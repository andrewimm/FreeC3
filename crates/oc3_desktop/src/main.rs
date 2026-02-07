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
use oc3_core::types::PlayerId;
use oc3_core::world::WorldConfig;

mod animation;
mod camera;
mod colors;
mod instances;
mod renderer;

use animation::AnimationState;
use camera::Camera;
use colors::{ownership_tint, player_color, road_tint, terrain_color};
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
    viewing_player: PlayerId,
    cached_view: Option<PlayerView>,
    ai_timer: f32,
    last_frame: Instant,
    game_over: bool,
    frame_count: u64,
    fps_timer: f32,
    current_fps: f32,
    paused: bool,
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

        self.game_state = Some(GameState {
            engine,
            agents,
            camera,
            animations: AnimationState::new(),
            viewing_player: PlayerId(0),
            cached_view: None,
            ai_timer: 0.0,
            last_frame: Instant::now(),
            game_over: false,
            frame_count: 0,
            fps_timer: 0.0,
            current_fps: 0.0,
            paused: false,
        });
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

fn build_tile_instances(
    view: &PlayerView,
    flash_tiles: &[(oc3_core::types::TileCoord, f32)],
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
                if event.state.is_pressed() {
                    if let PhysicalKey::Code(key) = event.physical_key {
                        self.handle_key(key);
                    }
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                if let Some(game) = &mut self.game_state {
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
                    game.camera.zoom_by(factor, 0.0, 0.0);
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
    fn handle_key(&mut self, key: KeyCode) {
        match key {
            KeyCode::Escape => {
                // handled in window_event via event_loop.exit()
                // but we can't access event_loop here, so just ignore
            }
            KeyCode::Space => {
                if let Some(game) = &mut self.game_state {
                    game.paused = !game.paused;
                }
            }
            KeyCode::ArrowLeft | KeyCode::KeyA => {
                if let Some(game) = &mut self.game_state {
                    game.camera.pan(50.0, 0.0);
                }
            }
            KeyCode::ArrowRight | KeyCode::KeyD => {
                if let Some(game) = &mut self.game_state {
                    game.camera.pan(-50.0, 0.0);
                }
            }
            KeyCode::ArrowUp | KeyCode::KeyW => {
                if let Some(game) = &mut self.game_state {
                    game.camera.pan(0.0, 50.0);
                }
            }
            KeyCode::ArrowDown | KeyCode::KeyS => {
                if let Some(game) = &mut self.game_state {
                    game.camera.pan(0.0, -50.0);
                }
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

        // AI step timer
        game.ai_timer += dt;
        if game.ai_timer >= AI_STEP_INTERVAL {
            game.ai_timer -= AI_STEP_INTERVAL;
            Self::step_ai(game);
        }

        // Update animations
        game.animations.update(dt);

        // Get or refresh the player view
        if game.cached_view.is_none() {
            game.cached_view = Some(game.engine.player_view(game.viewing_player));
        }

        // Build instance data from game state (no &mut self needed)
        let flash_tiles = game.animations.combat_flash_tiles();
        let view = game.cached_view.as_ref().unwrap();
        let wrap_offsets = game.camera.wrap_offsets();
        let tile_instances =
            apply_wrap_tile(&build_tile_instances(view, &flash_tiles), &wrap_offsets);
        let unit_instances = apply_wrap_unit(
            &build_unit_instances(view, &game.animations),
            &wrap_offsets,
        );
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

        // Prepare text overlays
        let width_f = width as f32;
        let height_f = height as f32;

        let hud_text = if game_over {
            let w = winner.map(|p| p.0).unwrap_or(0);
            format!("GAME OVER — Player {} wins!", w)
        } else {
            format!(
                "Turn {} — Player {} | Gold: {} | Space=Pause  WASD=Pan  +/-=Zoom",
                turn, viewing_player.0, gold
            )
        };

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

            let mut all_text_areas = vec![TextArea {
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
            }];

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
        match rs.renderer.render(text_info) {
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

fn main() {
    env_logger::init();
    log::info!("OpenC3 Desktop Viewer starting...");

    let event_loop = EventLoop::new().unwrap();
    event_loop.set_control_flow(winit::event_loop::ControlFlow::Poll);

    let mut app = DesktopApp::new();
    event_loop.run_app(&mut app).unwrap();
}
