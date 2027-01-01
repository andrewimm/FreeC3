use std::path::PathBuf;
use std::sync::Arc;

use glyphon::cosmic_text::Align;
use glyphon::FontSystem;
use winit::application::ApplicationHandler;
use winit::event::{MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::keyboard::PhysicalKey;
use winit::window::{WindowAttributes, WindowId};

use fc3_core::city::ProductionItem;
use fc3_core::engine::Engine;
use fc3_core::protocol::{AvailableCommand, Command, PlayerView};
use fc3_core::save::SavedGame;
use fc3_core::tile::Vegetation;
use fc3_core::types::{Direction, TileCoord};

mod advisor;
mod animation;
mod borders;
mod camera;
mod city_atlas;
mod city_banner;
mod city_screen;
mod city_view;
mod colors;
mod features;
mod game;
mod health_bar;
mod ini;
mod input;
mod instances;
mod junctions;
mod map_instances;
mod menu;
mod minimap;
mod renderer;
mod reticle;
mod screen;
mod team_colors;
mod tech_dialog;
mod terrain_atlas;
mod text;
mod ui_atlas;
mod ui_box;
mod ui_component;
mod ui_layer;
mod unit_atlas;

use camera::{iso_to_logical, logical_to_iso, Camera, CameraUniform};
use city_banner::{CityBannerInfo, BANNER_CHAR_W, BANNER_TEXT_PAD};
use city_screen::CityScreen;
use colors::{improvement_tint, player_color, road_tint, terrain_color, vegetation_tint, Srgb};
use features::wrap_back_to_front;
use game::GameState;
use instances::{
    SelectionCircleInstance, SpriteInstance, TileInstance, UIRectInstance, UITexturedRectInstance,
    UnitInstance,
};
use junctions::apply_wrap_junction;
use map_instances::{
    apply_wrap_city, apply_wrap_path_line, apply_wrap_tile, build_city_instances,
    build_highlight_instances, build_map_instances, build_unit_instances, TileOverlays,
};
use minimap::{
    build_minimap_tiles, build_minimap_viewport_indicator, minimap_backdrop, MinimapWindow,
};
use renderer::{Renderer, UnitDrawBatch};
use screen::UIScreen;
use tech_dialog::{TechDialog, TechDialogAction};
use text::{Label, TextState};
use ui_box::{BoxImage, BoxState, UIBox};
use ui_component::{flatten, BuildCtx, FlattenedUI};
use ui_layer::{build_layer_visuals, RectElement, UILayer};

const MAP_WIDTH: u32 = 60;
const MAP_HEIGHT: u32 = 60;
const NUM_PLAYERS: u8 = 3;
const MAX_TURNS: u32 = 100;
const SEED: u64 = 42;
/// The animation of a unit that stands at ease
const STANDING: &str = "DEFAULT";
const AI_STEP_INTERVAL: f32 = 0.1; // seconds between AI actions

/// The size the window opens at when `--window-size` names none.
const WINDOW_SIZE: (u32, u32) = (1280, 720);
/// The smallest the window can be made: room for the boxes in the lower corners
/// and the buttons between them.
const MIN_WINDOW_SIZE: (u32, u32) = (800, 480);
/// How many frames the window insists on its size before it lets go of it.
const FIXED_SIZE_FRAMES: u32 = 3;

/// What the box at the lower right says, blinking, once the player has nothing
/// left to do in a turn.
const TURN_PROMPT: &str = "ENTER or SPACEBAR for next turn";
/// How long the prompt is shown and how long it is hidden, in seconds.
const TURN_PROMPT_BLINK: (f32, f32) = (0.6, 0.4);

/// Whether the prompt to end the turn is lit, so long after it was first due.
fn turn_prompt_lit(seconds: f32) -> bool {
    let (lit, dark) = TURN_PROMPT_BLINK;
    seconds.rem_euclid(lit + dark) < lit
}

/// Reads a window size written as `1280x720`.
fn parse_window_size(text: &str) -> Option<(u32, u32)> {
    let (width, height) = text.split_once(['x', 'X'])?;
    let size = (width.trim().parse().ok()?, height.trim().parse().ok()?);
    (size.0 > 0 && size.1 > 0).then_some(size)
}

const MINIMAP_W: f32 = 200.0;
const MINIMAP_H: f32 = 125.0;
const MINIMAP_MARGIN: f32 = 10.0;
/// The inside of the frame of `box left`, from the sheet's top left corner: where the
/// minimap goes when that art is there. The frame's corners are rounded, and this
/// keeps clear of them.
const MINIMAP_IN_BOX: [f32; 4] = [27.0, 14.0, 225.0, 101.0];
/// How much of its light a tile in shade loses.
const SHADE: f32 = 0.45;

struct RenderState {
    text_state: TextState, // dropped before renderer so GPU resources release while device is alive
    renderer: Renderer,
    /// What the renderer's map surface and city buffers hold, if it is still the map.
    uploaded_map: Option<MapKey>,
    /// What the renderer's minimap tile buffer holds, if it is still the minimap: the
    /// state version and the size of the box it was laid out for, and the window its
    /// tiles are placed in.
    uploaded_minimap: Option<(u64, [f32; 2], MinimapWindow)>,
    title: String,
}

/// Everything the instances of the map surface and the cities are built from.
#[derive(PartialEq)]
struct MapKey {
    state_version: u64,
    wrap_offsets: Vec<f32>,
    lit: Option<Vec<TileCoord>>,
}

impl RenderState {
    /// Upload the map surface and the cities, unless the buffers already hold them.
    /// Given the tiles that are `lit`, all others are in shade.
    fn upload_map(
        &mut self,
        view: &PlayerView,
        state_version: u64,
        wrap_offsets: &[f32],
        lit: Option<&[TileCoord]>,
    ) {
        let renderer = &mut self.renderer;
        let key = MapKey {
            state_version,
            wrap_offsets: wrap_offsets.to_vec(),
            lit: lit.map(<[TileCoord]>::to_vec),
        };
        if self.uploaded_map.as_ref() == Some(&key) {
            return;
        }

        let mut map = build_map_instances(view, &renderer.terrain_atlas);
        // Shade is laid on the ground, and what stands on the ground is darkened
        let mut shade = Vec::new();
        if let Some(lit) = lit {
            let is_lit = |[x, y]: [f32; 2]| lit.iter().any(|t| [t.x as f32, t.y as f32] == [x, y]);
            for feature in map.features.iter_mut().filter(|f| !is_lit(f.position)) {
                for channel in &mut feature.tint[..3] {
                    *channel *= 1.0 - SHADE;
                }
            }
            let dark = view
                .visible_tiles
                .iter()
                .filter(|t| !lit.contains(&t.coord));
            shade.extend(dark.map(|tile| TileInstance {
                position: [tile.coord.x as f32, tile.coord.y as f32],
                color: [0.0; 3],
                border_color: [0.0; 3],
                border_mask: 0.0,
                base_alpha: SHADE,
            }));
        }
        renderer.upload_ground_shade(&apply_wrap_tile(&shade, wrap_offsets));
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

    /// Where the minimap goes on the map screen: inside the frame in the bottom left
    /// corner when the install has one, and otherwise in that corner on its own.
    fn minimap_rect(&self) -> [f32; 4] {
        let screen_height = self.renderer.config.height as f32;
        match self.renderer.box_left_size() {
            Some([_, box_height]) => {
                let [x, y, width, height] = MINIMAP_IN_BOX;
                [x, screen_height - box_height + y, width, height]
            }
            None => [
                MINIMAP_MARGIN,
                screen_height - MINIMAP_H - MINIMAP_MARGIN,
                MINIMAP_W,
                MINIMAP_H,
            ],
        }
    }

    /// Upload the minimap, to be drawn in `rect` on screen.
    fn upload_minimap(
        &mut self,
        view: &PlayerView,
        state_version: u64,
        camera: &Camera,
        rect: [f32; 4],
    ) {
        let box_size = [rect[2], rect[3]];
        let window = match self.uploaded_minimap {
            Some((version, size, window)) if version == state_version && size == box_size => window,
            _ => {
                let window = MinimapWindow::new(view, box_size);
                self.renderer
                    .upload_minimap_tiles(&build_minimap_tiles(view, &window));
                self.renderer
                    .upload_minimap_backdrop(&[minimap_backdrop(box_size)]);
                self.renderer
                    .update_minimap_camera(&window.camera(box_size));
                self.uploaded_minimap = Some((state_version, box_size, window));
                window
            }
        };
        self.renderer
            .upload_minimap_overlay(&build_minimap_viewport_indicator(camera, &window, box_size));
    }

    /// Set the window title, if it is a new one.
    fn set_title(&mut self, title: String) {
        if self.title != title {
            self.renderer.window.set_title(&title);
            self.title = title;
        }
    }

    /// Draw a frame from the uploaded buffers and the prepared text.
    fn render(&mut self, minimap_rect: [f32; 4]) {
        match self
            .renderer
            .render_with_minimap(&self.text_state, Some(minimap_rect))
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

struct DesktopApp {
    render_state: Option<RenderState>,
    game_state: Option<GameState>,
    resource_dir: Option<PathBuf>,
    /// A game that `--load` read, until the window is there to show it in
    loaded: Option<Engine>,
    /// The level of difficulty that `--difficulty` asked for a new game at
    difficulty: Option<String>,
    /// The size the window opens at
    window_size: (u32, u32),
    /// Frames drawn so far, as far as `FIXED_SIZE_FRAMES` counts them
    frames_shown: u32,
}

impl DesktopApp {
    fn new(
        resource_dir: Option<PathBuf>,
        loaded: Option<Engine>,
        difficulty: Option<String>,
        window_size: (u32, u32),
    ) -> Self {
        DesktopApp {
            render_state: None,
            game_state: None,
            resource_dir,
            loaded,
            difficulty,
            window_size,
            frames_shown: 0,
        }
    }

    /// Lets the window be resized, once it has been up for a few frames at the
    /// size it opened with (see `resumed`).
    fn release_window_size(&mut self) {
        if self.frames_shown >= FIXED_SIZE_FRAMES {
            return;
        }
        self.frames_shown += 1;
        if self.frames_shown < FIXED_SIZE_FRAMES {
            return;
        }
        if let Some(rs) = &self.render_state {
            let (width, height) = MIN_WINDOW_SIZE;
            let smallest = winit::dpi::LogicalSize::new(width, height);
            rs.renderer.window.set_min_inner_size(Some(smallest));
            rs.renderer
                .window
                .set_max_inner_size(None::<winit::dpi::LogicalSize<u32>>);
        }
    }
}

impl ApplicationHandler for DesktopApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.render_state.is_some() {
            return;
        }

        // A window cannot ask to float, but one that can have only one size is
        // left floating at that size by a tiling window manager, which has no
        // way to fit it into its tiles. So the window opens with its smallest
        // and largest size the same, and lets go of both once it is up
        // (`release_window_size`): floating still, and free to be resized.
        let (width, height) = self.window_size;
        let size = winit::dpi::LogicalSize::new(width, height);
        let window_attrs = WindowAttributes::default()
            .with_title("FreeC3")
            .with_inner_size(size)
            .with_min_inner_size(size)
            .with_max_inner_size(size);
        // The name by which a window manager's own rules can tell the window
        #[cfg(target_os = "linux")]
        let window_attrs = {
            use winit::platform::wayland::WindowAttributesExtWayland;
            window_attrs.with_name("freec3", "freec3")
        };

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

        let auto_play = auto_play();
        let mut game = match self.loaded.take() {
            Some(engine) => GameState::with_engine(engine, auto_play),
            None => GameState::new_at(auto_play, self.difficulty.take()).unwrap_or_else(|error| {
                eprintln!("Cannot start the game: {error}");
                std::process::exit(1);
            }),
        };
        game.city_screen_art = renderer.has_city_screen();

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
            title: String::new(),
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
                    if !event.state.is_pressed() {
                        game.release_key(key);
                    } else if !event.repeat {
                        game.press_key(key, screen);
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
                    let (map_width, map_height) = {
                        let world = game.engine.world().borrow();
                        (world.tiles.width, world.tiles.height)
                    };
                    game.input.hovered_tile =
                        game.camera.screen_to_tile(sx, sy, map_width, map_height);

                    // Update hovered action box and menu button (only when nothing covers them)
                    if !game.modal_open() {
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
                if game.tech_dialog.is_some() {
                    game.dialog_scroll_delta += scroll_delta;
                } else if let Some(top) = game.ui_layers.last_mut() {
                    top.handle_scroll(scroll_delta);
                }
            }
            WindowEvent::RedrawRequested => {
                self.update_and_render();
                self.release_window_size();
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

impl DesktopApp {
    fn update_and_render(&mut self) {
        let (Some(game), Some(rs)) = (&mut self.game_state, &mut self.render_state) else {
            return;
        };

        let founding_unit = game.update();

        match game.active_screen {
            UIScreen::Overworld => render_overworld(game, rs),
            UIScreen::CityView { .. } if rs.renderer.has_city_screen() => {
                render_city_screen(game, rs)
            }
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
    let vw = rs.renderer.config.width as f32;
    let vh = rs.renderer.config.height as f32;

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
        hovered_tile: game.input.hovered_tile.filter(|_| !game.modal_open()),
        selected_tile,
        selection_pulse,
    };

    rs.upload_map(&view, game.state_version, &wrap_offsets, None);
    let highlights = build_highlight_instances(&view, &overlays);
    rs.renderer
        .upload_highlights(&apply_wrap_tile(&highlights, &wrap_offsets));
    let path_line_instances = apply_wrap_path_line(&path_lines, &wrap_offsets);

    // Mark the selected unit where it is drawn, which while it walks is between tiles:
    // with the reticle from the art, or else with a circle
    let marked: Vec<[f32; 2]> = selected_tile
        .zip(game.input.selected_unit)
        .map(|(tile, unit)| game.animations.visual_position(unit, tile))
        .map(|at| wrap_offsets.iter().map(|off| [at.x + off, at.y]).collect())
        .unwrap_or_default();
    let mut selection_circle_instances: Vec<SelectionCircleInstance> = Vec::new();
    let mut reticle_instances: Vec<SpriteInstance> = Vec::new();
    match rs.renderer.reticle_frames() {
        Some(frames) => {
            let clock = game.animations.clock();
            reticle_instances.extend(marked.iter().map(|&at| frames.instance(at, clock)));
        }
        None => {
            let circle = |&position| SelectionCircleInstance {
                position,
                alpha: selection_pulse,
                _pad: 0.0,
            };
            selection_circle_instances.extend(marked.iter().map(circle));
        }
    }

    let units = build_unit_instances(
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
    // Where the map is drawn, so that what is placed over it stays on it
    let (camera_center_x, camera_center_y) = game.camera.drawn_center();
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
            // The buttons every unit type has come first
            for (available, col, id) in [
                (has_skip, 0, "__skip"),
                (has_fortify, 2, "__fortify"),
                (has_move, 4, "__goto"),
            ] {
                if available {
                    let uvs = icon_uvs_from_pos(col, 0, ui_atlas_w, ui_atlas_h, ui_layer_h);
                    let button = build_action_uibox(0.0, 0.0, uvs);
                    game.action_boxes.insert(0, (button, id.to_string()));
                }
            }
        }
    }
    // Position action boxes centered at the bottom of the screen
    let btn_size = 32.0;
    let gap = 4.0;
    let total_w = game.action_boxes.len() as f32 * (btn_size + gap) - gap;
    let start_x = (vw - total_w) / 2.0;
    let btn_y = vh - btn_size - 34.0; // above the bottom HUD text
    for (i, (b, _)) in game.action_boxes.iter_mut().enumerate() {
        b.x = start_x + i as f32 * (btn_size + gap);
        b.y = btn_y;
    }

    // Right box: top text (unit info) — 3 lines
    let right_box_unit_lines: Vec<String> = game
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
                u.unit_type.name.clone(),
                u.experience.name.clone(),
                format!(
                    "{}.{}.{}/{}",
                    u.unit_type.attack,
                    u.unit_type.defense,
                    u.movement / 3,
                    u.max_movement / 3
                ),
                terrain_name,
            ])
        })
        .unwrap_or_default();

    // Right box: bottom text (civ, gold, research) — 3 lines
    let civ_name = view.civ_name.as_deref().unwrap_or("Unknown");
    let government = view.government_name.as_deref().unwrap_or("No government");
    let research_line = match (&view.researching_name, view.research_turns_left) {
        (Some(name), Some(turns)) if turns >= 0 => {
            format!("{} ({} turns)", name, turns)
        }
        (Some(name), _) => name.clone(),
        (None, _) => String::new(),
    };
    let mut right_box_bottom_lines = vec![
        format!("{} - {}", civ_name, government),
        format!(
            "{}   {} Gold ({:+} per turn)",
            view.date, view.gold, view.gold_per_turn
        ),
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
        !has_unhandled && !has_idle_city && !game::needs_research(&view)
    };
    // With nothing left to do, the box asks for the next turn, and blinks
    let turn_prompt_due = can_end_turn && right_box_unit_lines.is_empty();
    if !turn_prompt_due {
        game.turn_prompt_clock = 0.0;
    }
    let turn_prompt = turn_prompt_due && turn_prompt_lit(game.turn_prompt_clock);

    // Where the count of turns stands at the end of the path: on every copy of
    // the map that shows the tile, as the line is
    let wrap_y = view.wrap_y;
    let path_turns_screen: Vec<(f32, f32, String)> = path_turns_info
        .iter()
        .flat_map(|&(coord, turns)| {
            let ly = coord.y as f32 + 0.5;
            wrap_offsets.iter().map(move |off| {
                let lx = coord.x as f32 + 0.5 + off;
                let display_y = camera::adjust_y_for_wrap(lx, ly, map_height_f, wrap_y);
                let (ix, iy) = logical_to_iso(lx, display_y);
                (ix, iy, turns.to_string())
            })
        })
        .collect();

    let (mut layer_rects, mut layer_texts) = build_layer_visuals(&game.ui_layers);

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
    // Processed after this frame is drawn, which still shows the current state
    let mut dialog_action = None;
    if let Some(props) = &mut game.tech_dialog {
        props.nine_slice_id = rs.renderer.dialog_nine_slice_id;
        props.nine_slice_tile = props.nine_slice_id.and_then(|id| {
            rs.renderer
                .nine_slice_registry
                .get(id)
                .map(|img| (img.sizes[1], img.sizes[4]))
        });

        // Compute advisor UV rect if the atlas is loaded
        props.advisor_uv = rs.renderer.advisor_atlas.as_ref().map(|atlas| {
            advisor::advisor_uv_rect(
                advisor::Age::Ancient,
                advisor::Emotion::Happy,
                atlas.width,
                atlas.height,
            )
        });

        let mut ctx = BuildCtx::new(
            &mut game.component_state,
            game.input.mouse_screen_pos,
            std::mem::take(&mut game.dialog_mouse_clicked),
            game.dialog_key_pressed.take(),
            std::mem::take(&mut game.dialog_scroll_delta),
            vw,
            vh,
        );
        let (element, action) = ctx.component::<TechDialog>(props);
        dialog_action = action;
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
    }

    rs.renderer.update_camera(&camera_uniform);

    rs.renderer.upload_path_lines(&path_line_instances);
    rs.renderer
        .upload_selection_circles(&selection_circle_instances);
    rs.renderer.upload_reticles(&reticle_instances);
    rs.renderer
        .upload_units(&units.instances, units.batches, &units.bars);

    // Upload dialog 9-slice quads and advisor portrait
    rs.renderer.upload_dialog_nine_slices(&dialog_nine_slices);
    rs.renderer.upload_advisor_rects(&advisor_rects);

    // Upload city banner rects, and UI layer rects to go on top of everything
    let mut banner_rects = Vec::new();
    for banner in &city_banners {
        banner.push_rects([vw, vh], &mut banner_rects);
    }
    rs.renderer.upload_ui_rects(&banner_rects);
    rs.renderer
        .upload_modal_rects(&rects_to_instances(&layer_rects, vw, vh));

    // Upload UI chrome (box left/right)
    rs.renderer.upload_ui_chrome(vw, vh);

    // Upload action box and menu button textured rects
    let action_box_instances: Vec<UITexturedRectInstance> = game
        .action_boxes
        .iter()
        .enumerate()
        .map(|(i, (b, _))| {
            let state = box_state(i, game.active_box_index, game.hovered_box_index);
            b.to_instance(&state, vw, vh)
        })
        .collect();
    rs.renderer.upload_ui_textured_rects(&action_box_instances);
    let menu_instances: Vec<UITexturedRectInstance> = game
        .menu_boxes
        .iter()
        .enumerate()
        .map(|(i, b)| {
            let state = box_state(i, game.active_menu_index, game.hovered_menu_index);
            b.to_instance(&state, vw, vh)
        })
        .collect();
    rs.renderer.upload_menu_buttons(&menu_instances);
    rs.renderer.upload_city_screen(&[], &[], [0.0; 2]);

    let minimap_rect = rs.minimap_rect();
    rs.upload_minimap(&view, game.state_version, &game.camera, minimap_rect);

    // The one thing written over the map: how the game ended
    let mut labels = Vec::new();
    if game_over {
        let w = winner.map(|p| p.0).unwrap_or(0);
        labels.push(Label::new(
            format!("GAME OVER — Player {} wins!", w),
            (18.0, 22.0),
            [vw, 30.0],
            [10.0, 5.0],
            [240, 240, 240],
        ));
    }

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
    if turn_prompt {
        labels.push(box_label(
            TURN_PROMPT.to_string(),
            box_y + 20.0,
            Align::Center,
        ));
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
    for (ix, iy, turns) in path_turns_screen {
        let sx = (ix - camera_center_x) * camera_zoom + vw / 2.0;
        let sy = (iy - camera_center_y) * camera_zoom + vh / 2.0;
        if !(0.0..=vw).contains(&sx) || !(0.0..=vh).contains(&sy) {
            continue;
        }
        let label_width = turns.len() as f32 * 10.0 + 8.0;
        labels.push(Label::new(
            turns,
            (16.0, 18.0),
            [label_width, 20.0],
            [sx - label_width / 2.0, sy - 9.0],
            [255, 255, 255],
        ));
    }

    let modal_labels: Vec<Label> = layer_texts.into_iter().map(Label::from).collect();
    rs.text_state.prepare(&rs.renderer, &labels, &modal_labels);
    rs.render(minimap_rect);

    if let Some(action) = dialog_action {
        game.tech_dialog = None;
        if let TechDialogAction::SelectTech { tech_id } = action {
            game.submit(game.viewing_player, Command::SetResearch { tech_id });
        }
    }

    let status = if game_over {
        let w = winner.map(|p| p.0).unwrap_or(0);
        format!("GAME OVER — Player {} wins!", w)
    } else if paused {
        "PAUSED".to_string()
    } else {
        format!("Turn {} — Player {}", turn, viewing_player.0)
    };
    rs.set_title(format!("FreeC3 — {} — {:.0} FPS", status, fps));
}

fn render_overworld_and_menu(game: &mut GameState, rs: &mut RenderState, selected_index: usize) {
    let view = game.view();
    let wrap_offsets = game.camera.wrap_offsets();

    rs.upload_map(&view, game.state_version, &wrap_offsets, None);
    rs.renderer.upload_highlights(&[]);
    let units = build_unit_instances(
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
    rs.renderer.upload_reticles(&[]);
    rs.renderer
        .upload_units(&units.instances, units.batches, &units.bars);

    rs.renderer.upload_ui_rects(&[]);
    let (layer_rects, layer_texts) = build_layer_visuals(&game.ui_layers);
    let layer_rects = rects_to_instances(&layer_rects, width as f32, height as f32);
    rs.renderer.upload_modal_rects(&layer_rects);
    rs.renderer.upload_menu_buttons(&[]);
    rs.renderer.upload_city_screen(&[], &[], [0.0; 2]);
    rs.renderer.upload_ui_textured_rects(&[]);
    rs.renderer.upload_dialog_nine_slices(&[]);
    rs.renderer.upload_advisor_rects(&[]);
    rs.renderer.ui_chrome_buffer = None;
    rs.renderer.ui_chrome_batches.clear();

    let minimap_rect = [
        width as f32 - MINIMAP_W - MINIMAP_MARGIN,
        height as f32 - MINIMAP_H - MINIMAP_MARGIN,
        MINIMAP_W,
        MINIMAP_H,
    ];
    rs.upload_minimap(&view, game.state_version, &game.camera, minimap_rect);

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
    let modal_labels: Vec<Label> = layer_texts.into_iter().map(Label::from).collect();
    rs.text_state.prepare(&rs.renderer, &labels, &modal_labels);
    rs.render(minimap_rect);

    rs.set_title(format!(
        "FreeC3 — Menu — Turn {} — Player {} — {:.0} FPS",
        turn, viewing_player.0, fps
    ));
}

/// The city screen of an install's art: the map around the city, and over it the
/// sheet with a hole for the map and everything that stands on the sheet.
fn render_city_screen(game: &mut GameState, rs: &mut RenderState) {
    let view = game.view();
    let Some(cvd) = &game.city_view_data else {
        // Data not loaded — go back to overworld
        game.active_screen = UIScreen::Overworld;
        return;
    };
    let city_pos = cvd.city.position;
    let width = rs.renderer.config.width as f32;
    let height = rs.renderer.config.height as f32;
    let screen = CityScreen::new([width, height]);
    let layout = screen.map_layout(city_pos, &game.camera);

    // The map, with the city where the layout has it
    let mut camera = game.camera.clone();
    let city_lx = city_pos.x as f32 + 0.5;
    let city_ly = city_pos.y as f32 + 0.5;
    let display_ly = camera::adjust_y_for_wrap(city_lx, city_ly, camera.map_height, camera.wrap_y);
    let (city_iso_x, city_iso_y) = logical_to_iso(city_lx, display_ly);
    camera.zoom = layout.scale;
    camera.viewport_width = width;
    camera.viewport_height = height;
    camera.center_x = city_iso_x - (layout.center[0] - width / 2.0) / layout.scale;
    camera.center_y = city_iso_y - (layout.center[1] - height / 2.0) / layout.scale;
    let wrap_offsets = camera.wrap_offsets();
    // The tiles the city cannot work are in shade: those out of its reach, and
    // those in it that its owner's border has not grown over
    let owner = game.viewing_player;
    let within = cvd.tile_snapshots.iter();
    let reach: Vec<TileCoord> = within
        .filter(|tile| tile.owner == Some(owner))
        .map(|tile| tile.coord)
        .collect();
    rs.upload_map(&view, game.state_version, &wrap_offsets, Some(&reach));
    rs.renderer.update_camera(&camera.to_uniform());

    rs.renderer.upload_highlights(&[]);
    rs.renderer.upload_path_lines(&[]);
    rs.renderer.upload_selection_circles(&[]);
    rs.renderer.upload_reticles(&[]);

    // A unit that the city makes stands on the button of what it makes, as it
    // would stand on the map: in its owner's colors and at ease
    let stand = screen.production_unit_stand();
    let unit_on_button = cvd.production.as_ref().and_then(|making| {
        let ProductionItem::Unit { .. } = making.item else {
            return None;
        };
        let atlas = &rs.renderer.unit_atlas;
        if !atlas.has_anim(&making.name, STANDING) {
            return None;
        }
        let frames = atlas.frames_per_dir(&making.name, STANDING);
        let frame = game.animations.loop_frame(frames);
        let sprite = atlas.sprite_info(&making.name, STANDING, Direction::SW.flic_index(), frame);
        // The place on the map that the camera shows at that point of the window
        let (center_x, center_y) = camera.drawn_center();
        let iso_x = center_x + (stand[0] - width / 2.0) / camera.zoom;
        let iso_y = center_y + (stand[1] - height / 2.0) / camera.zoom;
        let (lx, ly) = iso_to_logical(iso_x, iso_y);
        // And at the size of the screen's pictures, whatever the map's is
        let size = 64.0 * screen.detail() / camera.zoom;
        let instance = UnitInstance {
            position: [0.0, 0.0],
            color: player_color(cvd.city.owner).to_linear(),
            shape: 0.0,
            offset: [lx - 0.5, ly - 0.5],
            atlas_rect: sprite.atlas_rect,
            sprite_size: sprite.sprite_size.map(|side| side * size),
            palette: atlas.palette_row(cvd.city.owner),
        };
        let batch = UnitDrawBatch {
            unit_type: making.name.clone(),
            anim_name: STANDING.to_string(),
            start: 0,
            count: 1,
        };
        Some((instance, batch))
    });
    let unit_stands = unit_on_button.is_some();
    match unit_on_button {
        Some((instance, batch)) => rs
            .renderer
            .upload_units_on_city_screen(&[instance], vec![batch]),
        None => rs.renderer.upload_units(&[], Vec::new(), &[]),
    }

    // Nothing of the overworld's interface
    rs.uploaded_minimap = None;
    rs.renderer.upload_minimap_tiles(&[]);
    rs.renderer.upload_minimap_overlay(&[]);
    rs.renderer.upload_minimap_backdrop(&[]);
    rs.renderer.upload_ui_rects(&[]);
    rs.renderer.upload_menu_buttons(&[]);
    rs.renderer.upload_ui_textured_rects(&[]);
    rs.renderer.upload_dialog_nine_slices(&[]);
    rs.renderer.upload_advisor_rects(&[]);
    rs.renderer.ui_chrome_buffer = None;
    rs.renderer.ui_chrome_batches.clear();

    // The list of what the city could make is drawn from the screen's own art,
    // over everything else; any other layer draws itself
    let list = game.ui_layers.iter().find_map(|layer| match layer {
        UILayer::ProductionPopup { menu, options, .. } => Some((menu, options)),
        _ => None,
    });
    let (mouse_x, mouse_y) = game.input.mouse_screen_pos;
    let pointer = city_screen::Pointer {
        at: [mouse_x, mouse_y],
        choosing: list.is_some(),
    };
    let (sprites, texts) = city_screen::draw(&screen, cvd, &layout, &pointer, unit_stands);
    let (list_sprites, list_texts) = match list {
        Some((menu, options)) => city_screen::draw_production_list(&screen, menu, options),
        None => Default::default(),
    };
    rs.renderer
        .upload_city_screen(&sprites, &list_sprites, [width, height]);
    let label_of = |text: city_screen::Text| {
        let [x, y, w, h] = text.rect;
        let metrics = (text.size, (text.size * 1.25).round());
        let label = Label::new(text.text, metrics, [w, h], [x, y], text.color);
        match text.align {
            city_screen::Align::Left => label,
            city_screen::Align::Center => label.align(Align::Center),
            city_screen::Align::Right => label.align(Align::Right),
        }
    };
    let labels: Vec<Label> = texts.into_iter().map(label_of).collect();

    let other_layers = game.ui_layers.iter();
    let other_layers =
        other_layers.filter(|layer| !matches!(layer, UILayer::ProductionPopup { .. }));
    let (mut layer_rects, mut modal_labels) = (Vec::new(), Vec::new());
    for layer in other_layers {
        let visuals = layer.visuals();
        layer_rects.extend(visuals.rects);
        modal_labels.extend(visuals.texts.into_iter().map(Label::from));
    }
    modal_labels.extend(list_texts.into_iter().map(label_of));
    rs.renderer
        .upload_modal_rects(&rects_to_instances(&layer_rects, width, height));
    rs.text_state.prepare(&rs.renderer, &labels, &modal_labels);
    rs.render([0.0, 0.0, 1.0, 1.0]);

    rs.set_title(format!(
        "FreeC3 — City: {} — Turn {} — {:.0} FPS",
        cvd.city.name,
        game.engine.current_turn(),
        game.current_fps
    ));
}

/// The city screen without an install's art: flat-colored tiles and lines of text.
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
            color = color.brighten(0.15);
        }
        // And land that is not the owner's, which the city cannot work, is dim
        if ts.owner != Some(game.viewing_player) {
            color = color.darken(1.0 - SHADE);
        }
        // City center gets special highlight
        if ts.coord == city_pos {
            color = color.mix(Srgb([1.0, 0.9, 0.3]), 0.4);
        }
        tile_instances.push(TileInstance {
            position: [ts.coord.x as f32, ts.coord.y as f32],
            color: color.to_linear(),
            border_color: [0.0; 3],
            border_mask: 0.0,
            base_alpha: 1.0,
        });
    }

    let (layer_rects, layer_texts) = build_layer_visuals(&game.ui_layers);

    // City view camera: centered on city, zoomed to show ~7 tiles
    let cam_map_height = game.camera.map_height;
    let cam_wrap_y = game.camera.wrap_y;
    let city_lx = city_pos.x as f32 + 0.5;
    let city_ly = city_pos.y as f32 + 0.5;
    let city_display_ly = camera::adjust_y_for_wrap(city_lx, city_ly, cam_map_height, cam_wrap_y);
    let (city_iso_x, city_iso_y) = logical_to_iso(city_lx, city_display_ly);

    let width_f = rs.renderer.config.width as f32;
    let height_f = rs.renderer.config.height as f32;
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
    rs.renderer.upload_minimap_backdrop(&[]);

    // Clear main tile/unit/city/path buffers
    rs.renderer.upload_junctions(&[]);
    rs.renderer.upload_features(&[]);
    rs.renderer.upload_ground_shade(&[]);
    rs.renderer.upload_tiles(&[]);
    rs.renderer.upload_highlights(&[]);
    rs.renderer.upload_borders(&[]);
    rs.renderer.upload_path_lines(&[]);
    rs.renderer.upload_selection_circles(&[]);
    rs.renderer.upload_reticles(&[]);
    rs.renderer.upload_units(&[], Vec::new(), &[]);
    rs.renderer.upload_cities(&[]);

    // Upload UI layer rects
    rs.renderer.upload_ui_rects(&[]);
    rs.renderer
        .upload_modal_rects(&rects_to_instances(&layer_rects, width_f, height_f));
    rs.renderer.upload_menu_buttons(&[]);
    rs.renderer.upload_city_screen(&[], &[], [0.0; 2]);
    rs.renderer.upload_ui_textured_rects(&[]);
    rs.renderer.upload_dialog_nine_slices(&[]);
    rs.renderer.upload_advisor_rects(&[]);
    rs.renderer.ui_chrome_buffer = None;
    rs.renderer.ui_chrome_batches.clear();

    // Build text overlays
    let pop = city.population;
    let food_stockpile = city.food_stockpile.unwrap_or(0);
    let food_per_turn = city.food_per_turn.unwrap_or(0);
    let shield_stockpile = city.shield_stockpile.unwrap_or(0);
    let shields_per_turn = city.shields_per_turn.unwrap_or(0);
    let commerce_per_turn = city.commerce_per_turn.unwrap_or(0);
    let growth_threshold = city.food_growth_threshold.unwrap_or(0);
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
        match city.idle_citizens.unwrap_or(0) {
            0 => format!("{} -- Pop: {}", city.name, pop),
            idle => format!("{} -- Pop: {} ({} idle)", city.name, pop, idle),
        },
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
        "Click a tile to take its citizen off or put an idle one on; the city, to let the rules choose"
            .to_string(),
        cvd.message.clone().unwrap_or_default(),
    ];

    let mut labels = Vec::new();

    // Yield annotations on tiles (top half)
    let layout = city_view::CityMapLayout::top_half(city_pos, [width_f, height_f], &game.camera);
    for &(coord, f, s, c) in &cvd.tile_yields {
        let [screen_x, screen_y] = layout.screen_of(coord);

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
            0 => [255, 255, 100],  // City name in yellow
            6 => [100, 200, 255],  // Producing line in cyan (clickable)
            10 => [255, 140, 120], // Why an order was refused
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
    let modal_labels: Vec<Label> = layer_texts.into_iter().map(Label::from).collect();
    rs.text_state.prepare(&rs.renderer, &labels, &modal_labels);

    // Render: city tiles in top half using minimap viewport, text everywhere
    rs.render([0.0, 0.0, width_f, half_h]);

    rs.set_title(format!(
        "FreeC3 — City: {} — Turn {} — {:.0} FPS",
        cvd.city.name, turn, fps
    ));
}

fn box_state(index: usize, active: Option<usize>, hovered: Option<usize>) -> BoxState {
    if active == Some(index) {
        BoxState::Active
    } else if hovered == Some(index) {
        BoxState::Hovered
    } else {
        BoxState::Default
    }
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

/// AUTOPLAY=1 is spectator mode: the computer plays everyone. Otherwise the
/// user plays the first player.
fn auto_play() -> bool {
    std::env::var("AUTOPLAY").is_ok_and(|v| v == "1")
}

/// Reads a saved game from a file. The game goes on without a limit of turns,
/// whatever limit it was saved with: this client has no use for one. Whoever
/// played the first player when it was saved, the user does now, unless only
/// watching; and `--difficulty` changes the level it is played at.
fn load_game(path: &std::path::Path, difficulty: Option<&String>) -> Result<Engine, String> {
    let json = std::fs::read_to_string(path).map_err(|error| error.to_string())?;
    let mut saved = SavedGame::from_json(&json).map_err(|error| error.to_string())?;
    saved.max_turns = None;
    if let Some(first) = saved.players.first_mut() {
        first.human = !auto_play();
    }
    if difficulty.is_some() {
        saved.difficulty = difficulty.cloned();
    }
    Engine::load_game(&saved).map_err(|error| error.to_string())
}

fn main() {
    env_logger::init();
    log::info!("FreeC3 Desktop Viewer starting...");

    // --resource-dir, with the RESOURCE_DIR env var to fall back on, --load,
    // --difficulty and --window-size
    let (resource_dir, load_path, difficulty, window_size) = {
        let args: Vec<String> = std::env::args().collect();
        let mut dir: Option<PathBuf> = None;
        let mut load: Option<PathBuf> = None;
        let mut difficulty: Option<String> = None;
        let mut window_size = WINDOW_SIZE;
        let mut i = 1;
        while i < args.len() {
            let value = args.get(i + 1).map(PathBuf::from);
            match (args[i].as_str(), value) {
                ("--resource-dir", Some(path)) => dir = Some(path),
                ("--load", Some(path)) => load = Some(path),
                ("--difficulty", Some(_)) => difficulty = args.get(i + 1).cloned(),
                ("--window-size", Some(_)) => match parse_window_size(&args[i + 1]) {
                    Some(size) => window_size = size,
                    None => {
                        eprintln!("--window-size takes a size such as 1280x720");
                        std::process::exit(1);
                    }
                },
                _ => {
                    i += 1;
                    continue;
                }
            }
            i += 2;
        }
        if dir.is_none() {
            if let Ok(val) = std::env::var("RESOURCE_DIR") {
                dir = Some(PathBuf::from(val));
            }
        }
        (dir, load, difficulty, window_size)
    };
    // A game to go on with, read before there is a window to show it in
    let loaded = load_path.map(|path| match load_game(&path, difficulty.as_ref()) {
        Ok(engine) => engine,
        Err(error) => {
            eprintln!("Cannot load {}: {error}", path.display());
            std::process::exit(1);
        }
    });
    if let Some(ref dir) = resource_dir {
        log::info!("Resource directory: {}", dir.display());
    }

    let event_loop = EventLoop::new().unwrap();
    event_loop.set_control_flow(winit::event_loop::ControlFlow::Poll);

    let mut app = DesktopApp::new(resource_dir, loaded, difficulty, window_size);
    event_loop.run_app(&mut app).unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_turn_prompt_is_lit_at_once_and_blinks_once_a_second() {
        assert!(turn_prompt_lit(0.0));
        assert!(turn_prompt_lit(0.5));
        assert!(!turn_prompt_lit(0.7));
        assert!(turn_prompt_lit(1.0));
        assert!(!turn_prompt_lit(1.9));
    }

    #[test]
    fn test_window_size_is_read_as_width_by_height() {
        assert_eq!(parse_window_size("1280x720"), Some((1280, 720)));
        assert_eq!(parse_window_size("1024X768"), Some((1024, 768)));
    }

    #[test]
    fn test_window_size_without_two_whole_sizes_is_refused() {
        for text in ["big", "1280", "1280x", "x720", "0x720", "1280x-5", "12.5x7"] {
            assert_eq!(parse_window_size(text), None, "{text}");
        }
    }
}
