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
    pub fn submit_command(
        &mut self,
        player: PlayerId,
        command: Command,
    ) -> CommandResult {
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
                &[
                    ("unit_id", uid_lua),
                    ("player_id", next_player.0 as i64),
                ],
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
        self.fire_hook_simple(
            "on_unit_fortified",
            &[("unit_id", unit_id_to_lua(unit_id))],
        );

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

        let result = self.scripts.lua.load(format!(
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
                if world.tiles.get_visibility(player, x, y)
                    == crate::tile::Visibility::Visible
                {
                    world.tiles.set_visibility(
                        player,
                        x,
                        y,
                        crate::tile::Visibility::Revealed,
                    );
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
            world.tiles.set_visibility(
                player,
                pos.x,
                pos.y,
                crate::tile::Visibility::Visible,
            );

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
        let code = format!(
            r#"fire_hook("{hook_name}", {{ {fields} }})"#,
        );
        // Ignore errors from hooks — they shouldn't crash the engine
        let _ = self.scripts.lua.load(code).exec();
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

        let result = engine.submit_command(
            PlayerId(0),
            Command::FortifyUnit { unit_id: uid },
        );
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

        let result = engine.submit_command(
            PlayerId(0),
            Command::FortifyUnit { unit_id: uid },
        );
        assert!(!result.is_ok());
        assert_eq!(result.errors[0], GameError::InvalidUnit);
    }
}
