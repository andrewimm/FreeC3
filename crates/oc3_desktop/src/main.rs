use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use glyphon::{
    Attrs, Buffer as TextBuffer, Cache as GlyphonCache, Color as TextColor, Family, FontSystem,
    Metrics, Resolution, Shaping, SwashCache, TextArea, TextAtlas, TextBounds, TextRenderer,
    Viewport,
};
use rand::SeedableRng;
use rand_chacha::ChaCha8Rng;
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{WindowAttributes, WindowId};

use oc3_core::ai::{Agent, SimpleAgent};
use oc3_core::engine::{Engine, GameConfig};
use oc3_core::protocol::{Command, Event, PlayerView, TileSnapshot};
use oc3_core::tile::Visibility;
use oc3_core::types::{PlayerId, TileCoord};
use oc3_core::world::WorldConfig;

mod animation;
mod camera;
mod colors;
mod input;
mod instances;
mod renderer;

use animation::AnimationState;
use camera::{Camera, CameraUniform};
use colors::{ownership_tint, player_color, road_tint, terrain_color};
use input::InputState;
use instances::{CityInstance, TileInstance, UnitInstance};
use renderer::Renderer;

const MAP_WIDTH: u32 = 50;
const MAP_HEIGHT: u32 = 32;
const NUM_PLAYERS: u8 = 3;
const MAX_TURNS: u32 = 100;
const SEED: u64 = 42;
const AI_STEP_INTERVAL: f32 = 0.1; // seconds between AI actions

struct TextState {
    font_system: FontSystem,
    swash_cache: SwashCache,
    atlas: TextAtlas,
    viewport: Viewport,
    text_renderer: TextRenderer,
}

struct RenderState {
    renderer: Renderer,
    text_state: TextState,
}

struct GameState {
    engine: Engine,
    agents: Vec<Box<dyn Agent>>,
    camera: Camera,
    animations: AnimationState,
    input: InputState,
    viewing_player: PlayerId,
    cached_view: Option<PlayerView>,
    ai_timer: f32,
    last_frame: Instant,
    game_over: bool,
    frame_count: u64,
    fps_timer: f32,
    current_fps: f32,
    paused: bool,
    /// When true, all players are AI-controlled (spectator mode).
    /// When false, player 0 is human-controlled.
    auto_play: bool,
}

struct DesktopApp {
    render_state: Option<RenderState>,
    game_state: Option<GameState>,
}

impl DesktopApp {
    fn new() -> Self {
        DesktopApp {
            render_state: None,
            game_state: None,
        }
    }

    fn init_game(&mut self) {
        let config = GameConfig {
            world: WorldConfig {
                width: MAP_WIDTH,
                height: MAP_HEIGHT,
                wrap_x: true,
                num_players: NUM_PLAYERS,
                seed: SEED,
            },
            mod_paths: vec!["base".to_string()],
            units_per_player: vec!["warrior".to_string(), "settler".to_string()],
            max_turns: Some(MAX_TURNS),
        };

        let engine = Engine::new_game(&config).unwrap();
        let agents: Vec<Box<dyn Agent>> = (0..NUM_PLAYERS)
            .map(|i| {
                let agent_seed = SEED.wrapping_add(i as u64);
                Box::new(SimpleAgent::new(ChaCha8Rng::seed_from_u64(agent_seed))) as Box<dyn Agent>
            })
            .collect();

        let camera = Camera::new(
            MAP_WIDTH as f32,
            MAP_HEIGHT as f32,
            1280.0,
            720.0,
            config.world.wrap_x,
        );

        // Check environment for play mode: AUTOPLAY=1 for spectator, default is human play.
        let auto_play = std::env::var("AUTOPLAY").is_ok_and(|v| v == "1");

        // Auto-produce warriors for human player's cities (production gap stopgap)
        // This handles the case where cities have no production set
        let viewing_player = PlayerId(0);

        self.game_state = Some(GameState {
            engine,
            agents,
            camera,
            animations: AnimationState::new(),
            input: InputState::new(),
            viewing_player,
            cached_view: None,
            ai_timer: 0.0,
            last_frame: Instant::now(),
            game_over: false,
            frame_count: 0,
            fps_timer: 0.0,
            current_fps: 0.0,
            paused: false,
            auto_play,
        });

        // On game start in human mode, select first moveable unit and center camera
        if !auto_play {
            if let Some(game) = &mut self.game_state {
                Self::select_first_moveable_unit(game);
            }
        }
    }

    fn step_ai(game: &mut GameState) {
        if game.game_over || game.paused {
            return;
        }

        if game.engine.is_game_over().is_some() {
            game.game_over = true;
            game.cached_view = None;
            return;
        }

        let current = game.engine.current_player();

        if !game.engine.is_player_alive(current) {
            game.engine.submit_command(current, Command::EndTurn);
            game.cached_view = None;
            return;
        }

        let agent_idx = current.0 as usize;
        let view = game.engine.player_view(current);
        let available = game.engine.available_commands(current);
        let cmd = game.agents[agent_idx].decide(&view, &available);

        let is_end_turn = matches!(cmd, Command::EndTurn);

        let result = game.engine.submit_command(current, cmd);

        for event in &result.events {
            match event {
                Event::UnitMoved {
                    unit_id, from, to, ..
                } => {
                    game.animations.start_move(*unit_id, *from, *to);
                }
                Event::CombatStarted { tile, .. } => {
                    game.animations.start_combat_flash(*tile);
                }
                Event::UnitDestroyed { at, .. } => {
                    game.animations.start_combat_flash(*at);
                }
                _ => {}
            }
        }

        game.cached_view = None;

        if game.engine.is_game_over().is_some() {
            game.game_over = true;
        }

        if is_end_turn {
            game.viewing_player = game.engine.current_player();
        }
    }
}

/// Overlay info passed into tile instance building for hover/selection highlights.
struct TileOverlays {
    hovered_tile: Option<TileCoord>,
    selected_tile: Option<TileCoord>,
    /// Pulsing alpha for selection highlight (0.0 to 1.0 sine wave).
    selection_pulse: f32,
    /// Path preview tiles with color: (coord, [r,g,b,a]).
    path_tiles: Vec<(TileCoord, [f32; 4])>,
}

fn build_tile_instances(
    view: &PlayerView,
    flash_tiles: &[(oc3_core::types::TileCoord, f32)],
    overlays: &TileOverlays,
) -> Vec<TileInstance> {
    let mut instances = Vec::with_capacity(view.visible_tiles.len());

    for tile in &view.visible_tiles {
        let mut color = terrain_color(tile.terrain);

        if tile.road_level > 0 {
            color = road_tint(color);
        }

        if let Some(owner) = tile.owner {
            color = ownership_tint(color, owner);
        }

        for (flash_tile, intensity) in flash_tiles {
            if tile.coord == *flash_tile {
                let flash_color = [1.0, 0.3, 0.2];
                for i in 0..3 {
                    color[i] = color[i] * (1.0 - intensity) + flash_color[i] * intensity;
                }
            }
        }

        // Hover highlight: brighten the tile slightly
        if overlays.hovered_tile == Some(tile.coord) && tile.visibility != Visibility::Unseen {
            for c in &mut color {
                *c = (*c + 0.15).min(1.0);
            }
        }

        // Selection highlight: pulsing yellow-white tint
        if overlays.selected_tile == Some(tile.coord) && tile.visibility != Visibility::Unseen {
            let pulse = overlays.selection_pulse;
            let sel_color = [1.0, 0.95, 0.4];
            for i in 0..3 {
                color[i] = color[i] * (1.0 - pulse * 0.4) + sel_color[i] * pulse * 0.4;
            }
        }

        // Path preview highlight
        for (path_coord, path_color) in &overlays.path_tiles {
            if tile.coord == *path_coord {
                let a = path_color[3];
                for i in 0..3 {
                    color[i] = color[i] * (1.0 - a) + path_color[i] * a;
                }
            }
        }

        let visibility = match tile.visibility {
            Visibility::Unseen => 0.0,
            Visibility::Revealed => 1.0,
            Visibility::Visible => 2.0,
        };

        let border_mask = compute_border_mask(tile, &view.visible_tiles, view.map_width);
        let border_color = tile.owner.map(player_color).unwrap_or([0.0; 3]);

        instances.push(TileInstance {
            position: [tile.coord.x as f32, tile.coord.y as f32],
            color,
            visibility,
            border_color,
            border_mask: border_mask as f32,
        });
    }

    instances
}

fn build_unit_instances(view: &PlayerView, animations: &AnimationState) -> Vec<UnitInstance> {
    let mut units_per_tile: HashMap<(u32, u32), u32> = HashMap::new();
    let mut tile_counter: HashMap<(u32, u32), u32> = HashMap::new();

    for unit in &view.known_units {
        *units_per_tile
            .entry((unit.position.x, unit.position.y))
            .or_insert(0) += 1;
    }

    let mut instances = Vec::with_capacity(view.known_units.len());

    for unit in &view.known_units {
        let visual_pos = animations.visual_position(unit.id, unit.position);
        let color = player_color(unit.owner);
        let shape = if unit.category == "civilian" {
            1.0
        } else {
            0.0
        };
        let hp_frac = if unit.max_hp > 0 {
            unit.hp as f32 / unit.max_hp as f32
        } else {
            1.0
        };

        let key = (unit.position.x, unit.position.y);
        let count = units_per_tile.get(&key).copied().unwrap_or(1);
        let idx = tile_counter.entry(key).or_insert(0);
        let offset = if count > 1 {
            let offset_val = (*idx as f32 - (count - 1) as f32 / 2.0) * 0.12;
            [offset_val, offset_val]
        } else {
            [0.0, 0.0]
        };
        *idx += 1;

        instances.push(UnitInstance {
            position: [visual_pos.x, visual_pos.y],
            color,
            shape,
            hp_frac,
            offset,
        });
    }

    instances
}

fn build_city_instances(view: &PlayerView) -> Vec<CityInstance> {
    view.own_cities
        .iter()
        .chain(view.known_cities.iter())
        .map(|city| CityInstance {
            position: [city.position.x as f32, city.position.y as f32],
            color: player_color(city.owner),
            population: city.population as f32,
        })
        .collect()
}

fn compute_border_mask(tile: &TileSnapshot, all_tiles: &[TileSnapshot], map_width: u32) -> u32 {
    let owner = match tile.owner {
        Some(o) => o,
        None => return 0,
    };

    let find_owner = |dx: i32, dy: i32| -> Option<PlayerId> {
        let nx = (tile.coord.x as i32 + dx).rem_euclid(map_width as i32) as u32;
        let ny = tile.coord.y as i32 + dy;
        if ny < 0 {
            return None;
        }
        let ny = ny as u32;
        all_tiles
            .iter()
            .find(|t| t.coord.x == nx && t.coord.y == ny)
            .and_then(|t| t.owner)
    };

    let mut mask = 0u32;
    if find_owner(0, -1) != Some(owner) {
        mask |= 1;
    }
    if find_owner(1, 0) != Some(owner) {
        mask |= 2;
    }
    if find_owner(0, 1) != Some(owner) {
        mask |= 4;
    }
    if find_owner(-1, 0) != Some(owner) {
        mask |= 8;
    }
    mask
}

/// Duplicate tile instances at each wrap offset for seamless x-axis wrapping.
fn apply_wrap_tile(instances: &[TileInstance], offsets: &[f32]) -> Vec<TileInstance> {
    if offsets.len() == 1 {
        return instances.to_vec();
    }
    let mut out = Vec::with_capacity(instances.len() * offsets.len());
    for offset in offsets {
        for inst in instances {
            let mut copy = *inst;
            copy.position[0] += offset;
            out.push(copy);
        }
    }
    out
}

/// Duplicate unit instances at each wrap offset.
fn apply_wrap_unit(instances: &[UnitInstance], offsets: &[f32]) -> Vec<UnitInstance> {
    if offsets.len() == 1 {
        return instances.to_vec();
    }
    let mut out = Vec::with_capacity(instances.len() * offsets.len());
    for offset in offsets {
        for inst in instances {
            let mut copy = *inst;
            copy.position[0] += offset;
            out.push(copy);
        }
    }
    out
}

/// Duplicate city instances at each wrap offset.
fn apply_wrap_city(instances: &[CityInstance], offsets: &[f32]) -> Vec<CityInstance> {
    if offsets.len() == 1 {
        return instances.to_vec();
    }
    let mut out = Vec::with_capacity(instances.len() * offsets.len());
    for offset in offsets {
        for inst in instances {
            let mut copy = *inst;
            copy.position[0] += offset;
            out.push(copy);
        }
    }
    out
}

impl ApplicationHandler for DesktopApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.render_state.is_some() {
            return;
        }

        let window_attrs = WindowAttributes::default()
            .with_title("OpenC3 — Desktop Viewer")
            .with_inner_size(winit::dpi::LogicalSize::new(1280.0, 720.0));

        let window = Arc::new(event_loop.create_window(window_attrs).unwrap());

        let gpu_renderer = Renderer::new(window.clone());

        let font_system = FontSystem::new();
        let swash_cache = SwashCache::new();
        let glyphon_cache = GlyphonCache::new(&gpu_renderer.device);
        let mut atlas = TextAtlas::new(
            &gpu_renderer.device,
            &gpu_renderer.queue,
            &glyphon_cache,
            gpu_renderer.config.format,
        );
        let viewport = Viewport::new(&gpu_renderer.device, &glyphon_cache);
        let text_renderer = TextRenderer::new(
            &mut atlas,
            &gpu_renderer.device,
            wgpu::MultisampleState::default(),
            None,
        );

        self.render_state = Some(RenderState {
            renderer: gpu_renderer,
            text_state: TextState {
                font_system,
                swash_cache,
                atlas,
                viewport,
                text_renderer,
            },
        });

        self.init_game();

        if let Some(game) = &mut self.game_state {
            let size = window.inner_size();
            game.camera
                .set_viewport(size.width as f32, size.height as f32);
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        match event {
            WindowEvent::CloseRequested => {
                event_loop.exit();
            }
            WindowEvent::Resized(new_size) => {
                if let Some(rs) = &mut self.render_state {
                    rs.renderer.resize(new_size);
                    rs.text_state.viewport.update(
                        &rs.renderer.queue,
                        Resolution {
                            width: new_size.width,
                            height: new_size.height,
                        },
                    );
                }
                if let Some(game) = &mut self.game_state {
                    game.camera
                        .set_viewport(new_size.width as f32, new_size.height as f32);
                }
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if let PhysicalKey::Code(key) = event.physical_key {
                    if let Some(game) = &mut self.game_state {
                        if event.state.is_pressed() {
                            game.input.keys_held.insert(key);
                        } else {
                            game.input.keys_held.remove(&key);
                        }
                    }
                    if event.state.is_pressed() && !event.repeat {
                        self.handle_key(key);
                    }
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                if state.is_pressed() {
                    self.handle_mouse_click(button);
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                if let Some(game) = &mut self.game_state {
                    let sx = position.x as f32;
                    let sy = position.y as f32;
                    game.input.mouse_screen_pos = (sx, sy);
                    let (mw, mh) = game
                        .cached_view
                        .as_ref()
                        .map(|v| (v.map_width, v.map_height))
                        .unwrap_or((MAP_WIDTH, MAP_HEIGHT));
                    game.input.hovered_tile = game.camera.screen_to_tile(sx, sy, mw, mh);
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                if let Some(game) = &mut self.game_state {
                    let (sx, sy) = game.input.mouse_screen_pos;
                    let factor = match delta {
                        winit::event::MouseScrollDelta::LineDelta(_, y) => {
                            if y > 0.0 {
                                1.15
                            } else {
                                0.87
                            }
                        }
                        winit::event::MouseScrollDelta::PixelDelta(pos) => {
                            if pos.y > 0.0 {
                                1.05
                            } else {
                                0.95
                            }
                        }
                    };
                    // Zoom toward cursor position
                    let (wx_before, wy_before) = game.camera.screen_to_world(sx, sy);
                    game.camera.zoom_by(factor, 0.0, 0.0);
                    let (wx_after, wy_after) = game.camera.screen_to_world(sx, sy);
                    // Adjust center so the world point under cursor stays fixed
                    game.camera.center_x += wx_before - wx_after;
                    game.camera.center_y += wy_before - wy_after;
                }
            }
            WindowEvent::RedrawRequested => {
                self.update_and_render();
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, _event_loop: &ActiveEventLoop) {
        if let Some(rs) = &self.render_state {
            rs.renderer.window.request_redraw();
        }
    }
}

impl DesktopApp {
    /// Computes path preview tile overlay colors.
    /// Returns (coord, [r, g, b, a]) for each tile in the path.
    fn compute_path_preview(game: &mut GameState) -> Vec<(TileCoord, [f32; 4])> {
        let unit_id = match game.input.selected_unit {
            Some(uid) => uid,
            None => return Vec::new(),
        };
        let hovered = match game.input.hovered_tile {
            Some(t) => t,
            None => return Vec::new(),
        };

        // Get unit movement for reachability coloring
        let unit_movement = {
            if game.cached_view.is_none() {
                game.cached_view = Some(game.engine.player_view(game.viewing_player));
            }
            let view = game.cached_view.as_ref().unwrap();
            view.known_units
                .iter()
                .find(|u| u.id == unit_id)
                .map(|u| u.movement)
                .unwrap_or(0)
        };

        if unit_movement <= 0 {
            return Vec::new();
        }

        let path_result = game
            .engine
            .query_path(game.viewing_player, unit_id, hovered);

        match path_result {
            Some(path) => {
                let mut tiles = Vec::with_capacity(path.tiles.len());
                // Skip first tile (unit's current position)
                for i in 1..path.tiles.len() {
                    let cost = path.costs[i];
                    let reachable_this_turn = cost <= unit_movement;
                    let color = if reachable_this_turn {
                        [0.3, 0.8, 1.0, 0.3] // light blue = reachable
                    } else {
                        [1.0, 0.7, 0.2, 0.25] // orange = beyond this turn
                    };
                    tiles.push((path.tiles[i], color));
                }
                // Mark the stop point (last reachable tile) with brighter highlight
                if let Some(stop_idx) = (1..path.tiles.len())
                    .rev()
                    .find(|&i| path.costs[i] <= unit_movement)
                {
                    if let Some(entry) = tiles.iter_mut().find(|t| t.0 == path.tiles[stop_idx]) {
                        entry.1 = [0.2, 1.0, 0.4, 0.45]; // bright green = stop point
                    }
                }
                tiles
            }
            None => {
                // No path — mark hovered tile red
                vec![(hovered, [1.0, 0.2, 0.2, 0.35])]
            }
        }
    }

    fn handle_mouse_click(&mut self, button: winit::event::MouseButton) {
        let game = match &mut self.game_state {
            Some(g) => g,
            None => return,
        };
        if game.auto_play {
            return;
        }

        let hovered = match game.input.hovered_tile {
            Some(t) => t,
            None => return,
        };

        // Refresh view if needed
        if game.cached_view.is_none() {
            game.cached_view = Some(game.engine.player_view(game.viewing_player));
        }
        let view = game.cached_view.as_ref().unwrap();

        match button {
            winit::event::MouseButton::Left => {
                // Select a friendly unit on the hovered tile
                let found = view
                    .known_units
                    .iter()
                    .find(|u| u.position == hovered && u.owner == game.viewing_player);
                game.input.selected_unit = found.map(|u| u.id);
            }
            winit::event::MouseButton::Right => {
                // Move or attack with selected unit
                self.handle_right_click(hovered);
            }
            _ => {}
        }
    }

    fn handle_right_click(&mut self, target: TileCoord) {
        let game = match &mut self.game_state {
            Some(g) => g,
            None => return,
        };

        let unit_id = match game.input.selected_unit {
            Some(uid) => uid,
            None => return,
        };

        // Check if current player's turn
        if game.engine.current_player() != game.viewing_player {
            return;
        }

        // Determine if there's an adjacent enemy to attack
        if game.cached_view.is_none() {
            game.cached_view = Some(game.engine.player_view(game.viewing_player));
        }
        let view = game.cached_view.as_ref().unwrap();

        // Find the selected unit's position
        let unit_pos = match view
            .known_units
            .iter()
            .find(|u| u.id == unit_id)
            .map(|u| u.position)
        {
            Some(p) => p,
            None => {
                game.input.selected_unit = None;
                return;
            }
        };

        // Check if target tile has an adjacent enemy unit (for attack)
        let enemy_on_target = view
            .known_units
            .iter()
            .find(|u| u.position == target && u.owner != game.viewing_player);

        let adjacent = is_adjacent(unit_pos, target, view.map_width, view.wrap_x);

        let cmd = if let Some(enemy) = enemy_on_target {
            if adjacent {
                Command::AttackUnit {
                    attacker: unit_id,
                    defender: enemy.id,
                }
            } else {
                // Not adjacent — move toward the enemy instead
                Command::MoveUnit {
                    unit_id,
                    destination: target,
                }
            }
        } else {
            Command::MoveUnit {
                unit_id,
                destination: target,
            }
        };

        let result = game.engine.submit_command(game.viewing_player, cmd);
        game.cached_view = None;

        // Process events into animations
        for event in &result.events {
            match event {
                Event::UnitMoved {
                    unit_id, from, to, ..
                } => {
                    game.animations.start_move(*unit_id, *from, *to);
                }
                Event::CombatStarted { tile, .. } => {
                    game.animations.start_combat_flash(*tile);
                }
                Event::UnitDestroyed {
                    unit_id: uid, at, ..
                } => {
                    game.animations.start_combat_flash(*at);
                    // If our selected unit was destroyed, deselect
                    if *uid == unit_id {
                        game.input.selected_unit = None;
                    }
                }
                Event::MoveInterrupted { unit_id: _, at, .. } => {
                    game.animations.start_combat_flash(*at);
                }
                _ => {}
            }
        }

        // If there were errors, flash the target tile red
        if !result.errors.is_empty() {
            game.animations.start_combat_flash(target);
        }

        // Auto-cycle: if unit's movement is exhausted, select next moveable unit
        if let Some(uid) = game.input.selected_unit {
            let view = game.engine.player_view(game.viewing_player);
            let unit_still_moveable = view
                .known_units
                .iter()
                .find(|u| u.id == uid)
                .map(|u| u.movement > 0)
                .unwrap_or(false);

            if !unit_still_moveable {
                // Find next moveable unit (excluding fortified and skipped)
                let next = view.known_units.iter().find(|u| {
                    u.owner == game.viewing_player
                        && u.movement > 0
                        && !u.fortified
                        && !u.skipped
                        && u.id != uid
                });
                if let Some(next_unit) = next {
                    game.input.selected_unit = Some(next_unit.id);
                    game.camera.center_on(next_unit.position);
                } else {
                    game.input.selected_unit = None;
                }
            }
            game.cached_view = Some(view);
        }
    }

    fn handle_key(&mut self, key: KeyCode) {
        match key {
            KeyCode::Escape => {
                if let Some(game) = &mut self.game_state {
                    game.input.selected_unit = None;
                }
            }
            KeyCode::Space => {
                let is_auto_play = self
                    .game_state
                    .as_ref()
                    .map(|g| g.auto_play)
                    .unwrap_or(false);
                if is_auto_play {
                    if let Some(game) = &mut self.game_state {
                        game.paused = !game.paused;
                    }
                } else {
                    self.handle_skip();
                }
            }
            KeyCode::Enter | KeyCode::NumpadEnter => {
                self.handle_end_turn();
            }
            KeyCode::KeyF => {
                // Found city with selected settler
                self.handle_found_city();
            }
            KeyCode::KeyX => {
                // Fortify selected unit
                self.handle_fortify();
            }
            KeyCode::Equal | KeyCode::NumpadAdd => {
                if let Some(game) = &mut self.game_state {
                    game.camera.zoom_by(1.2, 0.0, 0.0);
                }
            }
            KeyCode::Minus | KeyCode::NumpadSubtract => {
                if let Some(game) = &mut self.game_state {
                    game.camera.zoom_by(0.8, 0.0, 0.0);
                }
            }
            _ => {}
        }
    }

    fn handle_found_city(&mut self) {
        let game = match &mut self.game_state {
            Some(g) => g,
            None => return,
        };
        if game.auto_play || game.game_over {
            return;
        }
        let unit_id = match game.input.selected_unit {
            Some(uid) => uid,
            None => return,
        };
        if game.engine.current_player() != game.viewing_player {
            return;
        }

        // Check if FoundCity is available for this unit
        let available = game.engine.available_commands(game.viewing_player);
        let can_found = available
            .iter()
            .any(|cmd| matches!(cmd, oc3_core::protocol::AvailableCommand::FoundCity { unit_id: uid } if *uid == unit_id));
        if !can_found {
            return;
        }

        let result = game.engine.submit_command(
            game.viewing_player,
            Command::FoundCity {
                settler_id: unit_id,
                name: String::new(), // engine will assign a name
            },
        );
        game.cached_view = None;
        game.input.selected_unit = None;

        // Auto-set production for the new city so EndTurn becomes available
        if result.errors.is_empty() {
            Self::auto_set_production(game);
            Self::select_first_moveable_unit(game);
        }
    }

    fn handle_fortify(&mut self) {
        let game = match &mut self.game_state {
            Some(g) => g,
            None => return,
        };
        if game.auto_play || game.game_over {
            return;
        }
        let unit_id = match game.input.selected_unit {
            Some(uid) => uid,
            None => return,
        };
        if game.engine.current_player() != game.viewing_player {
            return;
        }

        game.engine
            .submit_command(game.viewing_player, Command::FortifyUnit { unit_id });
        game.cached_view = None;

        // Select next moveable unit (excluding fortified and skipped)
        let view = game.engine.player_view(game.viewing_player);
        let next = view.known_units.iter().find(|u| {
            u.owner == game.viewing_player
                && u.movement > 0
                && !u.fortified
                && !u.skipped
                && u.id != unit_id
        });
        if let Some(next_unit) = next {
            game.input.selected_unit = Some(next_unit.id);
            game.camera.center_on(next_unit.position);
        } else {
            game.input.selected_unit = None;
        }
        game.cached_view = Some(view);
    }

    fn handle_skip(&mut self) {
        let game = match &mut self.game_state {
            Some(g) => g,
            None => return,
        };
        if game.auto_play || game.game_over {
            return;
        }
        let unit_id = match game.input.selected_unit {
            Some(uid) => uid,
            None => return,
        };
        if game.engine.current_player() != game.viewing_player {
            return;
        }

        game.engine
            .submit_command(game.viewing_player, Command::SkipUnit { unit_id });
        game.cached_view = None;

        // Select next moveable unit (excluding skipped)
        let view = game.engine.player_view(game.viewing_player);
        let next = view.known_units.iter().find(|u| {
            u.owner == game.viewing_player
                && u.movement > 0
                && !u.fortified
                && !u.skipped
                && u.id != unit_id
        });
        if let Some(next_unit) = next {
            game.input.selected_unit = Some(next_unit.id);
            game.camera.center_on(next_unit.position);
        } else {
            game.input.selected_unit = None;
        }
        game.cached_view = Some(view);
    }

    fn handle_end_turn(&mut self) {
        let game = match &mut self.game_state {
            Some(g) => g,
            None => return,
        };
        if game.auto_play || game.game_over {
            return;
        }
        if game.engine.current_player() != game.viewing_player {
            return;
        }

        // Auto-set production for idle cities (production gap stopgap)
        Self::auto_set_production(game);

        // Submit EndTurn for the human player
        game.input.selected_unit = None;
        let result = game
            .engine
            .submit_command(game.viewing_player, Command::EndTurn);
        game.cached_view = None;

        if !result.errors.is_empty() {
            // EndTurn still failed — shouldn't happen after auto-set, but just in case
            return;
        }

        // Process AI turns until it's the human's turn again (or game over)
        Self::process_ai_turns(game);

        // Auto-select first moveable unit
        Self::select_first_moveable_unit(game);
    }

    /// Run all AI player turns until it's the human player's turn again.
    fn process_ai_turns(game: &mut GameState) {
        let human = game.viewing_player;
        let mut safety = 0;
        let max_iterations = 5000; // prevent infinite loop

        while game.engine.current_player() != human && !game.game_over && safety < max_iterations {
            safety += 1;

            if game.engine.is_game_over().is_some() {
                game.game_over = true;
                break;
            }

            let current = game.engine.current_player();
            if !game.engine.is_player_alive(current) {
                game.engine.submit_command(current, Command::EndTurn);
                continue;
            }

            let view = game.engine.player_view(current);
            let available = game.engine.available_commands(current);
            let agent_idx = current.0 as usize;
            let cmd = game.agents[agent_idx].decide(&view, &available);
            let is_end_turn = matches!(cmd, Command::EndTurn);

            let result = game.engine.submit_command(current, cmd);

            // Queue animations for events visible to the human player
            let human_view = game.engine.player_view(human);
            for event in &result.events {
                match event {
                    Event::UnitMoved {
                        unit_id, from, to, ..
                    } => {
                        // Only animate if human can see either the from or to tile
                        let visible = human_view.visible_tiles.iter().any(|t| {
                            (t.coord == *from || t.coord == *to)
                                && t.visibility == Visibility::Visible
                        });
                        if visible {
                            game.animations.start_move(*unit_id, *from, *to);
                        }
                    }
                    Event::CombatStarted { tile, .. } => {
                        let visible = human_view
                            .visible_tiles
                            .iter()
                            .any(|t| t.coord == *tile && t.visibility == Visibility::Visible);
                        if visible {
                            game.animations.start_combat_flash(*tile);
                        }
                    }
                    Event::UnitDestroyed { at, .. } => {
                        let visible = human_view
                            .visible_tiles
                            .iter()
                            .any(|t| t.coord == *at && t.visibility == Visibility::Visible);
                        if visible {
                            game.animations.start_combat_flash(*at);
                        }
                    }
                    _ => {}
                }
            }

            if game.engine.is_game_over().is_some() {
                game.game_over = true;
                break;
            }

            if !is_end_turn {
                continue;
            }
        }

        game.cached_view = None;
    }

    /// Auto-set production for idle cities (production gap stopgap).
    /// Picks the first non-wealth unit option (usually warrior).
    fn auto_set_production(game: &mut GameState) {
        let available = game.engine.available_commands(game.viewing_player);
        for cmd in &available {
            if let oc3_core::protocol::AvailableCommand::SetProduction { city_id, options } = cmd {
                // Pick the first unit option (skip Wealth)
                let item = options
                    .iter()
                    .find(|o| !matches!(o.item, oc3_core::city::ProductionItem::Wealth))
                    .or(options.first());
                if let Some(opt) = item {
                    game.engine.submit_command(
                        game.viewing_player,
                        Command::SetProduction {
                            city_id: *city_id,
                            item: opt.item.clone(),
                        },
                    );
                }
            }
        }
    }

    /// Select the first unit belonging to the human player that still has movement
    /// and hasn't been fortified or skipped.
    fn select_first_moveable_unit(game: &mut GameState) {
        let view = game.engine.player_view(game.viewing_player);
        let next = view.known_units.iter().find(|u| {
            u.owner == game.viewing_player && u.movement > 0 && !u.fortified && !u.skipped
        });
        if let Some(unit) = next {
            game.input.selected_unit = Some(unit.id);
            game.camera.center_on(unit.position);
        } else {
            game.input.selected_unit = None;
        }
        game.cached_view = Some(view);
    }

    fn update_and_render(&mut self) {
        let game = match &mut self.game_state {
            Some(g) => g,
            None => return,
        };

        // Delta time
        let now = Instant::now();
        let dt = now.duration_since(game.last_frame).as_secs_f32();
        game.last_frame = now;

        // FPS counter
        game.frame_count += 1;
        game.fps_timer += dt;
        if game.fps_timer >= 1.0 {
            game.current_fps = game.frame_count as f32 / game.fps_timer;
            game.frame_count = 0;
            game.fps_timer = 0.0;
        }

        // Smooth camera pan from held keys
        {
            let pan_speed = 15.0; // tiles per second
            let mut dx = 0.0f32;
            let mut dy = 0.0f32;
            if game.input.keys_held.contains(&KeyCode::ArrowLeft)
                || game.input.keys_held.contains(&KeyCode::KeyA)
            {
                dx -= pan_speed * dt;
            }
            if game.input.keys_held.contains(&KeyCode::ArrowRight)
                || game.input.keys_held.contains(&KeyCode::KeyD)
            {
                dx += pan_speed * dt;
            }
            if game.input.keys_held.contains(&KeyCode::ArrowUp)
                || game.input.keys_held.contains(&KeyCode::KeyW)
            {
                dy -= pan_speed * dt;
            }
            if game.input.keys_held.contains(&KeyCode::ArrowDown)
                || game.input.keys_held.contains(&KeyCode::KeyS)
            {
                dy += pan_speed * dt;
            }
            if dx != 0.0 || dy != 0.0 {
                // pan() takes pixel deltas, so convert tile offset to pixels
                game.camera
                    .pan(-dx * game.camera.zoom, -dy * game.camera.zoom);
            }
        }

        // AI step timer — only auto-step when in auto_play mode
        if game.auto_play {
            game.ai_timer += dt;
            if game.ai_timer >= AI_STEP_INTERVAL {
                game.ai_timer -= AI_STEP_INTERVAL;
                Self::step_ai(game);
            }
        }

        // Update animations
        game.animations.update(dt);

        // Get or refresh the player view
        if game.cached_view.is_none() {
            game.cached_view = Some(game.engine.player_view(game.viewing_player));
        }

        // Compute path preview (needs &mut engine for pathfinding)
        let path_tiles = if !game.auto_play {
            Self::compute_path_preview(game)
        } else {
            Vec::new()
        };

        // Build instance data from game state
        let flash_tiles = game.animations.combat_flash_tiles();
        let view = game.cached_view.as_ref().unwrap();
        let wrap_offsets = game.camera.wrap_offsets();

        // Compute selection pulse (sine wave 0.2..0.5 over ~1 second)
        let pulse_time = game.frame_count as f32 * 0.016; // ~60fps approximation
        let selection_pulse = 0.35 + 0.15 * (pulse_time * 4.0).sin();

        // Find selected unit's tile
        let selected_tile = game.input.selected_unit.and_then(|uid| {
            view.known_units
                .iter()
                .find(|u| u.id == uid)
                .map(|u| u.position)
        });

        let overlays = TileOverlays {
            hovered_tile: game.input.hovered_tile,
            selected_tile,
            selection_pulse,
            path_tiles,
        };

        let tile_instances = apply_wrap_tile(
            &build_tile_instances(view, &flash_tiles, &overlays),
            &wrap_offsets,
        );
        let unit_instances =
            apply_wrap_unit(&build_unit_instances(view, &game.animations), &wrap_offsets);
        let city_instances = apply_wrap_city(&build_city_instances(view), &wrap_offsets);

        // Extract values we need for text/title before borrowing render_state
        let camera_uniform = game.camera.to_uniform();
        let turn = game.engine.current_turn();
        let viewing_player = game.viewing_player;
        let game_over = game.game_over;
        let paused = game.paused;
        let fps = game.current_fps;
        let winner = game.engine.is_game_over();
        let camera_center_x = game.camera.center_x;
        let camera_center_y = game.camera.center_y;
        let camera_zoom = game.camera.zoom;
        let gold = view.gold;
        let map_width_f = view.map_width as f32;
        let map_height_f = view.map_height as f32;

        // Selected unit info for HUD
        let selected_unit_info: Option<String> = game.input.selected_unit.and_then(|uid| {
            view.known_units.iter().find(|u| u.id == uid).map(|u| {
                format!(
                    "{} | HP: {}/{} | Move: {}/{}",
                    u.unit_type_name,
                    u.hp,
                    u.max_hp,
                    u.movement / 3,
                    u.max_movement / 3,
                )
            })
        });
        let auto_play = game.auto_play;

        // Check if EndTurn would be available (for HUD hint)
        let can_end_turn = if auto_play {
            false
        } else {
            let has_unhandled = view
                .known_units
                .iter()
                .any(|u| u.owner == viewing_player && u.movement > 0 && !u.fortified && !u.skipped);
            let has_idle_city = view.own_cities.iter().any(|c| c.producing.is_none());
            !has_unhandled && !has_idle_city
        };

        // Collect city info for text overlay (duplicated at wrap offsets)
        let city_info: Vec<(f32, f32, i32)> = view
            .own_cities
            .iter()
            .chain(view.known_cities.iter())
            .flat_map(|c| {
                wrap_offsets
                    .iter()
                    .map(move |off| (c.position.x as f32 + off, c.position.y as f32, c.population))
            })
            .collect();

        let rs = match &mut self.render_state {
            Some(rs) => rs,
            None => return,
        };

        // Update camera uniform
        rs.renderer.update_camera(&camera_uniform);

        // Update viewport
        let width = rs.renderer.config.width;
        let height = rs.renderer.config.height;
        rs.text_state
            .viewport
            .update(&rs.renderer.queue, Resolution { width, height });

        // Upload instances
        rs.renderer.upload_tiles(&tile_instances);
        rs.renderer.upload_units(&unit_instances);
        rs.renderer.upload_cities(&city_instances);

        // Minimap: build simplified tile instances and camera
        let minimap_w = 200.0f32;
        let minimap_h = 125.0f32;
        let minimap_margin = 10.0;
        let minimap_x = rs.renderer.config.width as f32 - minimap_w - minimap_margin;
        let minimap_y = rs.renderer.config.height as f32 - minimap_h - minimap_margin;
        let minimap_rect = [minimap_x, minimap_y, minimap_w, minimap_h];

        let minimap_tile_instances = build_minimap_tiles(view);
        rs.renderer.upload_minimap_tiles(&minimap_tile_instances);

        // Minimap camera: center on the full map, zoom to fit minimap viewport
        let minimap_camera = CameraUniform {
            center: [map_width_f / 2.0, map_height_f / 2.0],
            zoom: (minimap_w / map_width_f).min(minimap_h / map_height_f),
            aspect: minimap_w / minimap_h,
            viewport_w: minimap_w,
            viewport_h: minimap_h,
            _pad0: 0.0,
            _pad1: 0.0,
        };
        rs.renderer.update_minimap_camera(&minimap_camera);

        // Prepare text overlays
        let width_f = width as f32;
        let height_f = height as f32;

        let hud_text = if game_over {
            let w = winner.map(|p| p.0).unwrap_or(0);
            format!("GAME OVER — Player {} wins!", w)
        } else if auto_play {
            format!(
                "Turn {} — Player {} | Gold: {} | Space=Pause  WASD=Pan  +/-=Zoom",
                turn, viewing_player.0, gold
            )
        } else {
            let end_hint = if can_end_turn { " Enter=End" } else { "" };
            format!(
                "Turn {} | Gold: {} | LClick=Select RClick=Move/Attack{end_hint} Space=Skip F=City X=Fortify",
                turn, gold
            )
        };

        // Unit info HUD (bottom-left)
        let unit_hud_text = selected_unit_info.unwrap_or_default();

        {
            let ts = &mut rs.text_state;

            let mut hud_buffer = TextBuffer::new(&mut ts.font_system, Metrics::new(18.0, 22.0));
            hud_buffer.set_size(&mut ts.font_system, Some(width_f), Some(30.0));
            hud_buffer.set_text(
                &mut ts.font_system,
                &hud_text,
                &Attrs::new().family(Family::Monospace),
                Shaping::Basic,
                None,
            );
            hud_buffer.shape_until_scroll(&mut ts.font_system, false);

            // Unit info HUD (bottom-left)
            let mut unit_buffer = TextBuffer::new(&mut ts.font_system, Metrics::new(16.0, 20.0));
            unit_buffer.set_size(&mut ts.font_system, Some(width_f - 20.0), Some(24.0));
            unit_buffer.set_text(
                &mut ts.font_system,
                &unit_hud_text,
                &Attrs::new().family(Family::Monospace),
                Shaping::Basic,
                None,
            );
            unit_buffer.shape_until_scroll(&mut ts.font_system, false);

            let mut all_text_areas = vec![
                TextArea {
                    buffer: &hud_buffer,
                    left: 10.0,
                    top: 5.0,
                    scale: 1.0,
                    bounds: TextBounds {
                        left: 0,
                        top: 0,
                        right: width_f as i32,
                        bottom: height_f as i32,
                    },
                    default_color: TextColor::rgb(240, 240, 240),
                    custom_glyphs: &[],
                },
                TextArea {
                    buffer: &unit_buffer,
                    left: 10.0,
                    top: height_f - 28.0,
                    scale: 1.0,
                    bounds: TextBounds {
                        left: 0,
                        top: 0,
                        right: width_f as i32,
                        bottom: height_f as i32,
                    },
                    default_color: TextColor::rgb(255, 255, 180),
                    custom_glyphs: &[],
                },
            ];

            // City population labels
            let mut city_buffers: Vec<(TextBuffer, f32, f32)> = Vec::new();
            for &(cx, cy, pop) in &city_info {
                let screen_x = (cx + 0.5 - camera_center_x) * camera_zoom + width_f / 2.0;
                let screen_y = (cy + 0.5 - camera_center_y) * camera_zoom + height_f / 2.0;

                if screen_x < -50.0
                    || screen_x > width_f + 50.0
                    || screen_y < -50.0
                    || screen_y > height_f + 50.0
                {
                    continue;
                }

                let mut buf = TextBuffer::new(&mut ts.font_system, Metrics::new(14.0, 16.0));
                buf.set_size(&mut ts.font_system, Some(60.0), Some(20.0));
                buf.set_text(
                    &mut ts.font_system,
                    &format!("{}", pop),
                    &Attrs::new().family(Family::Monospace),
                    Shaping::Basic,
                    None,
                );
                buf.shape_until_scroll(&mut ts.font_system, false);
                city_buffers.push((buf, screen_x, screen_y));
            }

            for (buf, sx, sy) in &city_buffers {
                all_text_areas.push(TextArea {
                    buffer: buf,
                    left: sx - 10.0,
                    top: sy - 8.0,
                    scale: 1.0,
                    bounds: TextBounds {
                        left: 0,
                        top: 0,
                        right: width_f as i32,
                        bottom: height_f as i32,
                    },
                    default_color: TextColor::rgb(255, 255, 255),
                    custom_glyphs: &[],
                });
            }

            let _ = ts.text_renderer.prepare(
                &rs.renderer.device,
                &rs.renderer.queue,
                &mut ts.font_system,
                &mut ts.atlas,
                &ts.viewport,
                all_text_areas,
                &mut ts.swash_cache,
            );
        }

        // Render with text (ts borrow is dropped, can now borrow renderer + text_state separately)
        let text_info = Some((
            &rs.text_state.text_renderer,
            &rs.text_state.atlas,
            &rs.text_state.viewport,
        ));
        match rs
            .renderer
            .render_with_minimap(text_info, Some(minimap_rect))
        {
            Ok(()) => {}
            Err(wgpu::SurfaceError::Lost) => {
                let size = rs.renderer.window.inner_size();
                rs.renderer.resize(size);
            }
            Err(wgpu::SurfaceError::OutOfMemory) => {
                log::error!("Out of GPU memory");
            }
            Err(e) => {
                log::warn!("Surface error: {:?}", e);
            }
        }

        // Update window title
        let status = if game_over {
            let w = winner.map(|p| p.0).unwrap_or(0);
            format!("GAME OVER — Player {} wins!", w)
        } else if paused {
            "PAUSED".to_string()
        } else {
            format!("Turn {} — Player {}", turn, viewing_player.0)
        };
        rs.renderer
            .window
            .set_title(&format!("OpenC3 — {} — {:.0} FPS", status, fps));
    }
}

/// Build simplified tile instances for the minimap (no borders, no wrapping).
fn build_minimap_tiles(view: &PlayerView) -> Vec<TileInstance> {
    let mut instances = Vec::with_capacity(view.visible_tiles.len());

    // Build a set of unit positions and city positions for dots
    let mut unit_positions: HashMap<(u32, u32), PlayerId> = HashMap::new();
    for unit in &view.known_units {
        unit_positions
            .entry((unit.position.x, unit.position.y))
            .or_insert(unit.owner);
    }

    let mut city_positions: HashMap<(u32, u32), PlayerId> = HashMap::new();
    for city in view.own_cities.iter().chain(view.known_cities.iter()) {
        city_positions
            .entry((city.position.x, city.position.y))
            .or_insert(city.owner);
    }

    for tile in &view.visible_tiles {
        let mut color = match tile.visibility {
            Visibility::Unseen => [0.05, 0.05, 0.08],
            Visibility::Revealed => {
                let mut c = terrain_color(tile.terrain);
                for v in &mut c {
                    *v *= 0.4;
                }
                c
            }
            Visibility::Visible => terrain_color(tile.terrain),
        };

        // Ownership tint
        if let Some(owner) = tile.owner {
            if tile.visibility != Visibility::Unseen {
                color = ownership_tint(color, owner);
            }
        }

        // City dot: override with bright player color
        if let Some(&owner) = city_positions.get(&(tile.coord.x, tile.coord.y)) {
            let pc = player_color(owner);
            color = [pc[0] * 0.9 + 0.1, pc[1] * 0.9 + 0.1, pc[2] * 0.9 + 0.1];
        }
        // Unit dot: override with player color (cities take priority above)
        else if let Some(&owner) = unit_positions.get(&(tile.coord.x, tile.coord.y)) {
            if tile.visibility == Visibility::Visible {
                color = player_color(owner);
            }
        }

        instances.push(TileInstance {
            position: [tile.coord.x as f32, tile.coord.y as f32],
            color,
            visibility: 2.0, // always fully visible on minimap (fog applied via color above)
            border_color: [0.0; 3],
            border_mask: 0.0,
        });
    }

    instances
}

/// Check if two tiles are adjacent (including diagonal), handling x-wrapping.
fn is_adjacent(a: TileCoord, b: TileCoord, map_width: u32, wrap_x: bool) -> bool {
    let dy = (a.y as i32 - b.y as i32).abs();
    if dy > 1 {
        return false;
    }
    let dx = (a.x as i32 - b.x as i32).abs();
    let dx = if wrap_x {
        dx.min((map_width as i32) - dx)
    } else {
        dx
    };
    dx <= 1 && (dx + dy) > 0
}

fn main() {
    env_logger::init();
    log::info!("OpenC3 Desktop Viewer starting...");

    let event_loop = EventLoop::new().unwrap();
    event_loop.set_control_flow(winit::event_loop::ControlFlow::Poll);

    let mut app = DesktopApp::new();
    event_loop.run_app(&mut app).unwrap();
}
