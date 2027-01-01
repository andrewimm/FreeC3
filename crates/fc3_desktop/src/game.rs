//! The client's game state: input handling, the turn sequence and the AI players.

use std::rc::Rc;
use std::time::Instant;

use rand::SeedableRng;
use rand_chacha::ChaCha8Rng;
use winit::event::MouseButton;
use winit::keyboard::KeyCode;

use fc3_core::ai::{Agent, SimpleAgent};
use fc3_core::engine::{Engine, GameConfig};
use fc3_core::id::{CityId, UnitId};
use fc3_core::protocol::{
    AvailableCommand, Command, CommandResult, Event, PlayerView, TileSnapshot,
};
use fc3_core::tile::Visibility;
use fc3_core::types::{PlayerId, TileCoord};
use fc3_core::world::WorldConfig;

use crate::animation::AnimationState;
use crate::camera::Camera;
use crate::city_screen::{self, CityScreen};
use crate::city_view::{self, CityMapLayout, CityViewData};
use crate::input::{InputState, DOUBLE_CLICK_MS};
use crate::instances::PathLineInstance;
use crate::menu;
use crate::screen::UIScreen;
use crate::tech_dialog::{TechDialogProps, TechItem};
use crate::ui_box::UIBox;
use crate::ui_component::StateStore;
use crate::ui_layer::{LayerEvent, PopupMenu, PopupMenuItem, Rect, UILayer};
use crate::{AI_STEP_INTERVAL, MAP_HEIGHT, MAP_WIDTH, MAX_TURNS, NUM_PLAYERS, SEED};

/// Where the debug console's `save` writes the game when it is given no path.
const DEFAULT_SAVE: &str = "freec3_save.json";

pub struct GameState {
    pub engine: Engine,
    pub agents: Vec<Box<dyn Agent>>,
    pub camera: Camera,
    pub animations: AnimationState,
    pub input: InputState,
    pub viewing_player: PlayerId,
    /// The viewing player's view and available commands, kept until the state changes.
    pub cached_view: Option<Rc<PlayerView>>,
    pub cached_commands: Option<Rc<Vec<AvailableCommand>>>,
    /// Changes whenever the view may have changed.
    pub state_version: u64,
    pub ai_timer: f32,
    /// How long the player has had nothing left to do but end the turn, in
    /// seconds: the clock that the prompt to do so blinks by
    pub turn_prompt_clock: f32,
    pub last_frame: Instant,
    pub game_over: bool,
    pub frame_count: u64,
    pub fps_timer: f32,
    pub current_fps: f32,
    pub paused: bool,
    /// When true, all players are AI-controlled (spectator mode).
    /// When false, player 0 is human-controlled.
    pub auto_play: bool,
    /// Which UI screen/mode is currently active.
    pub active_screen: UIScreen,
    /// Set to true to close the application from a menu action.
    pub exit_requested: bool,
    /// Data for the city view screen, populated on entry.
    pub city_view_data: Option<CityViewData>,
    /// Whether the city screen is drawn from an install's art, which decides where
    /// the things on it are. Set by whoever loads the art.
    pub city_screen_art: bool,
    /// Stack of UI layers (popups, modals) rendered on top of the current screen.
    pub ui_layers: Vec<UILayer>,
    /// When true, all tiles shown as fully visible (no fog of war). Always on for a
    /// spectator, unless switched off in the debug console.
    pub debug_reveal: bool,
    /// When true, select next moveable unit once all queued animations finish.
    pub pending_auto_cycle: bool,
    /// When set, submit build_city for this unit once its animation finishes, then open city view.
    pub pending_found_city: Option<UnitId>,
    /// Action boxes displayed at the bottom of the screen for the selected unit.
    pub action_boxes: Vec<(UIBox, String)>,
    /// Which action box the mouse is currently hovering over.
    pub hovered_box_index: Option<usize>,
    /// Which action box is currently being pressed (mouse down).
    pub active_box_index: Option<usize>,
    /// Menu buttons displayed at the top-left of the screen.
    pub menu_boxes: Vec<UIBox>,
    /// Which menu button the mouse is currently hovering over.
    pub hovered_menu_index: Option<usize>,
    /// Which menu button is currently being pressed (mouse down).
    pub active_menu_index: Option<usize>,
    /// Component system state store (persists across frames).
    pub component_state: StateStore,
    /// The research dialog, while it is open. The art in it is filled in when drawing.
    pub tech_dialog: Option<TechDialogProps>,
    /// Consumed key for component dialog input (set during frame, cleared after build).
    pub dialog_key_pressed: Option<KeyCode>,
    /// Consumed scroll delta for component dialog input.
    pub dialog_scroll_delta: f32,
    /// Whether mouse was clicked this frame for component dialog input.
    pub dialog_mouse_clicked: bool,
}

impl GameState {
    /// A new game at the level of difficulty the rules choose. With `auto_play`
    /// every player is an AI and the user only watches.
    #[cfg(test)]
    pub fn new(auto_play: bool) -> Self {
        Self::new_at(auto_play, None).expect("a game at the level the rules choose starts")
    }

    /// A new game at a level of difficulty, or at the one the rules choose. An
    /// error names a level that the rules do not have.
    pub fn new_at(auto_play: bool, difficulty: Option<String>) -> Result<Self, String> {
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
            difficulty,
            // The user plays the first player, unless only watching
            human_players: match auto_play {
                true => Vec::new(),
                false => vec![0],
            },
        };

        let engine = Engine::new_game(&config).map_err(|error| error.to_string())?;
        Ok(Self::with_engine(engine, auto_play))
    }

    /// The client's state around a game that is under way: a new one, or one
    /// that was loaded.
    pub fn with_engine(engine: Engine, auto_play: bool) -> Self {
        let (players, width, height, wrap_x, wrap_y) = {
            let world = engine.world().borrow();
            let tiles = &world.tiles;
            (
                world.players.len() as u64,
                tiles.width,
                tiles.height,
                tiles.wrap_x,
                tiles.wrap_y,
            )
        };
        let agents: Vec<Box<dyn Agent>> = (0..players)
            .map(|i| {
                let agent_seed = SEED.wrapping_add(i);
                Box::new(SimpleAgent::new(ChaCha8Rng::seed_from_u64(agent_seed))) as Box<dyn Agent>
            })
            .collect();

        let camera = Camera::new(width as f32, height as f32, 1280.0, 720.0, wrap_x, wrap_y);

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
            turn_prompt_clock: 0.0,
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
            city_screen_art: false,
            ui_layers: Vec::new(),
            // A spectator has no side whose fog of war would apply, and the viewing
            // player changes with every turn
            debug_reveal: auto_play,
            pending_auto_cycle: false,
            pending_found_city: None,
            action_boxes: Vec::new(),
            hovered_box_index: None,
            active_box_index: None,
            menu_boxes: Vec::new(),
            hovered_menu_index: None,
            active_menu_index: None,
            component_state: StateStore::new(),
            tech_dialog: None,
            dialog_key_pressed: None,
            dialog_scroll_delta: 0.0,
            dialog_mouse_clicked: false,
        };

        // Start with the camera on the first moveable unit. A spectator only looks at it.
        game.select_next_unit();
        if auto_play {
            game.input.selected_unit = None;
        }
        game
    }

    /// The viewing player's view, using debug_view when reveal mode is on.
    pub fn view(&mut self) -> Rc<PlayerView> {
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
    pub fn available_commands(&mut self) -> Rc<Vec<AvailableCommand>> {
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
    pub fn submit(&mut self, player: PlayerId, command: Command) -> CommandResult {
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

impl GameState {
    /// Computes path preview as line segments between consecutive path tiles,
    /// plus the number of turns to reach the destination.
    pub fn path_preview(&mut self) -> (Vec<PathLineInstance>, Option<(TileCoord, i32)>) {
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
                let size = (view.map_width, view.map_height);
                let lines = path_lines(&path.tiles, size, (view.wrap_x, view.wrap_y));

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

    pub fn handle_left_click(&mut self, screen: [f32; 2]) {
        // Component dialog consumes all clicks when active
        if self.tech_dialog.is_some() {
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
        let Some(data) = &self.city_view_data else {
            return;
        };
        let city = data.city.position;

        // Where the close button, the map and what the city is making are depends on
        // whether the screen is drawn from an install's art
        let (close, map, production) = if self.city_screen_art {
            let screen = CityScreen::new([w, h]);
            (
                screen.close_button(),
                Some(screen.map_layout(city, &self.camera))
                    .filter(|_| city_screen::contains(screen.map_rect(), [sx, sy])),
                screen.production_button(),
            )
        } else {
            let half_h = h / 2.0;
            // The "Producing" line is the seventh of the lines under the map
            let line_height = 24.0;
            let producing_y = half_h + 20.0 + 6.0 * line_height;
            (
                [w - 50.0, 0.0, 50.0, 30.0],
                Some(CityMapLayout::top_half(city, [w, h], &self.camera)).filter(|_| sy < half_h),
                [30.0, producing_y, 370.0, line_height],
            )
        };

        if city_screen::contains(close, [sx, sy]) {
            self.close_city_view();
        } else if let Some(map) = map {
            // A click on the map is an order to the citizens
            let tiles = data.tile_snapshots.iter().map(|tile| tile.coord);
            let Some(tile) = map.tile_at([sx, sy], tiles) else {
                return;
            };
            let command = city_view::citizen_command(&data.city, tile);
            let result = self.submit(self.viewing_player, command);
            self.load_city_view(city_id);
            if let Some(data) = &mut self.city_view_data {
                data.message = result.errors.first().map(|error| error.to_string());
            }
        } else if city_screen::contains(production, [sx, sy]) {
            match self.city_screen_art {
                true => self.open_production_list(city_id, &CityScreen::new([w, h])),
                false => {
                    // The list opens under the line
                    let [x, y, _, height] = production;
                    self.open_production_popup(city_id, [x, y + height], [w, h]);
                }
            }
        }
    }

    /// Offer what the city can make on the city screen of an install's art: a
    /// list beside the button, each thing with the turns it would take. The
    /// line of what the city makes now is the one the keys start on.
    fn open_production_list(&mut self, city_id: CityId, screen: &CityScreen) {
        let options = self.engine.production_options(self.viewing_player, city_id);
        let Some(data) = self.city_view_data.as_ref().filter(|_| !options.is_empty()) else {
            return;
        };
        let city = &data.city;
        let rate = city.shields_per_turn.unwrap_or(0);
        let current = |option: &fc3_core::protocol::ProductionOption| {
            Some(&option.name) == city.producing.as_ref()
        };
        let items: Vec<PopupMenuItem> = options
            .iter()
            .map(|option| {
                // Only what is being made keeps the shields gathered so far
                let stock = match current(option) {
                    true => city.shield_stockpile.unwrap_or(0),
                    false => 0,
                };
                let detail = match city_screen::turns_until(stock, option.cost, rate) {
                    _ if option.cost <= 0 => None,
                    Some(turns) => Some(city_screen::in_turns(turns.max(1))),
                    None => Some(format!("{} shields", option.cost)),
                };
                PopupMenuItem {
                    label: city_screen::title(&option.name),
                    detail,
                    enabled: true,
                }
            })
            .collect();
        let [x, y, w, h] = screen.production_list(options.len());
        let (row, margin) = screen.production_list_rows();
        let mut menu = PopupMenu::in_box(items, Rect { x, y, w, h }, row, margin);
        for _ in 0..options.iter().position(current).unwrap_or(0) {
            menu.select_next();
        }
        self.ui_layers.push(UILayer::ProductionPopup {
            city_id,
            menu,
            options,
        });
    }

    /// Offer what the city can make, in a list at a place on the screen.
    fn open_production_popup(&mut self, city_id: CityId, [x, y]: [f32; 2], [w, h]: [f32; 2]) {
        let options = self.engine.production_options(self.viewing_player, city_id);
        if options.is_empty() {
            return;
        }

        let items: Vec<PopupMenuItem> = options
            .iter()
            .map(|opt| PopupMenuItem {
                label: opt.name.clone(),
                detail: Some(format!("{} shields", opt.cost)),
                enabled: true,
            })
            .collect();
        let menu = PopupMenu::new(Some("Set Production".to_string()), items, x, y, w, h);
        self.ui_layers.push(UILayer::ProductionPopup {
            city_id,
            menu,
            options: options.clone(),
        });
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

    /// Back to the map, and to the question of what to research if that is
    /// open: it comes up with the player's first city.
    fn close_city_view(&mut self) {
        self.active_screen = UIScreen::Overworld;
        self.city_view_data = None;
        self.ask_for_research();
    }

    /// Opens the list of technologies if the player has cities and researches
    /// nothing. Returns whether it is open now.
    fn ask_for_research(&mut self) -> bool {
        if self.tech_dialog.is_none() && needs_research(&self.view()) {
            self.open_tech_popup();
        }
        self.tech_dialog.is_some()
    }

    /// Takes the player to what stands in the way of ending the turn: the
    /// choice of what to research, or a city that builds nothing. Returns
    /// whether something did.
    fn attend_to_turn_blocker(&mut self) -> bool {
        if self.ask_for_research() {
            return true;
        }
        let view = self.view();
        let idle = view.own_cities.iter().find(|city| city.producing.is_none());
        match idle {
            Some(city) => {
                self.open_city_view(city.id);
                true
            }
            None => false,
        }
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
            message: None,
            founded: self.engine.query_city_founded(self.viewing_player, city_id),
            border_goal: self
                .engine
                .query_city_border_goal(self.viewing_player, city_id),
            gold: view.gold,
            government: view.government_name.clone().unwrap_or_default(),
            date: view.date.clone(),
            production: self
                .engine
                .query_city_production(self.viewing_player, city_id),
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

        // Drop the selection and scroll offset of the last time
        self.component_state = StateStore::new();
        self.tech_dialog = Some(TechDialogProps {
            options: items,
            nine_slice_id: None,
            nine_slice_tile: None,
            advisor_uv: None,
        });
    }

    /// Order the selected unit to a tile: attack an enemy next to it, otherwise move.
    pub fn order_selected_unit_to(&mut self, target: TileCoord) {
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
            Some(_) if adjacent => Command::Attack { unit_id, target },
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

    /// Handle a key going down. Keys that pan the camera do so until `release_key`.
    pub fn press_key(&mut self, key: KeyCode, screen: [f32; 2]) {
        // Decided first: handling the key may open a dialog or select another unit
        if self.pans_camera(key) {
            self.input.keys_held.insert(key);
        }
        self.handle_key(key, screen);
    }

    pub fn release_key(&mut self, key: KeyCode) {
        self.input.keys_held.remove(&key);
    }

    /// Whether pressing a key now pans the camera. Letters do so only when they are not
    /// the hotkey of something the selected unit can do.
    fn pans_camera(&mut self, key: KeyCode) -> bool {
        if self.modal_open() || !matches!(self.active_screen, UIScreen::Overworld) {
            return false;
        }
        match key {
            KeyCode::ArrowLeft | KeyCode::ArrowRight | KeyCode::ArrowUp | KeyCode::ArrowDown => {
                true
            }
            KeyCode::KeyW | KeyCode::KeyA | KeyCode::KeyS | KeyCode::KeyD => {
                self.hotkey_action(key).is_none()
            }
            _ => false,
        }
    }

    fn handle_key(&mut self, key: KeyCode, [screen_w, screen_h]: [f32; 2]) {
        // Component dialog consumes all keys when active
        if self.tech_dialog.is_some() {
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
                let closes = [KeyCode::Escape, KeyCode::Enter, KeyCode::NumpadEnter];
                if closes.contains(&key) {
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

    /// Whether a popup, a dialog or the debug console is open over the screen.
    pub fn modal_open(&self) -> bool {
        self.tech_dialog.is_some() || !self.ui_layers.is_empty()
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

    /// Space key handler: the selected unit sits the turn out. With no unit
    /// selected it does what Enter does, and so ends a turn that has nothing left.
    fn handle_skip(&mut self) {
        let Some(unit_id) = self.commandable_unit() else {
            self.handle_enter();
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
            KeyCode::KeyW => Some('w'),
            KeyCode::KeyX => Some('x'),
            KeyCode::KeyY => Some('y'),
            KeyCode::KeyZ => Some('z'),
            _ => None,
        }
    }

    /// The action available to the selected unit that a key is the hotkey of.
    fn hotkey_action(&mut self, key: KeyCode) -> Option<String> {
        let letter = Self::keycode_to_letter(key)?;
        let selected = self.commandable_unit()?;
        let available = self.available_commands();
        available.iter().find_map(|cmd| match cmd {
            AvailableCommand::UnitAction {
                unit_id,
                action_id,
                hotkey: Some(hotkey),
                ..
            } if *unit_id == selected && hotkey.to_lowercase() == letter.to_string() => {
                Some(action_id.clone())
            }
            _ => None,
        })
    }

    fn handle_action_hotkey(&mut self, key: KeyCode) {
        if let Some(action_id) = self.hotkey_action(key) {
            self.perform_action(action_id);
        }
    }

    /// Enter key handler: cycles through unhandled units, then goes to what
    /// else the turn is waiting for, then ends the turn.
    fn handle_enter(&mut self) {
        if !self.accepts_commands() || self.select_next_unit() {
            return;
        }
        if !self.attend_to_turn_blocker() {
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

        // What to research next, if the last turn finished a technology
        self.ask_for_research();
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
        let cmd = self.agents[current.0 as usize].decide(&view, &available, &|city| {
            self.engine.production_options(current, city)
        });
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
            "help" => "Commands: reveal, save [file], help".to_string(),
            _ => match command.split_once(' ').unwrap_or((command, "")) {
                ("save", path) => self.save_to(path.trim()),
                _ => format!("Unknown command: {command}"),
            },
        };
        if let Some(UILayer::DebugTerminal { output_lines, .. }) = self.ui_layers.last_mut() {
            output_lines.push(response);
        }
    }

    /// Writes the game to a file that `--load` starts from, and says how it
    /// went. Without a path the file is `DEFAULT_SAVE` in the working directory.
    fn save_to(&self, path: &str) -> String {
        let path = match path {
            "" => DEFAULT_SAVE,
            path => path,
        };
        let saved = match self.engine.save_game() {
            Ok(saved) => saved,
            Err(error) => return format!("Not saved: {error}"),
        };
        match std::fs::write(path, saved.to_json()) {
            Ok(()) => format!("Saved to {path}."),
            Err(error) => format!("Not saved to {path}: {error}"),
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
    pub fn update(&mut self) -> Option<UnitId> {
        let now = Instant::now();
        let dt = now.duration_since(self.last_frame).as_secs_f32();
        self.last_frame = now;
        self.turn_prompt_clock += dt;

        self.frame_count += 1;
        self.fps_timer += dt;
        if self.fps_timer >= 1.0 {
            self.current_fps = self.frame_count as f32 / self.fps_timer;
            self.frame_count = 0;
            self.fps_timer = 0.0;
        }

        // Camera pan from held keys (only in overworld, with nothing open over it)
        if matches!(self.active_screen, UIScreen::Overworld) && !self.modal_open() {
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
    pub fn found_city(&mut self, unit_id: UnitId) {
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

/// Whether the player has yet to say what to research: nothing is chosen, and
/// there is a city to do the research.
pub fn needs_research(view: &PlayerView) -> bool {
    view.researching.is_none() && !view.own_cities.is_empty()
}

/// The color of the line that shows where a unit would go
const PATH_COLOR: [f32; 4] = [0.9, 0.05, 0.05, 1.0];

/// How far it is from a place to another along one axis of a map of `size`, the
/// short way round where the map wraps.
fn wrapped_step(from: u32, to: u32, size: u32, wraps: bool) -> i32 {
    let (step, size) = (to as i32 - from as i32, size as i32);
    if !wraps || step.abs() * 2 <= size {
        step
    } else if step > 0 {
        step - size
    } else {
        step + size
    }
}

/// The line along a path, a piece for each step. A piece starts on its tile and
/// ends as far from it as the step goes, which is one tile whichever way: where
/// a step leaves the map by one edge to come back in by the other, its piece
/// runs off the edge, and is drawn on the next copy of the map like the rest.
fn path_lines(tiles: &[TileCoord], size: (u32, u32), wraps: (bool, bool)) -> Vec<PathLineInstance> {
    let steps = tiles.windows(2).map(|step| {
        let (from, to) = (step[0], step[1]);
        let dx = wrapped_step(from.x, to.x, size.0, wraps.0);
        let dy = wrapped_step(from.y, to.y, size.1, wraps.1);
        PathLineInstance {
            start_pos: [from.x as f32, from.y as f32],
            end_pos: [(from.x as i32 + dx) as f32, (from.y as i32 + dy) as f32],
            color: PATH_COLOR,
        }
    });
    steps.collect()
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tech_dialog::TechDialog;

    fn at(x: u32, y: u32) -> TileCoord {
        TileCoord { x, y }
    }

    /// Where each piece of the line along a path starts and ends.
    fn pieces(tiles: &[TileCoord], wraps: (bool, bool)) -> Vec<([f32; 2], [f32; 2])> {
        let lines = path_lines(tiles, (10, 8), wraps);
        lines
            .iter()
            .map(|line| (line.start_pos, line.end_pos))
            .collect()
    }

    #[test]
    fn test_path_line_has_a_piece_for_each_step() {
        let path = [at(2, 2), at(3, 3), at(3, 4)];
        assert_eq!(
            pieces(&path, (true, true)),
            [([2.0, 2.0], [3.0, 3.0]), ([3.0, 3.0], [3.0, 4.0])]
        );
        assert!(pieces(&path[..1], (true, true)).is_empty());
    }

    #[test]
    fn test_path_line_runs_off_the_edge_where_a_step_wraps() {
        // Off the right edge and on from the left one: no piece crosses the map
        let east = [at(8, 2), at(9, 3), at(0, 3), at(1, 3)];
        assert_eq!(
            pieces(&east, (true, false)),
            [
                ([8.0, 2.0], [9.0, 3.0]),
                ([9.0, 3.0], [10.0, 3.0]),
                ([0.0, 3.0], [1.0, 3.0]),
            ]
        );
        // And off the left edge, and off the top
        let west = [at(0, 3), at(9, 2)];
        assert_eq!(pieces(&west, (true, false)), [([0.0, 3.0], [-1.0, 2.0])]);
        let north = [at(4, 0), at(5, 7)];
        assert_eq!(pieces(&north, (true, true)), [([4.0, 0.0], [5.0, -1.0])]);
    }

    #[test]
    fn test_path_line_keeps_to_the_map_where_it_does_not_wrap() {
        let across = [at(9, 3), at(0, 3)];
        assert_eq!(pieces(&across, (false, false)), [([9.0, 3.0], [0.0, 3.0])]);
    }
    use crate::ui_component::{flatten, BuildCtx, FlattenedUI, NineSliceRegistry};

    /// The tile in the middle of the main view.
    fn centered_tile(game: &GameState) -> TileCoord {
        let camera = &game.camera;
        camera
            .screen_to_tile(
                camera.viewport_width / 2.0,
                camera.viewport_height / 2.0,
                MAP_WIDTH,
                MAP_HEIGHT,
            )
            .expect("the camera looks at the map")
    }

    /// The id of the player's first unit that can found a city.
    fn settler(game: &mut GameState) -> UnitId {
        let available = game.available_commands();
        let settler = available.iter().find_map(|cmd| match cmd {
            AvailableCommand::UnitAction {
                unit_id, action_id, ..
            } if action_id == "build_city" => Some(*unit_id),
            _ => None,
        });
        settler.expect("players start with a settler")
    }

    #[test]
    fn test_space_ends_a_turn_that_has_nothing_left_to_do() {
        let mut game = GameState::new(false);
        let player = game.viewing_player;
        let view = game.view();
        let own = view.known_units.iter().filter(|unit| unit.owner == player);
        let units: Vec<UnitId> = own.map(|unit| unit.id).collect();

        // With a unit selected, space has it sit the turn out
        game.handle_key_overworld(KeyCode::Space);
        assert_eq!(game.view().turn, view.turn);
        // Its pause over, the keys are live again
        for _ in 0..5 {
            game.animations.update(1.0);
        }
        assert!(!game.animations.is_busy());

        for unit_id in units {
            game.submit(player, Command::SkipUnit { unit_id });
        }
        game.input.selected_unit = None;
        game.handle_key_overworld(KeyCode::Space);
        assert_eq!(game.view().turn, view.turn + 1);
    }

    #[test]
    fn test_leaving_the_first_city_brings_up_the_choice_of_research() {
        let mut game = GameState::new(false);
        let unit_id = settler(&mut game);
        game.found_city(unit_id);
        assert!(matches!(game.active_screen, UIScreen::CityView { .. }));
        assert!(game.tech_dialog.is_none());

        // Enter leaves the city screen, as Escape does
        game.handle_key(KeyCode::Enter, [1280.0, 720.0]);
        assert!(matches!(game.active_screen, UIScreen::Overworld));
        assert!(game.tech_dialog.is_some());
    }

    #[test]
    fn test_enter_asks_for_research_before_it_ends_a_turn() {
        let mut game = GameState::new(false);
        found_first_city(&mut game);
        let player = game.viewing_player;
        let view = game.view();
        let own = view.known_units.iter().filter(|unit| unit.owner == player);
        for unit_id in own.map(|unit| unit.id).collect::<Vec<_>>() {
            game.submit(player, Command::SkipUnit { unit_id });
        }
        assert!(needs_research(&game.view()));

        // Nothing is researched yet: the turn stays, and the list comes up
        game.handle_key(KeyCode::Enter, [1280.0, 720.0]);
        assert_eq!(game.view().turn, view.turn);
        assert!(game.tech_dialog.is_some());

        // With research chosen, Enter ends the turn
        game.tech_dialog = None;
        let available = game.available_commands();
        let tech_id = available.iter().find_map(|cmd| match cmd {
            AvailableCommand::SetResearch { options } => Some(options[0].id.clone()),
            _ => None,
        });
        let tech_id = tech_id.expect("there is something to research");
        game.submit(player, Command::SetResearch { tech_id });
        game.handle_key(KeyCode::Enter, [1280.0, 720.0]);
        assert_eq!(game.view().turn, view.turn + 1);
    }

    fn found_first_city(game: &mut GameState) {
        let unit_id = settler(game);
        let action_id = "build_city".to_string();
        let found_city = Command::PerformAction { unit_id, action_id };
        let result = game.submit(game.viewing_player, found_city);
        assert!(result.errors.is_empty(), "{:?}", result.errors);
    }

    /// A game on a small map of its own, as `--load` would start it.
    fn loaded_game() -> GameState {
        let engine = Engine::load_json(
            r#"{
                "map": {"width": 12, "height": 8},
                "players": [{}, {}],
                "units": [
                    {"type": "warrior", "owner": 0, "at": [9, 6]},
                    {"type": "warrior", "owner": 1, "at": [2, 2]}
                ],
                "cities": [{"name": "Rome", "owner": 0, "at": [8, 5]}]
            }"#,
        )
        .expect("the scenario loads");
        GameState::with_engine(engine, false)
    }

    #[test]
    fn test_a_loaded_game_is_shown_at_the_size_of_its_own_map() {
        let mut game = loaded_game();
        assert_eq!(game.agents.len(), 2, "an agent for each of its players");
        let view = game.view();
        assert_eq!((view.map_width, view.map_height), (12, 8));
        // The first unit of the player is selected, and the camera is on it
        let selected = game.input.selected_unit.expect("a unit is selected");
        let unit = view.known_units.iter().find(|unit| unit.id == selected);
        assert_eq!(
            unit.map(|unit| unit.position),
            Some(TileCoord { x: 9, y: 6 })
        );
        let camera = &game.camera;
        let (x, y) = (camera.viewport_width / 2.0, camera.viewport_height / 2.0);
        let center = camera.screen_to_tile(x, y, 12, 8).expect("a tile is there");
        assert!(center.x.abs_diff(9) <= 3 && center.y.abs_diff(6) <= 3);
    }

    #[test]
    fn test_the_console_saves_a_game_that_loads_again() {
        let mut game = loaded_game();
        let path = std::env::temp_dir().join(format!("fc3_desktop_save_{}", std::process::id()));
        let path = path.to_string_lossy().to_string();
        game.ui_layers.push(UILayer::DebugTerminal {
            input_buffer: String::new(),
            output_lines: Vec::new(),
            screen_w: 1280.0,
            screen_h: 720.0,
        });

        game.process_debug_command(&format!("save {path}"));
        let json = std::fs::read_to_string(&path);
        std::fs::remove_file(&path).ok();
        let Some(UILayer::DebugTerminal { output_lines, .. }) = game.ui_layers.last() else {
            panic!("the console is open");
        };
        assert_eq!(output_lines.as_slice(), [format!("Saved to {path}.")]);

        let again = Engine::load_json(&json.expect("the file is written")).expect("it loads");
        assert_eq!(again.save_game().ok(), game.engine.save_game().ok());

        // Somewhere that cannot be written to is said, and is no crash
        game.process_debug_command("save /no/such/directory/game.json");
        let Some(UILayer::DebugTerminal { output_lines, .. }) = game.ui_layers.last() else {
            panic!("the console is open");
        };
        assert!(output_lines[1].starts_with("Not saved to /no/such/directory/game.json"));
    }

    #[test]
    fn test_spectator_starts_at_a_unit_without_selecting_it() {
        let mut game = GameState::new(true);
        let center = centered_tile(&game);
        let view = game.view();
        // The camera stops at the map's top and bottom, so a unit near them ends up
        // beside the middle of the view instead of in it
        let near = |a: u32, b: u32| a.abs_diff(b) <= 3;
        let in_view = |u: &fc3_core::protocol::UnitSnapshot| {
            near(u.position.x, center.x) && near(u.position.y, center.y)
        };
        assert!(view.known_units.iter().any(in_view));
        assert_eq!(game.input.selected_unit, None);
    }

    #[test]
    fn test_spectator_sees_the_whole_map_in_every_players_turn() {
        let mut game = GameState::new(true);
        let mut viewed = Vec::new();
        for _ in 0..200 {
            if !viewed.contains(&game.viewing_player) {
                viewed.push(game.viewing_player);
            }
            let view = game.view();
            assert_eq!(view.visible_tiles.len() as u32, MAP_WIDTH * MAP_HEIGHT);
            game.step_ai();
        }
        assert_eq!(viewed.len(), NUM_PLAYERS as usize);
    }

    #[test]
    fn test_tech_dialog_opens_scrolled_to_the_top() {
        let mut game = GameState::new(false);
        let options = (0..30).map(|i| TechItem {
            id: format!("tech{i}"),
            name: String::new(),
            cost: 1,
        });
        let long_list = TechDialogProps {
            options: options.collect(),
            nine_slice_id: None,
            nine_slice_tile: None,
            advisor_uv: None,
        };
        // How many of the marks for more rows above and below the list are shown, after
        // turning the wheel by `scroll`
        let scroll_marks = |game: &mut GameState, scroll| {
            let mut ctx = BuildCtx::new(
                &mut game.component_state,
                (0.0, 0.0),
                false,
                None,
                scroll,
                1280.0,
                720.0,
            );
            let (element, _) = ctx.component::<TechDialog>(&long_list);
            let mut flat = FlattenedUI::new();
            let registry = NineSliceRegistry::new();
            flatten(&element, 0.0, 0.0, [1280.0, 720.0], &registry, &mut flat);
            flat.texts.iter().filter(|t| t.text == "...").count()
        };
        assert_eq!(scroll_marks(&mut game, 0.0), 1);
        assert_eq!(scroll_marks(&mut game, 1.0), 2);
        assert_eq!(scroll_marks(&mut game, 0.0), 2);

        found_first_city(&mut game);
        game.open_tech_popup();
        assert!(game.tech_dialog.is_some());
        assert_eq!(scroll_marks(&mut game, 0.0), 1);
    }

    const SCREEN: [f32; 2] = [1280.0, 720.0];
    const ARROWS: [KeyCode; 4] = [
        KeyCode::ArrowUp,
        KeyCode::ArrowLeft,
        KeyCode::ArrowDown,
        KeyCode::ArrowRight,
    ];
    const WASD: [KeyCode; 4] = [KeyCode::KeyW, KeyCode::KeyA, KeyCode::KeyS, KeyCode::KeyD];

    /// A game with the settler selected and `new_hotkey` as the hotkey for founding a city.
    fn game_with_hotkey(new_hotkey: &str) -> GameState {
        let mut game = GameState::new(false);
        game.input.selected_unit = Some(settler(&mut game));
        let mut commands = game.available_commands().to_vec();
        for command in &mut commands {
            if let AvailableCommand::UnitAction {
                action_id, hotkey, ..
            } = command
            {
                if action_id == "build_city" {
                    *hotkey = Some(new_hotkey.to_string());
                }
            }
        }
        game.cached_commands = Some(Rc::new(commands));
        game
    }

    #[test]
    fn test_hotkey_triggers_the_action_without_panning() {
        for (hotkey, key) in ["W", "A", "S", "D", "X"].into_iter().zip([
            KeyCode::KeyW,
            KeyCode::KeyA,
            KeyCode::KeyS,
            KeyCode::KeyD,
            KeyCode::KeyX,
        ]) {
            let mut game = game_with_hotkey(hotkey);
            game.press_key(key, SCREEN);
            assert!(game.pending_found_city.is_some(), "{hotkey}");
            assert!(game.input.keys_held.is_empty(), "{hotkey}");
        }
    }

    #[test]
    fn test_other_letters_and_arrow_keys_pan_without_an_action() {
        for key in WASD.into_iter().chain(ARROWS) {
            let mut game = game_with_hotkey("B");
            game.press_key(key, SCREEN);
            assert!(game.input.keys_held.contains(&key));
            assert_eq!(game.pending_found_city, None);
            game.release_key(key);
            assert!(game.input.keys_held.is_empty());
        }
    }

    #[test]
    fn test_hotkey_letter_pans_when_no_unit_is_selected() {
        let mut game = game_with_hotkey("D");
        game.input.selected_unit = None;
        game.press_key(KeyCode::KeyD, SCREEN);
        assert!(game.input.keys_held.contains(&KeyCode::KeyD));
    }

    #[test]
    fn test_keyboard_goes_only_to_the_console_or_dialog_that_is_open() {
        let mut with_console = game_with_hotkey("D");
        with_console.press_key(KeyCode::Backquote, SCREEN);

        let mut with_dialog = GameState::new(false);
        found_first_city(&mut with_dialog);
        with_dialog.select_next_unit();
        with_dialog.open_tech_popup();

        for mut game in [with_console, with_dialog] {
            assert!(game.modal_open());
            let selected = game.input.selected_unit;
            let version = game.state_version;
            let fortify_and_goto = [KeyCode::KeyF, KeyCode::KeyG];
            for key in WASD.into_iter().chain(ARROWS).chain(fortify_and_goto) {
                game.press_key(key, SCREEN);
            }
            assert!(game.input.keys_held.is_empty());
            assert!(!game.input.goto_mode);
            assert_eq!(game.pending_found_city, None);
            assert_eq!(game.input.selected_unit, selected);
            assert_eq!(game.state_version, version);
        }
    }

    #[test]
    fn test_held_pan_key_stops_while_the_console_is_open() {
        let mut game = GameState::new(false);
        game.press_key(KeyCode::ArrowRight, SCREEN);
        game.press_key(KeyCode::Backquote, SCREEN);
        let before = game.camera.center_x;
        std::thread::sleep(std::time::Duration::from_millis(5));
        game.update();
        assert_eq!(game.camera.center_x, before);

        game.press_key(KeyCode::Escape, SCREEN);
        std::thread::sleep(std::time::Duration::from_millis(5));
        game.update();
        assert!(game.camera.center_x > before);
    }

    #[test]
    fn test_human_player_starts_in_the_fog_with_a_unit_selected() {
        let mut game = GameState::new(false);
        let view = game.view();
        assert!((view.visible_tiles.len() as u32) < MAP_WIDTH * MAP_HEIGHT);
        assert!(game.input.selected_unit.is_some());
    }
}
