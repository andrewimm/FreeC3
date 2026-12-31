use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use glyphon::cosmic_text::Align;
use glyphon::FontSystem;
use rand::SeedableRng;
use rand_chacha::ChaCha8Rng;
use winit::application::ApplicationHandler;
use winit::event::{MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{WindowAttributes, WindowId};

use fc3_core::ai::{Agent, SimpleAgent};
use fc3_core::engine::{Engine, GameConfig};
use fc3_core::id::{CityId, UnitId};
use fc3_core::protocol::{
    AvailableCommand, Command, CommandResult, Event, PlayerView, TileSnapshot,
};
use fc3_core::tile::{Vegetation, Visibility};
use fc3_core::types::{PlayerId, TileCoord};
use fc3_core::world::WorldConfig;

mod advisor;
mod animation;
mod borders;
mod camera;
mod city_atlas;
mod city_view;
mod colors;
mod features;
mod ini;
mod input;
mod instances;
mod junctions;
mod menu;
mod renderer;
mod screen;
mod tech_dialog;
mod terrain_atlas;
mod text;
mod ui_atlas;
mod ui_box;
mod ui_component;
mod ui_layer;
mod unit_atlas;

use animation::AnimationState;
use borders::{border_edges, build_border_instances, owners};
use camera::{adjust_y_for_wrap, logical_to_iso, Camera, CameraUniform};
use city_view::CityViewData;
use colors::{
    improvement_tint, ownership_tint, player_color, road_tint, terrain_color, vegetation_tint,
};
use features::{build_feature_instances, wrap_back_to_front};
use input::{InputState, DOUBLE_CLICK_MS};
use instances::{
    CityInstance, JunctionInstance, PathLineInstance, SelectionCircleInstance, SpriteInstance,
    TileInstance, UIRectInstance, UITexturedRectInstance, UnitInstance,
};
use junctions::{apply_wrap_junction, build_junction_instances, known_tiles, MapShape};
use renderer::{Renderer, UnitDrawBatch};
use screen::UIScreen;
use tech_dialog::{TechDialog, TechDialogAction, TechDialogProps, TechItem};
use text::{Label, TextState};
use ui_box::{BoxImage, BoxState, UIBox};
use ui_component::{flatten, BuildCtx, FlattenedUI, StateStore};
use ui_layer::{build_layer_visuals, LayerEvent, PopupMenu, PopupMenuItem, RectElement, UILayer};

const MAP_WIDTH: u32 = 60;
const MAP_HEIGHT: u32 = 60;
const NUM_PLAYERS: u8 = 3;
const MAX_TURNS: u32 = 100;
const SEED: u64 = 42;
const AI_STEP_INTERVAL: f32 = 0.1; // seconds between AI actions

const MINIMAP_W: f32 = 200.0;
const MINIMAP_H: f32 = 125.0;
const MINIMAP_MARGIN: f32 = 10.0;

struct RenderState {
    text_state: TextState, // dropped before renderer so GPU resources release while device is alive
    renderer: Renderer,
    /// What the renderer's map surface and city buffers hold, if it is still the map.
    uploaded_map: Option<MapKey>,
    /// What the renderer's minimap tile buffer holds, if it is still the minimap: the
    /// state version, and the iso center and extent of its tiles.
    uploaded_minimap: Option<(u64, (f32, f32, f32, f32))>,
}

/// Everything the instances of the map surface and the cities are built from.
#[derive(PartialEq)]
struct MapKey {
    state_version: u64,
    wrap_offsets: Vec<f32>,
    /// None with terrain art, where the tile tints do not show.
    overlays: Option<TileOverlays>,
}

impl RenderState {
    /// Upload the map surface and the cities, unless the buffers already hold them.
    fn upload_map(
        &mut self,
        view: &PlayerView,
        state_version: u64,
        wrap_offsets: &[f32],
        overlays: TileOverlays,
    ) {
        let renderer = &mut self.renderer;
        let key = MapKey {
            state_version,
            wrap_offsets: wrap_offsets.to_vec(),
            overlays: (!renderer.terrain_atlas.has_terrain()).then_some(overlays),
        };
        if self.uploaded_map.as_ref() == Some(&key) {
            return;
        }

        let map = build_map_instances(view, key.overlays.as_ref(), &renderer.terrain_atlas);
        renderer.upload_junctions(&apply_wrap_junction(
            &map.junctions,
            wrap_offsets,
            view.map_height,
            view.wrap_y,
        ));
        let wrap_sprites = |sprites: &[SpriteInstance]| {
            wrap_back_to_front(sprites, wrap_offsets, view.map_height, view.wrap_y)
        };
        renderer.upload_features(&wrap_sprites(&map.features));
        renderer.upload_borders(&wrap_sprites(&map.borders));
        renderer.upload_tiles(&apply_wrap_tile(&map.tiles, wrap_offsets));

        let city_rect = renderer.city_atlas.get_rect(0, 0); // ancient era town
        let cities = build_city_instances(view, city_rect);
        renderer.upload_cities(&apply_wrap_city(&cities, wrap_offsets));

        self.uploaded_map = Some(key);
    }

    /// Upload the minimap with its left edge at `x`. Returns its rectangle on screen.
    fn upload_minimap(
        &mut self,
        view: &PlayerView,
        state_version: u64,
        camera: &Camera,
        x: f32,
    ) -> [f32; 4] {
        let map_height = view.map_height as f32;
        let (center_x, center_y, iso_w, iso_h) = match self.uploaded_minimap {
            Some((version, extent)) if version == state_version => extent,
            _ => {
                self.renderer
                    .upload_minimap_tiles(&build_minimap_tiles(view));
                // Zoom into the revealed area when it's smaller than the full map
                let map_width = view.map_width as f32;
                let extent = minimap_visible_extent(view, map_width, map_height, view.wrap_y)
                    .unwrap_or_else(|| minimap_iso_extent(map_width, map_height, view.wrap_y));
                self.uploaded_minimap = Some((state_version, extent));
                extent
            }
        };

        let zoom = (MINIMAP_W / iso_w).min(MINIMAP_H / iso_h);
        self.renderer.update_minimap_camera(&CameraUniform {
            center: [center_x, center_y],
            zoom,
            aspect: MINIMAP_W / MINIMAP_H,
            viewport_w: MINIMAP_W,
            viewport_h: MINIMAP_H,
            map_height,
            wrap_y: if view.wrap_y { 1.0 } else { 0.0 },
        });
        let viewport_indicator = build_minimap_viewport_indicator(
            camera,
            [center_x, center_y],
            zoom,
            MINIMAP_W,
            MINIMAP_H,
        );
        self.renderer.upload_minimap_overlay(&viewport_indicator);

        let y = self.renderer.config.height as f32 - MINIMAP_H - MINIMAP_MARGIN;
        [x, y, MINIMAP_W, MINIMAP_H]
    }

    /// Draw a frame from the uploaded buffers and the prepared text.
    fn render(&mut self, minimap_rect: [f32; 4]) {
        let text_info = Some(self.text_state.render_info());
        match self
            .renderer
            .render_with_minimap(text_info, Some(minimap_rect))
        {
            Ok(()) => {}
            Err(wgpu::SurfaceError::Lost) => {
                let size = self.renderer.window.inner_size();
                self.renderer.resize(size);
            }
            Err(wgpu::SurfaceError::OutOfMemory) => {
                log::error!("Out of GPU memory");
            }
            Err(e) => {
                log::warn!("Surface error: {:?}", e);
            }
        }
    }
}

/// A component-based dialog currently active on screen.
enum ActiveDialog {
    TechSelect { options: Vec<TechItem> },
}

struct GameState {
    engine: Engine,
    agents: Vec<Box<dyn Agent>>,
    camera: Camera,
    animations: AnimationState,
    input: InputState,
    viewing_player: PlayerId,
    /// The viewing player's view and available commands, kept until the state changes.
    cached_view: Option<Rc<PlayerView>>,
    cached_commands: Option<Rc<Vec<AvailableCommand>>>,
    /// Changes whenever the view may have changed.
    state_version: u64,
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
    /// Which UI screen/mode is currently active.
    active_screen: UIScreen,
    /// Set to true to close the application from a menu action.
    exit_requested: bool,
    /// Data for the city view screen, populated on entry.
    city_view_data: Option<CityViewData>,
    /// Stack of UI layers (popups, modals) rendered on top of the current screen.
    ui_layers: Vec<UILayer>,
    /// Debug: when true, all tiles shown as fully visible (no fog of war).
    debug_reveal: bool,
    /// When true, select next moveable unit once all queued animations finish.
    pending_auto_cycle: bool,
    /// When set, submit build_city for this unit once its animation finishes, then open city view.
    pending_found_city: Option<UnitId>,
    /// Action boxes displayed at the bottom of the screen for the selected unit.
    action_boxes: Vec<(UIBox, String)>,
    /// Which action box the mouse is currently hovering over.
    hovered_box_index: Option<usize>,
    /// Which action box is currently being pressed (mouse down).
    active_box_index: Option<usize>,
    /// Menu buttons displayed at the top-left of the screen.
    menu_boxes: Vec<UIBox>,
    /// Which menu button the mouse is currently hovering over.
    hovered_menu_index: Option<usize>,
    /// Which menu button is currently being pressed (mouse down).
    active_menu_index: Option<usize>,
    /// Component system state store (persists across frames).
    component_state: StateStore,
    /// Active component-based dialog (if any).
    active_dialog: Option<ActiveDialog>,
    /// Consumed key for component dialog input (set during frame, cleared after build).
    dialog_key_pressed: Option<KeyCode>,
    /// Consumed scroll delta for component dialog input.
    dialog_scroll_delta: f32,
    /// Whether mouse was clicked this frame for component dialog input.
    dialog_mouse_clicked: bool,
}

impl GameState {
    fn new() -> Self {
        let config = GameConfig {
            world: WorldConfig {
                width: MAP_WIDTH,
                height: MAP_HEIGHT,
                wrap_x: true,
                wrap_y: true,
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
            config.world.wrap_y,
        );

        // Check environment for play mode: AUTOPLAY=1 for spectator, default is human play.
        let auto_play = std::env::var("AUTOPLAY").is_ok_and(|v| v == "1");

        let mut game = GameState {
            engine,
            agents,
            camera,
            animations: AnimationState::new(),
            input: InputState::new(),
            viewing_player: PlayerId(0),
            cached_view: None,
            cached_commands: None,
            state_version: 0,
            ai_timer: 0.0,
            last_frame: Instant::now(),
            game_over: false,
            frame_count: 0,
            fps_timer: 0.0,
            current_fps: 0.0,
            paused: false,
            auto_play,
            active_screen: UIScreen::Overworld,
            exit_requested: false,
            city_view_data: None,
            ui_layers: Vec::new(),
            debug_reveal: false,
            pending_auto_cycle: false,
            pending_found_city: None,
            action_boxes: Vec::new(),
            hovered_box_index: None,
            active_box_index: None,
            menu_boxes: Vec::new(),
            hovered_menu_index: None,
            active_menu_index: None,
            component_state: StateStore::new(),
            active_dialog: None,
            dialog_key_pressed: None,
            dialog_scroll_delta: 0.0,
            dialog_mouse_clicked: false,
        };

        // On game start in human mode, select first moveable unit and center camera
        if !auto_play {
            game.select_next_unit();
        }
        game
    }

    /// The viewing player's view, using debug_view when reveal mode is on.
    fn view(&mut self) -> Rc<PlayerView> {
        let view = self.cached_view.get_or_insert_with(|| {
            Rc::new(if self.debug_reveal {
                self.engine.debug_view(self.viewing_player)
            } else {
                self.engine.player_view(self.viewing_player)
            })
        });
        Rc::clone(view)
    }

    /// The commands available to the viewing player.
    fn available_commands(&mut self) -> Rc<Vec<AvailableCommand>> {
        let commands = self
            .cached_commands
            .get_or_insert_with(|| Rc::new(self.engine.available_commands(self.viewing_player)));
        Rc::clone(commands)
    }

    /// Whether the viewing player currently sees what happens on a tile.
    fn sees_tile(&self, tile: TileCoord) -> bool {
        let world = self.engine.world().borrow();
        self.debug_reveal
            || world
                .tiles
                .get_visibility(self.viewing_player, tile.x, tile.y)
                == Visibility::Visible
    }

    /// Submit a command to the engine. Every command goes through here, so that nothing
    /// cached from the state before it is used again.
    fn submit(&mut self, player: PlayerId, command: Command) -> CommandResult {
        let result = self.engine.submit_command(player, command);
        self.invalidate_cached_state();
        result
    }

    /// Drop everything cached from the game state, because the state, the viewing player
    /// or the reveal mode changed.
    fn invalidate_cached_state(&mut self) {
        self.cached_view = None;
        self.cached_commands = None;
        self.state_version += 1;
    }
}

struct DesktopApp {
    render_state: Option<RenderState>,
    game_state: Option<GameState>,
    resource_dir: Option<PathBuf>,
}

impl DesktopApp {
    fn new(resource_dir: Option<PathBuf>) -> Self {
        DesktopApp {
            render_state: None,
            game_state: None,
            resource_dir,
        }
    }
}

/// Highlights tinting flat-colored tiles.
#[derive(Default, PartialEq)]
struct TileOverlays {
    /// Combat flashes with their intensity (0-1).
    flash_tiles: Vec<(TileCoord, f32)>,
    hovered_tile: Option<TileCoord>,
    selected_tile: Option<TileCoord>,
    /// Pulsing alpha for selection highlight (0.0 to 1.0 sine wave).
    selection_pulse: f32,
}

/// Pre-computed city banner data for rendering the Civ3-style city label box.
struct CityBannerInfo {
    screen_x: f32,
    screen_y: f32,
    pop: i32,
    color: [f32; 3],
    line1: String,
    line2: String,
    text_w: f32,
}

const BANNER_BORDER: f32 = 2.0;
const BANNER_POP_W: f32 = 22.0;
const BANNER_RIGHT_W: f32 = 22.0;
const BANNER_INNER_H: f32 = 30.0;
const BANNER_Y_OFFSET: f32 = 10.0;
const BANNER_CHAR_W: f32 = 6.5;
const BANNER_TEXT_PAD: f32 = 8.0;
const BANNER_FONT_SIZE: f32 = 11.0;
const BANNER_LINE_H: f32 = 13.0;
const BANNER_POP_FONT: f32 = 14.0;

impl CityBannerInfo {
    fn total_w(&self) -> f32 {
        BANNER_POP_W + self.text_w + BANNER_RIGHT_W + BANNER_BORDER * 2.0
    }

    /// Top-left corner on screen.
    fn origin(&self) -> (f32, f32) {
        (
            self.screen_x - self.total_w() / 2.0,
            self.screen_y + BANNER_Y_OFFSET,
        )
    }

    /// The banner's background rects.
    fn push_rects(&self, viewport: [f32; 2], rects: &mut Vec<UIRectInstance>) {
        let (x, y) = self.origin();
        let inner_x = x + BANNER_BORDER;
        let inner_y = y + BANNER_BORDER;
        let total_w = self.total_w();
        let total_h = BANNER_INNER_H + BANNER_BORDER * 2.0;
        let [r, g, b] = self.color;
        let darker = [r * 0.6, g * 0.6, b * 0.6, 1.0];
        for (rect, color) in [
            // Outer border (player color)
            ([x, y, total_w, total_h], [r, g, b, 1.0]),
            // Left pop square
            ([inner_x, inner_y, BANNER_POP_W, BANNER_INNER_H], darker),
            // Middle text background (semi-transparent black)
            (
                [inner_x + BANNER_POP_W, inner_y, self.text_w, BANNER_INNER_H],
                [0.0, 0.0, 0.0, 0.7],
            ),
            // Right square
            (
                [
                    inner_x + BANNER_POP_W + self.text_w,
                    inner_y,
                    BANNER_RIGHT_W,
                    BANNER_INNER_H,
                ],
                darker,
            ),
        ] {
            rects.push(UIRectInstance {
                rect,
                color,
                viewport,
            });
        }
    }

    /// The banner's text: population, name and growth, production.
    fn push_labels(&self, labels: &mut Vec<Label>) {
        let white = [255, 255, 255];
        let (x, y) = self.origin();
        labels.push(
            Label::new(
                self.pop.to_string(),
                (BANNER_POP_FONT, BANNER_INNER_H),
                [BANNER_POP_W, BANNER_INNER_H],
                [x + BANNER_BORDER, y + BANNER_BORDER],
                white,
            )
            .align(Align::Center),
        );

        let text_x = x + BANNER_BORDER + BANNER_POP_W + 4.0;
        let line1_y = y + BANNER_BORDER + 1.0;
        let line_label = |line: &String, top: f32| {
            Label::new(
                line,
                (BANNER_FONT_SIZE, BANNER_LINE_H),
                [self.text_w - 8.0, BANNER_LINE_H + 2.0],
                [text_x, top],
                white,
            )
        };
        labels.push(line_label(&self.line1, line1_y));
        if !self.line2.is_empty() {
            labels.push(line_label(&self.line2, line1_y + BANNER_LINE_H));
        }
    }
}

/// The map surface as GPU instances, before wrapping: one list per render pass.
struct MapInstances {
    junctions: Vec<JunctionInstance>,
    features: Vec<SpriteInstance>,
    tiles: Vec<TileInstance>,
    borders: Vec<SpriteInstance>,
}

fn build_map_instances(
    view: &PlayerView,
    overlays: Option<&TileOverlays>,
    terrain_atlas: &terrain_atlas::TerrainAtlas,
) -> MapInstances {
    // Without terrain sheets there are no sprites: tiles are flat-colored diamonds
    // and fog is a plain per-tile dim.
    let textured = terrain_atlas.has_terrain();

    let shape = MapShape::of(view);
    let known = known_tiles(view);

    let (junctions, features) = if textured {
        (
            build_junction_instances(shape, &known, terrain_atlas),
            build_feature_instances(view, shape, &known, terrain_atlas),
        )
    } else {
        (Vec::new(), Vec::new())
    };

    // Borders are dashed sprites when the art is there, and otherwise solid lines
    // drawn with the tiles
    let borders = if textured && terrain_atlas.has_borders() {
        Some(build_border_instances(view, shape, &known, terrain_atlas))
    } else {
        None
    };
    let owners = owners(view);

    let mut instances = Vec::with_capacity(view.visible_tiles.len() + view.fringe_tiles.len());

    for tile in &view.visible_tiles {
        let mut color = terrain_color(tile.terrain);
        color = vegetation_tint(color, tile.vegetation);

        if tile.road_level > 0 {
            color = road_tint(color);
        }

        if let Some(imp) = tile.improvement {
            color = improvement_tint(color, imp);
        }

        if let Some(owner) = tile.owner {
            color = ownership_tint(color, owner);
        }

        if let Some(overlays) = overlays {
            color = overlay_tint(color, tile, overlays);
        }

        if !textured && tile.visibility == Visibility::Revealed {
            for c in &mut color {
                *c *= 0.6;
            }
        }

        let border_mask = match (tile.owner, &borders) {
            (Some(owner), None) => {
                solid_border_mask(border_edges(shape, &owners, tile.coord, owner))
            }
            _ => 0,
        };
        let border_color = tile.owner.map(player_color).unwrap_or([0.0; 3]);

        instances.push(TileInstance {
            position: [tile.coord.x as f32, tile.coord.y as f32],
            color,
            border_color,
            border_mask: border_mask as f32,
            base_alpha: if textured { 0.0 } else { 1.0 },
        });
    }

    // Fringe tiles: undiscovered neighbors of discovered tiles. The fog fades to
    // black toward their centers, so their grid lines show through only faintly.
    if textured {
        for fringe in &view.fringe_tiles {
            instances.push(TileInstance {
                position: [fringe.coord.x as f32, fringe.coord.y as f32],
                color: [0.0; 3],
                border_color: [0.0; 3],
                border_mask: 0.0,
                base_alpha: 0.0,
            });
        }
    }

    MapInstances {
        junctions,
        features,
        tiles: instances,
        borders: borders.unwrap_or_default(),
    }
}

fn overlay_tint(mut color: [f32; 3], tile: &TileSnapshot, overlays: &TileOverlays) -> [f32; 3] {
    for (flash_tile, intensity) in &overlays.flash_tiles {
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

    color
}

/// Look up a unit's type name from the engine (for animation duration lookup).
fn lookup_unit_type_name(engine: &fc3_core::engine::Engine, unit_id: UnitId) -> String {
    let world = engine.world().borrow();
    world
        .units
        .get(unit_id)
        .and_then(|idx| {
            let tid = world.units.unit_type[idx];
            world.unit_types.get(tid).map(|ut| ut.name.clone())
        })
        .unwrap_or_default()
}

fn build_unit_instances(
    view: &PlayerView,
    animations: &AnimationState,
    atlas: &unit_atlas::UnitAtlasSet,
    selected_unit: Option<UnitId>,
    tile_stack_index: &HashMap<TileCoord, usize>,
    viewing_player: PlayerId,
    wrap_offsets: &[f32],
) -> (Vec<UnitInstance>, Vec<UnitDrawBatch>) {
    // Group units by tile position
    let mut units_by_tile: HashMap<TileCoord, Vec<usize>> = HashMap::new();
    for (i, unit) in view.known_units.iter().enumerate() {
        units_by_tile.entry(unit.position).or_default().push(i);
    }

    // For each tile, pick one unit to display
    let mut chosen_units: Vec<(usize, usize)> = Vec::new(); // (unit_index, stack_count)
    for (tile, indices) in &units_by_tile {
        let stack_count = indices.len().min(5);

        // If the selected unit is on this tile, always show it
        if let Some(sel_id) = selected_unit {
            if let Some(&idx) = indices.iter().find(|&&i| view.known_units[i].id == sel_id) {
                chosen_units.push((idx, stack_count));
                continue;
            }
        }

        // Check tile_stack_index for cycling (only for friendly units)
        if let Some(&cycle_idx) = tile_stack_index.get(tile) {
            let friendly: Vec<usize> = indices
                .iter()
                .copied()
                .filter(|&i| view.known_units[i].owner == viewing_player)
                .collect();
            if !friendly.is_empty() {
                chosen_units.push((friendly[cycle_idx % friendly.len()], stack_count));
                continue;
            }
        }

        // Default: show the first unit
        chosen_units.push((indices[0], stack_count));
    }

    // Group units by (type_name, anim_name), preserving order within each group
    let mut groups: Vec<((&str, &str), Vec<UnitInstance>)> = Vec::new();

    for &(unit_idx, stack_count) in &chosen_units {
        let unit = &view.known_units[unit_idx];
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

        // Choose animation priority: RUN > named transition > looping action > FORTIFY idle > DEFAULT
        let is_moving = animations.is_moving(unit.id);
        let named = animations.named_anim_info(unit.id);
        let has_fortify_anim = atlas.has_anim(&unit.unit_type_name, "FORTIFY");
        let action_anim = unit
            .current_action_animation
            .as_deref()
            .filter(|a| atlas.has_anim(&unit.unit_type_name, a));
        let anim_name = if is_moving && atlas.has_anim(&unit.unit_type_name, "RUN") {
            "RUN"
        } else if let Some((name, _)) = named {
            if atlas.has_anim(&unit.unit_type_name, name) {
                name
            } else {
                "DEFAULT"
            }
        } else if let Some(a) = action_anim {
            a
        } else if unit.fortified && has_fortify_anim {
            "FORTIFY"
        } else {
            "DEFAULT"
        };

        let frame = if is_moving {
            // Sync frame to movement progress
            animations
                .run_frame(
                    unit.id,
                    atlas.frames_per_dir(&unit.unit_type_name, anim_name),
                )
                .unwrap_or(0)
        } else if let Some((_, progress)) = named {
            // Sync frame to named animation progress (play once through)
            let frames = atlas.frames_per_dir(&unit.unit_type_name, anim_name);
            if frames <= 1 {
                0
            } else {
                let f = (progress * frames as f32) as u32;
                f.min(frames - 1)
            }
        } else if action_anim.is_some() {
            // Loop action animation using idle clock
            animations.idle_frame(
                unit.id,
                atlas.frames_per_dir(&unit.unit_type_name, anim_name),
            )
        } else if unit.fortified && has_fortify_anim {
            // Show last frame of FORTIFY as static pose
            let frames = atlas.frames_per_dir(&unit.unit_type_name, "FORTIFY");
            frames.saturating_sub(1)
        } else {
            // Idle animation from global clock
            animations.idle_frame(
                unit.id,
                atlas.frames_per_dir(&unit.unit_type_name, "DEFAULT"),
            )
        };
        let direction = animations
            .direction_override(unit.id)
            .unwrap_or(unit.direction);
        let sprite = atlas.sprite_info(
            &unit.unit_type_name,
            anim_name,
            direction.flic_index(),
            frame,
        );

        let instance = UnitInstance {
            position: [visual_pos.x, visual_pos.y],
            color,
            shape,
            hp_frac,
            stack_count: stack_count as f32,
            offset: [0.0, 0.0],
            atlas_rect: sprite.atlas_rect,
            sprite_size: sprite.sprite_size,
        };

        let batch_key = (unit.unit_type_name.as_str(), anim_name);
        match groups.iter_mut().find(|(key, _)| *key == batch_key) {
            Some((_, instances)) => instances.push(instance),
            None => groups.push((batch_key, vec![instance])),
        }
    }

    // Flatten groups into a contiguous instance array with batch descriptors, with
    // every unit duplicated at each wrap offset
    let mut all_instances = Vec::with_capacity(chosen_units.len() * wrap_offsets.len());
    let mut batches = Vec::with_capacity(groups.len());

    for ((unit_type, anim_name), instances) in groups {
        let start = all_instances.len() as u32;
        for offset in wrap_offsets {
            for inst in &instances {
                let mut copy = *inst;
                copy.position[0] += offset;
                all_instances.push(copy);
            }
        }
        batches.push(UnitDrawBatch {
            unit_type: unit_type.to_string(),
            anim_name: anim_name.to_string(),
            start,
            count: all_instances.len() as u32 - start,
        });
    }

    (all_instances, batches)
}

fn build_city_instances(view: &PlayerView, city_sprite_rect: [f32; 4]) -> Vec<CityInstance> {
    view.own_cities
        .iter()
        .chain(view.known_cities.iter())
        .map(|city| CityInstance {
            position: [city.position.x as f32, city.position.y as f32],
            color: player_color(city.owner),
            population: city.population as f32,
            atlas_rect: city_sprite_rect,
        })
        .collect()
}

/// Border edges ([NW, NE, SW, SE]) as the bitmask tile.wgsl draws solid borders
/// from: NE = 1, SE = 2, SW = 4, NW = 8.
fn solid_border_mask(edges: [bool; 4]) -> u32 {
    let [nw, ne, sw, se] = edges;
    (ne as u32) | (se as u32) << 1 | (sw as u32) << 2 | (nw as u32) << 3
}

/// Duplicate tile instances at each wrap offset for seamless x-axis wrapping.
fn apply_wrap_tile(instances: &[TileInstance], offsets: &[f32]) -> Vec<TileInstance> {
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

/// Duplicate path line instances at each wrap offset.
fn apply_wrap_path_line(instances: &[PathLineInstance], offsets: &[f32]) -> Vec<PathLineInstance> {
    let mut out = Vec::with_capacity(instances.len() * offsets.len());
    for offset in offsets {
        for inst in instances {
            let mut copy = *inst;
            copy.start_pos[0] += offset;
            copy.end_pos[0] += offset;
            out.push(copy);
        }
    }
    out
}

/// Duplicate city instances at each wrap offset.
fn apply_wrap_city(instances: &[CityInstance], offsets: &[f32]) -> Vec<CityInstance> {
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
            .with_title("FreeC3 — Desktop Viewer")
            .with_inner_size(winit::dpi::LogicalSize::new(1280.0, 720.0));

        let window = Arc::new(event_loop.create_window(window_attrs).unwrap());

        let mut renderer = Renderer::new(window.clone(), self.resource_dir.as_deref());

        let mut font_system = FontSystem::new();
        let mut ui_font_family = None;
        if let Some(dir) = &self.resource_dir {
            let font_path = dir.join("LSANS.TTF");
            if font_path.exists() {
                match font_system.db_mut().load_font_file(&font_path) {
                    Ok(()) => {
                        ui_font_family = Some("Lucida Sans".to_string());
                        log::info!("Loaded UI font from {}", font_path.display());
                    }
                    Err(e) => {
                        log::warn!("Failed to load {}: {}", font_path.display(), e);
                    }
                }
            }
        }
        let text_state = TextState::new(&renderer, font_system, ui_font_family);

        let mut game = GameState::new();

        // Load per-unit-type sprite atlases now that the engine knows which unit types exist
        if let Some(dir) = &self.resource_dir {
            let unit_art = game.engine.unit_art_paths();
            if !unit_art.is_empty() {
                renderer.load_unit_art(dir, &unit_art);
                game.animations
                    .set_run_durations(renderer.unit_atlas.run_durations());
                for anim_name in renderer.unit_atlas.all_anim_names() {
                    game.animations.set_anim_durations(
                        &anim_name,
                        renderer.unit_atlas.anim_durations(&anim_name),
                    );
                }
            }
        }

        // Build static menu buttons from menu button atlas dimensions
        if let Some(atlas) = &renderer.menu_button_atlas {
            game.menu_boxes = build_menu_boxes(atlas.width, atlas.height);
        }

        let size = window.inner_size();
        game.camera
            .set_viewport(size.width as f32, size.height as f32);

        self.render_state = Some(RenderState {
            renderer,
            text_state,
            uploaded_map: None,
            uploaded_minimap: None,
        });
        self.game_state = Some(game);
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        let (Some(game), Some(rs)) = (&mut self.game_state, &mut self.render_state) else {
            return;
        };
        let screen = [
            rs.renderer.config.width as f32,
            rs.renderer.config.height as f32,
        ];

        match event {
            WindowEvent::CloseRequested => {
                event_loop.exit();
            }
            WindowEvent::Resized(new_size) => {
                rs.renderer.resize(new_size);
                game.camera
                    .set_viewport(new_size.width as f32, new_size.height as f32);
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if let PhysicalKey::Code(key) = event.physical_key {
                    // Track held keys for the camera pan. Presses count only in the
                    // overworld, releases always, so that keys don't stick.
                    if !event.state.is_pressed() {
                        game.input.keys_held.remove(&key);
                    } else if matches!(game.active_screen, UIScreen::Overworld) {
                        game.input.keys_held.insert(key);
                    }
                    if event.state.is_pressed() && !event.repeat {
                        game.handle_key(key, screen);
                    }
                    // Forward typed text to debug terminal
                    if event.state.is_pressed() {
                        if let (Some(text), Some(top)) = (&event.text, game.ui_layers.last_mut()) {
                            top.handle_text(text);
                        }
                    }
                }
            }
            WindowEvent::MouseInput { state, button, .. } => match (button, state.is_pressed()) {
                (MouseButton::Left, true) => {
                    game.active_box_index = game.hovered_box_index;
                    game.active_menu_index = game.hovered_menu_index;
                    game.handle_left_click(screen);
                }
                (MouseButton::Left, false) => {
                    game.active_box_index = None;
                    game.active_menu_index = None;
                }
                (MouseButton::Right, true) => {
                    // Just record the hold: the path preview shows until the release
                    game.input.mouse_buttons_held.insert(button);
                }
                (MouseButton::Right, false) => {
                    game.input.mouse_buttons_held.remove(&button);
                    let in_overworld = matches!(game.active_screen, UIScreen::Overworld);
                    if in_overworld && !game.auto_play && game.input.selected_unit.is_some() {
                        if let Some(hovered) = game.input.hovered_tile {
                            game.order_selected_unit_to(hovered);
                            game.input.goto_mode = false;
                        }
                    }
                }
                _ => {}
            },
            WindowEvent::CursorMoved { position, .. } => {
                let sx = position.x as f32;
                let sy = position.y as f32;
                game.input.mouse_screen_pos = (sx, sy);

                // Pass cursor to top layer if any
                if let Some(top) = game.ui_layers.last_mut() {
                    top.handle_cursor_move(sx, sy);
                }

                // Only update hovered tile in overworld
                if matches!(game.active_screen, UIScreen::Overworld) {
                    game.input.hovered_tile =
                        game.camera.screen_to_tile(sx, sy, MAP_WIDTH, MAP_HEIGHT);

                    // Update hovered action box and menu button (only when no layers open)
                    if game.ui_layers.is_empty() {
                        game.hovered_box_index = game
                            .action_boxes
                            .iter()
                            .position(|(b, _)| b.contains(sx, sy));
                        game.hovered_menu_index =
                            game.menu_boxes.iter().position(|b| b.contains(sx, sy));
                    } else {
                        game.hovered_box_index = None;
                        game.hovered_menu_index = None;
                    }
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let scroll_delta = match delta {
                    winit::event::MouseScrollDelta::LineDelta(_, y) => y,
                    winit::event::MouseScrollDelta::PixelDelta(pos) => pos.y as f32,
                };
                // Component dialog consumes scroll when active
                if game.active_dialog.is_some() {
                    game.dialog_scroll_delta += scroll_delta;
                } else if let Some(top) = game.ui_layers.last_mut() {
                    top.handle_scroll(scroll_delta);
                }
            }
            WindowEvent::RedrawRequested => {
                self.update_and_render();
            }
            _ => {}
        }
    }

    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        // Drop render state while the event loop is still alive.
        // On Linux the Vulkan surface drop needs a valid display connection;
        // deferring this to after run_app() returns causes SIGSEGV.
        self.render_state = None;
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if let Some(game) = &self.game_state {
            if game.exit_requested {
                event_loop.exit();
                return;
            }
        }
        if let Some(rs) = &self.render_state {
            rs.renderer.window.request_redraw();
        }
    }
}

impl GameState {
    /// Computes path preview as line segments between consecutive path tiles,
    /// plus the number of turns to reach the destination.
    fn path_preview(&mut self) -> (Vec<PathLineInstance>, Option<(TileCoord, i32)>) {
        // Only show path preview in goto mode or while right mouse button is held
        if self.auto_play
            || (!self.input.goto_mode
                && !self.input.mouse_buttons_held.contains(&MouseButton::Right))
        {
            return (Vec::new(), None);
        }

        let (Some(unit_id), Some(hovered)) = (self.input.selected_unit, self.input.hovered_tile)
        else {
            return (Vec::new(), None);
        };

        // Get unit movement info for turns calculation
        let view = self.view();
        let (movement, max_movement) = view
            .known_units
            .iter()
            .find(|u| u.id == unit_id)
            .map(|u| (u.movement, u.max_movement))
            .unwrap_or((0, 1));

        let path_result = self
            .engine
            .query_path(self.viewing_player, unit_id, hovered);

        match path_result {
            Some(path) if path.tiles.len() >= 2 => {
                let mut lines = Vec::with_capacity(path.tiles.len() - 1);
                for i in 0..path.tiles.len() - 1 {
                    let from = path.tiles[i];
                    let to = path.tiles[i + 1];
                    lines.push(PathLineInstance {
                        start_pos: [from.x as f32, from.y as f32],
                        end_pos: [to.x as f32, to.y as f32],
                        color: [0.9, 0.05, 0.05, 1.0],
                    });
                }

                // Simulate movement turn-by-turn to compute actual turns needed.
                // Rule: a unit with any movement > 0 can always move one tile,
                // even if the tile's cost exceeds remaining movement.
                let turns = if max_movement <= 0 {
                    0
                } else {
                    let mut t = 1;
                    let mut remaining = movement;
                    for i in 1..path.tiles.len() {
                        let step_cost = path.costs[i] - path.costs[i - 1];
                        if remaining <= 0 {
                            t += 1;
                            remaining = max_movement;
                        }
                        remaining = (remaining - step_cost).max(0);
                    }
                    t
                };

                let dest = *path.tiles.last().unwrap();
                (lines, Some((dest, turns)))
            }
            _ => (Vec::new(), None),
        }
    }

    fn handle_left_click(&mut self, screen: [f32; 2]) {
        // Component dialog consumes all clicks when active
        if self.active_dialog.is_some() {
            self.dialog_mouse_clicked = true;
            return;
        }

        // Layer-first input dispatch
        if let Some(top) = self.ui_layers.last_mut() {
            let (sx, sy) = self.input.mouse_screen_pos;
            if top.bounds().contains(sx, sy) {
                if let Some(event) = top.handle_click(sx, sy) {
                    self.process_layer_event(event);
                }
            } else {
                // Click outside top layer — close it
                self.ui_layers.pop();
            }
            return;
        }

        match self.active_screen {
            UIScreen::Overworld => self.handle_click_overworld(),
            UIScreen::CityView { city_id } => self.handle_click_city_view(city_id, screen),
            UIScreen::MainMenu { .. } => self.handle_click_main_menu(screen),
        }
    }

    fn handle_click_overworld(&mut self) {
        // Freeze game input during animations
        if self.animations.is_busy() {
            return;
        }

        // Check action box clicks first
        let (sx, sy) = self.input.mouse_screen_pos;
        let clicked_action = self.action_boxes.iter().find(|(b, _)| b.contains(sx, sy));
        if let Some((_, action_id)) = clicked_action {
            let action_id = action_id.clone();
            self.dispatch_action_box(action_id);
            return;
        }

        // Check menu button clicks
        if let Some(idx) = self.menu_boxes.iter().position(|b| b.contains(sx, sy)) {
            if idx == 0 {
                // Left button: open main menu (same as Escape with nothing selected)
                self.open_main_menu();
            }
            return;
        }

        let Some(hovered) = self.input.hovered_tile else {
            return;
        };

        // Goto mode: left-click commits the move and exits goto mode
        if self.input.goto_mode && self.input.selected_unit.is_some() {
            self.order_selected_unit_to(hovered);
            self.input.goto_mode = false;
            return;
        }

        if self.auto_play {
            return;
        }

        let view = self.view();

        // Detect double-click: same tile within threshold
        let now = Instant::now();
        let is_double_click = self.input.last_left_click.is_some_and(|(tile, time)| {
            tile == hovered && now.duration_since(time).as_millis() < DOUBLE_CLICK_MS
        });
        self.input.last_left_click = Some((hovered, now));

        // Double-click on own city: open city view (regardless of units)
        if is_double_click {
            if let Some(city) = view.own_cities.iter().find(|c| c.position == hovered) {
                self.open_city_view(city.id);
                return;
            }
        }

        // Single-click: select/cycle friendly units, or deselect if there are none
        let friendly_units: Vec<UnitId> = view
            .known_units
            .iter()
            .filter(|u| u.position == hovered && u.owner == self.viewing_player)
            .map(|u| u.id)
            .collect();

        self.input.goto_mode = false;
        if friendly_units.is_empty() {
            self.input.selected_unit = None;
            return;
        }

        let stack_index = self.input.tile_stack_index.get(&hovered);
        let mut idx = stack_index.copied().unwrap_or(0);
        // Clicking a tile that already contains the selected unit moves on to the next
        // unit in the stack
        let selected_on_tile = self
            .input
            .selected_unit
            .is_some_and(|sel| friendly_units.contains(&sel));
        if selected_on_tile && friendly_units.len() > 1 {
            idx = (idx + 1) % friendly_units.len();
            self.input.tile_stack_index.insert(hovered, idx);
        }
        self.input.selected_unit = Some(friendly_units[idx % friendly_units.len()]);
    }

    fn handle_click_city_view(&mut self, city_id: CityId, [w, h]: [f32; 2]) {
        let (sx, sy) = self.input.mouse_screen_pos;

        // Close button in top-right: x > w-50, y < 30
        if sx > w - 50.0 && sy < 30.0 {
            self.close_city_view();
            return;
        }

        // Check click on "Producing:" line (line index 6 in info panel)
        let half_h = h / 2.0;
        let panel_start_y = half_h + 20.0;
        let line_height = 24.0;
        let producing_line_y = panel_start_y + 6.0 * line_height;

        if sy >= producing_line_y
            && sy < producing_line_y + line_height
            && (30.0..400.0).contains(&sx)
        {
            // Open production popup
            let available = self.available_commands();
            let options = available.iter().find_map(|cmd| match cmd {
                AvailableCommand::SetProduction {
                    city_id: cid,
                    options,
                } if *cid == city_id => Some(options),
                _ => None,
            });
            let Some(options) = options.filter(|options| !options.is_empty()) else {
                return;
            };

            let items: Vec<PopupMenuItem> = options
                .iter()
                .map(|opt| PopupMenuItem {
                    label: opt.name.clone(),
                    detail: Some(format!("{} shields", opt.cost)),
                    enabled: true,
                })
                .collect();

            let menu = PopupMenu::new(
                Some("Set Production".to_string()),
                items,
                30.0,
                producing_line_y + line_height,
                w,
                h,
            );

            self.ui_layers.push(UILayer::ProductionPopup {
                city_id,
                menu,
                options: options.clone(),
            });
        }
    }

    fn handle_click_main_menu(&mut self, [w, h]: [f32; 2]) {
        let (sx, sy) = self.input.mouse_screen_pos;

        // Close button (X) in top-right: x > w-50, y < 30
        if sx > w - 50.0 && sy < 30.0 {
            self.active_screen = UIScreen::Overworld;
            return;
        }

        // Menu items: centered vertically, each ~30px tall, starting from center-40
        let menu_start_y = h / 2.0 - 40.0;
        let item_height = 30.0;
        let menu_x_min = w / 2.0 - 120.0;
        let menu_x_max = w / 2.0 + 120.0;

        if sx >= menu_x_min && sx <= menu_x_max {
            let clicked = (0..menu::MENU_ITEMS.len()).find(|&i| {
                let item_y = menu_start_y + i as f32 * item_height;
                sy >= item_y && sy < item_y + item_height
            });
            if let Some(i) = clicked {
                self.activate_menu_item(i);
            }
        }
    }

    fn open_main_menu(&mut self) {
        self.input.keys_held.clear();
        self.active_screen = UIScreen::MainMenu { selected_index: 0 };
    }

    fn activate_menu_item(&mut self, index: usize) {
        match index {
            0 => self.active_screen = UIScreen::Overworld, // Resume Game
            1 => self.exit_requested = true,               // Exit Game
            _ => {}
        }
    }

    fn open_city_view(&mut self, city_id: CityId) {
        self.input.keys_held.clear();
        if self.load_city_view(city_id) {
            self.active_screen = UIScreen::CityView { city_id };
        }
    }

    fn close_city_view(&mut self) {
        self.active_screen = UIScreen::Overworld;
        self.city_view_data = None;
    }

    /// Collect the data of the city view screen. Returns false, and leaves the data as it
    /// was, if the viewing player has no such city.
    fn load_city_view(&mut self, city_id: CityId) -> bool {
        let view = self.view();
        let Some(city) = view.own_cities.iter().find(|c| c.id == city_id) else {
            return false;
        };

        let tile_yields = self
            .engine
            .query_city_tile_yields(self.viewing_player, city_id)
            .unwrap_or_default();
        let radius_tiles = self.engine.query_city_radius(city_id).unwrap_or_default();
        let tile_snapshots: Vec<TileSnapshot> = radius_tiles
            .iter()
            .filter_map(|coord| {
                view.visible_tiles
                    .iter()
                    .find(|t| t.coord == *coord)
                    .cloned()
            })
            .collect();

        self.city_view_data = Some(CityViewData {
            city: city.clone(),
            tile_yields,
            tile_snapshots,
        });
        true
    }

    fn open_tech_popup(&mut self) {
        let available = self.available_commands();
        let options = available.iter().find_map(|cmd| match cmd {
            AvailableCommand::SetResearch { options } => Some(options),
            _ => None,
        });
        let Some(options) = options.filter(|options| !options.is_empty()) else {
            return;
        };

        let items: Vec<TechItem> = options
            .iter()
            .map(|opt| TechItem {
                id: opt.id.clone(),
                name: opt.name.clone(),
                cost: opt.cost,
            })
            .collect();

        self.active_dialog = Some(ActiveDialog::TechSelect { options: items });
    }

    /// Order the selected unit to a tile: attack an enemy next to it, otherwise move.
    fn order_selected_unit_to(&mut self, target: TileCoord) {
        // Freeze game input during animations
        if self.animations.is_busy() {
            return;
        }

        let Some(unit_id) = self.input.selected_unit else {
            return;
        };
        if self.engine.current_player() != self.viewing_player {
            return;
        }

        let view = self.view();
        let Some(unit) = view.known_units.iter().find(|u| u.id == unit_id) else {
            self.input.selected_unit = None;
            self.input.goto_mode = false;
            return;
        };

        // Check if target tile has an adjacent enemy unit (for attack)
        let adjacent = is_adjacent(
            unit.position,
            target,
            view.map_width,
            view.wrap_x,
            view.map_height,
            view.wrap_y,
        );
        let enemy_on_target = view
            .known_units
            .iter()
            .find(|u| u.position == target && u.owner != self.viewing_player);

        let cmd = match enemy_on_target {
            Some(enemy) if adjacent => Command::AttackUnit {
                attacker: unit_id,
                defender: enemy.id,
            },
            _ => Command::MoveUnit {
                unit_id,
                destination: target,
            },
        };

        let result = self.submit(self.viewing_player, cmd);

        // Process events into queued animations
        for event in &result.events {
            match event {
                Event::UnitMoved {
                    unit_id, from, to, ..
                } => {
                    let ut = lookup_unit_type_name(&self.engine, *unit_id);
                    self.animations.queue_move(*unit_id, *from, *to, &ut);
                }
                Event::CombatStarted { tile, .. } => {
                    self.animations.queue_combat_flash(*tile);
                }
                Event::UnitDestroyed {
                    unit_id: uid, at, ..
                } => {
                    self.animations.queue_combat_flash(*at);
                    // If our selected unit was destroyed, deselect
                    if *uid == unit_id {
                        self.input.selected_unit = None;
                        self.input.goto_mode = false;
                    }
                }
                Event::MoveInterrupted { at, .. } => {
                    self.animations.queue_combat_flash(*at);
                }
                _ => {}
            }
        }

        // If there were errors, flash the target tile red
        if !result.errors.is_empty() {
            self.animations.queue_combat_flash(target);
        }

        // Defer auto-cycle until animations finish
        if let Some(uid) = self.input.selected_unit {
            let view = self.view();
            let still_moveable = view
                .known_units
                .iter()
                .any(|u| u.id == uid && u.movement > 0);
            if !still_moveable {
                self.pending_auto_cycle = true;
            }
        }
    }

    fn handle_key(&mut self, key: KeyCode, [screen_w, screen_h]: [f32; 2]) {
        // Component dialog consumes all keys when active
        if self.active_dialog.is_some() {
            self.dialog_key_pressed = Some(key);
            return;
        }

        // Layer-first input dispatch
        if let Some(top) = self.ui_layers.last_mut() {
            if key == KeyCode::Escape {
                self.ui_layers.pop();
            } else if let Some(event) = top.handle_key(key) {
                self.process_layer_event(event);
            }
            return;
        }

        // Toggle debug terminal with backtick/tilde
        if key == KeyCode::Backquote {
            self.ui_layers.push(UILayer::DebugTerminal {
                input_buffer: String::new(),
                output_lines: Vec::new(),
                screen_w,
                screen_h,
            });
            return;
        }

        match self.active_screen {
            UIScreen::Overworld => self.handle_key_overworld(key),
            UIScreen::CityView { .. } => {
                if key == KeyCode::Escape {
                    self.close_city_view();
                }
            }
            UIScreen::MainMenu { selected_index } => self.handle_key_main_menu(key, selected_index),
        }
    }

    fn handle_key_overworld(&mut self, key: KeyCode) {
        // Freeze game input during animations (allow Escape to cancel)
        if key != KeyCode::Escape && self.animations.is_busy() {
            return;
        }
        match key {
            KeyCode::Escape => {
                if self.input.goto_mode {
                    // Cancel goto mode without deselecting the unit
                    self.input.goto_mode = false;
                } else if self.input.selected_unit.is_some() {
                    self.input.selected_unit = None;
                } else {
                    self.open_main_menu();
                }
            }
            KeyCode::Space if self.auto_play => self.paused = !self.paused,
            KeyCode::Space => self.handle_skip(),
            KeyCode::Enter | KeyCode::NumpadEnter => self.handle_enter(),
            KeyCode::KeyF => self.handle_fortify(),
            KeyCode::KeyG => self.enter_goto_mode(),
            _ => self.handle_action_hotkey(key),
        }
    }

    fn handle_key_main_menu(&mut self, key: KeyCode, selected_index: usize) {
        let selected_index = match key {
            KeyCode::ArrowUp => selected_index.saturating_sub(1),
            KeyCode::ArrowDown => (selected_index + 1).min(menu::MENU_ITEMS.len() - 1),
            KeyCode::Escape => {
                self.active_screen = UIScreen::Overworld;
                return;
            }
            KeyCode::Enter | KeyCode::NumpadEnter => {
                self.activate_menu_item(selected_index);
                return;
            }
            _ => return,
        };
        self.active_screen = UIScreen::MainMenu { selected_index };
    }

    /// Whether the player may give commands now.
    fn accepts_commands(&self) -> bool {
        !self.auto_play && !self.game_over && self.engine.current_player() == self.viewing_player
    }

    /// The selected unit, if the player may give it a command now.
    fn commandable_unit(&self) -> Option<UnitId> {
        self.input.selected_unit.filter(|_| self.accepts_commands())
    }

    fn dispatch_action_box(&mut self, action_id: String) {
        match action_id.as_str() {
            "__fortify" => self.handle_fortify(),
            "__skip" => self.handle_skip(),
            "__goto" => self.enter_goto_mode(),
            _ => self.perform_action(action_id),
        }
    }

    fn enter_goto_mode(&mut self) {
        if self.input.selected_unit.is_some() {
            self.input.goto_mode = true;
        }
    }

    fn handle_fortify(&mut self) {
        let Some(unit_id) = self.commandable_unit() else {
            return;
        };
        let unit_type = lookup_unit_type_name(&self.engine, unit_id);

        self.submit(self.viewing_player, Command::FortifyUnit { unit_id });

        // Queue fortify animation (or fallback pause) and defer auto-cycle
        self.animations.queue_fortify(unit_id, &unit_type);
        self.pending_auto_cycle = true;
    }

    fn handle_skip(&mut self) {
        let Some(unit_id) = self.commandable_unit() else {
            return;
        };

        self.submit(self.viewing_player, Command::SkipUnit { unit_id });

        // Queue a brief pause animation and defer auto-cycle
        self.animations.queue_action_pause(unit_id, 0.3);
        self.pending_auto_cycle = true;
    }

    /// Have the selected unit perform one of the actions its unit type defines.
    fn perform_action(&mut self, action_id: String) {
        let Some(unit_id) = self.commandable_unit() else {
            return;
        };

        if action_id == "build_city" {
            let available = self.available_commands();
            let can_found = available
                .iter()
                .any(|cmd| matches!(cmd, AvailableCommand::UnitAction { unit_id: uid, action_id, .. } if *uid == unit_id && action_id == "build_city"));
            if !can_found {
                return;
            }

            // Queue the BUILD animation before submitting the command — the settler
            // should remain visible on screen until the animation finishes.
            let unit_type = lookup_unit_type_name(&self.engine, unit_id);
            self.animations
                .queue_named_anim(unit_id, &unit_type, "BUILD", 0.4);
            self.pending_found_city = Some(unit_id);
            self.input.selected_unit = None;
            self.input.goto_mode = false;
            return;
        }

        let result = self.submit(
            self.viewing_player,
            Command::PerformAction { unit_id, action_id },
        );
        if result.errors.is_empty() {
            self.animations.queue_action_pause(unit_id, 0.3);
            self.pending_auto_cycle = true;
        }
    }

    /// The letter of a key that can be an action's hotkey. F and G have fixed meanings.
    fn keycode_to_letter(key: KeyCode) -> Option<char> {
        match key {
            KeyCode::KeyA => Some('a'),
            KeyCode::KeyB => Some('b'),
            KeyCode::KeyC => Some('c'),
            KeyCode::KeyD => Some('d'),
            KeyCode::KeyE => Some('e'),
            KeyCode::KeyH => Some('h'),
            KeyCode::KeyI => Some('i'),
            KeyCode::KeyJ => Some('j'),
            KeyCode::KeyK => Some('k'),
            KeyCode::KeyL => Some('l'),
            KeyCode::KeyM => Some('m'),
            KeyCode::KeyN => Some('n'),
            KeyCode::KeyO => Some('o'),
            KeyCode::KeyP => Some('p'),
            KeyCode::KeyQ => Some('q'),
            KeyCode::KeyR => Some('r'),
            KeyCode::KeyS => Some('s'),
            KeyCode::KeyT => Some('t'),
            KeyCode::KeyU => Some('u'),
            KeyCode::KeyV => Some('v'),
            KeyCode::KeyY => Some('y'),
            KeyCode::KeyZ => Some('z'),
            _ => None,
        }
    }

    fn handle_action_hotkey(&mut self, key: KeyCode) {
        let (Some(letter), Some(selected)) =
            (Self::keycode_to_letter(key), self.commandable_unit())
        else {
            return;
        };

        // Find an action for this unit with a matching hotkey
        let available = self.available_commands();
        let matching_action = available.iter().find_map(|cmd| match cmd {
            AvailableCommand::UnitAction {
                unit_id,
                action_id,
                hotkey: Some(hotkey),
                ..
            } if *unit_id == selected && hotkey.to_lowercase() == letter.to_string() => {
                Some(action_id.clone())
            }
            _ => None,
        });
        if let Some(action_id) = matching_action {
            self.perform_action(action_id);
        }
    }

    /// Enter key handler: cycles through unhandled units, then ends the turn.
    fn handle_enter(&mut self) {
        if self.accepts_commands() && !self.select_next_unit() {
            self.end_turn();
        }
    }

    fn end_turn(&mut self) {
        self.input.selected_unit = None;
        self.input.goto_mode = false;
        let result = self.submit(self.viewing_player, Command::EndTurn);
        if !result.errors.is_empty() {
            return;
        }

        // Process AI turns until it's the human's turn again (or game over)
        self.process_ai_turns();

        // Reset cycle index for new turn and select first unit
        self.input.unit_cycle_index = 0;
        self.select_next_unit();

        // Check if tech popup needed at turn start:
        // player has science income but no research selected
        let view = self.view();
        if view.science_per_turn > 0 && view.researching.is_none() {
            self.open_tech_popup();
        }
    }

    /// Run all AI player turns until it's the human player's turn again.
    fn process_ai_turns(&mut self) {
        // The limit prevents an infinite loop
        for _ in 0..5000 {
            if self.engine.current_player() == self.viewing_player || self.game_over {
                break;
            }
            if let Some((mut events, _)) = self.run_ai_command() {
                // Only animate what the human player can see
                events.retain(|event| match event {
                    Event::UnitMoved { from, to, .. } => {
                        self.sees_tile(*from) || self.sees_tile(*to)
                    }
                    Event::CombatStarted { tile, .. } => self.sees_tile(*tile),
                    Event::UnitDestroyed { at, .. } => self.sees_tile(*at),
                    _ => false,
                });
                self.animate_ai_events(&events);
            }
        }
    }

    /// Spectator mode: run one AI command, and switch to the view of the next player at
    /// the end of a turn.
    fn step_ai(&mut self) {
        if self.game_over || self.paused {
            return;
        }
        if let Some((events, ended_turn)) = self.run_ai_command() {
            self.animate_ai_events(&events);
            if ended_turn {
                self.viewing_player = self.engine.current_player();
                self.invalidate_cached_state();
            }
        }
    }

    /// Submit the next command of the current player's agent. Returns its events and
    /// whether it ended the turn, or None if the game is over or the player is dead.
    fn run_ai_command(&mut self) -> Option<(Vec<Event>, bool)> {
        if self.engine.is_game_over().is_some() {
            self.game_over = true;
            return None;
        }

        let current = self.engine.current_player();
        if !self.engine.is_player_alive(current) {
            self.submit(current, Command::EndTurn);
            return None;
        }

        let view = self.engine.player_view(current);
        let available = self.engine.available_commands(current);
        let cmd = self.agents[current.0 as usize].decide(&view, &available);
        let ends_turn = matches!(cmd, Command::EndTurn);
        let result = self.submit(current, cmd);

        self.game_over = self.engine.is_game_over().is_some();
        Some((result.events, ends_turn))
    }

    fn animate_ai_events(&mut self, events: &[Event]) {
        for event in events {
            match event {
                Event::UnitMoved {
                    unit_id, from, to, ..
                } => {
                    let ut = lookup_unit_type_name(&self.engine, *unit_id);
                    self.animations.start_move(*unit_id, *from, *to, &ut);
                }
                Event::CombatStarted { tile, .. } => {
                    self.animations.start_combat_flash(*tile);
                }
                Event::UnitDestroyed { at, .. } => {
                    self.animations.start_combat_flash(*at);
                }
                _ => {}
            }
        }
    }

    /// Process an event returned from a UI layer.
    fn process_layer_event(&mut self, event: LayerEvent) {
        match event {
            LayerEvent::Consumed => {}
            LayerEvent::Close => {
                self.ui_layers.pop();
            }
            LayerEvent::ProductionSelected { city_id, item } => {
                self.submit(
                    self.viewing_player,
                    Command::SetProduction { city_id, item },
                );
                self.ui_layers.pop();

                // Refresh city view data if we're in city view for this city
                if matches!(self.active_screen, UIScreen::CityView { city_id: shown } if shown == city_id)
                {
                    self.load_city_view(city_id);
                }
            }
            LayerEvent::DebugCommand { command } => self.process_debug_command(&command),
        }
    }

    fn process_debug_command(&mut self, command: &str) {
        let response = match command {
            "reveal" => {
                self.debug_reveal = !self.debug_reveal;
                self.invalidate_cached_state();
                if self.debug_reveal {
                    "Map revealed.".to_string()
                } else {
                    "Fog of war restored.".to_string()
                }
            }
            "help" => "Commands: reveal, help".to_string(),
            _ => format!("Unknown command: {command}"),
        };
        if let Some(UILayer::DebugTerminal { output_lines, .. }) = self.ui_layers.last_mut() {
            output_lines.push(response);
        }
    }

    /// Select the next unhandled unit belonging to the human player, cycling
    /// through them by `unit_cycle_index`. Returns true if a unit was selected.
    fn select_next_unit(&mut self) -> bool {
        let view = self.view();
        let mut eligible: Vec<_> = view
            .known_units
            .iter()
            .filter(|u| {
                u.owner == self.viewing_player
                    && u.movement > 0
                    && !u.fortified
                    && !u.skipped
                    && u.current_action.is_none()
                    && u.destination.is_none()
            })
            .map(|u| (u.id, u.position))
            .collect();
        // Stable ordering by unit ID
        eligible.sort_by_key(|(id, _)| (id.index, id.generation));

        self.input.goto_mode = false;

        if eligible.is_empty() {
            self.input.selected_unit = None;
            return false;
        }

        let idx = self.input.unit_cycle_index % eligible.len();
        let (uid, pos) = eligible[idx];
        self.input.selected_unit = Some(uid);
        self.camera.center_on(pos);
        self.input.unit_cycle_index = idx + 1;
        true
    }

    /// Advance the clocks, the camera, the AI players in spectator mode and the
    /// animations by one frame. Returns the unit whose BUILD animation has finished, which
    /// founds its city after this frame is drawn.
    fn update(&mut self) -> Option<UnitId> {
        let now = Instant::now();
        let dt = now.duration_since(self.last_frame).as_secs_f32();
        self.last_frame = now;

        self.frame_count += 1;
        self.fps_timer += dt;
        if self.fps_timer >= 1.0 {
            self.current_fps = self.frame_count as f32 / self.fps_timer;
            self.frame_count = 0;
            self.fps_timer = 0.0;
        }

        // Camera pan from held keys (only in overworld)
        if matches!(self.active_screen, UIScreen::Overworld) {
            let pan_speed = 15.0;
            let held = |arrow, letter| {
                self.input.keys_held.contains(&arrow) || self.input.keys_held.contains(&letter)
            };
            let mut dx = 0.0f32;
            let mut dy = 0.0f32;
            if held(KeyCode::ArrowLeft, KeyCode::KeyA) {
                dx -= pan_speed * dt;
            }
            if held(KeyCode::ArrowRight, KeyCode::KeyD) {
                dx += pan_speed * dt;
            }
            if held(KeyCode::ArrowUp, KeyCode::KeyW) {
                dy -= pan_speed * dt;
            }
            if held(KeyCode::ArrowDown, KeyCode::KeyS) {
                dy += pan_speed * dt;
            }
            if dx != 0.0 || dy != 0.0 {
                self.camera
                    .pan(-dx * self.camera.zoom, -dy * self.camera.zoom);
            }
        }

        // AI step timer
        if self.auto_play {
            self.ai_timer += dt;
            if self.ai_timer >= AI_STEP_INTERVAL {
                self.ai_timer -= AI_STEP_INTERVAL;
                self.step_ai();
            }
        }

        self.animations.update(dt);
        if self.animations.is_busy() {
            return None;
        }

        // Auto-cycle when queued animations finish
        if self.pending_auto_cycle {
            self.pending_auto_cycle = false;
            self.select_next_unit();
        }
        self.pending_found_city.take()
    }

    /// Submit the build_city command deferred until the BUILD animation finished, and open
    /// the city view.
    fn found_city(&mut self, unit_id: UnitId) {
        let result = self.submit(
            self.viewing_player,
            Command::PerformAction {
                unit_id,
                action_id: "build_city".to_string(),
            },
        );
        let founded = result.events.iter().find_map(|e| match e {
            Event::CityFounded { city_id, .. } => Some(*city_id),
            _ => None,
        });
        if let Some(city_id) = founded {
            self.open_city_view(city_id);
        }
    }
}

impl DesktopApp {
    fn update_and_render(&mut self) {
        let (Some(game), Some(rs)) = (&mut self.game_state, &mut self.render_state) else {
            return;
        };

        let founding_unit = game.update();

        match game.active_screen {
            UIScreen::Overworld => render_overworld(game, rs),
            UIScreen::CityView { .. } => render_city_view(game, rs),
            // Render overworld as background, then overlay the menu
            UIScreen::MainMenu { selected_index } => {
                render_overworld_and_menu(game, rs, selected_index);
            }
        }

        if let Some(unit_id) = founding_unit {
            game.found_city(unit_id);
        }
    }
}

fn render_overworld(game: &mut GameState, rs: &mut RenderState) {
    let view = game.view();

    let (path_lines, path_turns_info) = game.path_preview();

    let wrap_offsets = game.camera.wrap_offsets();

    let pulse_time = game.frame_count as f32 * 0.016;
    let selection_pulse = 0.35 + 0.15 * (pulse_time * 4.0).sin();

    let selected_tile = game.input.selected_unit.and_then(|uid| {
        view.known_units
            .iter()
            .find(|u| u.id == uid)
            .map(|u| u.position)
    });

    let overlays = TileOverlays {
        flash_tiles: game.animations.combat_flash_tiles(),
        hovered_tile: game.input.hovered_tile,
        selected_tile,
        selection_pulse,
    };

    rs.upload_map(&view, game.state_version, &wrap_offsets, overlays);
    let path_line_instances = apply_wrap_path_line(&path_lines, &wrap_offsets);

    // Build selection circle instance for the selected unit's tile
    let selection_circle_instances: Vec<SelectionCircleInstance> = if let Some(tile) = selected_tile
    {
        wrap_offsets
            .iter()
            .map(|off| SelectionCircleInstance {
                position: [tile.x as f32 + off, tile.y as f32],
                alpha: selection_pulse,
                _pad: 0.0,
            })
            .collect()
    } else {
        Vec::new()
    };

    let (unit_instances, unit_batches) = build_unit_instances(
        &view,
        &game.animations,
        &rs.renderer.unit_atlas,
        game.input.selected_unit,
        &game.input.tile_stack_index,
        game.viewing_player,
        &wrap_offsets,
    );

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

    let map_height_f = view.map_height as f32;

    // Build action hints and action boxes for selected unit from available commands
    let ui_atlas_w = rs.renderer.ui_atlas.width;
    let ui_atlas_h = rs.renderer.ui_atlas.height;
    let ui_layer_h = rs.renderer.ui_atlas_layer_height;
    game.action_boxes.clear();
    if let Some(uid) = game.input.selected_unit {
        if !game.auto_play && !game.game_over {
            let available = game.available_commands();
            let mut has_fortify = false;
            let mut has_skip = false;
            let mut has_move = false;
            for cmd in available.iter() {
                match cmd {
                    AvailableCommand::Move { unit_id, .. } if *unit_id == uid => {
                        has_move = true;
                    }
                    AvailableCommand::Fortify { unit_id } if *unit_id == uid => {
                        has_fortify = true;
                    }
                    AvailableCommand::Skip { unit_id } if *unit_id == uid => {
                        has_skip = true;
                    }
                    AvailableCommand::UnitAction {
                        unit_id,
                        name,
                        hotkey,
                        action_id,
                        icon_atlas_pos,
                        ..
                    } if *unit_id == uid => {
                        let (col, row) = icon_atlas_pos.unwrap_or((7, 4));
                        game.action_boxes.push((
                            build_action_uibox(
                                0.0,
                                0.0,
                                icon_uvs_from_pos(col, row, ui_atlas_w, ui_atlas_h, ui_layer_h),
                            ),
                            action_id.clone(),
                        ));
                    }
                    _ => {}
                }
            }
            // Prepend fortify and skip buttons
            if has_skip {
                game.action_boxes.insert(
                    0,
                    (
                        build_action_uibox(
                            0.0,
                            0.0,
                            icon_uvs_from_pos(0, 0, ui_atlas_w, ui_atlas_h, ui_layer_h),
                        ),
                        "__skip".to_string(),
                    ),
                );
            }
            if has_fortify {
                game.action_boxes.insert(
                    0,
                    (
                        build_action_uibox(
                            0.0,
                            0.0,
                            icon_uvs_from_pos(2, 0, ui_atlas_w, ui_atlas_h, ui_layer_h),
                        ),
                        "__fortify".to_string(),
                    ),
                );
            }
            if has_move {
                game.action_boxes.insert(
                    0,
                    (
                        build_action_uibox(
                            0.0,
                            0.0,
                            icon_uvs_from_pos(4, 0, ui_atlas_w, ui_atlas_h, ui_layer_h),
                        ),
                        "__goto".to_string(),
                    ),
                );
            }
        }
    }
    // Position action boxes centered at the bottom of the screen
    {
        let vw = rs.renderer.config.width as f32;
        let vh = rs.renderer.config.height as f32;
        let btn_size = 32.0;
        let gap = 4.0;
        let total_w = game.action_boxes.len() as f32 * (btn_size + gap) - gap;
        let start_x = (vw - total_w) / 2.0;
        let btn_y = vh - btn_size - 34.0; // above the bottom HUD text
        for (i, (b, _)) in game.action_boxes.iter_mut().enumerate() {
            b.x = start_x + i as f32 * (btn_size + gap);
            b.y = btn_y;
        }
    }

    // Right box: top text (unit info) — 3 lines
    let mut right_box_unit_lines: Vec<String> = game
        .input
        .selected_unit
        .and_then(|uid| {
            let u = view.known_units.iter().find(|u| u.id == uid)?;
            let terrain_name = view
                .visible_tiles
                .iter()
                .find(|t| t.coord == u.position)
                .map(|t| {
                    let veg = match t.vegetation {
                        Vegetation::Forest => "Forest ",
                        Vegetation::Jungle => "Jungle ",
                        Vegetation::None => "",
                    };
                    format!("{}{:?}", veg, t.terrain)
                })
                .unwrap_or_default();
            Some(vec![
                u.unit_type_name.clone(),
                "Regular".to_string(),
                format!(
                    "{}.{}.{}/{}",
                    u.attack,
                    u.defense,
                    u.movement / 3,
                    u.max_movement / 3
                ),
                terrain_name,
            ])
        })
        .unwrap_or_default();

    // Right box: bottom text (civ, gold, research) — 3 lines
    let civ_name = view.civ_name.as_deref().unwrap_or("Unknown");
    let gold_delta = view.gold_per_turn;
    let gold_delta_str = if gold_delta >= 0 {
        format!("+{}", gold_delta)
    } else {
        format!("{}", gold_delta)
    };
    let research_line = match (&view.researching_name, view.research_turns_left) {
        (Some(name), Some(turns)) if turns >= 0 => {
            format!("{} ({} turns)", name, turns)
        }
        (Some(name), _) => name.clone(),
        (None, _) => String::new(),
    };
    let mut right_box_bottom_lines = vec![
        format!("{} - Despotism", civ_name),
        format!("{} Gold ({} per turn)", view.gold, gold_delta_str),
        research_line,
    ];
    let auto_play = game.auto_play;

    let can_end_turn = if auto_play {
        false
    } else {
        let has_unhandled = view.known_units.iter().any(|u| {
            u.owner == viewing_player
                && u.movement > 0
                && !u.fortified
                && !u.skipped
                && u.current_action.is_none()
        });
        let has_idle_city = view.own_cities.iter().any(|c| c.producing.is_none());
        let needs_research = view.researching.is_none() && !view.own_cities.is_empty();
        !has_unhandled && !has_idle_city && !needs_research
    };
    if can_end_turn && right_box_unit_lines.is_empty() {
        right_box_unit_lines.push("ENTER for next turn".to_string());
    }

    // Compute screen position for path turns label
    let path_turns_screen: Option<(f32, f32, String)> = path_turns_info.map(|(coord, turns)| {
        let lx = coord.x as f32 + 0.5;
        let ly = coord.y as f32 + 0.5;
        let display_y = camera::adjust_y_for_wrap(lx, ly, map_height_f, view.wrap_y);
        let (ix, iy) = logical_to_iso(lx, display_y);
        (ix, iy, turns.to_string())
    });

    let (mut layer_rects, mut layer_texts) = build_layer_visuals(&game.ui_layers);

    // Build component dialog (if active)
    let width = rs.renderer.config.width;
    let height = rs.renderer.config.height;
    let vw = width as f32;
    let vh = height as f32;

    // Build city banner data (screen positions + text lines)
    let mut city_banners: Vec<CityBannerInfo> = Vec::new();
    for c in view.own_cities.iter().chain(view.known_cities.iter()) {
        let cx = c.position.x as f32 + 0.5;
        let cy = c.position.y as f32 + 0.5;
        let color = player_color(c.owner);

        let turns_to_growth = match (c.food_per_turn, c.food_stockpile, c.food_growth_threshold) {
            (Some(fpt), Some(fs), Some(fgt)) if fpt > 0 => Some(((fgt - fs) + fpt - 1) / fpt),
            _ => None,
        };
        let turns_to_production = match (c.shields_per_turn, c.shield_stockpile, c.production_cost)
        {
            (Some(spt), Some(ss), Some(pc)) if spt > 0 => Some(((pc - ss) + spt - 1) / spt),
            _ => None,
        };

        let line1 = match turns_to_growth {
            Some(t) => format!("{}: {}", c.name, t),
            None => c.name.clone(),
        };
        let line2 = match (&c.producing, turns_to_production) {
            (Some(prod), Some(t)) => format!("{}: {}", prod, t),
            (Some(prod), None) => prod.clone(),
            _ => String::new(),
        };
        let text_w = line1.len().max(line2.len().max(1)) as f32 * BANNER_CHAR_W + BANNER_TEXT_PAD;

        for off in &wrap_offsets {
            let lx = cx + off;
            let display_y = camera::adjust_y_for_wrap(lx, cy, map_height_f, view.wrap_y);
            let (ix, iy) = logical_to_iso(lx, display_y);
            let screen_x = (ix - camera_center_x) * camera_zoom + vw / 2.0;
            let screen_y = (iy - camera_center_y) * camera_zoom + vh / 2.0;

            if screen_x < -200.0
                || screen_x > vw + 200.0
                || screen_y < -50.0
                || screen_y > vh + 50.0
            {
                continue;
            }

            city_banners.push(CityBannerInfo {
                screen_x,
                screen_y,
                pop: c.population,
                color,
                line1: line1.clone(),
                line2: line2.clone(),
                text_w,
            });
        }
    }

    let mut dialog_nine_slices: Vec<UITexturedRectInstance> = Vec::new();
    let mut advisor_rects: Vec<UITexturedRectInstance> = Vec::new();
    // Deferred action from component dialog (processed after view borrow is dropped)
    let mut deferred_tech_select: Option<String> = None;
    let mut deferred_dialog_close = false;
    if game.active_dialog.is_some() {
        let mouse_pos = game.input.mouse_screen_pos;
        let mouse_clicked = game.dialog_mouse_clicked;
        let key_pressed = game.dialog_key_pressed.take();
        let scroll_delta = game.dialog_scroll_delta;
        game.dialog_mouse_clicked = false;
        game.dialog_scroll_delta = 0.0;

        let nine_slice_id = rs.renderer.dialog_nine_slice_id;
        let nine_slice_tile = nine_slice_id.and_then(|id| {
            rs.renderer
                .nine_slice_registry
                .get(id)
                .map(|img| (img.sizes[1], img.sizes[4]))
        });

        // Compute advisor UV rect if the atlas is loaded
        let advisor_uv = rs.renderer.advisor_atlas.as_ref().map(|atlas| {
            advisor::advisor_uv_rect(
                advisor::Age::Ancient,
                advisor::Emotion::Happy,
                atlas.width,
                atlas.height,
            )
        });

        let dialog_action = match &game.active_dialog {
            Some(ActiveDialog::TechSelect { options }) => {
                let props = TechDialogProps {
                    options: options
                        .iter()
                        .map(|o| TechItem {
                            id: o.id.clone(),
                            name: o.name.clone(),
                            cost: o.cost,
                        })
                        .collect(),
                    nine_slice_id,
                    nine_slice_tile,
                    advisor_uv,
                };
                let mut ctx = BuildCtx::new(
                    &mut game.component_state,
                    mouse_pos,
                    mouse_clicked,
                    key_pressed,
                    scroll_delta,
                    vw,
                    vh,
                );
                let (element, action) = ctx.component::<TechDialog>(&props);
                let mut flat = FlattenedUI::new();
                flatten(
                    &element,
                    0.0,
                    0.0,
                    [vw, vh],
                    &rs.renderer.nine_slice_registry,
                    &mut flat,
                );
                layer_rects.extend(flat.rects);
                layer_texts.extend(flat.texts);
                dialog_nine_slices = flat.textured_rects;
                advisor_rects = flat.image_rects;
                action
            }
            None => None,
        };

        // Defer dialog action processing (view borrow still active)
        if let Some(action) = dialog_action {
            match action {
                TechDialogAction::SelectTech { tech_id } => {
                    deferred_tech_select = Some(tech_id);
                }
                TechDialogAction::Close => {
                    deferred_dialog_close = true;
                }
            }
        }
    }

    rs.renderer.update_camera(&camera_uniform);

    rs.renderer.upload_path_lines(&path_line_instances);
    rs.renderer
        .upload_selection_circles(&selection_circle_instances);
    rs.renderer.upload_units(&unit_instances, unit_batches);

    // Upload dialog 9-slice quads and advisor portrait
    rs.renderer.upload_dialog_nine_slices(&dialog_nine_slices);
    rs.renderer.upload_advisor_rects(&advisor_rects);

    // Upload UI layer rects + city banner rects
    let mut ui_rect_instances = rects_to_instances(&layer_rects, vw, vh);
    for banner in &city_banners {
        banner.push_rects([vw, vh], &mut ui_rect_instances);
    }
    rs.renderer.upload_ui_rects(&ui_rect_instances);

    // Upload UI chrome (box left/right)
    rs.renderer.upload_ui_chrome(vw, vh);

    // Upload action box textured rects
    let textured_rect_instances: Vec<UITexturedRectInstance> = game
        .action_boxes
        .iter()
        .enumerate()
        .map(|(i, (b, _))| {
            let state = if game.active_box_index == Some(i) {
                BoxState::Active
            } else if game.hovered_box_index == Some(i) {
                BoxState::Hovered
            } else {
                BoxState::Default
            };
            b.to_instance(&state, vw, vh)
        })
        .collect();
    rs.renderer
        .upload_ui_textured_rects(&textured_rect_instances);

    // Upload menu button textured rects
    let menu_instances: Vec<UITexturedRectInstance> = game
        .menu_boxes
        .iter()
        .enumerate()
        .map(|(i, b)| {
            let state = if game.active_menu_index == Some(i) {
                BoxState::Active
            } else if game.hovered_menu_index == Some(i) {
                BoxState::Hovered
            } else {
                BoxState::Default
            };
            b.to_instance(&state, vw, vh)
        })
        .collect();
    rs.renderer.upload_menu_buttons(&menu_instances);

    let minimap_rect = rs.upload_minimap(&view, game.state_version, &game.camera, MINIMAP_MARGIN);

    let hud_text = if game_over {
        let w = winner.map(|p| p.0).unwrap_or(0);
        format!("GAME OVER — Player {} wins!", w)
    } else if auto_play {
        format!("Turn {} — Player {}", turn, viewing_player.0)
    } else {
        format!("Turn {}", turn)
    };

    let mut labels = vec![Label::new(
        hud_text,
        (18.0, 22.0),
        [vw, 30.0],
        [10.0, 5.0],
        [240, 240, 240],
    )];

    // Right box: unit info at the top right, civ/gold/research centered at the bottom
    let [box_w, box_h] = rs.renderer.box_right_size;
    let (box_x, box_y) = (vw - box_w, vh - box_h);
    let line_height = 14.0;
    let box_label = |text: String, top: f32, align: Align| {
        Label::new(
            text,
            (12.0, line_height),
            [box_w - 60.0, line_height + 2.0],
            [box_x + 30.0, top],
            [0, 0, 0],
        )
        .align(align)
    };
    for (i, line) in right_box_unit_lines.into_iter().enumerate() {
        let top = box_y + 20.0 + i as f32 * line_height;
        labels.push(box_label(line, top, Align::Right));
    }
    right_box_bottom_lines.retain(|line| !line.is_empty());
    let bottom_block_h = right_box_bottom_lines.len() as f32 * line_height;
    let bottom_start_y = box_y + box_h - bottom_block_h - 14.0;
    for (i, line) in right_box_bottom_lines.into_iter().enumerate() {
        let top = bottom_start_y + i as f32 * line_height;
        labels.push(box_label(line, top, Align::Center));
    }

    for banner in &city_banners {
        banner.push_labels(&mut labels);
    }

    // Path turns label on hovered destination tile
    if let Some((ix, iy, turns)) = path_turns_screen {
        let sx = (ix - camera_center_x) * camera_zoom + vw / 2.0;
        let sy = (iy - camera_center_y) * camera_zoom + vh / 2.0;
        let label_width = turns.len() as f32 * 10.0 + 8.0;
        labels.push(Label::new(
            turns,
            (16.0, 18.0),
            [label_width, 20.0],
            [sx - label_width / 2.0, sy - 9.0],
            [255, 255, 255],
        ));
    }

    labels.extend(layer_texts.into_iter().map(Label::from));
    rs.text_state.prepare(&rs.renderer, &labels);
    rs.render(minimap_rect);

    // Process deferred component dialog actions (after view borrow is released)
    if let Some(tech_id) = deferred_tech_select {
        game.submit(game.viewing_player, Command::SetResearch { tech_id });
        game.active_dialog = None;
    } else if deferred_dialog_close {
        game.active_dialog = None;
    }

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
        .set_title(&format!("FreeC3 — {} — {:.0} FPS", status, fps));
}

fn render_overworld_and_menu(game: &mut GameState, rs: &mut RenderState, selected_index: usize) {
    let view = game.view();
    let wrap_offsets = game.camera.wrap_offsets();

    rs.upload_map(
        &view,
        game.state_version,
        &wrap_offsets,
        TileOverlays::default(),
    );
    let (unit_instances, unit_batches) = build_unit_instances(
        &view,
        &game.animations,
        &rs.renderer.unit_atlas,
        game.input.selected_unit,
        &game.input.tile_stack_index,
        game.viewing_player,
        &wrap_offsets,
    );

    let camera_uniform = game.camera.to_uniform();
    let turn = game.engine.current_turn();
    let viewing_player = game.viewing_player;
    let fps = game.current_fps;
    rs.renderer.update_camera(&camera_uniform);

    let width = rs.renderer.config.width;
    let height = rs.renderer.config.height;

    rs.renderer.upload_path_lines(&[]);
    rs.renderer.upload_selection_circles(&[]);
    rs.renderer.upload_units(&unit_instances, unit_batches);

    rs.renderer.upload_ui_rects(&[]);
    rs.renderer.upload_ui_textured_rects(&[]);
    rs.renderer.upload_dialog_nine_slices(&[]);
    rs.renderer.upload_advisor_rects(&[]);
    rs.renderer.ui_chrome_buffer = None;
    rs.renderer.ui_chrome_count = 0;
    rs.renderer.ui_chrome_batches.clear();

    let minimap_x = width as f32 - MINIMAP_W - MINIMAP_MARGIN;
    let minimap_rect = rs.upload_minimap(&view, game.state_version, &game.camera, minimap_x);

    let width_f = width as f32;
    let height_f = height as f32;

    let mut labels = vec![Label::new(
        "MENU",
        (28.0, 34.0),
        [300.0, 40.0],
        [width_f / 2.0 - 40.0, height_f / 2.0 - 80.0],
        [255, 255, 255],
    )];
    for (i, item) in menu::MENU_ITEMS.iter().enumerate() {
        let (prefix, color) = if i == selected_index {
            ("> ", [255, 255, 100])
        } else {
            ("  ", [200, 200, 200])
        };
        labels.push(Label::new(
            format!("{}{}", prefix, item),
            (22.0, 28.0),
            [300.0, 30.0],
            [
                width_f / 2.0 - 80.0,
                height_f / 2.0 - 40.0 + i as f32 * 30.0,
            ],
            color,
        ));
    }
    labels.push(close_label(width_f));
    labels.push(Label::new(
        "Arrow keys to navigate, Enter to select, Escape to close",
        (14.0, 18.0),
        [400.0, 24.0],
        [width_f / 2.0 - 200.0, height_f / 2.0 + 40.0],
        [150, 150, 150],
    ));
    rs.text_state.prepare(&rs.renderer, &labels);
    rs.render(minimap_rect);

    rs.renderer.window.set_title(&format!(
        "FreeC3 — Menu — Turn {} — Player {} — {:.0} FPS",
        turn, viewing_player.0, fps
    ));
}

fn render_city_view(game: &mut GameState, rs: &mut RenderState) {
    let fps = game.current_fps;
    let turn = game.engine.current_turn();

    // Get city view data
    let cvd = match &game.city_view_data {
        Some(d) => d,
        None => {
            // Data not loaded — go back to overworld
            game.active_screen = UIScreen::Overworld;
            return;
        }
    };

    let city = &cvd.city;
    let city_pos = city.position;

    // Build tile instances for the city radius (top half of screen)
    let mut tile_instances = Vec::new();
    let worked_set: std::collections::HashSet<TileCoord> = city
        .worked_tiles
        .as_ref()
        .map(|wt| wt.iter().copied().collect())
        .unwrap_or_default();

    for ts in &cvd.tile_snapshots {
        let mut color = terrain_color(ts.terrain);
        color = vegetation_tint(color, ts.vegetation);
        if ts.road_level > 0 {
            color = road_tint(color);
        }
        if let Some(imp) = ts.improvement {
            color = improvement_tint(color, imp);
        }
        // Worked tiles get brighter tint
        if worked_set.contains(&ts.coord) {
            for c in &mut color {
                *c = (*c + 0.15).min(1.0);
            }
        }
        // City center gets special highlight
        if ts.coord == city_pos {
            let highlight = [1.0, 0.9, 0.3];
            for i in 0..3 {
                color[i] = color[i] * 0.6 + highlight[i] * 0.4;
            }
        }
        tile_instances.push(TileInstance {
            position: [ts.coord.x as f32, ts.coord.y as f32],
            color,
            border_color: [0.0; 3],
            border_mask: 0.0,
            base_alpha: 1.0,
        });
    }

    let (layer_rects, layer_texts) = build_layer_visuals(&game.ui_layers);

    // Extract camera params before borrowing render_state
    let cam_map_height = game.camera.map_height;
    let cam_wrap_y = game.camera.wrap_y;
    let city_lx = city_pos.x as f32 + 0.5;
    let city_ly = city_pos.y as f32 + 0.5;
    let city_display_ly = camera::adjust_y_for_wrap(city_lx, city_ly, cam_map_height, cam_wrap_y);
    let (city_iso_x, city_iso_y) = logical_to_iso(city_lx, city_display_ly);

    // City view camera: centered on city, zoomed to show ~7 tiles

    let width = rs.renderer.config.width;
    let height = rs.renderer.config.height;
    let width_f = width as f32;
    let height_f = height as f32;
    let half_h = height_f / 2.0;

    // This screen empties the map buffers, and draws its tiles with the minimap's
    // buffers (they never coexist)
    rs.uploaded_map = None;
    rs.uploaded_minimap = None;
    let city_zoom = half_h / 7.0; // ~7 iso units across the top half
    let city_camera = CameraUniform {
        center: [city_iso_x, city_iso_y],
        zoom: city_zoom,
        aspect: width_f / half_h,
        viewport_w: width_f,
        viewport_h: half_h,
        map_height: cam_map_height,
        wrap_y: if cam_wrap_y { 1.0 } else { 0.0 },
    };
    rs.renderer.update_minimap_camera(&city_camera);
    rs.renderer.upload_minimap_tiles(&tile_instances);
    rs.renderer.upload_minimap_overlay(&[]);

    // Clear main tile/unit/city/path buffers
    rs.renderer.upload_junctions(&[]);
    rs.renderer.upload_features(&[]);
    rs.renderer.upload_tiles(&[]);
    rs.renderer.upload_borders(&[]);
    rs.renderer.upload_path_lines(&[]);
    rs.renderer.upload_selection_circles(&[]);
    rs.renderer.upload_units(&[], Vec::new());
    rs.renderer.upload_cities(&[]);

    // Upload UI layer rects
    let ui_rect_instances = rects_to_instances(&layer_rects, width_f, height_f);
    rs.renderer.upload_ui_rects(&ui_rect_instances);
    rs.renderer.upload_ui_textured_rects(&[]);
    rs.renderer.upload_dialog_nine_slices(&[]);
    rs.renderer.upload_advisor_rects(&[]);
    rs.renderer.ui_chrome_buffer = None;
    rs.renderer.ui_chrome_count = 0;
    rs.renderer.ui_chrome_batches.clear();

    // Build text overlays
    let pop = city.population;
    let food_stockpile = city.food_stockpile.unwrap_or(0);
    let food_per_turn = city.food_per_turn.unwrap_or(0);
    let shield_stockpile = city.shield_stockpile.unwrap_or(0);
    let shields_per_turn = city.shields_per_turn.unwrap_or(0);
    let commerce_per_turn = city.commerce_per_turn.unwrap_or(0);
    let growth_threshold = city.food_growth_threshold.unwrap_or(10 + 2 * pop);
    let producing_name = city.producing.as_deref().unwrap_or("None");
    let prod_cost = city.production_cost.unwrap_or(0);
    let turns_left = if shields_per_turn > 0 && prod_cost > 0 {
        let remaining = (prod_cost - shield_stockpile).max(0);
        (remaining + shields_per_turn - 1) / shields_per_turn
    } else {
        0
    };

    let producing_line = if producing_name == "None" {
        "Producing: None  [Change]".to_string()
    } else if turns_left > 0 {
        format!(
            "Producing: {} -- {} turns  [Change]",
            producing_name, turns_left
        )
    } else {
        format!("Producing: {}  [Change]", producing_name)
    };

    let info_lines = vec![
        format!("{} -- Pop: {}", city.name, pop),
        String::new(),
        format!(
            "Food:     +{}/turn   {}/{}",
            food_per_turn, food_stockpile, growth_threshold
        ),
        format!(
            "Shields:  +{}/turn   {}/{}",
            shields_per_turn, shield_stockpile, prod_cost
        ),
        format!("Commerce: +{}/turn", commerce_per_turn),
        String::new(),
        producing_line,
        String::new(),
        "[Escape] Close".to_string(),
    ];

    let mut labels = Vec::new();

    // Yield annotations on tiles (top half)
    for &(coord, f, s, c) in &cvd.tile_yields {
        let (tile_ix, tile_iy) = logical_to_iso(coord.x as f32 + 0.5, coord.y as f32 + 0.5);
        let screen_x = (tile_ix - city_iso_x) * city_zoom + width_f / 2.0;
        let screen_y = (tile_iy - city_iso_y) * city_zoom + half_h / 2.0;

        if screen_x < -50.0
            || screen_x > width_f + 50.0
            || screen_y < -50.0
            || screen_y > half_h + 50.0
        {
            continue;
        }

        labels.push(
            Label::new(
                format!("{}/{}/{}", f, s, c),
                (12.0, 14.0),
                [80.0, 16.0],
                [screen_x - 20.0, screen_y - 7.0],
                [255, 255, 200],
            )
            .clip_bottom(half_h),
        );
    }

    // Info panel (bottom half)
    for (i, line) in info_lines.into_iter().enumerate() {
        let color = match i {
            0 => [255, 255, 100], // City name in yellow
            6 => [100, 200, 255], // Producing line in cyan (clickable)
            _ => [220, 220, 220],
        };
        labels.push(Label::new(
            line,
            (18.0, 22.0),
            [width_f - 60.0, 26.0],
            [30.0, half_h + 20.0 + i as f32 * 24.0],
            color,
        ));
    }

    labels.push(close_label(width_f));
    labels.extend(layer_texts.into_iter().map(Label::from));
    rs.text_state.prepare(&rs.renderer, &labels);

    // Render: city tiles in top half using minimap viewport, text everywhere
    rs.render([0.0, 0.0, width_f, half_h]);

    rs.renderer.window.set_title(&format!(
        "FreeC3 — City: {} — Turn {} — {:.0} FPS",
        cvd.city.name, turn, fps
    ));
}

/// Close button "[X]" in the top-right corner of the menu and the city screen.
fn close_label(width: f32) -> Label {
    Label::new(
        "[X]",
        (20.0, 24.0),
        [40.0, 28.0],
        [width - 50.0, 5.0],
        [255, 100, 100],
    )
}

/// Convert layer RectElements to GPU instances.
fn rects_to_instances(
    rects: &[RectElement],
    viewport_w: f32,
    viewport_h: f32,
) -> Vec<UIRectInstance> {
    rects
        .iter()
        .map(|r| UIRectInstance {
            rect: [r.rect.x, r.rect.y, r.rect.w, r.rect.h],
            color: r.color,
            viewport: [viewport_w, viewport_h],
        })
        .collect()
}

/// Compute the iso center and extent for the minimap, accounting for wrap_y.
fn minimap_iso_extent(map_width: f32, map_height: f32, wrap_y: bool) -> (f32, f32, f32, f32) {
    if wrap_y {
        // With wrap_y: iso_x ∈ [-H, 2W], iso_y ∈ [0, H/2]
        let cx = (2.0 * map_width - map_height) / 2.0;
        let cy = map_height / 4.0;
        let w = 2.0 * map_width + map_height;
        let h = map_height / 2.0;
        (cx, cy, w, h)
    } else {
        let (cx, cy) = logical_to_iso(map_width / 2.0, map_height / 2.0);
        let w = map_width + map_height;
        let h = (map_width + map_height) / 2.0;
        (cx, cy, w, h)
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
        let mut color = terrain_color(tile.terrain);
        color = vegetation_tint(color, tile.vegetation);

        // Ownership tint
        if let Some(owner) = tile.owner {
            color = ownership_tint(color, owner);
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
            border_color: [0.0; 3],
            border_mask: 0.0,
            base_alpha: 1.0,
        });
    }

    instances
}

/// Compute the iso bounding box of all revealed/visible tiles for adaptive minimap scaling.
/// Returns (center_x, center_y, width, height) in iso space, or None if no tiles are revealed.
/// The extent is capped to the full map extent so it never exceeds it.
fn minimap_visible_extent(
    view: &PlayerView,
    map_width: f32,
    map_height: f32,
    wrap_y: bool,
) -> Option<(f32, f32, f32, f32)> {
    let mut min_ix = f32::MAX;
    let mut max_ix = f32::MIN;
    let mut min_iy = f32::MAX;
    let mut max_iy = f32::MIN;
    let mut has_revealed = false;

    for tile in &view.visible_tiles {
        if tile.visibility == Visibility::Unseen {
            continue;
        }
        has_revealed = true;
        let lx = tile.coord.x as f32;
        let ly = tile.coord.y as f32;
        let display_y = adjust_y_for_wrap(lx, ly, map_height, wrap_y);
        let (ix, iy) = logical_to_iso(lx, display_y);
        min_ix = min_ix.min(ix);
        max_ix = max_ix.max(ix);
        min_iy = min_iy.min(iy);
        max_iy = max_iy.max(iy);
    }

    if !has_revealed {
        return None;
    }

    // Add padding (1.5 tiles in iso space)
    let padding = 1.5;
    min_ix -= padding;
    max_ix += padding;
    min_iy -= padding * 0.5;
    max_iy += padding * 0.5;

    // Cap to full map extent
    let (full_cx, full_cy, full_w, full_h) = minimap_iso_extent(map_width, map_height, wrap_y);
    let full_min_ix = full_cx - full_w / 2.0;
    let full_max_ix = full_cx + full_w / 2.0;
    let full_min_iy = full_cy - full_h / 2.0;
    let full_max_iy = full_cy + full_h / 2.0;
    min_ix = min_ix.max(full_min_ix);
    max_ix = max_ix.min(full_max_ix);
    min_iy = min_iy.max(full_min_iy);
    max_iy = max_iy.min(full_max_iy);

    // Enforce a minimum extent so the minimap doesn't zoom in ridiculously
    let min_extent = 8.0;
    let w = (max_ix - min_ix).max(min_extent);
    let h = (max_iy - min_iy).max(min_extent * 0.5);
    let cx = (min_ix + max_ix) / 2.0;
    let cy = (min_iy + max_iy) / 2.0;

    Some((cx, cy, w, h))
}

/// Build UIRectInstance line segments for the camera viewport indicator on the minimap.
/// Returns up to 4 rect instances forming a white rectangle outline.
fn build_minimap_viewport_indicator(
    camera: &Camera,
    minimap_center: [f32; 2],
    minimap_zoom: f32,
    minimap_w: f32,
    minimap_h: f32,
) -> Vec<UIRectInstance> {
    // Main camera viewport bounds in iso space
    let iso_half_w = camera.viewport_width / (2.0 * camera.zoom);
    let iso_half_h = camera.viewport_height / (2.0 * camera.zoom);
    let iso_left = camera.center_x - iso_half_w;
    let iso_right = camera.center_x + iso_half_w;
    let iso_top = camera.center_y - iso_half_h;
    let iso_bottom = camera.center_y + iso_half_h;

    // Convert iso coords to minimap pixel coords (relative to minimap top-left)
    let to_mm_x = |ix: f32| (ix - minimap_center[0]) * minimap_zoom + minimap_w / 2.0;
    let to_mm_y = |iy: f32| (iy - minimap_center[1]) * minimap_zoom + minimap_h / 2.0;

    let mm_left = to_mm_x(iso_left).clamp(0.0, minimap_w);
    let mm_right = to_mm_x(iso_right).clamp(0.0, minimap_w);
    let mm_top = to_mm_y(iso_top).clamp(0.0, minimap_h);
    let mm_bottom = to_mm_y(iso_bottom).clamp(0.0, minimap_h);

    let box_w = mm_right - mm_left;
    let box_h = mm_bottom - mm_top;

    // If the viewport covers most of the minimap, don't draw (not useful)
    if box_w >= minimap_w - 2.0 && box_h >= minimap_h - 2.0 {
        return Vec::new();
    }

    let line_w = 1.0f32;
    let color = [1.0, 1.0, 1.0, 0.8]; // White, slightly transparent
    let viewport = [minimap_w, minimap_h];

    vec![
        // Top edge
        UIRectInstance {
            rect: [mm_left, mm_top, box_w, line_w],
            color,
            viewport,
        },
        // Bottom edge
        UIRectInstance {
            rect: [mm_left, mm_bottom - line_w, box_w, line_w],
            color,
            viewport,
        },
        // Left edge
        UIRectInstance {
            rect: [mm_left, mm_top, line_w, box_h],
            color,
            viewport,
        },
        // Right edge
        UIRectInstance {
            rect: [mm_right - line_w, mm_top, line_w, box_h],
            color,
            viewport,
        },
    ]
}

/// Check if two tiles are adjacent (including diagonal), handling wrapping.
fn is_adjacent(
    a: TileCoord,
    b: TileCoord,
    map_width: u32,
    wrap_x: bool,
    map_height: u32,
    wrap_y: bool,
) -> bool {
    let dy = (a.y as i32 - b.y as i32).abs();
    let dy = if wrap_y {
        dy.min((map_height as i32) - dy)
    } else {
        dy
    };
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

/// Returns normalized UV rects [default, hover, active] for a grid position.
/// The atlas stacks NormButtons / RollOverButtons / HighlightedButtons vertically.
fn icon_uvs_from_pos(
    col: i32,
    row: i32,
    atlas_w: u32,
    atlas_h: u32,
    layer_h: u32,
) -> [[f32; 4]; 3] {
    let aw = atlas_w.max(1) as f32;
    let ah = atlas_h.max(1) as f32;
    let px_x = col as f32 * 32.0;
    let px_y = row as f32 * 32.0;
    let lh = layer_h as f32;
    let u = px_x / aw;
    let w = 32.0 / aw;
    let h = 32.0 / ah;
    [
        [u, px_y / ah, w, h],
        [u, (px_y + lh) / ah, w, h],
        [u, (px_y + lh * 2.0) / ah, w, h],
    ]
}

/// Build a UIBox for an action button from default/hover/active UV rects.
fn build_action_uibox(x: f32, y: f32, uvs: [[f32; 4]; 3]) -> UIBox {
    UIBox {
        x,
        y,
        width: 32.0,
        height: 32.0,
        default_image: BoxImage::Atlas {
            u: uvs[0][0],
            v: uvs[0][1],
            w: uvs[0][2],
            h: uvs[0][3],
        },
        hover_image: Some(BoxImage::Atlas {
            u: uvs[1][0],
            v: uvs[1][1],
            w: uvs[1][2],
            h: uvs[1][3],
        }),
        active_image: Some(BoxImage::Atlas {
            u: uvs[2][0],
            v: uvs[2][1],
            w: uvs[2][2],
            h: uvs[2][3],
        }),
    }
}

/// Build the three top-left menu buttons from the menuButtons.pcx atlas.
/// The atlas contains all 3 states in one image at known pixel offsets:
///   Normal at y=0, Hover at y=61, Active at y=120
/// Button positions: (0,0) 36x30, (37,0) 36x30, (74,0) 32x30
fn build_menu_boxes(atlas_w: u32, atlas_h: u32) -> Vec<UIBox> {
    let aw = atlas_w.max(1) as f32;
    let ah = atlas_h.max(1) as f32;
    // (px_x, px_y_normal, btn_w, btn_h)
    let buttons: [(f32, f32, f32); 3] = [(0.0, 36.0, 30.0), (37.0, 36.0, 30.0), (74.0, 32.0, 30.0)];
    let gap = 2.0;
    let mut boxes = Vec::with_capacity(3);
    let mut screen_x = 30.0;
    for &(px_x, btn_w, btn_h) in &buttons {
        let u = px_x / aw;
        let w = btn_w / aw;
        let h = btn_h / ah;
        let v_normal = 0.0 / ah;
        let v_hover = 60.0 / ah;
        let v_active = 120.0 / ah;
        boxes.push(UIBox {
            x: screen_x,
            y: 20.0,
            width: btn_w,
            height: btn_h,
            default_image: BoxImage::Atlas {
                u,
                v: v_normal,
                w,
                h,
            },
            hover_image: Some(BoxImage::Atlas {
                u,
                v: v_hover,
                w,
                h,
            }),
            active_image: Some(BoxImage::Atlas {
                u,
                v: v_active,
                w,
                h,
            }),
        });
        screen_x += btn_w + gap;
    }
    boxes
}

fn main() {
    env_logger::init();
    log::info!("FreeC3 Desktop Viewer starting...");

    // Parse --resource-dir from CLI args, fallback to RESOURCE_DIR env var
    let resource_dir = {
        let args: Vec<String> = std::env::args().collect();
        let mut dir: Option<PathBuf> = None;
        let mut i = 1;
        while i < args.len() {
            if args[i] == "--resource-dir" && i + 1 < args.len() {
                dir = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            } else {
                i += 1;
            }
        }
        if dir.is_none() {
            if let Ok(val) = std::env::var("RESOURCE_DIR") {
                dir = Some(PathBuf::from(val));
            }
        }
        dir
    };
    if let Some(ref dir) = resource_dir {
        log::info!("Resource directory: {}", dir.display());
    }

    let event_loop = EventLoop::new().unwrap();
    event_loop.set_control_flow(winit::event_loop::ControlFlow::Poll);

    let mut app = DesktopApp::new(resource_dir);
    event_loop.run_app(&mut app).unwrap();
}
