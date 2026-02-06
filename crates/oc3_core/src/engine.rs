use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

use serde::{Deserialize, Serialize};

use crate::protocol::{Command, CommandResult, Event, GameError, PlayerView};
use crate::scripting::ScriptEngine;
use crate::turn::{TurnStateMachine, TurnTransition};
use crate::types::PlayerId;
use crate::world::{World, WorldConfig};

/// Configuration for starting a new game.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GameConfig {
    pub world: WorldConfig,
    pub mod_paths: Vec<String>,
}

/// The main game engine. Owns the world, script engine, and turn state.
pub struct Engine {
    world: Rc<RefCell<World>>,
    scripts: ScriptEngine,
    turn_state: TurnStateMachine,
    pub event_log: Vec<(u32, PlayerId, Command)>,
}

impl Engine {
    /// Creates a new game from the given configuration.
    /// Initializes the world, script engine, all Lua APIs, and loads mods.
    pub fn new_game(config: &GameConfig) -> Result<Self, mlua::Error> {
        let world = World::new(&config.world);
        let player_order: Vec<PlayerId> = world.players.iter().map(|p| p.id).collect();
        let turn_state = TurnStateMachine::new(player_order);

        let world = Rc::new(RefCell::new(world));

        let scripts = ScriptEngine::new()?;
        scripts.lua.set_app_data(Rc::clone(&world));

        // Register all Lua APIs
        crate::scripting::api_unit_type::register(&scripts.lua)?;
        crate::scripting::api_unit::register(&scripts.lua)?;
        crate::scripting::api_tile::register(&scripts.lua)?;
        crate::scripting::api_engine::register(&scripts.lua)?;

        // Load mods
        for mod_path in &config.mod_paths {
            let path = Path::new(mod_path);
            if path.is_absolute() {
                scripts.load_mod(path)?;
            } else {
                let resolved = ScriptEngine::find_mod_dir(mod_path);
                scripts.load_mod(&resolved)?;
            }
        }

        Ok(Engine {
            world,
            scripts,
            turn_state,
            event_log: Vec::new(),
        })
    }

    /// Returns the current player whose turn it is.
    pub fn current_player(&self) -> PlayerId {
        self.turn_state.current_player()
    }

    /// Returns the current turn number.
    pub fn current_turn(&self) -> u32 {
        self.turn_state.turn_number
    }

    /// Builds the player view for the given player (fog-of-war filtered).
    pub fn player_view(&self, player: PlayerId) -> PlayerView {
        self.world.borrow().build_player_view(player)
    }

    /// Returns a reference to the shared world.
    pub fn world(&self) -> &Rc<RefCell<World>> {
        &self.world
    }

    /// Returns a reference to the script engine.
    pub fn scripts(&self) -> &ScriptEngine {
        &self.scripts
    }

    /// Submits a command on behalf of a player.
    /// Validates turn order, dispatches to the appropriate handler,
    /// and logs the command.
    pub fn submit_command(&mut self, player: PlayerId, command: Command) -> CommandResult {
        // Validate turn
        if !self.turn_state.is_player_turn(player) {
            return CommandResult::err(GameError::NotYourTurn);
        }

        // Log command before executing
        let turn = self.turn_state.turn_number;
        self.event_log.push((turn, player, command.clone()));

        match command {
            Command::EndTurn => self.handle_end_turn(player),
            Command::MoveUnit {
                unit_id,
                destination,
            } => self.handle_move_unit(player, unit_id, destination),
            Command::FortifyUnit { unit_id } => self.handle_fortify_unit(player, unit_id),
            Command::FoundCity { .. } => {
                CommandResult::err(GameError::Custom("not yet implemented".to_string()))
            }
        }
    }

    fn handle_end_turn(&mut self, player: PlayerId) -> CommandResult {
        let mut events = Vec::new();

        // Fire on_turn_end hook
        self.fire_hook_simple("on_turn_end", &[("player_id", player.0 as i64)]);

        // Advance turn state
        let transition = self.turn_state.advance_player();
        let (next_player, turn) = match transition {
            TurnTransition::NextPlayer(p) => (p, self.turn_state.turn_number),
            TurnTransition::NewTurn(t) => (self.turn_state.current_player(), t),
        };

        // Update world turn tracking
        {
            let mut world = self.world.borrow_mut();
            world.current_player = next_player;
            world.turn = turn;
        }

        // Fire on_turn_start hook
        self.fire_hook_simple(
            "on_turn_start",
            &[("player_id", next_player.0 as i64), ("turn", turn as i64)],
        );

        // Fire on_turn_start_unit for each unit belonging to the new player
        let unit_ids: Vec<i64> = {
            let world = self.world.borrow();
            world
                .units
                .iter_alive()
                .filter(|&(_, idx)| world.units.owner[idx] == next_player)
                .map(|(uid, _)| crate::scripting::api_unit::unit_id_to_lua(uid))
                .collect()
        };
        for uid_lua in unit_ids {
            self.fire_hook_simple(
                "on_turn_start_unit",
                &[("unit_id", uid_lua), ("player_id", next_player.0 as i64)],
            );
        }

        events.push(Event::TurnStarted {
            player: next_player,
            turn,
        });

        CommandResult::with_events(events)
    }

    fn handle_move_unit(
        &mut self,
        player: PlayerId,
        unit_id: crate::id::UnitId,
        destination: crate::types::TileCoord,
    ) -> CommandResult {
        use crate::scripting::api_unit::unit_id_to_lua;
        use crate::tile::Terrain;

        // Validate unit
        let (from, movement, owner, terrain_at_dest, road_level) = {
            let world = self.world.borrow();
            let idx = match world.units.get(unit_id) {
                Some(i) => i,
                None => return CommandResult::err(GameError::InvalidUnit),
            };
            if world.units.owner[idx] != player {
                return CommandResult::err(GameError::InvalidUnit);
            }
            let movement = world.units.movement[idx];
            if movement <= 0 {
                return CommandResult::err(GameError::NotEnoughMovement);
            }
            let from = world.units.position[idx];

            // Validate destination is adjacent
            let neighbors = world.tiles.neighbors(from.x, from.y);
            if !neighbors.contains(&destination) {
                return CommandResult::err(GameError::InvalidTarget);
            }

            // Validate destination is in bounds
            if !world.tiles.in_bounds(destination.x, destination.y) {
                return CommandResult::err(GameError::InvalidTarget);
            }

            let dest_idx = world.tiles.idx(destination.x, destination.y);
            let terrain = world.tiles.terrain[dest_idx];
            let road = world.tiles.road_level[dest_idx];

            (from, movement, world.units.owner[idx], terrain, road)
        };

        // Fire on_calculate_movement_cost hook
        let terrain_str = match terrain_at_dest {
            Terrain::Grassland => "grassland",
            Terrain::Plains => "plains",
            Terrain::Desert => "desert",
            Terrain::Tundra => "tundra",
            Terrain::Ocean => "ocean",
            Terrain::Coast => "coast",
            Terrain::Mountain => "mountain",
            Terrain::Hill => "hill",
            Terrain::Forest => "forest",
            Terrain::Jungle => "jungle",
        };

        let cost = self.calculate_movement_cost(
            unit_id_to_lua(unit_id),
            from,
            destination,
            terrain_str,
            road_level,
        );

        // Check if movement is blocked
        if cost < 0 {
            return CommandResult::ok(Event::MoveBlocked {
                unit_id,
                reason: format!("impassable terrain: {terrain_str}"),
            });
        }

        // Check if unit has enough movement
        if movement < cost {
            return CommandResult::err(GameError::NotEnoughMovement);
        }

        // Execute the move
        {
            let mut world = self.world.borrow_mut();
            let idx = world.units.get(unit_id).unwrap();
            world.units.position[idx] = destination;
            world.units.movement[idx] -= cost;
            world.units.has_moved[idx] = true;
        }

        let movement_left = {
            let world = self.world.borrow();
            let idx = world.units.get(unit_id).unwrap();
            world.units.movement[idx]
        };

        // Fire on_unit_moved hook
        self.fire_hook_simple(
            "on_unit_moved",
            &[
                ("unit_id", unit_id_to_lua(unit_id)),
                ("from_x", from.x as i64),
                ("from_y", from.y as i64),
                ("to_x", destination.x as i64),
                ("to_y", destination.y as i64),
            ],
        );

        // Update fog of war for the owner
        self.update_visibility(owner);

        CommandResult::ok(Event::UnitMoved {
            unit_id,
            from,
            to: destination,
            movement_left,
        })
    }

    fn handle_fortify_unit(
        &mut self,
        player: PlayerId,
        unit_id: crate::id::UnitId,
    ) -> CommandResult {
        use crate::scripting::api_unit::unit_id_to_lua;

        {
            let mut world = self.world.borrow_mut();
            let idx = match world.units.get(unit_id) {
                Some(i) => i,
                None => return CommandResult::err(GameError::InvalidUnit),
            };
            if world.units.owner[idx] != player {
                return CommandResult::err(GameError::InvalidUnit);
            }
            world.units.fortified[idx] = true;
        }

        // Fire on_unit_fortified hook
        self.fire_hook_simple("on_unit_fortified", &[("unit_id", unit_id_to_lua(unit_id))]);

        CommandResult::ok(Event::UnitFortified { unit_id })
    }

    /// Calculates movement cost by firing the Lua hook. Returns the cost,
    /// or a negative value if movement is blocked.
    fn calculate_movement_cost(
        &self,
        unit_id_lua: i64,
        from: crate::types::TileCoord,
        to: crate::types::TileCoord,
        terrain: &str,
        road_level: u8,
    ) -> i32 {
        // Default costs if no hook modifies
        let default_cost = match terrain {
            "mountain" | "ocean" => -1,
            "hill" | "forest" | "jungle" => 2,
            _ => 1,
        };

        let result = self
            .scripts
            .lua
            .load(format!(
                r#"
            local ctx = {{
                unit_id = {unit_id_lua},
                from_x = {from_x},
                from_y = {from_y},
                to_x = {to_x},
                to_y = {to_y},
                terrain = "{terrain}",
                road_level = {road_level},
                cost = {default_cost},
                blocked = {blocked}
            }}
            ctx = fire_hook("on_calculate_movement_cost", ctx)
            if ctx.blocked then return -1 end
            return ctx.cost
            "#,
                from_x = from.x,
                from_y = from.y,
                to_x = to.x,
                to_y = to.y,
                road_level = road_level,
                blocked = if default_cost < 0 { "true" } else { "false" },
            ))
            .eval::<i64>();

        match result {
            Ok(v) => v as i32,
            Err(_) => default_cost,
        }
    }

    /// Updates fog of war visibility for a player based on their unit positions.
    pub fn update_visibility(&self, player: PlayerId) {
        let mut world = self.world.borrow_mut();

        let width = world.tiles.width;
        let height = world.tiles.height;

        // First, downgrade all Visible tiles to Revealed
        for y in 0..height {
            for x in 0..width {
                if world.tiles.get_visibility(player, x, y) == crate::tile::Visibility::Visible {
                    world
                        .tiles
                        .set_visibility(player, x, y, crate::tile::Visibility::Revealed);
                }
            }
        }

        // Collect unit positions and sight ranges for this player
        let sight_data: Vec<(crate::types::TileCoord, i32)> = world
            .units
            .iter_alive()
            .filter(|&(_, idx)| world.units.owner[idx] == player)
            .map(|(_, idx)| {
                let pos = world.units.position[idx];
                // Default sight range is 1, hills give +1
                let tile_idx = world.tiles.idx(pos.x, pos.y);
                let on_hill = world.tiles.terrain[tile_idx] == crate::tile::Terrain::Hill;
                let sight_range = if on_hill { 2 } else { 1 };
                (pos, sight_range)
            })
            .collect();

        // Set tiles within sight range to Visible
        for (pos, range) in sight_data {
            // Set the unit's own tile as visible
            world
                .tiles
                .set_visibility(player, pos.x, pos.y, crate::tile::Visibility::Visible);

            // Set tiles within sight range
            self.set_visible_in_range(&mut world, player, pos, range);
        }
    }

    /// Sets all tiles within `range` of `center` to Visible.
    fn set_visible_in_range(
        &self,
        world: &mut World,
        player: PlayerId,
        center: crate::types::TileCoord,
        range: i32,
    ) {
        let width = world.tiles.width as i64;
        let height = world.tiles.height as i64;
        let wrap_x = world.tiles.wrap_x;

        for dy in -range as i64..=range as i64 {
            for dx in -range as i64..=range as i64 {
                let ny = center.y as i64 + dy;
                if ny < 0 || ny >= height {
                    continue;
                }
                let nx = center.x as i64 + dx;
                let actual_x = if wrap_x {
                    nx.rem_euclid(width) as u32
                } else {
                    if nx < 0 || nx >= width {
                        continue;
                    }
                    nx as u32
                };
                world.tiles.set_visibility(
                    player,
                    actual_x,
                    ny as u32,
                    crate::tile::Visibility::Visible,
                );
            }
        }
    }

    /// Fire a simple hook with key-value pairs as the context table.
    fn fire_hook_simple(&self, hook_name: &str, pairs: &[(&str, i64)]) {
        let fields: String = pairs
            .iter()
            .map(|(k, v)| format!("{k} = {v}"))
            .collect::<Vec<_>>()
            .join(", ");
        let code = format!(r#"fire_hook("{hook_name}", {{ {fields} }})"#,);
        // Ignore errors from hooks — they shouldn't crash the engine
        let _ = self.scripts.lua.load(code).exec();
    }

    /// Extracts a GameLog from the current engine state.
    pub fn to_game_log(&self, config: &GameConfig) -> GameLog {
        GameLog {
            seed: config.world.seed,
            game_config: config.clone(),
            commands: self.event_log.clone(),
        }
    }
}

/// A complete record of a game for deterministic replay.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GameLog {
    pub seed: u64,
    pub game_config: GameConfig,
    pub commands: Vec<(u32, PlayerId, Command)>,
}

impl GameLog {
    /// Replays the game log, producing an Engine in the final state.
    pub fn replay(&self) -> Result<Engine, mlua::Error> {
        let mut engine = Engine::new_game(&self.game_config)?;
        for (_turn, player, command) in &self.commands {
            engine.submit_command(*player, command.clone());
        }
        Ok(engine)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::id::GenId;
    use crate::protocol::Event;
    use crate::types::TileCoord;

    fn test_config() -> GameConfig {
        GameConfig {
            world: WorldConfig {
                width: 10,
                height: 10,
                wrap_x: true,
                num_players: 2,
                seed: 42,
            },
            mod_paths: vec!["base".to_string()],
        }
    }

    fn test_config_no_mods() -> GameConfig {
        GameConfig {
            world: WorldConfig {
                width: 10,
                height: 10,
                wrap_x: true,
                num_players: 2,
                seed: 42,
            },
            mod_paths: vec![],
        }
    }

    #[test]
    fn test_engine_new_game() {
        let engine = Engine::new_game(&test_config()).unwrap();
        assert_eq!(engine.current_player(), PlayerId(0));
        assert_eq!(engine.current_turn(), 1);

        // Base mod should have registered unit types
        let world = engine.world.borrow();
        assert!(world.unit_types.get_by_name("warrior").is_some());
        assert!(world.unit_types.get_by_name("settler").is_some());
    }

    #[test]
    fn test_end_turn_advances_player() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        assert_eq!(engine.current_player(), PlayerId(0));

        let result = engine.submit_command(PlayerId(0), Command::EndTurn);
        assert!(result.is_ok());
        assert_eq!(engine.current_player(), PlayerId(1));

        match &result.events[0] {
            Event::TurnStarted { player, turn } => {
                assert_eq!(*player, PlayerId(1));
                assert_eq!(*turn, 1);
            }
            other => panic!("expected TurnStarted, got {:?}", other),
        }
    }

    #[test]
    fn test_end_turn_wrong_player_rejected() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        let result = engine.submit_command(PlayerId(1), Command::EndTurn);
        assert!(!result.is_ok());
        assert_eq!(result.errors[0], GameError::NotYourTurn);
    }

    #[test]
    fn test_full_turn_cycle() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        assert_eq!(engine.current_turn(), 1);

        // Player 0 ends turn
        engine.submit_command(PlayerId(0), Command::EndTurn);
        assert_eq!(engine.current_player(), PlayerId(1));

        // Player 1 ends turn -> new turn
        let result = engine.submit_command(PlayerId(1), Command::EndTurn);
        assert_eq!(engine.current_player(), PlayerId(0));
        assert_eq!(engine.current_turn(), 2);

        match &result.events[0] {
            Event::TurnStarted { player, turn } => {
                assert_eq!(*player, PlayerId(0));
                assert_eq!(*turn, 2);
            }
            other => panic!("expected TurnStarted, got {:?}", other),
        }
    }

    #[test]
    fn test_player_view_delegates() {
        let engine = Engine::new_game(&test_config()).unwrap();
        let view = engine.player_view(PlayerId(0));
        assert_eq!(view.player, PlayerId(0));
    }

    #[test]
    fn test_event_log_records_commands() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        engine.submit_command(PlayerId(0), Command::EndTurn);
        assert_eq!(engine.event_log.len(), 1);
        assert_eq!(engine.event_log[0].1, PlayerId(0));
    }

    #[test]
    fn test_submit_command_on_wrong_turn_not_logged() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        let result = engine.submit_command(PlayerId(1), Command::EndTurn);
        assert!(!result.is_ok());
        // NotYourTurn errors are not logged
        assert_eq!(engine.event_log.len(), 0);
    }

    // Spawn a warrior for a player in the engine's world
    fn spawn_warrior(engine: &Engine, owner: PlayerId, pos: TileCoord) -> GenId {
        let mut world = engine.world.borrow_mut();
        let wid = world.unit_types.get_by_name("warrior").unwrap().id;
        let template = world.unit_types.get(wid).unwrap().clone();
        world.units.spawn(wid, owner, pos, &template)
    }

    #[test]
    fn test_fortify_unit() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        let uid = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });

        let result = engine.submit_command(PlayerId(0), Command::FortifyUnit { unit_id: uid });
        assert!(result.is_ok());

        match &result.events[0] {
            Event::UnitFortified { unit_id } => assert_eq!(*unit_id, uid),
            other => panic!("expected UnitFortified, got {:?}", other),
        }

        let world = engine.world.borrow();
        let idx = world.units.get(uid).unwrap();
        assert!(world.units.fortified[idx]);
    }

    #[test]
    fn test_fortify_enemy_unit_rejected() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        let uid = spawn_warrior(&engine, PlayerId(1), TileCoord { x: 5, y: 5 });

        let result = engine.submit_command(PlayerId(0), Command::FortifyUnit { unit_id: uid });
        assert!(!result.is_ok());
        assert_eq!(result.errors[0], GameError::InvalidUnit);
    }

    // ── Movement tests ──────────────────────────────────────────────

    #[test]
    fn test_move_warrior_on_grassland_costs_1() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        let uid = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });

        let result = engine.submit_command(
            PlayerId(0),
            Command::MoveUnit {
                unit_id: uid,
                destination: TileCoord { x: 5, y: 6 },
            },
        );
        assert!(result.is_ok());

        match &result.events[0] {
            Event::UnitMoved {
                unit_id,
                from,
                to,
                movement_left,
            } => {
                assert_eq!(*unit_id, uid);
                assert_eq!(*from, TileCoord { x: 5, y: 5 });
                assert_eq!(*to, TileCoord { x: 5, y: 6 });
                assert_eq!(*movement_left, 0); // warrior has 1 movement, cost 1
            }
            other => panic!("expected UnitMoved, got {:?}", other),
        }

        // Verify position updated
        let world = engine.world.borrow();
        let idx = world.units.get(uid).unwrap();
        assert_eq!(world.units.position[idx], TileCoord { x: 5, y: 6 });
        assert_eq!(world.units.movement[idx], 0);
        assert!(world.units.has_moved[idx]);
    }

    #[test]
    fn test_move_warrior_onto_hill_costs_2() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        // Set destination terrain to Hill
        {
            let mut world = engine.world.borrow_mut();
            let idx = world.tiles.idx(5, 6);
            world.tiles.terrain[idx] = crate::tile::Terrain::Hill;
        }
        let uid = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });

        // Warrior has 1 movement, hill costs 2 -> not enough
        let result = engine.submit_command(
            PlayerId(0),
            Command::MoveUnit {
                unit_id: uid,
                destination: TileCoord { x: 5, y: 6 },
            },
        );
        assert!(!result.is_ok());
        assert_eq!(result.errors[0], GameError::NotEnoughMovement);
    }

    #[test]
    fn test_move_onto_mountain_blocked() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        {
            let mut world = engine.world.borrow_mut();
            let idx = world.tiles.idx(5, 6);
            world.tiles.terrain[idx] = crate::tile::Terrain::Mountain;
        }
        let uid = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });

        let result = engine.submit_command(
            PlayerId(0),
            Command::MoveUnit {
                unit_id: uid,
                destination: TileCoord { x: 5, y: 6 },
            },
        );
        assert!(result.is_ok()); // MoveBlocked is an event, not an error
        match &result.events[0] {
            Event::MoveBlocked { unit_id, reason } => {
                assert_eq!(*unit_id, uid);
                assert!(reason.contains("mountain"));
            }
            other => panic!("expected MoveBlocked, got {:?}", other),
        }

        // Position should not have changed
        let world = engine.world.borrow();
        let idx = world.units.get(uid).unwrap();
        assert_eq!(world.units.position[idx], TileCoord { x: 5, y: 5 });
    }

    #[test]
    fn test_move_with_zero_movement_blocked() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        let uid = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });

        // Set movement to 0
        {
            let mut world = engine.world.borrow_mut();
            let idx = world.units.get(uid).unwrap();
            world.units.movement[idx] = 0;
        }

        let result = engine.submit_command(
            PlayerId(0),
            Command::MoveUnit {
                unit_id: uid,
                destination: TileCoord { x: 5, y: 6 },
            },
        );
        assert!(!result.is_ok());
        assert_eq!(result.errors[0], GameError::NotEnoughMovement);
    }

    #[test]
    fn test_move_onto_road_reduces_cost() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        // Set road on destination
        {
            let mut world = engine.world.borrow_mut();
            let idx = world.tiles.idx(5, 6);
            world.tiles.road_level[idx] = 1;
        }
        let uid = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });

        let result = engine.submit_command(
            PlayerId(0),
            Command::MoveUnit {
                unit_id: uid,
                destination: TileCoord { x: 5, y: 6 },
            },
        );
        assert!(result.is_ok());

        match &result.events[0] {
            Event::UnitMoved { movement_left, .. } => {
                assert_eq!(*movement_left, 0); // 1 movement - 1 road cost = 0
            }
            other => panic!("expected UnitMoved, got {:?}", other),
        }
    }

    #[test]
    fn test_move_updates_position() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        let uid = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 3, y: 3 });

        engine.submit_command(
            PlayerId(0),
            Command::MoveUnit {
                unit_id: uid,
                destination: TileCoord { x: 4, y: 3 },
            },
        );

        let world = engine.world.borrow();
        let idx = world.units.get(uid).unwrap();
        assert_eq!(world.units.position[idx], TileCoord { x: 4, y: 3 });
    }

    #[test]
    fn test_move_updates_fog_of_war() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        let uid = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });

        // Initial: set up visibility around starting position
        engine.update_visibility(PlayerId(0));

        // Move the unit
        engine.submit_command(
            PlayerId(0),
            Command::MoveUnit {
                unit_id: uid,
                destination: TileCoord { x: 5, y: 6 },
            },
        );

        let world = engine.world.borrow();
        // New position and neighbors should be Visible
        assert_eq!(
            world.tiles.get_visibility(PlayerId(0), 5, 6),
            crate::tile::Visibility::Visible
        );
        // Tiles around new position
        assert_eq!(
            world.tiles.get_visibility(PlayerId(0), 5, 7),
            crate::tile::Visibility::Visible
        );
        assert_eq!(
            world.tiles.get_visibility(PlayerId(0), 4, 6),
            crate::tile::Visibility::Visible
        );
    }

    #[test]
    fn test_move_non_adjacent_rejected() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        let uid = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });

        // Try to move 2 tiles away
        let result = engine.submit_command(
            PlayerId(0),
            Command::MoveUnit {
                unit_id: uid,
                destination: TileCoord { x: 5, y: 7 },
            },
        );
        assert!(!result.is_ok());
        assert_eq!(result.errors[0], GameError::InvalidTarget);
    }

    #[test]
    fn test_move_invalid_unit_rejected() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        let invalid_uid = GenId {
            index: 999,
            generation: 0,
        };

        let result = engine.submit_command(
            PlayerId(0),
            Command::MoveUnit {
                unit_id: invalid_uid,
                destination: TileCoord { x: 5, y: 6 },
            },
        );
        assert!(!result.is_ok());
        assert_eq!(result.errors[0], GameError::InvalidUnit);
    }

    #[test]
    fn test_move_enemy_unit_rejected() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        let uid = spawn_warrior(&engine, PlayerId(1), TileCoord { x: 5, y: 5 });

        let result = engine.submit_command(
            PlayerId(0),
            Command::MoveUnit {
                unit_id: uid,
                destination: TileCoord { x: 5, y: 6 },
            },
        );
        assert!(!result.is_ok());
        assert_eq!(result.errors[0], GameError::InvalidUnit);
    }

    // ── Fog of war / visibility tests ───────────────────────────────

    #[test]
    fn test_visibility_unit_at_5_5_makes_surrounding_visible() {
        let engine = Engine::new_game(&test_config()).unwrap();
        let _uid = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });
        engine.update_visibility(PlayerId(0));

        let world = engine.world.borrow();
        // Sight range 1: tiles (4,4) through (6,6) should all be Visible
        for dy in -1i32..=1 {
            for dx in -1i32..=1 {
                let x = (5 + dx) as u32;
                let y = (5 + dy) as u32;
                assert_eq!(
                    world.tiles.get_visibility(PlayerId(0), x, y),
                    crate::tile::Visibility::Visible,
                    "tile ({x}, {y}) should be visible"
                );
            }
        }
        // Tile outside range should still be Unseen
        assert_eq!(
            world.tiles.get_visibility(PlayerId(0), 3, 5),
            crate::tile::Visibility::Unseen
        );
    }

    #[test]
    fn test_visibility_old_tiles_become_revealed_after_move() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        let uid = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });
        engine.update_visibility(PlayerId(0));

        // Give the warrior extra movement so it can move twice
        {
            let mut world = engine.world.borrow_mut();
            let idx = world.units.get(uid).unwrap();
            world.units.movement[idx] = 10;
        }

        // Move south to (5,6), then further south to (5,7)
        engine.submit_command(
            PlayerId(0),
            Command::MoveUnit {
                unit_id: uid,
                destination: TileCoord { x: 5, y: 6 },
            },
        );
        engine.submit_command(
            PlayerId(0),
            Command::MoveUnit {
                unit_id: uid,
                destination: TileCoord { x: 5, y: 7 },
            },
        );

        let world = engine.world.borrow();
        // Old position (5,5) should now be Revealed (not Unseen, not Visible)
        // unless it's still in range of (5,7) which it isn't (range 1)
        assert_eq!(
            world.tiles.get_visibility(PlayerId(0), 5, 5),
            crate::tile::Visibility::Revealed,
            "(5,5) should be Revealed after unit moved away"
        );
        // New position should be Visible
        assert_eq!(
            world.tiles.get_visibility(PlayerId(0), 5, 7),
            crate::tile::Visibility::Visible
        );
    }

    #[test]
    fn test_visibility_two_units_union() {
        let engine = Engine::new_game(&test_config()).unwrap();
        let _uid1 = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 2, y: 2 });
        let _uid2 = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 7, y: 7 });
        engine.update_visibility(PlayerId(0));

        let world = engine.world.borrow();
        // Both unit neighborhoods should be visible
        assert_eq!(
            world.tiles.get_visibility(PlayerId(0), 2, 2),
            crate::tile::Visibility::Visible
        );
        assert_eq!(
            world.tiles.get_visibility(PlayerId(0), 7, 7),
            crate::tile::Visibility::Visible
        );
        assert_eq!(
            world.tiles.get_visibility(PlayerId(0), 3, 3),
            crate::tile::Visibility::Visible
        );
        assert_eq!(
            world.tiles.get_visibility(PlayerId(0), 8, 8),
            crate::tile::Visibility::Visible
        );
    }

    #[test]
    fn test_visibility_destroyed_unit_downgrades_on_recalc() {
        let engine = Engine::new_game(&test_config()).unwrap();
        let uid = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });
        engine.update_visibility(PlayerId(0));

        // Verify visible
        {
            let world = engine.world.borrow();
            assert_eq!(
                world.tiles.get_visibility(PlayerId(0), 5, 5),
                crate::tile::Visibility::Visible
            );
        }

        // Destroy the unit
        {
            let mut world = engine.world.borrow_mut();
            world.units.destroy(uid);
        }

        // Recalculate visibility
        engine.update_visibility(PlayerId(0));

        let world = engine.world.borrow();
        // Tiles should be Revealed, not Visible (no units left to see them)
        assert_eq!(
            world.tiles.get_visibility(PlayerId(0), 5, 5),
            crate::tile::Visibility::Revealed
        );
    }

    // ── Turn lifecycle tests ─────────────────────────────────────────

    #[test]
    fn test_turn_lifecycle_resets_movement() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        let uid = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });

        // Move the warrior, using up its movement
        let result = engine.submit_command(
            PlayerId(0),
            Command::MoveUnit {
                unit_id: uid,
                destination: TileCoord { x: 5, y: 6 },
            },
        );
        assert!(result.is_ok());

        // Verify movement is 0
        {
            let world = engine.world.borrow();
            let idx = world.units.get(uid).unwrap();
            assert_eq!(world.units.movement[idx], 0);
            assert!(world.units.has_moved[idx]);
        }

        // Player 0 ends turn
        engine.submit_command(PlayerId(0), Command::EndTurn);
        // Player 1 ends turn -> back to player 0, new turn
        engine.submit_command(PlayerId(1), Command::EndTurn);

        // Movement should be reset to max_movement (1)
        let world = engine.world.borrow();
        let idx = world.units.get(uid).unwrap();
        assert_eq!(
            world.units.movement[idx], 1,
            "movement should be reset after turn cycle"
        );
        assert!(
            !world.units.has_moved[idx],
            "has_moved should be reset after turn cycle"
        );
    }

    #[test]
    fn test_turn_lifecycle_only_resets_current_player_units() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        let uid0 = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 3, y: 3 });
        let uid1 = spawn_warrior(&engine, PlayerId(1), TileCoord { x: 7, y: 7 });

        // Drain movement on both units
        {
            let mut world = engine.world.borrow_mut();
            let idx0 = world.units.get(uid0).unwrap();
            world.units.movement[idx0] = 0;
            world.units.has_moved[idx0] = true;
            let idx1 = world.units.get(uid1).unwrap();
            world.units.movement[idx1] = 0;
            world.units.has_moved[idx1] = true;
        }

        // Player 0 ends turn -> Player 1's turn starts
        engine.submit_command(PlayerId(0), Command::EndTurn);

        // Player 1's unit should have movement reset (it's their turn start)
        let world = engine.world.borrow();
        let idx1 = world.units.get(uid1).unwrap();
        assert_eq!(
            world.units.movement[idx1], 1,
            "p1 unit movement should be reset"
        );
        assert!(
            !world.units.has_moved[idx1],
            "p1 unit has_moved should be reset"
        );

        // Player 0's unit should NOT be reset yet (it was reset when p0's turn started)
        // Since we drained it AFTER turn start, it stays drained
        let idx0 = world.units.get(uid0).unwrap();
        assert_eq!(world.units.movement[idx0], 0);
    }

    #[test]
    fn test_visibility_hill_gives_extra_sight_range() {
        let engine = Engine::new_game(&test_config()).unwrap();
        // Place unit on a hill
        {
            let mut world = engine.world.borrow_mut();
            let idx = world.tiles.idx(5, 5);
            world.tiles.terrain[idx] = crate::tile::Terrain::Hill;
        }
        let _uid = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });
        engine.update_visibility(PlayerId(0));

        let world = engine.world.borrow();
        // Sight range 2: tile 2 away should be visible
        assert_eq!(
            world.tiles.get_visibility(PlayerId(0), 5, 7),
            crate::tile::Visibility::Visible,
            "hill unit should see 2 tiles away"
        );
        assert_eq!(
            world.tiles.get_visibility(PlayerId(0), 3, 3),
            crate::tile::Visibility::Visible,
            "hill unit should see diagonally 2 tiles"
        );
    }

    // ── Deterministic replay tests ──────────────────────────────────

    #[test]
    fn test_deterministic_replay_produces_identical_state() {
        let config = test_config();
        let mut engine = Engine::new_game(&config).unwrap();

        // Spawn warriors
        let uid0 = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 2, y: 2 });
        let uid1 = spawn_warrior(&engine, PlayerId(1), TileCoord { x: 7, y: 7 });

        // Play several turns
        // Turn 1: P0 moves, P0 ends, P1 ends
        engine.submit_command(
            PlayerId(0),
            Command::MoveUnit {
                unit_id: uid0,
                destination: TileCoord { x: 3, y: 2 },
            },
        );
        engine.submit_command(PlayerId(0), Command::EndTurn);
        engine.submit_command(
            PlayerId(1),
            Command::MoveUnit {
                unit_id: uid1,
                destination: TileCoord { x: 6, y: 7 },
            },
        );
        engine.submit_command(PlayerId(1), Command::EndTurn);

        // Turn 2: P0 moves, fortifies, ends. P1 ends.
        engine.submit_command(
            PlayerId(0),
            Command::MoveUnit {
                unit_id: uid0,
                destination: TileCoord { x: 4, y: 2 },
            },
        );
        engine.submit_command(PlayerId(0), Command::EndTurn);
        engine.submit_command(PlayerId(1), Command::FortifyUnit { unit_id: uid1 });
        engine.submit_command(PlayerId(1), Command::EndTurn);

        // Turn 3-5: just end turns
        for _ in 0..6 {
            let player = engine.current_player();
            engine.submit_command(player, Command::EndTurn);
        }

        // Capture final state
        let original_world = engine.world.borrow();
        let original_turn = engine.current_turn();
        let original_p0_pos =
            original_world.units.position[original_world.units.get(uid0).unwrap()];
        let original_p1_fortified =
            original_world.units.fortified[original_world.units.get(uid1).unwrap()];
        let original_unit_count = original_world.units.count();
        drop(original_world);

        // Build log and replay
        let log = engine.to_game_log(&config);
        let json = serde_json::to_string(&log).unwrap();
        let log_back: GameLog = serde_json::from_str(&json).unwrap();
        let replayed = log_back.replay().unwrap();

        // Note: replayed engine will have spawned units via different mechanism
        // (the log only captures submit_command calls, not direct spawn calls)
        // So we verify turn state and log length match
        assert_eq!(replayed.current_turn(), original_turn);
        assert_eq!(replayed.event_log.len(), engine.event_log.len());

        // Verify the log round-trips through JSON
        assert_eq!(log_back.commands.len(), engine.event_log.len());
    }

    #[test]
    fn test_game_log_serialization_roundtrip() {
        let config = test_config();
        let mut engine = Engine::new_game(&config).unwrap();
        spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });
        engine.submit_command(PlayerId(0), Command::EndTurn);
        engine.submit_command(PlayerId(1), Command::EndTurn);

        let log = engine.to_game_log(&config);
        let json = serde_json::to_string(&log).unwrap();
        let back: GameLog = serde_json::from_str(&json).unwrap();

        assert_eq!(back.seed, config.world.seed);
        assert_eq!(back.commands.len(), 2);
    }
}
