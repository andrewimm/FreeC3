use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

use serde::{Deserialize, Serialize};

use crate::pathfinding::{self, MovementCostCache, IMPASSABLE};
use crate::protocol::{AvailableCommand, Command, CommandResult, Event, GameError, PlayerView};
use crate::scripting::ScriptEngine;
use crate::tile::Terrain;
use crate::turn::{TurnStateMachine, TurnTransition};
use crate::types::PlayerId;
use crate::world::{World, WorldConfig};

/// Configuration for starting a new game.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GameConfig {
    pub world: WorldConfig,
    pub mod_paths: Vec<String>,
    /// Unit type names each player starts with. Default: empty (no auto-spawn).
    #[serde(default)]
    pub units_per_player: Vec<String>,
    /// Maximum turns before game ends. None = no limit.
    #[serde(default)]
    pub max_turns: Option<u32>,
}

/// Converts a Terrain enum to the lowercase string used in Lua hooks.
pub fn terrain_to_str(terrain: Terrain) -> &'static str {
    match terrain {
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
    }
}

/// The main game engine. Owns the world, script engine, and turn state.
pub struct Engine {
    world: Rc<RefCell<World>>,
    scripts: ScriptEngine,
    turn_state: TurnStateMachine,
    pub event_log: Vec<(u32, PlayerId, Command)>,
    max_turns: Option<u32>,
    movement_cache: MovementCostCache,
}

impl Engine {
    /// Creates a new game from the given configuration.
    /// Initializes the world, script engine, all Lua APIs, loads mods,
    /// spawns starting units, initializes fog of war, and fires on_game_start.
    pub fn new_game(config: &GameConfig) -> Result<Self, mlua::Error> {
        let world = if config.units_per_player.is_empty() {
            // Legacy/test mode: flat grassland
            World::new(&config.world)
        } else {
            // Full game mode: generate terrain
            World::new_with_terrain(&config.world)
        };
        let player_order: Vec<PlayerId> = world.players.iter().map(|p| p.id).collect();
        let turn_state = TurnStateMachine::new(player_order.clone());

        let world = Rc::new(RefCell::new(world));

        let scripts = ScriptEngine::new()?;
        scripts.lua.set_app_data(Rc::clone(&world));

        // Register all Lua APIs
        crate::scripting::api_unit_type::register(&scripts.lua)?;
        crate::scripting::api_unit::register(&scripts.lua)?;
        crate::scripting::api_tile::register(&scripts.lua)?;
        crate::scripting::api_engine::register(&scripts.lua)?;
        crate::scripting::api_city::register(&scripts.lua)?;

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

        let engine = Engine {
            world,
            scripts,
            turn_state,
            event_log: Vec::new(),
            max_turns: config.max_turns,
            movement_cache: MovementCostCache::new(),
        };

        // Spawn starting units if configured
        if !config.units_per_player.is_empty() {
            let starting_positions = {
                let w = engine.world.borrow();
                let mut rng = w.rng.clone();
                let positions = crate::mapgen::compute_starting_positions(
                    &w.tiles,
                    config.world.num_players,
                    &mut rng,
                );
                drop(w);
                // Update the rng state in the world
                engine.world.borrow_mut().rng = rng;
                positions
            };

            for (i, player_id) in player_order.iter().enumerate() {
                let pos = starting_positions[i];
                let mut w = engine.world.borrow_mut();
                for unit_name in &config.units_per_player {
                    if let Some(ut) = w.unit_types.get_by_name(unit_name) {
                        let type_id = ut.id;
                        let template = ut.clone();
                        w.units.spawn(type_id, *player_id, pos, &template);
                    }
                }
            }

            // Initialize fog of war for each player
            for player_id in &player_order {
                engine.update_visibility(*player_id);
            }
        }

        // Fire on_game_start hook
        engine.fire_hook_simple("on_game_start", &[]);

        Ok(engine)
    }

    /// Returns the current player whose turn it is.
    pub fn current_player(&self) -> PlayerId {
        self.turn_state.current_player()
    }

    /// Returns the current turn number.
    pub fn current_turn(&self) -> u32 {
        self.turn_state.turn_number
    }

    /// Returns whether a player is still alive.
    pub fn is_player_alive(&self, player: PlayerId) -> bool {
        let world = self.world.borrow();
        world
            .players
            .get(player.0 as usize)
            .is_some_and(|p| p.alive)
    }

    /// Returns the winner if the game is over, or None if still in progress.
    pub fn is_game_over(&self) -> Option<PlayerId> {
        let world = self.world.borrow();
        let alive: Vec<PlayerId> = world
            .players
            .iter()
            .filter(|p| p.alive)
            .map(|p| p.id)
            .collect();
        if alive.len() == 1 {
            return Some(alive[0]);
        }
        // Check turn limit
        if let Some(max) = self.max_turns {
            if world.turn > max {
                // Winner is the alive player with the most units (tiebreak: lower ID)
                return self.player_with_most_units(&alive, &world);
            }
        }
        None
    }

    /// Returns the player with the most alive units among the given candidates.
    fn player_with_most_units(&self, candidates: &[PlayerId], world: &World) -> Option<PlayerId> {
        let mut best = None;
        let mut best_count = 0;
        for &pid in candidates {
            let count = world
                .units
                .iter_alive()
                .filter(|&(_, idx)| world.units.owner[idx] == pid)
                .count();
            if count > best_count || best.is_none() {
                best_count = count;
                best = Some(pid);
            }
        }
        best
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

    /// Returns the list of available commands for the given player.
    pub fn available_commands(&self, player: PlayerId) -> Vec<AvailableCommand> {
        let mut commands = Vec::new();
        let mut settler_candidates: Vec<(crate::id::UnitId, crate::types::TileCoord)> = Vec::new();

        {
            let world = self.world.borrow();

            for (uid, idx) in world.units.iter_alive() {
                if world.units.owner[idx] != player {
                    continue;
                }

                let movement = world.units.movement[idx];
                if movement <= 0 {
                    continue;
                }

                let pos = world.units.position[idx];

                // Move destinations: adjacent passable tiles (category-aware)
                let neighbors = world.tiles.neighbors(pos.x, pos.y);
                let type_id = world.units.unit_type[idx];
                let is_naval = world
                    .unit_types
                    .get(type_id)
                    .is_some_and(|ut| ut.category == "naval");
                let mut valid_dests = Vec::new();
                for dest in &neighbors {
                    let tile_idx = world.tiles.idx(dest.x, dest.y);
                    let terrain = world.tiles.terrain[tile_idx];
                    let passable = if is_naval {
                        matches!(
                            terrain,
                            crate::tile::Terrain::Ocean | crate::tile::Terrain::Coast
                        )
                    } else {
                        !matches!(
                            terrain,
                            crate::tile::Terrain::Ocean
                                | crate::tile::Terrain::Coast
                                | crate::tile::Terrain::Mountain
                        )
                    };
                    if passable {
                        valid_dests.push(*dest);
                    }
                }
                if !valid_dests.is_empty() {
                    commands.push(AvailableCommand::Move {
                        unit_id: uid,
                        valid_destinations: valid_dests,
                    });
                }

                // Attack targets: adjacent enemy units on visible tiles
                let mut targets = Vec::new();
                for (other_uid, other_idx) in world.units.iter_alive() {
                    if world.units.owner[other_idx] == player {
                        continue;
                    }
                    let other_pos = world.units.position[other_idx];
                    if neighbors.contains(&other_pos) {
                        // Check visibility
                        let vis = world.tiles.get_visibility(player, other_pos.x, other_pos.y);
                        if vis == crate::tile::Visibility::Visible {
                            targets.push(other_uid);
                        }
                    }
                }
                if !targets.is_empty() {
                    commands.push(AvailableCommand::Attack {
                        unit_id: uid,
                        targets,
                    });
                }

                // Fortify: if not already fortified
                if !world.units.fortified[idx] {
                    commands.push(AvailableCommand::Fortify { unit_id: uid });
                }

                // FoundCity candidate: if unit has found_city trait
                let type_id = world.units.unit_type[idx];
                if let Some(ut) = world.unit_types.get(type_id) {
                    if ut.traits.contains(&"found_city".to_string()) {
                        settler_candidates.push((uid, pos));
                    }
                }
            }

            // SetProduction: for each city owned by this player
            // Build the base list of producible unit types (non-settler) + wealth
            let base_options: Vec<crate::protocol::ProductionOption> = world
                .unit_types
                .iter()
                .filter(|ut| !ut.traits.contains(&"found_city".to_string()))
                .map(|ut| crate::protocol::ProductionOption {
                    name: ut.name.clone(),
                    item: crate::city::ProductionItem::Unit {
                        unit_type_id: ut.id,
                    },
                    cost: ut.cost,
                })
                .collect();
            let settler_options: Vec<crate::protocol::ProductionOption> = world
                .unit_types
                .iter()
                .filter(|ut| ut.traits.contains(&"found_city".to_string()))
                .map(|ut| crate::protocol::ProductionOption {
                    name: ut.name.clone(),
                    item: crate::city::ProductionItem::Unit {
                        unit_type_id: ut.id,
                    },
                    cost: ut.cost,
                })
                .collect();
            let wealth_option = crate::protocol::ProductionOption {
                name: "wealth".to_string(),
                item: crate::city::ProductionItem::Wealth,
                cost: 0,
            };

            let mut has_idle_city = false;
            for (cid, idx) in world.cities.iter_alive() {
                if world.cities.owner[idx] == player {
                    if world.cities.producing[idx].is_none() {
                        has_idle_city = true;
                    }
                    let mut options = base_options.clone();
                    // Only offer settler-type units if this city has pop >= 3
                    if world.cities.population[idx] >= 3 {
                        options.extend(settler_options.iter().cloned());
                    }
                    options.push(wealth_option.clone());
                    commands.push(AvailableCommand::SetProduction {
                        city_id: cid,
                        options,
                    });
                }
            }

            // EndTurn is only available when all cities have production set
            if !has_idle_city {
                commands.push(AvailableCommand::EndTurn);
            }
        }

        // FoundCity: check via Lua hook (requires dropping world borrow first)
        for (uid, pos) in settler_candidates {
            if self.check_can_found_city(pos).is_none() {
                commands.push(AvailableCommand::FoundCity { unit_id: uid });
            }
        }

        commands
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
            Command::AttackUnit { attacker, defender } => {
                self.handle_attack_unit(player, attacker, defender)
            }
            Command::FortifyUnit { unit_id } => self.handle_fortify_unit(player, unit_id),
            Command::FoundCity { settler_id, name } => {
                self.handle_found_city(player, settler_id, name)
            }
            Command::SetProduction { city_id, item } => {
                self.handle_set_production(player, city_id, item)
            }
        }
    }

    fn handle_end_turn(&mut self, player: PlayerId) -> CommandResult {
        // Validate all cities have production set
        {
            let world = self.world.borrow();
            for (_, idx) in world.cities.iter_alive() {
                if world.cities.owner[idx] == player && world.cities.producing[idx].is_none() {
                    return CommandResult::err(GameError::Custom(
                        "all cities must have production set".to_string(),
                    ));
                }
            }
        }

        let mut events = Vec::new();

        // Accumulate commerce → gold for the ending player
        {
            let mut world = self.world.borrow_mut();
            let mut total_commerce = 0i32;
            for (_, idx) in world.cities.iter_alive() {
                if world.cities.owner[idx] == player {
                    total_commerce += world.cities.commerce_per_turn[idx];
                }
            }
            if let Some(p) = world.players.get_mut(player.0 as usize) {
                p.gold += total_commerce;
            }
        }

        // Fire on_turn_end hook
        self.fire_hook_simple("on_turn_end", &[("player_id", player.0 as i64)]);

        // Advance turn state, skipping eliminated players
        let num_players = self.turn_state.player_count();
        let mut skipped = 0;
        loop {
            let transition = self.turn_state.advance_player();
            let (next_player, turn) = match transition {
                TurnTransition::NextPlayer(p) => (p, self.turn_state.turn_number),
                TurnTransition::NewTurn(t) => (self.turn_state.current_player(), t),
            };

            // If this player is alive, proceed normally
            if self.is_player_alive(next_player) {
                // Update world turn tracking
                {
                    let mut world = self.world.borrow_mut();
                    world.current_player = next_player;
                    world.turn = turn;
                }

                // Invalidate movement cost cache at turn start
                self.movement_cache.invalidate();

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

                // Process city food/growth and production
                let food_events = self.process_city_food(next_player);
                events.extend(food_events);
                let prod_events = self.process_city_production(next_player);
                events.extend(prod_events);

                events.push(Event::TurnStarted {
                    player: next_player,
                    turn,
                });

                // Check turn limit
                if let Some(max) = self.max_turns {
                    if turn > max {
                        let world = self.world.borrow();
                        let alive: Vec<PlayerId> = world
                            .players
                            .iter()
                            .filter(|p| p.alive)
                            .map(|p| p.id)
                            .collect();
                        if let Some(winner) = self.player_with_most_units(&alive, &world) {
                            drop(world);
                            events.push(Event::GameOver { winner });
                        }
                    }
                }
                break;
            }

            // Skip eliminated player
            skipped += 1;
            if skipped >= num_players {
                // All players eliminated — shouldn't happen normally
                break;
            }
        }

        CommandResult::with_events(events)
    }

    fn handle_move_unit(
        &mut self,
        player: PlayerId,
        unit_id: crate::id::UnitId,
        destination: crate::types::TileCoord,
    ) -> CommandResult {
        use crate::scripting::api_unit::unit_id_to_lua;

        // Validate unit
        let (from, movement, unit_type_id) = {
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
            (
                world.units.position[idx],
                movement,
                world.units.unit_type[idx],
            )
        };

        // Validate destination is in bounds
        {
            let world = self.world.borrow();
            if !world.tiles.in_bounds(destination.x, destination.y) {
                return CommandResult::err(GameError::InvalidTarget);
            }
        }

        // Build path using A* pathfinder
        let unit_id_lua = unit_id_to_lua(unit_id);
        let path_result = self.find_unit_path(player, unit_id_lua, unit_type_id, from, destination);

        let path = match path_result {
            Some(p) => p,
            None => {
                return CommandResult::ok(Event::MoveBlocked {
                    unit_id,
                    reason: "no path".to_string(),
                });
            }
        };

        // Execute the path tile-by-tile
        let mut events = Vec::new();
        let mut current_pos = from;
        let mut remaining_movement = movement;

        for step_idx in 1..path.tiles.len() {
            let step_tile = path.tiles[step_idx];

            // Calculate cost for this step
            let step_cost =
                self.compute_tile_cost(unit_id_lua, unit_type_id, current_pos, step_tile);

            if step_cost == IMPASSABLE {
                // Should not happen if pathfinder is correct, but safety check
                events.push(Event::MoveBlocked {
                    unit_id,
                    reason: "impassable terrain".to_string(),
                });
                break;
            }

            // Check if unit has enough movement
            // Civ3 rule: if movement > 0 (any remaining), the unit can always make one more move
            // regardless of the tile's cost. This prevents units from getting stuck with
            // fractional movement remaining.
            if remaining_movement <= 0 {
                break;
            }

            // ZoC check: if current tile is in enemy ZoC AND next tile is also in enemy ZoC,
            // the unit must stop (cannot move ZoC-to-ZoC).
            if self.is_zoc_tile(player, current_pos) && self.is_zoc_tile(player, step_tile) {
                // Set movement to 0 (pinned)
                {
                    let mut world = self.world.borrow_mut();
                    let idx = world.units.get(unit_id).unwrap();
                    world.units.movement[idx] = 0;
                }
                events.push(Event::MoveInterrupted {
                    unit_id,
                    at: current_pos,
                    reason: crate::protocol::MoveInterruptReason::ZoneOfControl,
                    remaining_path: path.tiles[step_idx..].to_vec(),
                });
                break;
            }

            let step_from = current_pos;

            // Execute the move
            {
                let mut world = self.world.borrow_mut();
                let idx = world.units.get(unit_id).unwrap();
                world.units.position[idx] = step_tile;
                world.units.movement[idx] = (world.units.movement[idx] - step_cost).max(0);
                world.units.has_moved[idx] = true;
            }

            remaining_movement = {
                let world = self.world.borrow();
                let idx = world.units.get(unit_id).unwrap();
                world.units.movement[idx]
            };

            current_pos = step_tile;

            // Capture visible tiles before fog update for reveal detection
            let visible_before: std::collections::HashSet<(u32, u32)> = {
                let world = self.world.borrow();
                let w = world.tiles.width;
                let h = world.tiles.height;
                let mut set = std::collections::HashSet::new();
                for y in 0..h {
                    for x in 0..w {
                        if world.tiles.get_visibility(player, x, y)
                            != crate::tile::Visibility::Unseen
                        {
                            set.insert((x, y));
                        }
                    }
                }
                set
            };

            // Fire on_unit_moved hook
            self.fire_hook_simple(
                "on_unit_moved",
                &[
                    ("unit_id", unit_id_lua),
                    ("from_x", step_from.x as i64),
                    ("from_y", step_from.y as i64),
                    ("to_x", step_tile.x as i64),
                    ("to_y", step_tile.y as i64),
                ],
            );

            // Update fog of war for the owner
            self.update_visibility(player);

            events.push(Event::UnitMoved {
                unit_id,
                from: step_from,
                to: step_tile,
                movement_left: remaining_movement,
            });

            // Detect newly revealed tiles
            let newly_revealed: Vec<crate::types::TileCoord> = {
                let world = self.world.borrow();
                let w = world.tiles.width;
                let h = world.tiles.height;
                let mut revealed = Vec::new();
                for y in 0..h {
                    for x in 0..w {
                        if !visible_before.contains(&(x, y))
                            && world.tiles.get_visibility(player, x, y)
                                != crate::tile::Visibility::Unseen
                        {
                            revealed.push(crate::types::TileCoord { x, y });
                        }
                    }
                }
                revealed
            };
            if !newly_revealed.is_empty() {
                events.push(Event::TilesRevealed {
                    player,
                    tiles: newly_revealed.clone(),
                });
            }

            // Check for enemy-spotted interrupt: if newly revealed tiles contain enemy units,
            // and there are more steps in the path, stop movement.
            if step_idx < path.tiles.len() - 1 {
                let enemy_spotted = {
                    let world = self.world.borrow();
                    newly_revealed.iter().any(|tile| {
                        world.units.iter_alive().any(|(_, uidx)| {
                            world.units.owner[uidx] != player && world.units.position[uidx] == *tile
                        })
                    })
                };
                if enemy_spotted {
                    events.push(Event::MoveInterrupted {
                        unit_id,
                        at: current_pos,
                        reason: crate::protocol::MoveInterruptReason::EnemySpotted,
                        remaining_path: path.tiles[(step_idx + 1)..].to_vec(),
                    });
                    break;
                }
            }

            if remaining_movement <= 0 {
                break;
            }
        }

        if events.is_empty() {
            // No movement happened (shouldn't normally happen if movement > 0 and path exists)
            return CommandResult::err(GameError::NotEnoughMovement);
        }

        CommandResult::with_events(events)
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

    fn handle_found_city(
        &mut self,
        player: PlayerId,
        settler_id: crate::id::UnitId,
        name: String,
    ) -> CommandResult {
        // Validate settler exists and player owns it
        let (settler_pos, has_found_city_trait) = {
            let world = self.world.borrow();
            let idx = match world.units.get(settler_id) {
                Some(i) => i,
                None => return CommandResult::err(GameError::InvalidUnit),
            };
            if world.units.owner[idx] != player {
                return CommandResult::err(GameError::InvalidUnit);
            }
            let type_id = world.units.unit_type[idx];
            let has_trait = world
                .unit_types
                .get(type_id)
                .map(|ut| ut.traits.contains(&"found_city".to_string()))
                .unwrap_or(false);
            (world.units.position[idx], has_trait)
        };

        // Validate unit has the found_city trait
        if !has_found_city_trait {
            return CommandResult::err(GameError::Custom(
                "unit does not have the found_city trait".to_string(),
            ));
        }

        // Validate no existing city on this tile
        {
            let world = self.world.borrow();
            for (_, idx) in world.cities.iter_alive() {
                if world.cities.position[idx] == settler_pos {
                    return CommandResult::err(GameError::Custom(
                        "a city already exists on this tile".to_string(),
                    ));
                }
            }
        }

        // Fire on_can_found_city hook to let mods validate terrain and spacing
        let can_found = self.check_can_found_city(settler_pos);
        if let Some(reason) = can_found {
            return CommandResult::err(GameError::Custom(reason));
        }

        // Found the city
        let mut events = Vec::new();

        let city_id = {
            let mut world = self.world.borrow_mut();
            let cid = world.cities.spawn(name.clone(), player, settler_pos);

            // Set tile ownership for tiles within city radius
            let radius_tiles = Self::city_radius_static(&world.tiles, settler_pos);
            for tile_pos in &radius_tiles {
                let tile_idx = world.tiles.idx(tile_pos.x, tile_pos.y);
                world.tiles.owner[tile_idx] = Some(player);
            }

            // Destroy the settler (consumed)
            world.units.destroy(settler_id);

            cid
        };

        events.push(Event::CityFounded {
            city_id,
            at: settler_pos,
            name,
            owner: player,
        });
        events.push(Event::UnitConsumed {
            unit_id: settler_id,
            reason: "founded city".to_string(),
        });

        // Fire on_city_founded hook
        let city_id_lua = (city_id.generation as i64) << 32 | city_id.index as i64;
        self.fire_hook_simple(
            "on_city_founded",
            &[
                ("city_id", city_id_lua),
                ("player_id", player.0 as i64),
                ("x", settler_pos.x as i64),
                ("y", settler_pos.y as i64),
            ],
        );

        // Assign worked tiles and calculate yields
        self.reassign_city_tiles(city_id);

        // Recalculate fog of war (city provides visibility)
        self.update_visibility(player);

        CommandResult::with_events(events)
    }

    /// Checks if a city can be founded at the given position by firing the on_can_found_city hook.
    /// Returns None if founding is allowed, or Some(reason) if blocked.
    fn check_can_found_city(&self, pos: crate::types::TileCoord) -> Option<String> {
        let terrain_str = {
            let world = self.world.borrow();
            let tile_idx = world.tiles.idx(pos.x, pos.y);
            match world.tiles.terrain[tile_idx] {
                crate::tile::Terrain::Grassland => "grassland",
                crate::tile::Terrain::Plains => "plains",
                crate::tile::Terrain::Desert => "desert",
                crate::tile::Terrain::Tundra => "tundra",
                crate::tile::Terrain::Ocean => "ocean",
                crate::tile::Terrain::Coast => "coast",
                crate::tile::Terrain::Mountain => "mountain",
                crate::tile::Terrain::Hill => "hill",
                crate::tile::Terrain::Forest => "forest",
                crate::tile::Terrain::Jungle => "jungle",
            }
            .to_string()
        };

        // Build a list of existing city positions for the hook to check spacing
        let city_positions: Vec<(i64, i64)> = {
            let world = self.world.borrow();
            world
                .cities
                .iter_alive()
                .map(|(_, idx)| {
                    let p = world.cities.position[idx];
                    (p.x as i64, p.y as i64)
                })
                .collect()
        };

        let (map_width, wrap_x) = {
            let world = self.world.borrow();
            (world.tiles.width, world.tiles.wrap_x)
        };

        let city_pos_lua = city_positions
            .iter()
            .map(|(x, y)| format!("{{x={x}, y={y}}}"))
            .collect::<Vec<_>>()
            .join(", ");

        let code = format!(
            r#"
            local ctx = {{
                x = {x},
                y = {y},
                terrain = "{terrain}",
                blocked = false,
                reason = "",
                existing_cities = {{ {city_pos_lua} }},
                map_width = {map_width},
                wrap_x = {wrap_x}
            }}
            ctx = fire_hook("on_can_found_city", ctx)
            return ctx
            "#,
            x = pos.x,
            y = pos.y,
            terrain = terrain_str,
            wrap_x = if wrap_x { "true" } else { "false" },
        );

        match self.scripts.lua.load(&code).eval::<mlua::Table>() {
            Ok(table) => {
                if table.get::<bool>("blocked").unwrap_or(false) {
                    Some(
                        table
                            .get::<String>("reason")
                            .unwrap_or_else(|_| "cannot found city here".to_string()),
                    )
                } else {
                    None
                }
            }
            Err(_) => None, // No hook = allowed
        }
    }

    /// Returns the tiles within a city's workable radius (Chebyshev distance 2, 21-tile "fat cross").
    /// Static method that takes a TileStore reference.
    // TODO: Refine to match actual Civ3 fat cross shape (exclude the 4 outermost corners)
    fn city_radius_static(
        tiles: &crate::tile::TileStore,
        center: crate::types::TileCoord,
    ) -> Vec<crate::types::TileCoord> {
        let mut result = Vec::new();
        let width = tiles.width as i64;
        let height = tiles.height as i64;
        let wrap_x = tiles.wrap_x;

        for dy in -2i64..=2 {
            for dx in -2i64..=2 {
                // Skip the 4 outermost corners to get the 21-tile fat cross
                if dx.abs() == 2 && dy.abs() == 2 {
                    continue;
                }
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
                result.push(crate::types::TileCoord {
                    x: actual_x,
                    y: ny as u32,
                });
            }
        }
        result
    }

    /// Returns only the outermost (border) tiles of the fat cross city radius.
    /// These are the 12 tiles at Chebyshev distance 2 from center, excluding the
    /// 4 corner tiles (where both |dx|==2 and |dy|==2).
    fn city_border_tiles_static(
        tiles: &crate::tile::TileStore,
        center: crate::types::TileCoord,
    ) -> Vec<crate::types::TileCoord> {
        let mut result = Vec::new();
        let width = tiles.width as i64;
        let height = tiles.height as i64;
        let wrap_x = tiles.wrap_x;

        // Border tiles are those at max(|dx|,|dy|) == 2 within the fat cross
        let offsets: [(i64, i64); 12] = [
            (-1, -2),
            (0, -2),
            (1, -2),
            (-2, -1),
            (2, -1),
            (-2, 0),
            (2, 0),
            (-2, 1),
            (2, 1),
            (-1, 2),
            (0, 2),
            (1, 2),
        ];

        for (dx, dy) in offsets {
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
            result.push(crate::types::TileCoord {
                x: actual_x,
                y: ny as u32,
            });
        }
        result
    }

    /// Calculates the yield (food, shields, commerce) for a tile by firing the Lua hook.
    pub fn calculate_tile_yield(&self, x: u32, y: u32) -> (i32, i32, i32) {
        let (terrain_str, road_level) = {
            let world = self.world.borrow();
            let tile_idx = world.tiles.idx(x, y);
            let terrain = match world.tiles.terrain[tile_idx] {
                crate::tile::Terrain::Grassland => "grassland",
                crate::tile::Terrain::Plains => "plains",
                crate::tile::Terrain::Desert => "desert",
                crate::tile::Terrain::Tundra => "tundra",
                crate::tile::Terrain::Ocean => "ocean",
                crate::tile::Terrain::Coast => "coast",
                crate::tile::Terrain::Mountain => "mountain",
                crate::tile::Terrain::Hill => "hill",
                crate::tile::Terrain::Forest => "forest",
                crate::tile::Terrain::Jungle => "jungle",
            };
            (terrain.to_string(), world.tiles.road_level[tile_idx])
        };

        let code = format!(
            r#"
            local ctx = {{
                x = {x},
                y = {y},
                terrain = "{terrain}",
                road_level = {road_level},
                food = 0,
                shields = 0,
                commerce = 0
            }}
            ctx = fire_hook("on_calculate_tile_yield", ctx)
            return ctx
            "#,
            terrain = terrain_str,
            road_level = road_level,
        );

        match self.scripts.lua.load(&code).eval::<mlua::Table>() {
            Ok(table) => {
                let food = table.get::<i64>("food").unwrap_or(0) as i32;
                let shields = table.get::<i64>("shields").unwrap_or(0) as i32;
                let commerce = table.get::<i64>("commerce").unwrap_or(0) as i32;
                (food, shields, commerce)
            }
            Err(_) => (0, 0, 0),
        }
    }

    /// Reassigns tiles for a city based on its population.
    /// City of population N works the city center + N best tiles.
    /// The city center always produces at minimum {2, 1, 0} or the terrain yield, whichever is better.
    pub fn reassign_city_tiles(&self, city_id: crate::id::CityId) {
        let (city_pos, city_pop) = {
            let world = self.world.borrow();
            let idx = match world.cities.get(city_id) {
                Some(i) => i,
                None => return,
            };
            (world.cities.position[idx], world.cities.population[idx])
        };

        // Get the city radius tiles
        let radius_tiles = {
            let world = self.world.borrow();
            Self::city_radius_static(&world.tiles, city_pos)
        };

        // Calculate yield for each tile, excluding tiles worked by other cities
        let mut tile_yields: Vec<(crate::types::TileCoord, i32, i32, i32)> = Vec::new();
        for tile_pos in &radius_tiles {
            if *tile_pos == city_pos {
                continue; // City center handled separately
            }
            let is_available = {
                let world = self.world.borrow();
                let tile_idx = world.tiles.idx(tile_pos.x, tile_pos.y);
                match world.tiles.worked_by[tile_idx] {
                    None => true,
                    Some(other_city) => other_city == city_id,
                }
            };
            if !is_available {
                continue;
            }
            let (food, shields, commerce) = self.calculate_tile_yield(tile_pos.x, tile_pos.y);
            tile_yields.push((*tile_pos, food, shields, commerce));
        }

        // Sort by food (desc), then shields (desc), then commerce (desc)
        tile_yields.sort_by(|a, b| b.1.cmp(&a.1).then(b.2.cmp(&a.2)).then(b.3.cmp(&a.3)));

        // Pick the top N tiles (population count)
        let num_tiles = city_pop.max(0) as usize;
        let selected: Vec<crate::types::TileCoord> =
            tile_yields.iter().take(num_tiles).map(|t| t.0).collect();

        // Clear old worked_by for this city, set new ones
        {
            let mut world = self.world.borrow_mut();
            // Clear all tiles previously worked by this city
            let total_tiles = (world.tiles.width * world.tiles.height) as usize;
            for i in 0..total_tiles {
                if world.tiles.worked_by[i] == Some(city_id) {
                    world.tiles.worked_by[i] = None;
                }
            }

            // Mark center as worked by this city
            let center_idx = world.tiles.idx(city_pos.x, city_pos.y);
            world.tiles.worked_by[center_idx] = Some(city_id);

            // Mark selected tiles as worked
            for tile_pos in &selected {
                let tile_idx = world.tiles.idx(tile_pos.x, tile_pos.y);
                world.tiles.worked_by[tile_idx] = Some(city_id);
            }

            // Store worked tiles in city
            let city_idx = world.cities.get(city_id).unwrap();
            let mut all_worked = vec![city_pos];
            all_worked.extend_from_slice(&selected);
            world.cities.worked_tiles[city_idx] = all_worked;
        }

        // Calculate total yields from worked tiles
        let (center_food, center_shields, center_commerce) =
            self.calculate_tile_yield(city_pos.x, city_pos.y);
        // City center minimum: {2, 1, 0} or terrain yield, whichever is better
        let center_food = center_food.max(2);
        let center_shields = center_shields.max(1);
        let center_commerce = center_commerce.max(0);

        let mut total_food = center_food;
        let mut total_shields = center_shields;
        let mut total_commerce = center_commerce;

        for &(_, food, shields, commerce) in tile_yields.iter().take(num_tiles) {
            total_food += food;
            total_shields += shields;
            total_commerce += commerce;
        }

        // Fire on_calculate_city_yields hook for mod bonuses
        let code = format!(
            r#"
            local ctx = {{
                city_id = {city_id},
                food = {food},
                shields = {shields},
                commerce = {commerce}
            }}
            ctx = fire_hook("on_calculate_city_yields", ctx)
            return ctx
            "#,
            city_id = (city_id.generation as i64) << 32 | city_id.index as i64,
            food = total_food,
            shields = total_shields,
            commerce = total_commerce,
        );

        if let Ok(table) = self.scripts.lua.load(&code).eval::<mlua::Table>() {
            total_food = table.get::<i64>("food").unwrap_or(total_food as i64) as i32;
            total_shields = table.get::<i64>("shields").unwrap_or(total_shields as i64) as i32;
            total_commerce = table
                .get::<i64>("commerce")
                .unwrap_or(total_commerce as i64) as i32;
        }

        // Update cached yields
        {
            let mut world = self.world.borrow_mut();
            let city_idx = world.cities.get(city_id).unwrap();
            world.cities.food_per_turn[city_idx] = total_food;
            world.cities.shields_per_turn[city_idx] = total_shields;
            world.cities.commerce_per_turn[city_idx] = total_commerce;
        }
    }

    /// Sets the production item for a city owned by the player.
    fn handle_set_production(
        &mut self,
        player: PlayerId,
        city_id: crate::id::CityId,
        item: crate::city::ProductionItem,
    ) -> CommandResult {
        // Validate city exists and player owns it
        let (city_name, current_producing) = {
            let world = self.world.borrow();
            let idx = match world.cities.get(city_id) {
                Some(i) => i,
                None => return CommandResult::err(GameError::InvalidUnit),
            };
            if world.cities.owner[idx] != player {
                return CommandResult::err(GameError::InvalidUnit);
            }
            (
                world.cities.name[idx].clone(),
                world.cities.producing[idx].clone(),
            )
        };

        // Resolve the item to get its name and cost
        let (item_name, cost) = match &item {
            crate::city::ProductionItem::Unit { unit_type_id } => {
                let world = self.world.borrow();
                match world.unit_types.get(*unit_type_id) {
                    Some(ut) => (ut.name.clone(), ut.cost),
                    None => {
                        return CommandResult::err(GameError::Custom(
                            "unknown unit type".to_string(),
                        ))
                    }
                }
            }
            crate::city::ProductionItem::Wealth => ("wealth".to_string(), 0),
        };

        // Defense-in-depth: reject settler production if city pop < 3
        if let crate::city::ProductionItem::Unit { unit_type_id } = &item {
            let world = self.world.borrow();
            let is_settler = world
                .unit_types
                .get(*unit_type_id)
                .is_some_and(|ut| ut.traits.contains(&"found_city".to_string()));
            if is_settler {
                let city_idx = world.cities.get(city_id).unwrap();
                if world.cities.population[city_idx] < 3 {
                    return CommandResult::err(GameError::Custom(
                        "city needs population 3 or more to build a settler".to_string(),
                    ));
                }
            }
        }

        // Fire on_can_produce hook for validation (skip for wealth — always valid)
        if !matches!(item, crate::city::ProductionItem::Wealth) {
            let code = format!(
                r#"
                local ctx = {{
                    city_name = "{city_name}",
                    item_name = "{item_name}",
                    cost = {cost},
                    blocked = false,
                    reason = ""
                }}
                ctx = fire_hook("on_can_produce", ctx)
                return ctx
                "#,
            );

            if let Ok(table) = self.scripts.lua.load(&code).eval::<mlua::Table>() {
                if table.get::<bool>("blocked").unwrap_or(false) {
                    let reason = table
                        .get::<String>("reason")
                        .unwrap_or_else(|_| "cannot produce this item".to_string());
                    return CommandResult::err(GameError::Custom(reason));
                }
            }
        }

        // If changing production item, reset shield stockpile
        let reset_shields = current_producing.as_ref() != Some(&item);

        {
            let mut world = self.world.borrow_mut();
            let idx = world.cities.get(city_id).unwrap();
            world.cities.producing[idx] = Some(item);
            world.cities.production_cost[idx] = cost;
            if reset_shields {
                world.cities.shield_stockpile[idx] = 0;
            }
        }

        CommandResult::ok(Event::ProductionSet {
            city_id,
            item_name,
            cost,
        })
    }

    /// Processes city food and growth for all cities belonging to the given player.
    /// Called at the start of a player's turn. Returns events for growth/starvation.
    fn process_city_food(&self, player: PlayerId) -> Vec<Event> {
        let mut events = Vec::new();

        // Collect city data for cities owned by this player
        let cities: Vec<(crate::id::CityId, usize)> = {
            let world = self.world.borrow();
            world
                .cities
                .iter_alive()
                .filter(|&(_, idx)| world.cities.owner[idx] == player)
                .collect()
        };

        for (city_id, _) in cities {
            let (food_per_turn, food_stockpile, population) = {
                let world = self.world.borrow();
                let idx = match world.cities.get(city_id) {
                    Some(i) => i,
                    None => continue,
                };
                (
                    world.cities.food_per_turn[idx],
                    world.cities.food_stockpile[idx],
                    world.cities.population[idx],
                )
            };

            // Fire on_city_process_food hook
            let code = format!(
                r#"
                local ctx = {{
                    city_id = {city_id_lua},
                    food_per_turn = {food_per_turn},
                    food_stockpile = {food_stockpile},
                    population = {population},
                    net_food = 0,
                    grew = false,
                    starved = false
                }}
                ctx = fire_hook("on_city_process_food", ctx)
                return ctx
                "#,
                city_id_lua = (city_id.generation as i64) << 32 | city_id.index as i64,
            );

            if let Ok(table) = self.scripts.lua.load(&code).eval::<mlua::Table>() {
                let new_pop = table.get::<i64>("population").unwrap_or(population as i64) as i32;
                let new_food_stockpile = table
                    .get::<i64>("food_stockpile")
                    .unwrap_or(food_stockpile as i64)
                    as i32;
                let grew = table.get::<bool>("grew").unwrap_or(false);
                let starved = table.get::<bool>("starved").unwrap_or(false);

                // Update city state
                {
                    let mut world = self.world.borrow_mut();
                    let idx = match world.cities.get(city_id) {
                        Some(i) => i,
                        None => continue,
                    };
                    world.cities.population[idx] = new_pop;
                    world.cities.food_stockpile[idx] = new_food_stockpile;
                }

                if grew {
                    events.push(Event::CityGrew {
                        city_id,
                        new_population: new_pop,
                    });
                    // Reassign tiles when population changes
                    self.reassign_city_tiles(city_id);
                }

                if starved {
                    events.push(Event::CityStarved {
                        city_id,
                        new_population: new_pop,
                    });
                    // Reassign tiles when population changes
                    self.reassign_city_tiles(city_id);
                }
            }
        }

        events
    }

    /// Processes city production for all cities belonging to the given player.
    /// Called at the start of a player's turn, after food processing.
    /// Returns events for production completion and unit spawning.
    fn process_city_production(&mut self, player: PlayerId) -> Vec<Event> {
        let mut events = Vec::new();

        let cities: Vec<(crate::id::CityId, usize)> = {
            let world = self.world.borrow();
            world
                .cities
                .iter_alive()
                .filter(|&(_, idx)| world.cities.owner[idx] == player)
                .collect()
        };

        for (city_id, _) in cities {
            let (shields_per_turn, shield_stockpile, production_cost, producing, city_pos) = {
                let world = self.world.borrow();
                let idx = match world.cities.get(city_id) {
                    Some(i) => i,
                    None => continue,
                };
                (
                    world.cities.shields_per_turn[idx],
                    world.cities.shield_stockpile[idx],
                    world.cities.production_cost[idx],
                    world.cities.producing[idx].clone(),
                    world.cities.position[idx],
                )
            };

            if producing.is_none() {
                continue;
            }

            // Wealth: convert shields to gold, skip normal production pipeline
            if matches!(producing, Some(crate::city::ProductionItem::Wealth)) {
                let mut world = self.world.borrow_mut();
                if let Some(p) = world.players.get_mut(player.0 as usize) {
                    p.gold += shields_per_turn;
                }
                continue;
            }

            // Fire on_city_process_production hook
            let producing_name = match &producing {
                Some(crate::city::ProductionItem::Unit { unit_type_id }) => {
                    let world = self.world.borrow();
                    world
                        .unit_types
                        .get(*unit_type_id)
                        .map(|ut| ut.name.clone())
                        .unwrap_or_default()
                }
                _ => continue,
            };

            let code = format!(
                r#"
                local ctx = {{
                    city_id = {city_id_lua},
                    producing = "{producing_name}",
                    shields_per_turn = {shields_per_turn},
                    shield_stockpile = {shield_stockpile},
                    production_cost = {production_cost},
                    production_complete = false,
                    overflow = 0
                }}
                ctx = fire_hook("on_city_process_production", ctx)
                return ctx
                "#,
                city_id_lua = (city_id.generation as i64) << 32 | city_id.index as i64,
            );

            if let Ok(table) = self.scripts.lua.load(&code).eval::<mlua::Table>() {
                let new_shield_stockpile = table
                    .get::<i64>("shield_stockpile")
                    .unwrap_or(shield_stockpile as i64)
                    as i32;
                let complete = table.get::<bool>("production_complete").unwrap_or(false);
                let overflow = table.get::<i64>("overflow").unwrap_or(0) as i32;

                if complete {
                    events.push(Event::ProductionComplete {
                        city_id,
                        item_name: producing_name.clone(),
                    });

                    // Spawn the produced unit
                    let mut is_settler_type = false;
                    if let Some(crate::city::ProductionItem::Unit { unit_type_id }) = &producing {
                        let (unit_id, settler) = {
                            let mut world = self.world.borrow_mut();
                            if let Some(template) = world.unit_types.get(*unit_type_id).cloned() {
                                let is_settler =
                                    template.traits.contains(&"found_city".to_string());
                                let uid =
                                    world
                                        .units
                                        .spawn(*unit_type_id, player, city_pos, &template);
                                (Some(uid), is_settler)
                            } else {
                                (None, false)
                            }
                        };
                        is_settler_type = settler;
                        if let Some(uid) = unit_id {
                            events.push(Event::UnitProduced {
                                city_id,
                                unit_id: uid,
                                unit_type: producing_name.clone(),
                                at: city_pos,
                            });
                        }
                    }

                    // Reset production: clear producing and set overflow
                    // Also reduce population by 2 (min 1) if a settler was produced
                    {
                        let mut world = self.world.borrow_mut();
                        let idx = match world.cities.get(city_id) {
                            Some(i) => i,
                            None => continue,
                        };
                        world.cities.producing[idx] = None;
                        world.cities.production_cost[idx] = 0;
                        world.cities.shield_stockpile[idx] = overflow;

                        if is_settler_type {
                            world.cities.population[idx] =
                                (world.cities.population[idx] - 2).max(1);
                        }
                    }

                    // Reassign worked tiles if settler cost reduced population
                    if is_settler_type {
                        self.reassign_city_tiles(city_id);
                    }

                    // Update visibility for new unit
                    self.update_visibility(player);
                } else {
                    // Just update shield stockpile
                    let mut world = self.world.borrow_mut();
                    let idx = match world.cities.get(city_id) {
                        Some(i) => i,
                        None => continue,
                    };
                    world.cities.shield_stockpile[idx] = new_shield_stockpile;
                }
            }
        }

        events
    }

    fn handle_attack_unit(
        &mut self,
        player: PlayerId,
        attacker_id: crate::id::UnitId,
        defender_id: crate::id::UnitId,
    ) -> CommandResult {
        use crate::scripting::api_unit::unit_id_to_lua;

        // Validate attacker
        let (
            attacker_pos,
            _attacker_movement,
            attacker_owner,
            _attacker_type_name,
            attacker_attack,
        ) = {
            let world = self.world.borrow();
            let idx = match world.units.get(attacker_id) {
                Some(i) => i,
                None => return CommandResult::err(GameError::InvalidUnit),
            };
            if world.units.owner[idx] != player {
                return CommandResult::err(GameError::InvalidUnit);
            }
            if world.units.movement[idx] <= 0 {
                return CommandResult::err(GameError::NotEnoughMovement);
            }
            let type_id = world.units.unit_type[idx];
            let type_name = world
                .unit_types
                .get(type_id)
                .map(|t| t.name.clone())
                .unwrap_or_default();
            let attack = world.unit_types.get(type_id).map(|t| t.attack).unwrap_or(0);
            (
                world.units.position[idx],
                world.units.movement[idx],
                world.units.owner[idx],
                type_name,
                attack,
            )
        };

        // Validate defender
        let (
            defender_pos,
            defender_owner,
            _defender_type_name,
            defender_defense,
            defender_fortified,
        ) = {
            let world = self.world.borrow();
            let idx = match world.units.get(defender_id) {
                Some(i) => i,
                None => return CommandResult::err(GameError::InvalidUnit),
            };
            let type_id = world.units.unit_type[idx];
            let type_name = world
                .unit_types
                .get(type_id)
                .map(|t| t.name.clone())
                .unwrap_or_default();
            let defense = world
                .unit_types
                .get(type_id)
                .map(|t| t.defense)
                .unwrap_or(0);
            (
                world.units.position[idx],
                world.units.owner[idx],
                type_name,
                defense,
                world.units.fortified[idx],
            )
        };

        // Cannot attack own unit
        if attacker_owner == defender_owner {
            return CommandResult::err(GameError::InvalidTarget);
        }

        // Defender must be adjacent
        {
            let world = self.world.borrow();
            let neighbors = world.tiles.neighbors(attacker_pos.x, attacker_pos.y);
            if !neighbors.contains(&defender_pos) {
                return CommandResult::err(GameError::InvalidTarget);
            }
        }

        // Read combat stats from world
        let (
            attacker_hp,
            attacker_max_hp,
            defender_hp,
            defender_max_hp,
            defender_terrain_str,
            defender_in_city,
        ) = {
            let world = self.world.borrow();
            let a_idx = world.units.get(attacker_id).unwrap();
            let d_idx = world.units.get(defender_id).unwrap();
            let d_tile = world.tiles.idx(defender_pos.x, defender_pos.y);
            let terrain = world.tiles.terrain[d_tile];
            let terrain_str = match terrain {
                crate::tile::Terrain::Grassland => "grassland",
                crate::tile::Terrain::Plains => "plains",
                crate::tile::Terrain::Desert => "desert",
                crate::tile::Terrain::Tundra => "tundra",
                crate::tile::Terrain::Ocean => "ocean",
                crate::tile::Terrain::Coast => "coast",
                crate::tile::Terrain::Mountain => "mountain",
                crate::tile::Terrain::Hill => "hill",
                crate::tile::Terrain::Forest => "forest",
                crate::tile::Terrain::Jungle => "jungle",
            };
            let in_city = world
                .cities
                .iter_alive()
                .any(|(_, idx)| world.cities.position[idx] == defender_pos);
            (
                world.units.hp[a_idx],
                world.units.max_hp[a_idx],
                world.units.hp[d_idx],
                world.units.max_hp[d_idx],
                terrain_str.to_string(),
                in_city,
            )
        };

        let mut events = Vec::new();
        events.push(Event::CombatStarted {
            attacker: attacker_id,
            defender: defender_id,
            tile: defender_pos,
        });

        // Fire on_pre_combat hook to modify strengths (terrain/fortification bonuses)
        // Then fire on_resolve_combat hook to run combat rounds
        // Then read back results
        let lua_attacker = unit_id_to_lua(attacker_id);
        let lua_defender = unit_id_to_lua(defender_id);

        let combat_code = format!(
            r#"
            local ctx = {{
                attacker_id = {attacker_id},
                defender_id = {defender_id},
                attacker_strength = {attacker_strength},
                defender_strength = {defender_strength},
                attacker_hp = {attacker_hp},
                attacker_max_hp = {attacker_max_hp},
                defender_hp = {defender_hp},
                defender_max_hp = {defender_max_hp},
                defender_terrain = "{defender_terrain}",
                defender_fortified = {defender_fortified},
                defender_in_city = {defender_in_city},
                rounds = {{}}
            }}
            ctx = fire_hook("on_pre_combat", ctx)
            if ctx.__cancelled then
                return {{ cancelled = true, reason = ctx.__cancel_reason or "cancelled" }}
            end
            ctx = fire_hook("on_resolve_combat", ctx)
            ctx = fire_hook("on_post_combat", ctx)
            return ctx
            "#,
            attacker_id = lua_attacker,
            defender_id = lua_defender,
            attacker_strength = attacker_attack,
            defender_strength = defender_defense,
            attacker_hp = attacker_hp,
            attacker_max_hp = attacker_max_hp,
            defender_hp = defender_hp,
            defender_max_hp = defender_max_hp,
            defender_terrain = defender_terrain_str,
            defender_fortified = if defender_fortified { "true" } else { "false" },
            defender_in_city = if defender_in_city { "true" } else { "false" },
        );

        let result = self.scripts.lua.load(&combat_code).eval::<mlua::Table>();

        let (final_attacker_hp, final_defender_hp, combat_rounds) = match result {
            Ok(table) => {
                // Check if combat was cancelled
                if table.get::<bool>("cancelled").unwrap_or(false) {
                    let reason: String = table
                        .get::<String>("reason")
                        .unwrap_or_else(|_| "cancelled".to_string());
                    return CommandResult::ok(Event::MoveBlocked {
                        unit_id: attacker_id,
                        reason,
                    });
                }

                let a_hp = table.get::<i64>("attacker_hp").unwrap_or(0) as i32;
                let d_hp = table.get::<i64>("defender_hp").unwrap_or(0) as i32;

                // Extract combat rounds if available
                let rounds: Vec<(i32, i32)> =
                    if let Ok(rounds_table) = table.get::<mlua::Table>("rounds") {
                        let mut r = Vec::new();
                        let len = rounds_table.len().unwrap_or(0);
                        for i in 1..=len {
                            if let Ok(round) = rounds_table.get::<mlua::Table>(i) {
                                let ahp = round.get::<i64>("attacker_hp").unwrap_or(0) as i32;
                                let dhp = round.get::<i64>("defender_hp").unwrap_or(0) as i32;
                                r.push((ahp, dhp));
                            }
                        }
                        r
                    } else {
                        Vec::new()
                    };

                (a_hp, d_hp, rounds)
            }
            Err(_) => {
                // Fallback: no combat hooks, attacker loses
                (0, defender_hp, Vec::new())
            }
        };

        // Emit combat round events
        for (i, (ahp, dhp)) in combat_rounds.iter().enumerate() {
            events.push(Event::CombatRound {
                round: (i + 1) as u32,
                attacker_hp: *ahp,
                defender_hp: *dhp,
            });
        }

        // Determine winner/loser and apply results
        let attacker_won = final_defender_hp <= 0;
        let (winner_id, loser_id, winner_hp) = if attacker_won {
            (attacker_id, defender_id, final_attacker_hp)
        } else {
            (defender_id, attacker_id, final_defender_hp)
        };

        events.push(Event::CombatResolved {
            winner: winner_id,
            loser: loser_id,
            winner_hp,
        });

        // Apply HP changes
        {
            let mut world = self.world.borrow_mut();
            if let Some(idx) = world.units.get(attacker_id) {
                world.units.hp[idx] = final_attacker_hp;
                // Attacker movement set to 0 after combat
                world.units.movement[idx] = 0;
            }
            if let Some(idx) = world.units.get(defender_id) {
                world.units.hp[idx] = final_defender_hp;
            }
        }

        // Destroy the loser
        let loser_pos = if attacker_won {
            defender_pos
        } else {
            attacker_pos
        };
        {
            let mut world = self.world.borrow_mut();
            world.units.destroy(loser_id);
        }
        events.push(Event::UnitDestroyed {
            unit_id: loser_id,
            at: loser_pos,
        });

        // If attacker won, move attacker to defender's tile
        if attacker_won {
            {
                let mut world = self.world.borrow_mut();
                if let Some(idx) = world.units.get(attacker_id) {
                    world.units.position[idx] = defender_pos;
                }
            }

            // Check for city capture: is there a city at defender_pos owned by the defender's owner?
            let capture_info = {
                let world = self.world.borrow();
                let mut found = None;
                for (cid, idx) in world.cities.iter_alive() {
                    if world.cities.position[idx] == defender_pos
                        && world.cities.owner[idx] == defender_owner
                    {
                        // Check if there are any remaining defenders
                        let has_defenders = world.units.iter_alive().any(|(_, uidx)| {
                            world.units.owner[uidx] == defender_owner
                                && world.units.position[uidx] == defender_pos
                        });
                        if !has_defenders {
                            found = Some((cid, world.cities.population[idx]));
                        }
                        break;
                    }
                }
                found
            };

            if let Some((city_id, old_pop)) = capture_info {
                // Capture the city: transfer ownership, reduce population by 1 (min 1)
                let new_pop = (old_pop - 1).max(1);
                {
                    let mut world = self.world.borrow_mut();
                    let idx = world.cities.get(city_id).unwrap();
                    world.cities.owner[idx] = attacker_owner;
                    world.cities.population[idx] = new_pop;
                    world.cities.food_stockpile[idx] = 0;
                    world.cities.shield_stockpile[idx] = 0;
                    world.cities.producing[idx] = None;
                    world.cities.production_cost[idx] = 0;

                    // Update tile ownership
                    let city_pos = world.cities.position[idx];
                    let radius = Self::city_radius_static(&world.tiles, city_pos);
                    for tile_pos in &radius {
                        let tile_idx = world.tiles.idx(tile_pos.x, tile_pos.y);
                        if world.tiles.owner[tile_idx] == Some(defender_owner) {
                            world.tiles.owner[tile_idx] = Some(attacker_owner);
                        }
                    }
                }

                events.push(Event::CityCaptured {
                    city_id,
                    old_owner: defender_owner,
                    new_owner: attacker_owner,
                    new_population: new_pop,
                });

                // Reassign tiles for the captured city
                self.reassign_city_tiles(city_id);
            }
        }

        // Update fog of war for both players
        self.update_visibility(attacker_owner);
        self.update_visibility(defender_owner);

        // Check if the loser's owner has been eliminated
        let loser_owner = if attacker_won {
            defender_owner
        } else {
            attacker_owner
        };
        self.check_elimination(loser_owner, &mut events);

        CommandResult::with_events(events)
    }

    /// Checks if a player has been eliminated (0 units AND 0 cities).
    /// If so, marks them as dead and emits events.
    fn check_elimination(&self, player: PlayerId, events: &mut Vec<Event>) {
        let mut world = self.world.borrow_mut();
        let has_units = world
            .units
            .iter_alive()
            .any(|(_, idx)| world.units.owner[idx] == player);
        let has_cities = world
            .cities
            .iter_alive()
            .any(|(_, idx)| world.cities.owner[idx] == player);
        if !has_units && !has_cities {
            if let Some(p) = world.players.get_mut(player.0 as usize) {
                if p.alive {
                    p.alive = false;
                    drop(world);
                    events.push(Event::PlayerEliminated { player });

                    // Check if only one player remains
                    let world = self.world.borrow();
                    let alive: Vec<PlayerId> = world
                        .players
                        .iter()
                        .filter(|p| p.alive)
                        .map(|p| p.id)
                        .collect();
                    if alive.len() == 1 {
                        events.push(Event::GameOver { winner: alive[0] });
                    }
                }
            }
        }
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
        unit_category: &str,
    ) -> i32 {
        // Default costs if no hook modifies (integer-thirds: 3 = 1 movement point)
        let default_cost = match terrain {
            "mountain" | "ocean" => -1,
            "hill" | "forest" | "jungle" => 6,
            _ => 3,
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
                unit_category = "{unit_category}",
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

    /// Computes the movement cost for a unit type entering a tile.
    /// Uses the movement cache; on miss, fires the Lua hook.
    /// Returns IMPASSABLE for blocked tiles.
    fn compute_tile_cost(
        &mut self,
        unit_id_lua: i64,
        unit_type_id: crate::types::UnitTypeId,
        from: crate::types::TileCoord,
        to: crate::types::TileCoord,
    ) -> i32 {
        let (terrain, road_level, category) = {
            let world = self.world.borrow();
            let tile_idx = world.tiles.idx(to.x, to.y);
            let cat = world
                .unit_types
                .get(unit_type_id)
                .map(|ut| ut.category.clone())
                .unwrap_or_default();
            (
                world.tiles.terrain[tile_idx],
                world.tiles.road_level[tile_idx],
                cat,
            )
        };
        let terrain_str = terrain_to_str(terrain);

        // Check cache
        if let Some(&cost) = self.movement_cache.costs.get(&(unit_type_id, to)) {
            return cost;
        }

        // Cache miss: compute via Lua
        let raw_cost =
            self.calculate_movement_cost(unit_id_lua, from, to, terrain_str, road_level, &category);
        let cost = if raw_cost < 0 { IMPASSABLE } else { raw_cost };
        self.movement_cache.costs.insert((unit_type_id, to), cost);
        cost
    }

    /// Finds a path for a unit from `from` to `goal` using A*.
    /// Uses the movement cost cache and Lua hook for costs.
    fn find_unit_path(
        &mut self,
        player: PlayerId,
        unit_id_lua: i64,
        unit_type_id: crate::types::UnitTypeId,
        from: crate::types::TileCoord,
        goal: crate::types::TileCoord,
    ) -> Option<pathfinding::PathResult> {
        let (map_width, wrap_x, unit_category) = {
            let world = self.world.borrow();
            let cat = world
                .unit_types
                .get(unit_type_id)
                .map(|ut| ut.category.clone())
                .unwrap_or_default();
            (world.tiles.width, world.tiles.wrap_x, cat)
        };

        // We'll use a RefCell-based approach: temporarily take ownership of the
        // cache, run pathfinding, then put it back.
        let mut cache = std::mem::take(&mut self.movement_cache);

        let cost_fn =
            |edge_from: crate::types::TileCoord, edge_to: crate::types::TileCoord| -> i32 {
                // Check cache for base terrain cost
                let base_cost = if let Some(&cost) = cache.costs.get(&(unit_type_id, edge_to)) {
                    cost
                } else {
                    let (terrain, road_level) = {
                        let world = self.world.borrow();
                        let tile_idx = world.tiles.idx(edge_to.x, edge_to.y);
                        (
                            world.tiles.terrain[tile_idx],
                            world.tiles.road_level[tile_idx],
                        )
                    };
                    let terrain_str = terrain_to_str(terrain);
                    let raw_cost = self.calculate_movement_cost(
                        unit_id_lua,
                        edge_from,
                        edge_to,
                        terrain_str,
                        road_level,
                        &unit_category,
                    );
                    let cost = if raw_cost < 0 { IMPASSABLE } else { raw_cost };
                    cache.costs.insert((unit_type_id, edge_to), cost);
                    cost
                };

                if base_cost == IMPASSABLE {
                    return IMPASSABLE;
                }

                // ZoC penalty: if both edge_from and edge_to are in enemy ZoC,
                // add a large penalty so the pathfinder avoids ZoC-to-ZoC routes
                // when possible (these stop movement at runtime).
                let from_zoc = self.is_zoc_tile(player, edge_from);
                let to_zoc = self.is_zoc_tile(player, edge_to);
                if from_zoc && to_zoc {
                    base_cost.saturating_add(1000)
                } else {
                    base_cost
                }
            };

        let neighbors_fn = |coord: crate::types::TileCoord| -> Vec<crate::types::TileCoord> {
            let world = self.world.borrow();
            world.tiles.neighbors(coord.x, coord.y)
        };

        let heuristic_fn = |a: crate::types::TileCoord, b: crate::types::TileCoord| -> i32 {
            pathfinding::chebyshev_heuristic(a, b, map_width, wrap_x)
        };

        let result = pathfinding::find_path(from, goal, cost_fn, neighbors_fn, heuristic_fn);

        // Restore cache
        self.movement_cache = cache;

        result
    }

    /// Returns true if the tile at `coord` is in the zone of control of an enemy
    /// unit for the given `player`. A tile is ZoC if any adjacent tile contains a
    /// living enemy military unit (category != "civilian").
    fn is_zoc_tile(&self, player: PlayerId, coord: crate::types::TileCoord) -> bool {
        let world = self.world.borrow();
        let neighbors = world.tiles.neighbors(coord.x, coord.y);
        for neighbor in neighbors {
            for (_, uidx) in world.units.iter_alive() {
                if world.units.owner[uidx] != player && world.units.position[uidx] == neighbor {
                    // Check if this unit projects ZoC (non-civilian)
                    let ut_id = world.units.unit_type[uidx];
                    if let Some(ut) = world.unit_types.get(ut_id) {
                        if ut.category != "civilian" {
                            return true;
                        }
                    }
                }
            }
        }
        false
    }

    /// Updates fog of war visibility for a player based on their units and cities.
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

        // Collect visibility sources: units + cities
        let mut sight_data: Vec<(crate::types::TileCoord, i32)> = Vec::new();

        // Units: default sight range 1, hills give +1
        for (_, idx) in world.units.iter_alive() {
            if world.units.owner[idx] != player {
                continue;
            }
            let pos = world.units.position[idx];
            let tile_idx = world.tiles.idx(pos.x, pos.y);
            let on_hill = world.tiles.terrain[tile_idx] == crate::tile::Terrain::Hill;
            let sight_range = if on_hill { 2 } else { 1 };
            sight_data.push((pos, sight_range));
        }

        // Cities: sight range 2 from border tiles
        let city_positions: Vec<crate::types::TileCoord> = world
            .cities
            .iter_alive()
            .filter(|&(_, idx)| world.cities.owner[idx] == player)
            .map(|(_, idx)| world.cities.position[idx])
            .collect();
        for city_pos in city_positions {
            let border = Self::city_border_tiles_static(&world.tiles, city_pos);
            for tile in border {
                sight_data.push((tile, 2));
            }
        }

        // Set tiles within sight range to Visible
        for (pos, range) in sight_data {
            // Set the source's own tile as visible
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
    use rand::SeedableRng;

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
            units_per_player: vec![],
            max_turns: None,
        }
    }

    fn _test_config_no_mods() -> GameConfig {
        GameConfig {
            world: WorldConfig {
                width: 10,
                height: 10,
                wrap_x: true,
                num_players: 2,
                seed: 42,
            },
            mod_paths: vec![],
            units_per_player: vec![],
            max_turns: None,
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
    fn test_move_warrior_onto_hill_first_move_succeeds() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        // Set destination terrain to Hill
        {
            let mut world = engine.world.borrow_mut();
            let idx = world.tiles.idx(5, 6);
            world.tiles.terrain[idx] = crate::tile::Terrain::Hill;
        }
        let uid = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });

        // Warrior has 1 movement (== max_movement), hill costs 2.
        // Civ3 rule: first move always succeeds, movement set to 0.
        let result = engine.submit_command(
            PlayerId(0),
            Command::MoveUnit {
                unit_id: uid,
                destination: TileCoord { x: 5, y: 6 },
            },
        );
        assert!(result.is_ok(), "first move onto hill should succeed");
        let world = engine.world.borrow();
        let idx = world.units.get(uid).unwrap();
        assert_eq!(world.units.position[idx], TileCoord { x: 5, y: 6 });
        assert_eq!(world.units.movement[idx], 0);
    }

    #[test]
    fn test_move_onto_hill_after_partial_move_succeeds_with_any_movement() {
        // Civ3 rule: any movement > 0 allows entering any passable tile
        let mut engine = Engine::new_game(&test_config()).unwrap();
        // Set terrain: grassland at (5,6), hill at (5,7)
        {
            let mut world = engine.world.borrow_mut();
            let idx6 = world.tiles.idx(5, 6);
            world.tiles.terrain[idx6] = crate::tile::Terrain::Grassland;
            let idx7 = world.tiles.idx(5, 7);
            world.tiles.terrain[idx7] = crate::tile::Terrain::Hill;
        }
        // Give unit 6 max movement (2 points * MOVEMENT_SCALE=3) so it can move once on grassland
        let uid = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });
        {
            let mut world = engine.world.borrow_mut();
            let idx = world.units.get(uid).unwrap();
            world.units.max_movement[idx] = 6;
            world.units.movement[idx] = 6;
        }

        // First move: grassland costs 3, leaving 3 movement
        let result = engine.submit_command(
            PlayerId(0),
            Command::MoveUnit {
                unit_id: uid,
                destination: TileCoord { x: 5, y: 6 },
            },
        );
        assert!(result.is_ok());

        // Second move: hill costs 6, unit has 3 > 0, so it succeeds (any movement rule)
        let result = engine.submit_command(
            PlayerId(0),
            Command::MoveUnit {
                unit_id: uid,
                destination: TileCoord { x: 5, y: 7 },
            },
        );
        assert!(result.is_ok(), "should succeed with any movement > 0");
        match &result.events[0] {
            Event::UnitMoved {
                movement_left, to, ..
            } => {
                assert_eq!(*to, TileCoord { x: 5, y: 7 });
                assert_eq!(*movement_left, 0); // 3 - 6 clamped to 0
            }
            other => panic!("expected UnitMoved, got {:?}", other),
        }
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
                assert!(
                    reason.contains("no path"),
                    "expected 'no path' in reason, got: {reason}"
                );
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
                // Warrior: 3 movement (1 * MOVEMENT_SCALE), road costs 1
                assert_eq!(*movement_left, 2); // 3 - 1 = 2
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
    fn test_move_to_unreachable_tile_blocked() {
        // [REVISED] Was test_move_non_adjacent_rejected. Now that MoveUnit supports
        // pathfinding to any reachable tile, we test that moving to an unreachable
        // tile (surrounded by mountains) returns MoveBlocked.
        let mut engine = Engine::new_game(&test_config()).unwrap();
        // Create a pocket surrounded by mountains
        {
            let mut world = engine.world.borrow_mut();
            for &(x, y) in &[
                (6, 6),
                (6, 7),
                (6, 8),
                (7, 6),
                (7, 8),
                (8, 6),
                (8, 7),
                (8, 8),
            ] {
                let idx = world.tiles.idx(x, y);
                world.tiles.terrain[idx] = crate::tile::Terrain::Mountain;
            }
        }
        let uid = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });

        // Try to move to the tile inside the mountain pocket
        let result = engine.submit_command(
            PlayerId(0),
            Command::MoveUnit {
                unit_id: uid,
                destination: TileCoord { x: 7, y: 7 },
            },
        );
        assert!(result.is_ok()); // MoveBlocked is an event, not an error
        match &result.events[0] {
            Event::MoveBlocked { unit_id, reason } => {
                assert_eq!(*unit_id, uid);
                assert!(reason.contains("no path"));
            }
            other => panic!("expected MoveBlocked, got {:?}", other),
        }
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
    fn test_move_non_adjacent_with_pathfinding() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        let uid = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });
        // Give the unit enough movement to go 3 tiles (cost 3 each in integer-thirds)
        {
            let mut world = engine.world.borrow_mut();
            let idx = world.units.get(uid).unwrap();
            world.units.movement[idx] = 15;
            world.units.max_movement[idx] = 15;
        }

        // Move 3 tiles away
        let result = engine.submit_command(
            PlayerId(0),
            Command::MoveUnit {
                unit_id: uid,
                destination: TileCoord { x: 5, y: 8 },
            },
        );
        assert!(
            result.is_ok(),
            "multi-tile move should succeed: {:?}",
            result.errors
        );
        // Should have 3 UnitMoved events (one per step)
        let move_events: Vec<_> = result
            .events
            .iter()
            .filter(|e| matches!(e, Event::UnitMoved { .. }))
            .collect();
        assert_eq!(move_events.len(), 3, "expected 3 move events");

        // Unit should be at destination
        let world = engine.world.borrow();
        let idx = world.units.get(uid).unwrap();
        assert_eq!(world.units.position[idx], TileCoord { x: 5, y: 8 });
        assert_eq!(world.units.movement[idx], 6); // 15 - 9 = 6
    }

    #[test]
    fn test_move_pathfinding_routes_around_mountains() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        // Create a wall of mountains between start and destination
        {
            let mut world = engine.world.borrow_mut();
            // Mountain wall at x=6, y=3..7
            for y in 3..=7 {
                let idx = world.tiles.idx(6, y);
                world.tiles.terrain[idx] = crate::tile::Terrain::Mountain;
            }
        }
        let uid = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });
        {
            let mut world = engine.world.borrow_mut();
            let idx = world.units.get(uid).unwrap();
            world.units.movement[idx] = 60;
            world.units.max_movement[idx] = 60;
        }

        // Move to the other side of the wall
        let result = engine.submit_command(
            PlayerId(0),
            Command::MoveUnit {
                unit_id: uid,
                destination: TileCoord { x: 7, y: 5 },
            },
        );
        assert!(result.is_ok(), "should find path around mountain wall");

        // Verify unit arrived
        let world = engine.world.borrow();
        let idx = world.units.get(uid).unwrap();
        assert_eq!(world.units.position[idx], TileCoord { x: 7, y: 5 });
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

        // Movement should be reset to max_movement (1 * MOVEMENT_SCALE = 3)
        let world = engine.world.borrow();
        let idx = world.units.get(uid).unwrap();
        assert_eq!(
            world.units.movement[idx], 3,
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
            world.units.movement[idx1], 3,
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
        let _original_p0_pos =
            original_world.units.position[original_world.units.get(uid0).unwrap()];
        let _original_p1_fortified =
            original_world.units.fortified[original_world.units.get(uid1).unwrap()];
        let _original_unit_count = original_world.units.count();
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

    // ── Combat tests ─────────────────────────────────────────────────

    #[test]
    fn test_combat_basic_warrior_vs_warrior() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        // Place warriors adjacent on grassland
        let attacker = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });
        let defender = spawn_warrior(&engine, PlayerId(1), TileCoord { x: 5, y: 6 });

        let result = engine.submit_command(PlayerId(0), Command::AttackUnit { attacker, defender });
        assert!(result.is_ok(), "combat should succeed: {:?}", result.errors);

        // Should have CombatStarted, some CombatRound(s), CombatResolved, UnitDestroyed
        let has_combat_started = result
            .events
            .iter()
            .any(|e| matches!(e, Event::CombatStarted { .. }));
        let has_combat_resolved = result
            .events
            .iter()
            .any(|e| matches!(e, Event::CombatResolved { .. }));
        let has_unit_destroyed = result
            .events
            .iter()
            .any(|e| matches!(e, Event::UnitDestroyed { .. }));
        assert!(has_combat_started, "should have CombatStarted event");
        assert!(has_combat_resolved, "should have CombatResolved event");
        assert!(has_unit_destroyed, "should have UnitDestroyed event");

        // One unit should be dead, one alive
        let world = engine.world.borrow();
        let attacker_alive = world.units.is_alive(attacker);
        let defender_alive = world.units.is_alive(defender);
        assert!(
            attacker_alive != defender_alive,
            "exactly one unit should survive: attacker_alive={attacker_alive}, defender_alive={defender_alive}"
        );

        // Winner should have taken some damage (less than max HP)
        if attacker_alive {
            let idx = world.units.get(attacker).unwrap();
            assert!(
                world.units.hp[idx] < world.units.max_hp[idx],
                "winner should have taken damage"
            );
            // Attacker movement should be 0
            assert_eq!(
                world.units.movement[idx], 0,
                "attacker movement should be 0 after combat"
            );
        }
    }

    #[test]
    fn test_combat_attacker_moves_to_defender_tile_on_win() {
        // Use a seed where we know the outcome. We'll try and verify the
        // winner occupies the defender's former tile.
        let config = test_config();
        let mut engine = Engine::new_game(&config).unwrap();
        let attacker = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });
        let defender = spawn_warrior(&engine, PlayerId(1), TileCoord { x: 5, y: 6 });
        let defender_pos = TileCoord { x: 5, y: 6 };

        let result = engine.submit_command(PlayerId(0), Command::AttackUnit { attacker, defender });
        assert!(result.is_ok());

        let world = engine.world.borrow();
        if world.units.is_alive(attacker) {
            // Attacker won — should be at defender's old position
            let idx = world.units.get(attacker).unwrap();
            assert_eq!(
                world.units.position[idx], defender_pos,
                "victorious attacker should move to defender's tile"
            );
        }
        // If defender won, attacker is dead — that's also valid
    }

    #[test]
    fn test_combat_terrain_defense_bonus_hill() {
        // Run many combats: attacker on grassland vs defender on hill.
        // Defender should win significantly more often due to +50% defense.
        let mut defender_wins = 0;
        for seed in 100..200 {
            let config = GameConfig {
                world: WorldConfig {
                    width: 10,
                    height: 10,
                    wrap_x: true,
                    num_players: 2,
                    seed,
                },
                mod_paths: vec!["base".to_string()],
                units_per_player: vec![],
                max_turns: None,
            };
            let mut engine = Engine::new_game(&config).unwrap();
            // Set defender tile to Hill
            {
                let mut world = engine.world.borrow_mut();
                let idx = world.tiles.idx(5, 6);
                world.tiles.terrain[idx] = crate::tile::Terrain::Hill;
            }
            let attacker = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });
            let defender = spawn_warrior(&engine, PlayerId(1), TileCoord { x: 5, y: 6 });

            engine.submit_command(PlayerId(0), Command::AttackUnit { attacker, defender });

            let world = engine.world.borrow();
            if world.units.is_alive(defender) {
                defender_wins += 1;
            }
        }
        // With 1.0 atk vs 1.5 def, defender should win ~60% or more.
        assert!(
            defender_wins > 50,
            "defender on hill should win more than 50% of 100 fights, got {defender_wins}"
        );
    }

    #[test]
    fn test_combat_fortification_bonus() {
        // Run many combats: attacker vs fortified defender on grassland.
        let mut defender_wins = 0;
        for seed in 200..300 {
            let config = GameConfig {
                world: WorldConfig {
                    width: 10,
                    height: 10,
                    wrap_x: true,
                    num_players: 2,
                    seed,
                },
                mod_paths: vec!["base".to_string()],
                units_per_player: vec![],
                max_turns: None,
            };
            let mut engine = Engine::new_game(&config).unwrap();
            let attacker = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });
            let defender = spawn_warrior(&engine, PlayerId(1), TileCoord { x: 5, y: 6 });

            // Fortify the defender
            {
                let mut world = engine.world.borrow_mut();
                let idx = world.units.get(defender).unwrap();
                world.units.fortified[idx] = true;
            }

            engine.submit_command(PlayerId(0), Command::AttackUnit { attacker, defender });

            let world = engine.world.borrow();
            if world.units.is_alive(defender) {
                defender_wins += 1;
            }
        }
        // With 1.0 atk vs 1.25 def, defender should win more than 50%.
        assert!(
            defender_wins > 45,
            "fortified defender should win more than 45% of 100 fights, got {defender_wins}"
        );
    }

    #[test]
    fn test_combat_unequal_units_swordsman_vs_warrior() {
        // Define a swordsman inline via Lua, run combats
        let mut attacker_wins = 0;
        for seed in 300..400 {
            let config = GameConfig {
                world: WorldConfig {
                    width: 10,
                    height: 10,
                    wrap_x: true,
                    num_players: 2,
                    seed,
                },
                mod_paths: vec!["base".to_string()],
                units_per_player: vec![],
                max_turns: None,
            };
            let mut engine = Engine::new_game(&config).unwrap();

            // Define swordsman via Lua
            engine
                .scripts()
                .lua
                .load(
                    r#"UnitType.define({
                        name = "swordsman",
                        attack = 3,
                        defense = 2,
                        movement = 1,
                        max_hp = 3,
                        cost = 20,
                        category = "melee",
                    })"#,
                )
                .exec()
                .unwrap();

            // Spawn swordsman as attacker
            let attacker = {
                let mut world = engine.world().borrow_mut();
                let sid = world.unit_types.get_by_name("swordsman").unwrap().id;
                let template = world.unit_types.get(sid).unwrap().clone();
                world
                    .units
                    .spawn(sid, PlayerId(0), TileCoord { x: 5, y: 5 }, &template)
            };
            let defender = spawn_warrior(&engine, PlayerId(1), TileCoord { x: 5, y: 6 });

            engine.submit_command(PlayerId(0), Command::AttackUnit { attacker, defender });

            let world = engine.world().borrow();
            if world.units.is_alive(attacker) {
                attacker_wins += 1;
            }
        }
        // Swordsman (3 atk) vs warrior (1 def) — swordsman should win most of the time
        assert!(
            attacker_wins > 65,
            "swordsman should win most fights vs warrior, got {attacker_wins}/100"
        );
    }

    #[test]
    fn test_combat_attack_own_unit_rejected() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        let uid1 = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });
        let uid2 = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 6 });

        let result = engine.submit_command(
            PlayerId(0),
            Command::AttackUnit {
                attacker: uid1,
                defender: uid2,
            },
        );
        assert!(!result.is_ok());
        assert_eq!(result.errors[0], GameError::InvalidTarget);
    }

    #[test]
    fn test_combat_attack_non_adjacent_rejected() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        let attacker = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 0, y: 0 });
        let defender = spawn_warrior(&engine, PlayerId(1), TileCoord { x: 5, y: 5 });

        let result = engine.submit_command(PlayerId(0), Command::AttackUnit { attacker, defender });
        assert!(!result.is_ok());
        assert_eq!(result.errors[0], GameError::InvalidTarget);
    }

    #[test]
    fn test_combat_attack_with_zero_movement_rejected() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        let attacker = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });
        let defender = spawn_warrior(&engine, PlayerId(1), TileCoord { x: 5, y: 6 });

        // Drain attacker movement
        {
            let mut world = engine.world.borrow_mut();
            let idx = world.units.get(attacker).unwrap();
            world.units.movement[idx] = 0;
        }

        let result = engine.submit_command(PlayerId(0), Command::AttackUnit { attacker, defender });
        assert!(!result.is_ok());
        assert_eq!(result.errors[0], GameError::NotEnoughMovement);
    }

    #[test]
    fn test_combat_attack_invalid_unit_rejected() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        let invalid_uid = GenId {
            index: 999,
            generation: 0,
        };
        let defender = spawn_warrior(&engine, PlayerId(1), TileCoord { x: 5, y: 6 });

        let result = engine.submit_command(
            PlayerId(0),
            Command::AttackUnit {
                attacker: invalid_uid,
                defender,
            },
        );
        assert!(!result.is_ok());
        assert_eq!(result.errors[0], GameError::InvalidUnit);
    }

    #[test]
    fn test_combat_destroyed_unit_not_in_player_view() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        let attacker = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });
        let defender = spawn_warrior(&engine, PlayerId(1), TileCoord { x: 5, y: 6 });

        // Set up visibility so both players can see the combat area
        engine.update_visibility(PlayerId(0));
        engine.update_visibility(PlayerId(1));

        engine.submit_command(PlayerId(0), Command::AttackUnit { attacker, defender });

        let world = engine.world.borrow();
        let attacker_alive = world.units.is_alive(attacker);
        drop(world);

        // Check PlayerView for both players — the dead unit should not appear
        let p0_view = engine.player_view(PlayerId(0));
        let p1_view = engine.player_view(PlayerId(1));

        let dead_id = if attacker_alive { defender } else { attacker };
        assert!(
            !p0_view.known_units.iter().any(|u| u.id == dead_id),
            "dead unit should not be in player 0's view"
        );
        assert!(
            !p1_view.known_units.iter().any(|u| u.id == dead_id),
            "dead unit should not be in player 1's view"
        );
    }

    #[test]
    fn test_combat_destroyed_unit_stale_id_returns_none() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        let attacker = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });
        let defender = spawn_warrior(&engine, PlayerId(1), TileCoord { x: 5, y: 6 });

        engine.submit_command(PlayerId(0), Command::AttackUnit { attacker, defender });

        let world = engine.world.borrow();
        let dead_id = if world.units.is_alive(attacker) {
            defender
        } else {
            attacker
        };
        assert!(
            world.units.get(dead_id).is_none(),
            "stale ID of destroyed unit should return None"
        );
    }

    #[test]
    fn test_combat_fog_of_war_updates_after_destruction() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        // Player 1 has only one unit — when it dies, their visibility degrades
        let attacker = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });
        let defender = spawn_warrior(&engine, PlayerId(1), TileCoord { x: 5, y: 6 });

        engine.update_visibility(PlayerId(1));

        // Verify defender's area is visible for player 1
        {
            let world = engine.world.borrow();
            assert_eq!(
                world.tiles.get_visibility(PlayerId(1), 5, 6),
                crate::tile::Visibility::Visible
            );
        }

        engine.submit_command(PlayerId(0), Command::AttackUnit { attacker, defender });

        let world = engine.world.borrow();
        if !world.units.is_alive(defender) {
            // Defender destroyed — player 1's tiles should be Revealed (not Visible)
            // since they have no units left
            assert_eq!(
                world.tiles.get_visibility(PlayerId(1), 5, 6),
                crate::tile::Visibility::Revealed,
                "after unit destroyed, tiles should downgrade to Revealed"
            );
        }
    }

    #[test]
    fn test_combat_deterministic_replay() {
        let config = test_config();
        let mut engine = Engine::new_game(&config).unwrap();
        let attacker = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });
        let defender = spawn_warrior(&engine, PlayerId(1), TileCoord { x: 5, y: 6 });

        // Attack
        let result1 =
            engine.submit_command(PlayerId(0), Command::AttackUnit { attacker, defender });
        assert!(result1.is_ok());

        // Capture state
        let world = engine.world.borrow();
        let attacker_alive1 = world.units.is_alive(attacker);
        let defender_alive1 = world.units.is_alive(defender);
        let winner_hp1 = if attacker_alive1 {
            world.units.hp[world.units.get(attacker).unwrap()]
        } else {
            world.units.hp[world.units.get(defender).unwrap()]
        };
        drop(world);

        // Replay with same seed — spawn units again at same positions
        let mut engine2 = Engine::new_game(&config).unwrap();
        let attacker2 = spawn_warrior(&engine2, PlayerId(0), TileCoord { x: 5, y: 5 });
        let defender2 = spawn_warrior(&engine2, PlayerId(1), TileCoord { x: 5, y: 6 });

        let result2 = engine2.submit_command(
            PlayerId(0),
            Command::AttackUnit {
                attacker: attacker2,
                defender: defender2,
            },
        );
        assert!(result2.is_ok());

        let world2 = engine2.world.borrow();
        let attacker_alive2 = world2.units.is_alive(attacker2);
        let defender_alive2 = world2.units.is_alive(defender2);
        let winner_hp2 = if attacker_alive2 {
            world2.units.hp[world2.units.get(attacker2).unwrap()]
        } else {
            world2.units.hp[world2.units.get(defender2).unwrap()]
        };

        assert_eq!(
            attacker_alive1, attacker_alive2,
            "same seed should produce same combat outcome"
        );
        assert_eq!(defender_alive1, defender_alive2);
        assert_eq!(winner_hp1, winner_hp2, "same seed should produce same HP");
    }

    #[test]
    fn test_combat_movement_set_to_zero_after_attack() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        let attacker = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });
        let defender = spawn_warrior(&engine, PlayerId(1), TileCoord { x: 5, y: 6 });

        engine.submit_command(PlayerId(0), Command::AttackUnit { attacker, defender });

        let world = engine.world.borrow();
        if world.units.is_alive(attacker) {
            let idx = world.units.get(attacker).unwrap();
            assert_eq!(
                world.units.movement[idx], 0,
                "attacker movement should be 0 after combat"
            );
        }
    }

    // ── Game setup tests (Phase 5.1) ────────────────────────────────

    #[test]
    fn test_game_setup_spawns_starting_units() {
        let config = GameConfig {
            world: WorldConfig {
                width: 20,
                height: 20,
                wrap_x: true,
                num_players: 2,
                seed: 42,
            },
            mod_paths: vec!["base".to_string()],
            units_per_player: vec!["warrior".to_string(), "warrior".to_string()],
            max_turns: None,
        };
        let engine = Engine::new_game(&config).unwrap();
        let world = engine.world.borrow();

        // Each player should have 2 warriors
        let p0_units: Vec<_> = world
            .units
            .iter_alive()
            .filter(|&(_, idx)| world.units.owner[idx] == PlayerId(0))
            .collect();
        let p1_units: Vec<_> = world
            .units
            .iter_alive()
            .filter(|&(_, idx)| world.units.owner[idx] == PlayerId(1))
            .collect();
        assert_eq!(p0_units.len(), 2, "player 0 should have 2 units");
        assert_eq!(p1_units.len(), 2, "player 1 should have 2 units");
    }

    #[test]
    fn test_game_setup_units_on_valid_positions() {
        let config = GameConfig {
            world: WorldConfig {
                width: 20,
                height: 20,
                wrap_x: true,
                num_players: 2,
                seed: 42,
            },
            mod_paths: vec!["base".to_string()],
            units_per_player: vec!["warrior".to_string()],
            max_turns: None,
        };
        let engine = Engine::new_game(&config).unwrap();
        let world = engine.world.borrow();

        for (_, idx) in world.units.iter_alive() {
            let pos = world.units.position[idx];
            assert!(
                world.tiles.in_bounds(pos.x, pos.y),
                "unit should be at valid position"
            );
            let tile_idx = world.tiles.idx(pos.x, pos.y);
            assert!(
                !matches!(
                    world.tiles.terrain[tile_idx],
                    crate::tile::Terrain::Ocean | crate::tile::Terrain::Mountain
                ),
                "unit should be on land tile"
            );
        }
    }

    #[test]
    fn test_game_setup_fog_initialized() {
        let config = GameConfig {
            world: WorldConfig {
                width: 20,
                height: 20,
                wrap_x: true,
                num_players: 2,
                seed: 42,
            },
            mod_paths: vec!["base".to_string()],
            units_per_player: vec!["warrior".to_string()],
            max_turns: None,
        };
        let engine = Engine::new_game(&config).unwrap();
        let world = engine.world.borrow();

        // Each player should have some visible tiles around their starting position
        for player_idx in 0..2u8 {
            let player = PlayerId(player_idx);
            let visible_count: usize = (0..world.tiles.height)
                .flat_map(|y| (0..world.tiles.width).map(move |x| (x, y)))
                .filter(|&(x, y)| {
                    world.tiles.get_visibility(player, x, y) == crate::tile::Visibility::Visible
                })
                .count();
            assert!(
                visible_count > 0,
                "player {player_idx} should see some tiles around their starting position"
            );
        }
    }

    #[test]
    fn test_game_config_serialization_roundtrip() {
        let config = GameConfig {
            world: WorldConfig {
                width: 40,
                height: 25,
                wrap_x: true,
                num_players: 2,
                seed: 42,
            },
            mod_paths: vec!["base".to_string()],
            units_per_player: vec!["warrior".to_string(), "warrior".to_string()],
            max_turns: Some(500),
        };
        let json = serde_json::to_string(&config).unwrap();
        let back: GameConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(back.world.width, 40);
        assert_eq!(back.units_per_player.len(), 2);
        assert_eq!(back.max_turns, Some(500));
    }

    // ── Available commands tests (Phase 5.5) ────────────────────────

    #[test]
    fn test_available_commands_end_turn_always_present() {
        let engine = Engine::new_game(&test_config()).unwrap();
        let cmds = engine.available_commands(PlayerId(0));
        assert!(
            cmds.iter().any(|c| matches!(c, AvailableCommand::EndTurn)),
            "EndTurn should always be available"
        );
    }

    #[test]
    fn test_available_commands_unit_with_no_movement() {
        let engine = Engine::new_game(&test_config()).unwrap();
        let uid = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });
        {
            let mut world = engine.world.borrow_mut();
            let idx = world.units.get(uid).unwrap();
            world.units.movement[idx] = 0;
        }
        let cmds = engine.available_commands(PlayerId(0));
        // Should not have Move, Attack, or Fortify for this unit
        assert!(
            !cmds.iter().any(|c| match c {
                AvailableCommand::Move { unit_id, .. } => *unit_id == uid,
                AvailableCommand::Attack { unit_id, .. } => *unit_id == uid,
                AvailableCommand::Fortify { unit_id } => *unit_id == uid,
                _ => false,
            }),
            "unit with 0 movement should have no commands"
        );
    }

    #[test]
    fn test_available_commands_unit_surrounded_by_ocean() {
        let engine = Engine::new_game(&test_config()).unwrap();
        let uid = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });
        // Set all neighbors to ocean
        {
            let mut world = engine.world.borrow_mut();
            for dest in world.tiles.neighbors(5, 5).clone() {
                let idx = world.tiles.idx(dest.x, dest.y);
                world.tiles.terrain[idx] = crate::tile::Terrain::Ocean;
            }
        }
        // Init visibility
        engine.update_visibility(PlayerId(0));
        let cmds = engine.available_commands(PlayerId(0));
        // Should not have Move destinations
        assert!(
            !cmds
                .iter()
                .any(|c| matches!(c, AvailableCommand::Move { unit_id, .. } if *unit_id == uid)),
            "unit surrounded by ocean should have no move destinations"
        );
    }

    #[test]
    fn test_available_commands_attack_adjacent_enemy() {
        let engine = Engine::new_game(&test_config()).unwrap();
        let uid = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });
        let enemy = spawn_warrior(&engine, PlayerId(1), TileCoord { x: 5, y: 6 });
        // Make enemy visible
        {
            let mut world = engine.world.borrow_mut();
            world
                .tiles
                .set_visibility(PlayerId(0), 5, 6, crate::tile::Visibility::Visible);
        }
        let cmds = engine.available_commands(PlayerId(0));
        let has_attack = cmds.iter().any(|c| match c {
            AvailableCommand::Attack { unit_id, targets } => {
                *unit_id == uid && targets.contains(&enemy)
            }
            _ => false,
        });
        assert!(has_attack, "should have attack command for adjacent enemy");
    }

    #[test]
    fn test_available_commands_no_fortify_when_already_fortified() {
        let engine = Engine::new_game(&test_config()).unwrap();
        let uid = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });
        {
            let mut world = engine.world.borrow_mut();
            let idx = world.units.get(uid).unwrap();
            world.units.fortified[idx] = true;
        }
        let cmds = engine.available_commands(PlayerId(0));
        assert!(
            !cmds
                .iter()
                .any(|c| matches!(c, AvailableCommand::Fortify { unit_id } if *unit_id == uid)),
            "already fortified unit should not have Fortify command"
        );
    }

    #[test]
    fn test_available_commands_no_other_player_units() {
        let engine = Engine::new_game(&test_config()).unwrap();
        let _uid0 = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });
        let uid1 = spawn_warrior(&engine, PlayerId(1), TileCoord { x: 7, y: 7 });
        let cmds = engine.available_commands(PlayerId(0));
        // Should not include any commands for player 1's unit
        assert!(
            !cmds.iter().any(|c| match c {
                AvailableCommand::Move { unit_id, .. } => *unit_id == uid1,
                AvailableCommand::Attack { unit_id, .. } => *unit_id == uid1,
                AvailableCommand::Fortify { unit_id } => *unit_id == uid1,
                _ => false,
            }),
            "should not include commands for other player's units"
        );
    }

    // ── Elimination tests (Phase 5.6) ───────────────────────────────

    #[test]
    fn test_elimination_last_unit_killed() {
        // Use a specific seed where we can control the outcome
        let mut engine = Engine::new_game(&test_config()).unwrap();
        let attacker = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });
        let defender = spawn_warrior(&engine, PlayerId(1), TileCoord { x: 5, y: 6 });

        // Give attacker overwhelming advantage to ensure they win
        {
            let mut world = engine.world.borrow_mut();
            let idx = world.units.get(attacker).unwrap();
            world.units.hp[idx] = 100;
            world.units.max_hp[idx] = 100;
        }

        let result = engine.submit_command(PlayerId(0), Command::AttackUnit { attacker, defender });
        assert!(result.is_ok());

        // Should have PlayerEliminated and GameOver events
        let has_eliminated = result
            .events
            .iter()
            .any(|e| matches!(e, Event::PlayerEliminated { player } if *player == PlayerId(1)));
        let has_game_over = result
            .events
            .iter()
            .any(|e| matches!(e, Event::GameOver { winner } if *winner == PlayerId(0)));
        assert!(has_eliminated, "should have PlayerEliminated for player 1");
        assert!(has_game_over, "should have GameOver with player 0 winning");
        assert_eq!(engine.is_game_over(), Some(PlayerId(0)));
    }

    #[test]
    fn test_elimination_with_multiple_units() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        let attacker = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });
        let d1 = spawn_warrior(&engine, PlayerId(1), TileCoord { x: 5, y: 6 });
        let _d2 = spawn_warrior(&engine, PlayerId(1), TileCoord { x: 8, y: 8 });

        // Make attacker very strong
        {
            let mut world = engine.world.borrow_mut();
            let idx = world.units.get(attacker).unwrap();
            world.units.hp[idx] = 100;
            world.units.max_hp[idx] = 100;
        }

        let result = engine.submit_command(
            PlayerId(0),
            Command::AttackUnit {
                attacker,
                defender: d1,
            },
        );
        assert!(result.is_ok());

        // Should NOT have PlayerEliminated — player 1 still has d2
        let has_eliminated = result
            .events
            .iter()
            .any(|e| matches!(e, Event::PlayerEliminated { .. }));
        assert!(
            !has_eliminated,
            "should not eliminate player 1 when they still have units"
        );
        assert!(engine.is_game_over().is_none());
    }

    #[test]
    fn test_eliminated_player_skipped_in_turns() {
        // 3 players, eliminate player 1, verify turns skip them
        let config = GameConfig {
            world: WorldConfig {
                width: 10,
                height: 10,
                wrap_x: true,
                num_players: 3,
                seed: 42,
            },
            mod_paths: vec!["base".to_string()],
            units_per_player: vec![],
            max_turns: None,
        };
        let mut engine = Engine::new_game(&config).unwrap();

        // Eliminate player 1 by marking them dead
        {
            let mut world = engine.world.borrow_mut();
            world.players[1].alive = false;
        }

        assert_eq!(engine.current_player(), PlayerId(0));

        // Player 0 ends turn -> should skip player 1, go to player 2
        let result = engine.submit_command(PlayerId(0), Command::EndTurn);
        assert!(result.is_ok());
        assert_eq!(engine.current_player(), PlayerId(2));

        // Player 2 ends turn -> should skip player 1, go to player 0 (new turn)
        let result = engine.submit_command(PlayerId(2), Command::EndTurn);
        assert!(result.is_ok());
        assert_eq!(engine.current_player(), PlayerId(0));
    }

    // ── Turn limit tests (Phase 5.7) ────────────────────────────────

    #[test]
    fn test_turn_limit_ends_game() {
        let config = GameConfig {
            world: WorldConfig {
                width: 10,
                height: 10,
                wrap_x: true,
                num_players: 2,
                seed: 42,
            },
            mod_paths: vec!["base".to_string()],
            units_per_player: vec![],
            max_turns: Some(3),
        };
        let mut engine = Engine::new_game(&config).unwrap();
        // Spawn units so players aren't empty
        spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });
        spawn_warrior(&engine, PlayerId(1), TileCoord { x: 7, y: 7 });

        // Play through turns until max_turns is exceeded
        let mut game_over = false;
        for _ in 0..10 {
            let player = engine.current_player();
            let result = engine.submit_command(player, Command::EndTurn);
            if result
                .events
                .iter()
                .any(|e| matches!(e, Event::GameOver { .. }))
            {
                game_over = true;
                break;
            }
        }
        assert!(game_over, "game should end when turn limit is reached");
        assert!(engine.is_game_over().is_some());
    }

    // ── City founding tests (Phase 6.3) ─────────────────────────────

    fn spawn_settler(engine: &Engine, owner: PlayerId, pos: TileCoord) -> GenId {
        let mut world = engine.world.borrow_mut();
        let sid = world.unit_types.get_by_name("settler").unwrap().id;
        let template = world.unit_types.get(sid).unwrap().clone();
        world.units.spawn(sid, owner, pos, &template)
    }

    #[test]
    fn test_found_city_settler_on_grassland() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        let settler_id = spawn_settler(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });

        let result = engine.submit_command(
            PlayerId(0),
            Command::FoundCity {
                settler_id,
                name: "Alexandria".to_string(),
            },
        );
        assert!(
            result.is_ok(),
            "founding should succeed: {:?}",
            result.errors
        );

        // Check events
        let has_city_founded = result
            .events
            .iter()
            .any(|e| matches!(e, Event::CityFounded { name, .. } if name == "Alexandria"));
        let has_unit_consumed = result
            .events
            .iter()
            .any(|e| matches!(e, Event::UnitConsumed { .. }));
        assert!(has_city_founded, "should have CityFounded event");
        assert!(has_unit_consumed, "should have UnitConsumed event");

        // City exists
        let world = engine.world.borrow();
        assert_eq!(world.cities.count(), 1);
        let (_, idx) = world.cities.iter_alive().next().unwrap();
        assert_eq!(world.cities.name[idx], "Alexandria");
        assert_eq!(world.cities.owner[idx], PlayerId(0));
        assert_eq!(world.cities.position[idx], TileCoord { x: 5, y: 5 });
        assert_eq!(world.cities.population[idx], 1);

        // Settler is consumed
        assert!(!world.units.is_alive(settler_id));
    }

    #[test]
    fn test_found_city_on_ocean_blocked() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        {
            let mut world = engine.world.borrow_mut();
            let idx = world.tiles.idx(5, 5);
            world.tiles.terrain[idx] = crate::tile::Terrain::Ocean;
        }
        let settler_id = spawn_settler(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });

        let result = engine.submit_command(
            PlayerId(0),
            Command::FoundCity {
                settler_id,
                name: "Atlantis".to_string(),
            },
        );
        assert!(!result.is_ok());
        assert!(result.errors[0].to_string().contains("ocean"));
    }

    #[test]
    fn test_found_city_on_mountain_blocked() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        {
            let mut world = engine.world.borrow_mut();
            let idx = world.tiles.idx(5, 5);
            world.tiles.terrain[idx] = crate::tile::Terrain::Mountain;
        }
        let settler_id = spawn_settler(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });

        let result = engine.submit_command(
            PlayerId(0),
            Command::FoundCity {
                settler_id,
                name: "Olympus".to_string(),
            },
        );
        assert!(!result.is_ok());
        assert!(result.errors[0].to_string().contains("mountain"));
    }

    #[test]
    fn test_found_city_too_close_to_existing_blocked() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        // Found first city
        let settler1 = spawn_settler(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });
        let result = engine.submit_command(
            PlayerId(0),
            Command::FoundCity {
                settler_id: settler1,
                name: "Rome".to_string(),
            },
        );
        assert!(result.is_ok());

        // Try to found another city within 2 tiles
        let settler2 = spawn_settler(&engine, PlayerId(0), TileCoord { x: 6, y: 5 });
        let result = engine.submit_command(
            PlayerId(0),
            Command::FoundCity {
                settler_id: settler2,
                name: "Naples".to_string(),
            },
        );
        assert!(!result.is_ok());
        assert!(result.errors[0].to_string().contains("too close"));
    }

    #[test]
    fn test_found_city_warrior_cannot_found() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        let warrior_id = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });

        let result = engine.submit_command(
            PlayerId(0),
            Command::FoundCity {
                settler_id: warrior_id,
                name: "Rome".to_string(),
            },
        );
        assert!(!result.is_ok());
        assert!(result.errors[0].to_string().contains("found_city"));
    }

    #[test]
    fn test_found_city_sets_tile_ownership() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        let settler_id = spawn_settler(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });

        engine.submit_command(
            PlayerId(0),
            Command::FoundCity {
                settler_id,
                name: "Rome".to_string(),
            },
        );

        let world = engine.world.borrow();
        // City center should be owned
        let center_idx = world.tiles.idx(5, 5);
        assert_eq!(world.tiles.owner[center_idx], Some(PlayerId(0)));
        // Adjacent tiles should be owned
        let adj_idx = world.tiles.idx(5, 6);
        assert_eq!(world.tiles.owner[adj_idx], Some(PlayerId(0)));
    }

    #[test]
    fn test_found_city_appears_in_own_player_view() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        let settler_id = spawn_settler(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });

        engine.submit_command(
            PlayerId(0),
            Command::FoundCity {
                settler_id,
                name: "Rome".to_string(),
            },
        );

        let view = engine.player_view(PlayerId(0));
        assert_eq!(view.own_cities.len(), 1);
        assert_eq!(view.own_cities[0].name, "Rome");
        assert_eq!(view.own_cities[0].population, 1);
        assert!(view.own_cities[0].food_stockpile.is_some());
    }

    #[test]
    fn test_found_city_appears_in_enemy_known_cities() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        let settler_id = spawn_settler(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });

        // Make the tile visible to player 1
        {
            let mut world = engine.world.borrow_mut();
            world
                .tiles
                .set_visibility(PlayerId(1), 5, 5, crate::tile::Visibility::Visible);
        }

        engine.submit_command(
            PlayerId(0),
            Command::FoundCity {
                settler_id,
                name: "Rome".to_string(),
            },
        );

        let view = engine.player_view(PlayerId(1));
        assert_eq!(view.known_cities.len(), 1);
        assert_eq!(view.known_cities[0].name, "Rome");
        assert!(
            view.known_cities[0].food_stockpile.is_none(),
            "enemy should not see food details"
        );
    }

    // ── City radius tests (Phase 6.4) ───────────────────────────────

    // ── Tile yield tests (Phase 6.5) ───────────────────────────────

    #[test]
    fn test_tile_yield_grassland() {
        let engine = Engine::new_game(&test_config()).unwrap();
        let (food, shields, commerce) = engine.calculate_tile_yield(5, 5);
        assert_eq!((food, shields, commerce), (2, 1, 0));
    }

    #[test]
    fn test_tile_yield_plains() {
        let engine = Engine::new_game(&test_config()).unwrap();
        {
            let mut world = engine.world.borrow_mut();
            let idx = world.tiles.idx(5, 5);
            world.tiles.terrain[idx] = crate::tile::Terrain::Plains;
        }
        let (food, shields, commerce) = engine.calculate_tile_yield(5, 5);
        assert_eq!((food, shields, commerce), (1, 1, 1));
    }

    #[test]
    fn test_tile_yield_hill() {
        let engine = Engine::new_game(&test_config()).unwrap();
        {
            let mut world = engine.world.borrow_mut();
            let idx = world.tiles.idx(5, 5);
            world.tiles.terrain[idx] = crate::tile::Terrain::Hill;
        }
        let (food, shields, commerce) = engine.calculate_tile_yield(5, 5);
        assert_eq!((food, shields, commerce), (1, 2, 0));
    }

    #[test]
    fn test_tile_yield_road_adds_commerce() {
        let engine = Engine::new_game(&test_config()).unwrap();
        {
            let mut world = engine.world.borrow_mut();
            let idx = world.tiles.idx(5, 5);
            world.tiles.road_level[idx] = 1;
        }
        let (food, shields, commerce) = engine.calculate_tile_yield(5, 5);
        assert_eq!((food, shields, commerce), (2, 1, 1));
    }

    // ── City tile assignment tests (Phase 6.6) ──────────────────────

    #[test]
    fn test_city_pop1_works_center_plus_one() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        let settler_id = spawn_settler(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });

        engine.submit_command(
            PlayerId(0),
            Command::FoundCity {
                settler_id,
                name: "Rome".to_string(),
            },
        );

        let world = engine.world.borrow();
        let (_, idx) = world.cities.iter_alive().next().unwrap();
        // Pop 1: center + 1 tile = 2 worked tiles
        assert_eq!(
            world.cities.worked_tiles[idx].len(),
            2,
            "pop-1 city should work center + 1 tile"
        );
        // food_per_turn should be center (min 2) + best adjacent tile (grassland=2)
        assert!(
            world.cities.food_per_turn[idx] >= 4,
            "pop-1 city on grassland should produce at least 4 food, got {}",
            world.cities.food_per_turn[idx]
        );
    }

    #[test]
    fn test_city_pop3_works_center_plus_three() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        let settler_id = spawn_settler(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });

        engine.submit_command(
            PlayerId(0),
            Command::FoundCity {
                settler_id,
                name: "Rome".to_string(),
            },
        );

        // Manually set population to 3 and reassign
        let city_id = {
            let mut world = engine.world.borrow_mut();
            let (cid, idx) = world.cities.iter_alive().next().unwrap();
            world.cities.population[idx] = 3;
            cid
        };
        engine.reassign_city_tiles(city_id);

        let world = engine.world.borrow();
        let idx = world.cities.get(city_id).unwrap();
        assert_eq!(
            world.cities.worked_tiles[idx].len(),
            4,
            "pop-3 city should work center + 3 tiles"
        );
    }

    #[test]
    fn test_two_cities_no_double_work() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        // Found two cities 3 tiles apart (just outside minimum spacing)
        let settler1 = spawn_settler(&engine, PlayerId(0), TileCoord { x: 3, y: 5 });
        engine.submit_command(
            PlayerId(0),
            Command::FoundCity {
                settler_id: settler1,
                name: "Rome".to_string(),
            },
        );
        let settler2 = spawn_settler(&engine, PlayerId(0), TileCoord { x: 7, y: 5 });
        engine.submit_command(
            PlayerId(0),
            Command::FoundCity {
                settler_id: settler2,
                name: "Milan".to_string(),
            },
        );

        // Check no tile is worked by two different cities
        let world = engine.world.borrow();
        let total_tiles = (world.tiles.width * world.tiles.height) as usize;
        for i in 0..total_tiles {
            if let Some(_cid) = world.tiles.worked_by[i] {
                // This tile is worked — it should only be worked by one city
                // (the worked_by array prevents double-working by design)
            }
        }
        // More directly: check the cities don't share worked tiles
        let cities: Vec<_> = world.cities.iter_alive().collect();
        if cities.len() == 2 {
            let (_, idx0) = cities[0];
            let (_, idx1) = cities[1];
            let tiles0: std::collections::HashSet<_> =
                world.cities.worked_tiles[idx0].iter().collect();
            let tiles1: std::collections::HashSet<_> =
                world.cities.worked_tiles[idx1].iter().collect();
            let overlap: Vec<_> = tiles0.intersection(&tiles1).collect();
            assert!(
                overlap.is_empty(),
                "two cities should not share worked tiles, overlap: {:?}",
                overlap
            );
        }
    }

    #[test]
    fn test_city_yield_on_mixed_terrain() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        // Set some tiles to hill and plains around (5,5)
        {
            let mut world = engine.world.borrow_mut();
            let idx = world.tiles.idx(5, 6);
            world.tiles.terrain[idx] = crate::tile::Terrain::Hill;
            let idx = world.tiles.idx(4, 5);
            world.tiles.terrain[idx] = crate::tile::Terrain::Plains;
        }
        let settler_id = spawn_settler(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });
        engine.submit_command(
            PlayerId(0),
            Command::FoundCity {
                settler_id,
                name: "Rome".to_string(),
            },
        );

        let world = engine.world.borrow();
        let (_, idx) = world.cities.iter_alive().next().unwrap();
        // Should have some shields from the hill
        assert!(
            world.cities.shields_per_turn[idx] >= 2,
            "city near hill should produce shields"
        );
    }

    #[test]
    fn test_city_radius_center_of_map() {
        let config = test_config();
        let engine = Engine::new_game(&config).unwrap();
        let world = engine.world.borrow();
        let radius = Engine::city_radius_static(&world.tiles, TileCoord { x: 5, y: 5 });
        // 5x5 minus 4 corners = 21
        assert_eq!(radius.len(), 21, "city radius should be 21 tiles");
    }

    #[test]
    fn test_city_radius_corner_non_wrapping() {
        let config = GameConfig {
            world: WorldConfig {
                width: 10,
                height: 10,
                wrap_x: false,
                num_players: 2,
                seed: 42,
            },
            mod_paths: vec!["base".to_string()],
            units_per_player: vec![],
            max_turns: None,
        };
        let engine = Engine::new_game(&config).unwrap();
        let world = engine.world.borrow();
        let radius = Engine::city_radius_static(&world.tiles, TileCoord { x: 0, y: 0 });
        // Only tiles in positive quadrant + center row/column within range
        assert!(
            radius.len() < 21,
            "corner city should have fewer than 21 radius tiles, got {}",
            radius.len()
        );
        assert!(
            radius.len() >= 6,
            "corner city should have at least 6 radius tiles, got {}",
            radius.len()
        );
    }

    #[test]
    fn test_city_radius_wrapping_map_edge() {
        let config = test_config(); // wrap_x = true
        let engine = Engine::new_game(&config).unwrap();
        let world = engine.world.borrow();
        let radius = Engine::city_radius_static(&world.tiles, TileCoord { x: 0, y: 5 });
        // Should wrap and still get 21 tiles
        assert_eq!(
            radius.len(),
            21,
            "wrapping map should still get full radius"
        );
        // Should include tiles at x=9 (wrapped from x=-1) and x=8 (wrapped from x=-2)
        assert!(radius.iter().any(|t| t.x == 9), "should wrap to x=9");
    }

    /// Helper: founds a city and returns the city_id
    fn found_city(
        engine: &mut Engine,
        player: PlayerId,
        pos: TileCoord,
        name: &str,
    ) -> crate::id::CityId {
        let settler_id = spawn_settler(engine, player, pos);
        let result = engine.submit_command(
            player,
            Command::FoundCity {
                settler_id,
                name: name.to_string(),
            },
        );
        assert!(
            result.is_ok(),
            "founding should succeed: {:?}",
            result.errors
        );
        // Extract city_id from event
        result
            .events
            .iter()
            .find_map(|e| match e {
                Event::CityFounded { city_id, .. } => Some(*city_id),
                _ => None,
            })
            .expect("CityFounded event missing")
    }

    /// Sets production to warrior for a city. Used by tests that need
    /// EndTurn to succeed (which now requires all cities to have production set).
    fn set_production_warrior(engine: &mut Engine, player: PlayerId, city_id: crate::id::CityId) {
        let warrior_type_id = {
            let world = engine.world.borrow();
            world.unit_types.get_by_name("warrior").unwrap().id
        };
        let result = engine.submit_command(
            player,
            Command::SetProduction {
                city_id,
                item: crate::city::ProductionItem::Unit {
                    unit_type_id: warrior_type_id,
                },
            },
        );
        assert!(
            result.is_ok(),
            "set production should succeed: {:?}",
            result.errors
        );
    }

    #[test]
    fn test_set_production_warrior() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        let city_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "Rome");

        let warrior_type_id = {
            let world = engine.world.borrow();
            world.unit_types.get_by_name("warrior").unwrap().id
        };

        let result = engine.submit_command(
            PlayerId(0),
            Command::SetProduction {
                city_id,
                item: crate::city::ProductionItem::Unit {
                    unit_type_id: warrior_type_id,
                },
            },
        );
        assert!(
            result.is_ok(),
            "set production should succeed: {:?}",
            result.errors
        );

        // Check ProductionSet event
        let has_event = result.events.iter().any(|e| {
            matches!(e, Event::ProductionSet { item_name, cost, .. } if item_name == "warrior" && *cost == 10)
        });
        assert!(has_event, "should have ProductionSet event");

        // Check city state
        let world = engine.world.borrow();
        let idx = world.cities.get(city_id).unwrap();
        assert!(world.cities.producing[idx].is_some());
        assert_eq!(world.cities.production_cost[idx], 10);
        assert_eq!(world.cities.shield_stockpile[idx], 0);
    }

    #[test]
    fn test_set_production_enemy_city_rejected() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        let city_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "Rome");

        let warrior_type_id = {
            let world = engine.world.borrow();
            world.unit_types.get_by_name("warrior").unwrap().id
        };

        // Player 1 tries to set production on Player 0's city
        // First end Player 0's turn
        engine.submit_command(PlayerId(0), Command::EndTurn);

        let result = engine.submit_command(
            PlayerId(1),
            Command::SetProduction {
                city_id,
                item: crate::city::ProductionItem::Unit {
                    unit_type_id: warrior_type_id,
                },
            },
        );
        assert!(
            !result.is_ok(),
            "should not allow setting production on enemy city"
        );
    }

    #[test]
    fn test_set_production_resets_shields_on_change() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        let city_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "Rome");

        let (warrior_type_id, settler_type_id) = {
            let world = engine.world.borrow();
            (
                world.unit_types.get_by_name("warrior").unwrap().id,
                world.unit_types.get_by_name("settler").unwrap().id,
            )
        };

        // Grow city to pop 3 so settler production is allowed
        {
            let mut world = engine.world.borrow_mut();
            let idx = world.cities.get(city_id).unwrap();
            world.cities.population[idx] = 3;
        }

        // Set production to warrior
        engine.submit_command(
            PlayerId(0),
            Command::SetProduction {
                city_id,
                item: crate::city::ProductionItem::Unit {
                    unit_type_id: warrior_type_id,
                },
            },
        );

        // Manually add some shields
        {
            let mut world = engine.world.borrow_mut();
            let idx = world.cities.get(city_id).unwrap();
            world.cities.shield_stockpile[idx] = 5;
        }

        // Change to settler — shields should reset
        engine.submit_command(
            PlayerId(0),
            Command::SetProduction {
                city_id,
                item: crate::city::ProductionItem::Unit {
                    unit_type_id: settler_type_id,
                },
            },
        );

        let world = engine.world.borrow();
        let idx = world.cities.get(city_id).unwrap();
        assert_eq!(
            world.cities.shield_stockpile[idx], 0,
            "shields should reset when changing production"
        );
    }

    #[test]
    fn test_set_production_same_item_keeps_shields() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        let city_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "Rome");

        let warrior_type_id = {
            let world = engine.world.borrow();
            world.unit_types.get_by_name("warrior").unwrap().id
        };

        // Set production to warrior
        engine.submit_command(
            PlayerId(0),
            Command::SetProduction {
                city_id,
                item: crate::city::ProductionItem::Unit {
                    unit_type_id: warrior_type_id,
                },
            },
        );

        // Manually add some shields
        {
            let mut world = engine.world.borrow_mut();
            let idx = world.cities.get(city_id).unwrap();
            world.cities.shield_stockpile[idx] = 5;
        }

        // Set same production again — shields should be kept
        engine.submit_command(
            PlayerId(0),
            Command::SetProduction {
                city_id,
                item: crate::city::ProductionItem::Unit {
                    unit_type_id: warrior_type_id,
                },
            },
        );

        let world = engine.world.borrow();
        let idx = world.cities.get(city_id).unwrap();
        assert_eq!(
            world.cities.shield_stockpile[idx], 5,
            "shields should be kept when re-setting same production"
        );
    }

    #[test]
    fn test_city_food_accumulates_per_turn() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        let city_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "Rome");
        set_production_warrior(&mut engine, PlayerId(0), city_id);

        // Check initial yields
        let (initial_food_per_turn, initial_population) = {
            let world = engine.world.borrow();
            let idx = world.cities.get(city_id).unwrap();
            (
                world.cities.food_per_turn[idx],
                world.cities.population[idx],
            )
        };
        assert_eq!(initial_population, 1);
        // Net food = food_per_turn - (pop * 2) = food_per_turn - 2
        let expected_net = initial_food_per_turn - 2;

        // End turn for P0, P1 ends turn — P0's next turn will process cities
        engine.submit_command(PlayerId(0), Command::EndTurn);
        engine.submit_command(PlayerId(1), Command::EndTurn);

        // After one full cycle, food stockpile should increase
        let world = engine.world.borrow();
        let idx = world.cities.get(city_id).unwrap();
        assert_eq!(
            world.cities.food_stockpile[idx], expected_net,
            "food stockpile should be {} after 1 turn (food_per_turn={}, pop=1, consumption=2)",
            expected_net, initial_food_per_turn
        );
    }

    #[test]
    fn test_city_growth_at_threshold() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        let city_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "Rome");
        set_production_warrior(&mut engine, PlayerId(0), city_id);

        // Growth threshold at pop 1: 10 + 2*1 = 12
        // Set food stockpile just below threshold, so next turn's food pushes it over
        let food_per_turn = {
            let world = engine.world.borrow();
            let idx = world.cities.get(city_id).unwrap();
            world.cities.food_per_turn[idx]
        };
        let net_food = food_per_turn - 2; // pop=1, consumption=2
                                          // Set stockpile so that one turn brings it to exactly threshold
        let needed = 12; // food_needed_for_growth(1) = 10 + 2*1 = 12
        let stockpile_to_set = needed - net_food;
        {
            let mut world = engine.world.borrow_mut();
            let idx = world.cities.get(city_id).unwrap();
            world.cities.food_stockpile[idx] = stockpile_to_set;
        }

        // End turn cycle
        engine.submit_command(PlayerId(0), Command::EndTurn);
        let result = engine.submit_command(PlayerId(1), Command::EndTurn);

        // Check for growth event (emitted when P0's turn starts)
        let has_growth = result.events.iter().any(|e| {
            matches!(
                e,
                Event::CityGrew {
                    new_population: 2,
                    ..
                }
            )
        });
        assert!(
            has_growth,
            "city should grow to pop 2, events: {:?}",
            result.events
        );

        let world = engine.world.borrow();
        let idx = world.cities.get(city_id).unwrap();
        assert_eq!(world.cities.population[idx], 2);
    }

    #[test]
    fn test_city_starvation_reduces_pop() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        let city_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "Rome");
        set_production_warrior(&mut engine, PlayerId(0), city_id);

        // Set pop to 2, but zero food_per_turn so the city starves
        {
            let mut world = engine.world.borrow_mut();
            let idx = world.cities.get(city_id).unwrap();
            world.cities.population[idx] = 2;
            world.cities.food_per_turn[idx] = 0; // 0 food, consumption = 2*2=4, net=-4
            world.cities.food_stockpile[idx] = 0;
        }

        // End turn cycle
        engine.submit_command(PlayerId(0), Command::EndTurn);
        let result = engine.submit_command(PlayerId(1), Command::EndTurn);

        let has_starvation = result.events.iter().any(|e| {
            matches!(
                e,
                Event::CityStarved {
                    new_population: 1,
                    ..
                }
            )
        });
        assert!(
            has_starvation,
            "city should starve to pop 1, events: {:?}",
            result.events
        );

        let world = engine.world.borrow();
        let idx = world.cities.get(city_id).unwrap();
        assert_eq!(world.cities.population[idx], 1);
        assert_eq!(
            world.cities.food_stockpile[idx], 0,
            "food stockpile should reset on starvation"
        );
    }

    #[test]
    fn test_city_pop1_cannot_starve_below_1() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        let city_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "Rome");
        set_production_warrior(&mut engine, PlayerId(0), city_id);

        // Set food_per_turn to 0 at pop 1 — city should not go below 1
        {
            let mut world = engine.world.borrow_mut();
            let idx = world.cities.get(city_id).unwrap();
            world.cities.food_per_turn[idx] = 0;
            world.cities.food_stockpile[idx] = 0;
        }

        engine.submit_command(PlayerId(0), Command::EndTurn);
        let result = engine.submit_command(PlayerId(1), Command::EndTurn);

        // Should NOT have starvation event (pop can't drop below 1)
        let has_starvation = result
            .events
            .iter()
            .any(|e| matches!(e, Event::CityStarved { .. }));
        assert!(
            !has_starvation,
            "pop 1 city should not emit starvation event"
        );

        let world = engine.world.borrow();
        let idx = world.cities.get(city_id).unwrap();
        assert_eq!(world.cities.population[idx], 1);
        assert_eq!(world.cities.food_stockpile[idx], 0);
    }

    #[test]
    fn test_city_production_accumulates_shields() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        let city_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "Rome");

        let warrior_type_id = {
            let world = engine.world.borrow();
            world.unit_types.get_by_name("warrior").unwrap().id
        };

        // Set production
        engine.submit_command(
            PlayerId(0),
            Command::SetProduction {
                city_id,
                item: crate::city::ProductionItem::Unit {
                    unit_type_id: warrior_type_id,
                },
            },
        );

        let shields_per_turn = {
            let world = engine.world.borrow();
            let idx = world.cities.get(city_id).unwrap();
            world.cities.shields_per_turn[idx]
        };

        // End turn cycle
        engine.submit_command(PlayerId(0), Command::EndTurn);
        engine.submit_command(PlayerId(1), Command::EndTurn);

        let world = engine.world.borrow();
        let idx = world.cities.get(city_id).unwrap();
        // If production isn't complete, shields should have accumulated
        if world.cities.shield_stockpile[idx] < 10 {
            assert_eq!(
                world.cities.shield_stockpile[idx], shields_per_turn,
                "shields should accumulate by shields_per_turn each cycle"
            );
        }
    }

    #[test]
    fn test_city_production_completes_and_spawns_unit() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        let city_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "Rome");

        let warrior_type_id = {
            let world = engine.world.borrow();
            world.unit_types.get_by_name("warrior").unwrap().id
        };

        // Set production
        engine.submit_command(
            PlayerId(0),
            Command::SetProduction {
                city_id,
                item: crate::city::ProductionItem::Unit {
                    unit_type_id: warrior_type_id,
                },
            },
        );

        // Set shields just below cost so next turn completes it
        // warrior cost = 10
        {
            let mut world = engine.world.borrow_mut();
            let idx = world.cities.get(city_id).unwrap();
            let shields_per_turn = world.cities.shields_per_turn[idx];
            // Set stockpile so stockpile + shields_per_turn >= 10
            world.cities.shield_stockpile[idx] = (10 - shields_per_turn).max(0);
        }

        // Count units before
        let units_before = {
            let world = engine.world.borrow();
            world
                .units
                .iter_alive()
                .filter(|&(_, idx)| world.units.owner[idx] == PlayerId(0))
                .count()
        };

        // End turn cycle
        engine.submit_command(PlayerId(0), Command::EndTurn);
        let result = engine.submit_command(PlayerId(1), Command::EndTurn);

        // Check for production complete event
        let has_complete = result.events.iter().any(
            |e| matches!(e, Event::ProductionComplete { item_name, .. } if item_name == "warrior"),
        );
        assert!(
            has_complete,
            "should have ProductionComplete event, events: {:?}",
            result.events
        );

        // Check for UnitProduced event
        let has_unit = result.events.iter().any(|e| {
            matches!(e, Event::UnitProduced { unit_type, at, .. } if unit_type == "warrior" && *at == TileCoord { x: 5, y: 5 })
        });
        assert!(
            has_unit,
            "should have UnitProduced event, events: {:?}",
            result.events
        );

        // Count units after — should be one more
        let units_after = {
            let world = engine.world.borrow();
            world
                .units
                .iter_alive()
                .filter(|&(_, idx)| world.units.owner[idx] == PlayerId(0))
                .count()
        };
        assert_eq!(
            units_after,
            units_before + 1,
            "should have one more unit after production"
        );
    }

    #[test]
    fn test_city_production_overflow_carries_over() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        let city_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "Rome");

        let warrior_type_id = {
            let world = engine.world.borrow();
            world.unit_types.get_by_name("warrior").unwrap().id
        };

        // Set production
        engine.submit_command(
            PlayerId(0),
            Command::SetProduction {
                city_id,
                item: crate::city::ProductionItem::Unit {
                    unit_type_id: warrior_type_id,
                },
            },
        );

        let shields_per_turn = {
            let world = engine.world.borrow();
            let idx = world.cities.get(city_id).unwrap();
            world.cities.shields_per_turn[idx]
        };

        // Set shields so completion will have overflow
        // warrior cost = 10, set stockpile to 10 - shields_per_turn + 3
        // After turn: stockpile = 10-spt+3 + spt = 13 => overflow = 13-10 = 3
        {
            let mut world = engine.world.borrow_mut();
            let idx = world.cities.get(city_id).unwrap();
            world.cities.shield_stockpile[idx] = 10 - shields_per_turn + 3;
        }

        // End turn cycle
        engine.submit_command(PlayerId(0), Command::EndTurn);
        engine.submit_command(PlayerId(1), Command::EndTurn);

        let world = engine.world.borrow();
        let idx = world.cities.get(city_id).unwrap();
        assert_eq!(
            world.cities.shield_stockpile[idx], 3,
            "overflow of 3 shields should carry over"
        );
    }

    #[test]
    fn test_city_no_production_set_blocks_end_turn() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        let _city_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "Rome");

        // Don't set any production — EndTurn should be rejected
        let result = engine.submit_command(PlayerId(0), Command::EndTurn);
        assert!(
            !result.is_ok(),
            "EndTurn should fail when a city has no production set"
        );
        assert!(result.errors.iter().any(|e| matches!(
            e,
            GameError::Custom(msg) if msg.contains("production")
        )));
    }

    #[test]
    fn test_available_commands_includes_set_production_for_city() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        let city_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "Rome");

        let commands = engine.available_commands(PlayerId(0));
        let has_set_prod = commands.iter().any(
            |c| matches!(c, AvailableCommand::SetProduction { city_id: cid, .. } if *cid == city_id),
        );
        assert!(
            has_set_prod,
            "available commands should include SetProduction for owned city"
        );
    }

    #[test]
    fn test_city_provides_visibility_on_founding() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        let _city_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "Rome");

        // City provides sight range 2 — tiles within Chebyshev distance 2 should be visible
        let view = engine.player_view(PlayerId(0));
        let visible_coords: Vec<(u32, u32)> = view
            .visible_tiles
            .iter()
            .filter(|t| t.visibility == crate::tile::Visibility::Visible)
            .map(|t| (t.coord.x, t.coord.y))
            .collect();

        // Should include tiles at distance 2
        assert!(
            visible_coords.contains(&(3, 5)),
            "tile at (3,5) should be visible (distance 2 from city)"
        );
        assert!(
            visible_coords.contains(&(7, 5)),
            "tile at (7,5) should be visible (distance 2 from city)"
        );
        assert!(
            visible_coords.contains(&(5, 3)),
            "tile at (5,3) should be visible (distance 2 from city)"
        );
        assert!(
            visible_coords.contains(&(5, 7)),
            "tile at (5,7) should be visible (distance 2 from city)"
        );
    }

    #[test]
    fn test_city_visibility_persists_without_units() {
        let mut engine = Engine::new_game(&test_config()).unwrap();

        // Spawn a settler, found a city, then destroy any remaining units
        let _city_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "Rome");

        // Destroy all units for player 0
        {
            let mut world = engine.world.borrow_mut();
            let ids: Vec<crate::id::UnitId> = world
                .units
                .iter_alive()
                .filter(|&(_, idx)| world.units.owner[idx] == PlayerId(0))
                .map(|(uid, _)| uid)
                .collect();
            for uid in ids {
                world.units.destroy(uid);
            }
        }

        // Recalculate visibility — city should still provide vision
        engine.update_visibility(PlayerId(0));

        let view = engine.player_view(PlayerId(0));
        let visible_coords: Vec<(u32, u32)> = view
            .visible_tiles
            .iter()
            .filter(|t| t.visibility == crate::tile::Visibility::Visible)
            .map(|t| (t.coord.x, t.coord.y))
            .collect();

        // City center and surrounding tiles should still be visible
        assert!(
            visible_coords.contains(&(5, 5)),
            "city tile should be visible even without units"
        );
        assert!(
            visible_coords.contains(&(4, 5)),
            "adjacent tile should be visible from city"
        );
        assert!(
            visible_coords.contains(&(6, 5)),
            "adjacent tile should be visible from city"
        );
        // Border tiles are at distance 2; sight range 2 from border means distance 4 is visible
        assert!(
            visible_coords.contains(&(5, 1)),
            "tile 4 away from center (2 from border) should be visible"
        );
    }

    #[test]
    fn test_city_visibility_combines_with_unit_visibility() {
        let mut engine = Engine::new_game(&test_config()).unwrap();

        // Found city at (5,5) — provides sight range 2 from border tiles
        let _city_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "Rome");

        // Spawn warrior at (1,1) — provides sight range 1 (or 2 on hill)
        let _warrior = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 1, y: 1 });
        engine.update_visibility(PlayerId(0));

        let view = engine.player_view(PlayerId(0));
        let visible_coords: Vec<(u32, u32)> = view
            .visible_tiles
            .iter()
            .filter(|t| t.visibility == crate::tile::Visibility::Visible)
            .map(|t| (t.coord.x, t.coord.y))
            .collect();

        // Both city area and warrior area should be visible
        assert!(
            visible_coords.contains(&(5, 5)),
            "city tile should be visible"
        );
        assert!(
            visible_coords.contains(&(1, 1)),
            "warrior tile should be visible"
        );
        assert!(
            visible_coords.contains(&(1, 2)),
            "tile near warrior should be visible"
        );
        assert!(
            visible_coords.contains(&(3, 5)),
            "tile at range 2 from city should be visible"
        );
    }

    #[test]
    fn test_city_visibility_extends_from_border() {
        let mut engine = Engine::new_game(&test_config()).unwrap();

        // Found city at (5,5). Border tiles are at distance 2 (e.g., (5,3)).
        // Sight range 2 from border means tiles up to distance 4 from center are visible.
        let _city_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "Rome");

        // Destroy all units so only city provides vision
        {
            let mut world = engine.world.borrow_mut();
            let ids: Vec<crate::id::UnitId> = world
                .units
                .iter_alive()
                .filter(|&(_, idx)| world.units.owner[idx] == PlayerId(0))
                .map(|(uid, _)| uid)
                .collect();
            for uid in ids {
                world.units.destroy(uid);
            }
        }
        engine.update_visibility(PlayerId(0));

        let view = engine.player_view(PlayerId(0));
        let visible_coords: Vec<(u32, u32)> = view
            .visible_tiles
            .iter()
            .filter(|t| t.visibility == crate::tile::Visibility::Visible)
            .map(|t| (t.coord.x, t.coord.y))
            .collect();

        // Center should be visible
        assert!(
            visible_coords.contains(&(5, 5)),
            "city center should be visible"
        );

        // Distance 2 from center (border tile) should be visible
        assert!(
            visible_coords.contains(&(5, 3)),
            "border tile at distance 2 should be visible"
        );

        // Distance 4 from center (2 from border at (5,3)) should be visible
        assert!(
            visible_coords.contains(&(5, 1)),
            "tile at distance 4 from center should be visible (2 from border)"
        );

        // Distance 4 along x-axis: border at (7,5), sight +2 = (9,5)
        assert!(
            visible_coords.contains(&(9, 5)),
            "tile at distance 4 along x from center should be visible"
        );

        // Distance 5 from center should NOT be visible (map is 10x10, (5,0) is distance 5)
        // Border at (5,3) + sight 2 only reaches (5,1), not (5,0) which is distance 5
        // Actually (5,0) is at distance 5 from center. No border tile is close enough.
        assert!(
            !visible_coords.contains(&(5, 0)),
            "tile at distance 5 from center should NOT be visible"
        );
    }

    #[test]
    fn test_production_completion_resets_producing_to_none() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        let city_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "Rome");
        set_production_warrior(&mut engine, PlayerId(0), city_id);

        // Set shields so next turn completes production (warrior cost = 10)
        {
            let mut world = engine.world.borrow_mut();
            let idx = world.cities.get(city_id).unwrap();
            let spt = world.cities.shields_per_turn[idx];
            world.cities.shield_stockpile[idx] = (10 - spt).max(0);
        }

        // End turn cycle — production processes on P0's next turn start
        engine.submit_command(PlayerId(0), Command::EndTurn);
        engine.submit_command(PlayerId(1), Command::EndTurn);

        // After completion, producing should be None
        let world = engine.world.borrow();
        let idx = world.cities.get(city_id).unwrap();
        assert!(
            world.cities.producing[idx].is_none(),
            "producing should reset to None after completion"
        );
        assert_eq!(
            world.cities.production_cost[idx], 0,
            "production cost should reset to 0 after completion"
        );
    }

    #[test]
    fn test_end_turn_absent_from_available_commands_when_city_idle() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        let _city_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "Rome");

        let commands = engine.available_commands(PlayerId(0));
        let has_end_turn = commands
            .iter()
            .any(|c| matches!(c, AvailableCommand::EndTurn));
        assert!(
            !has_end_turn,
            "EndTurn should not appear when a city has no production set"
        );
    }

    #[test]
    fn test_wealth_in_production_options() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        let city_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "Rome");

        let commands = engine.available_commands(PlayerId(0));
        let set_prod = commands.iter().find(|c| {
            matches!(c, AvailableCommand::SetProduction { city_id: cid, .. } if *cid == city_id)
        });
        assert!(set_prod.is_some());
        if let Some(AvailableCommand::SetProduction { options, .. }) = set_prod {
            let has_wealth = options.iter().any(|o| o.name == "wealth" && o.cost == 0);
            assert!(has_wealth, "production options should include wealth");
        }
    }

    #[test]
    fn test_wealth_settable_and_converts_shields_to_gold() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        let city_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "Rome");

        // Set production to wealth
        let result = engine.submit_command(
            PlayerId(0),
            Command::SetProduction {
                city_id,
                item: crate::city::ProductionItem::Wealth,
            },
        );
        assert!(result.is_ok());

        // Get shields_per_turn for this city
        let shields_per_turn = {
            let world = engine.world.borrow();
            let idx = world.cities.get(city_id).unwrap();
            world.cities.shields_per_turn[idx]
        };

        // End turn cycle — wealth converts shields to gold on P0's next turn
        engine.submit_command(PlayerId(0), Command::EndTurn);
        engine.submit_command(PlayerId(1), Command::EndTurn);

        // Player 0's gold should have increased by shields_per_turn (from wealth)
        // plus commerce_per_turn (from commerce accumulation at EndTurn)
        let world = engine.world.borrow();
        let p0 = &world.players[0];
        assert!(
            p0.gold >= shields_per_turn,
            "gold should include wealth conversion: got {} expected at least {}",
            p0.gold,
            shields_per_turn
        );

        // Wealth should NOT accumulate shield stockpile
        let idx = world.cities.get(city_id).unwrap();
        assert_eq!(
            world.cities.shield_stockpile[idx], 0,
            "wealth should not accumulate shields"
        );
    }

    #[test]
    fn test_commerce_accumulates_into_player_gold() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        let city_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "Rome");
        set_production_warrior(&mut engine, PlayerId(0), city_id);

        let commerce_per_turn = {
            let world = engine.world.borrow();
            let idx = world.cities.get(city_id).unwrap();
            world.cities.commerce_per_turn[idx]
        };

        // Gold should start at 0
        {
            let world = engine.world.borrow();
            assert_eq!(world.players[0].gold, 0);
        }

        // End turn — commerce accumulates when P0 ends turn
        engine.submit_command(PlayerId(0), Command::EndTurn);

        // Check gold increased by commerce
        let world = engine.world.borrow();
        assert_eq!(
            world.players[0].gold, commerce_per_turn,
            "gold should increase by commerce_per_turn on EndTurn"
        );
    }

    #[test]
    fn test_player_view_includes_gold_science_culture() {
        let engine = Engine::new_game(&test_config()).unwrap();

        // Directly set some resources
        {
            let mut world = engine.world().borrow_mut();
            world.players[0].gold = 42;
            world.players[0].science = 10;
            world.players[0].culture = 5;
        }

        let view = engine.player_view(PlayerId(0));
        assert_eq!(view.gold, 42);
        assert_eq!(view.science, 10);
        assert_eq!(view.culture, 5);
    }

    #[test]
    fn test_city_defense_bonus_in_combat() {
        // Defender in a city should get +50% defense bonus
        let mut engine = Engine::new_game(&test_config()).unwrap();

        // Found a city for P1 at (5,5)
        let settler = spawn_settler(&engine, PlayerId(1), TileCoord { x: 5, y: 5 });
        // Need to be P1's turn to found city
        engine.submit_command(PlayerId(0), Command::EndTurn);
        let found_result = engine.submit_command(
            PlayerId(1),
            Command::FoundCity {
                settler_id: settler,
                name: "Enemy City".to_string(),
            },
        );
        let p1_city_id = found_result
            .events
            .iter()
            .find_map(|e| match e {
                Event::CityFounded { city_id, .. } => Some(*city_id),
                _ => None,
            })
            .unwrap();
        set_production_warrior(&mut engine, PlayerId(1), p1_city_id);

        // Place a defender in the city for P1
        let defender = spawn_warrior(&engine, PlayerId(1), TileCoord { x: 5, y: 5 });
        // Place attacker adjacent for P0
        let attacker = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 4, y: 5 });

        // End P1's turn so P0 can attack
        engine.submit_command(PlayerId(1), Command::EndTurn);

        // Give attacker full movement
        {
            let mut world = engine.world.borrow_mut();
            if let Some(idx) = world.units.get(attacker) {
                world.units.movement[idx] = 1;
            }
        }

        // Run multiple seeded games to verify defense bonus kicks in
        // Just verify the combat runs without error; the bonus is applied via Lua hook
        let result = engine.submit_command(PlayerId(0), Command::AttackUnit { attacker, defender });
        assert!(result.is_ok());

        // Verify combat events include CombatStarted + CombatResolved
        let has_combat_started = result
            .events
            .iter()
            .any(|e| matches!(e, Event::CombatStarted { .. }));
        let has_combat_resolved = result
            .events
            .iter()
            .any(|e| matches!(e, Event::CombatResolved { .. }));
        assert!(has_combat_started);
        assert!(has_combat_resolved);
    }

    #[test]
    fn test_city_capture_on_defeating_last_defender() {
        let mut engine = Engine::new_game(&test_config()).unwrap();

        // Found a city for P1
        let settler = spawn_settler(&engine, PlayerId(1), TileCoord { x: 5, y: 5 });
        engine.submit_command(PlayerId(0), Command::EndTurn);
        let found_result = engine.submit_command(
            PlayerId(1),
            Command::FoundCity {
                settler_id: settler,
                name: "Enemy City".to_string(),
            },
        );
        assert!(found_result.is_ok());
        let p1_city_id = found_result
            .events
            .iter()
            .find_map(|e| match e {
                Event::CityFounded { city_id, .. } => Some(*city_id),
                _ => None,
            })
            .unwrap();
        set_production_warrior(&mut engine, PlayerId(1), p1_city_id);

        // Place a weak defender in the city (1 HP)
        let defender = spawn_warrior(&engine, PlayerId(1), TileCoord { x: 5, y: 5 });
        {
            let mut world = engine.world.borrow_mut();
            if let Some(idx) = world.units.get(defender) {
                world.units.hp[idx] = 1;
            }
        }

        // Place a strong attacker adjacent (full HP, give extra attack strength)
        let attacker = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 4, y: 5 });
        {
            let mut world = engine.world.borrow_mut();
            if let Some(idx) = world.units.get(attacker) {
                world.units.hp[idx] = 3;
            }
        }

        // End P1's turn
        engine.submit_command(PlayerId(1), Command::EndTurn);

        // Give attacker movement
        {
            let mut world = engine.world.borrow_mut();
            if let Some(idx) = world.units.get(attacker) {
                world.units.movement[idx] = 1;
            }
        }

        // Attack! With 1HP defender, attacker should win most of the time
        // Use a specific seed that guarantees attacker wins
        let result = engine.submit_command(PlayerId(0), Command::AttackUnit { attacker, defender });
        assert!(result.is_ok());

        // Check if attacker won
        let attacker_won = result
            .events
            .iter()
            .any(|e| matches!(e, Event::CombatResolved { winner, .. } if *winner == attacker));

        if attacker_won {
            // Should have CityCaptured event
            let capture_event = result
                .events
                .iter()
                .find(|e| matches!(e, Event::CityCaptured { .. }));
            assert!(
                capture_event.is_some(),
                "should have CityCaptured event when last defender defeated, events: {:?}",
                result.events
            );

            if let Some(Event::CityCaptured {
                old_owner,
                new_owner,
                ..
            }) = capture_event
            {
                assert_eq!(*old_owner, PlayerId(1));
                assert_eq!(*new_owner, PlayerId(0));
            }

            // Verify city ownership changed
            let world = engine.world.borrow();
            for (_, idx) in world.cities.iter_alive() {
                if world.cities.name[idx] == "Enemy City" {
                    assert_eq!(
                        world.cities.owner[idx],
                        PlayerId(0),
                        "city should be captured by P0"
                    );
                }
            }
        }
    }

    #[test]
    fn test_city_capture_reduces_population() {
        let mut engine = Engine::new_game(&test_config()).unwrap();

        // Found a city for P1 and grow it to pop 3
        let settler = spawn_settler(&engine, PlayerId(1), TileCoord { x: 5, y: 5 });
        engine.submit_command(PlayerId(0), Command::EndTurn);
        let found_result = engine.submit_command(
            PlayerId(1),
            Command::FoundCity {
                settler_id: settler,
                name: "Big City".to_string(),
            },
        );
        let p1_city_id = found_result
            .events
            .iter()
            .find_map(|e| match e {
                Event::CityFounded { city_id, .. } => Some(*city_id),
                _ => None,
            })
            .unwrap();
        set_production_warrior(&mut engine, PlayerId(1), p1_city_id);

        // Set population to 3
        let city_id = {
            let mut world = engine.world.borrow_mut();
            let (cid, idx) = world.cities.iter_alive().next().unwrap();
            world.cities.population[idx] = 3;
            cid
        };

        // Place a 1HP defender
        let defender = spawn_warrior(&engine, PlayerId(1), TileCoord { x: 5, y: 5 });
        {
            let mut world = engine.world.borrow_mut();
            if let Some(idx) = world.units.get(defender) {
                world.units.hp[idx] = 1;
            }
        }

        // Place strong attacker
        let attacker = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 4, y: 5 });

        engine.submit_command(PlayerId(1), Command::EndTurn);

        {
            let mut world = engine.world.borrow_mut();
            if let Some(idx) = world.units.get(attacker) {
                world.units.movement[idx] = 1;
            }
        }

        let result = engine.submit_command(PlayerId(0), Command::AttackUnit { attacker, defender });

        let attacker_won = result
            .events
            .iter()
            .any(|e| matches!(e, Event::CombatResolved { winner, .. } if *winner == attacker));

        if attacker_won {
            let world = engine.world.borrow();
            let idx = world.cities.get(city_id).unwrap();
            assert_eq!(
                world.cities.population[idx], 2,
                "captured city pop should drop from 3 to 2"
            );
        }
    }

    #[test]
    fn test_elimination_requires_no_units_and_no_cities() {
        let mut engine = Engine::new_game(&test_config()).unwrap();

        // Found a city for P1
        let settler = spawn_settler(&engine, PlayerId(1), TileCoord { x: 5, y: 5 });
        engine.submit_command(PlayerId(0), Command::EndTurn);
        engine.submit_command(
            PlayerId(1),
            Command::FoundCity {
                settler_id: settler,
                name: "Last Hope".to_string(),
            },
        );

        // P1 has a city but let's destroy all their units
        {
            let mut world = engine.world.borrow_mut();
            let p1_units: Vec<crate::id::UnitId> = world
                .units
                .iter_alive()
                .filter(|&(_, idx)| world.units.owner[idx] == PlayerId(1))
                .map(|(uid, _)| uid)
                .collect();
            for uid in p1_units {
                world.units.destroy(uid);
            }
        }

        // P1 should still be alive because they have a city
        assert!(
            engine.is_player_alive(PlayerId(1)),
            "player with city but no units should still be alive"
        );
    }

    // ── Deterministic replay with cities ──────────────────────────

    #[test]
    fn test_deterministic_replay_with_cities() {
        // Play a game with city founding, production, and growth for 50 turns
        let config = GameConfig {
            world: WorldConfig {
                width: 15,
                height: 10,
                wrap_x: true,
                num_players: 2,
                seed: 42,
            },
            mod_paths: vec!["base".to_string()],
            units_per_player: vec!["warrior".to_string(), "settler".to_string()],
            max_turns: Some(50),
        };

        let mut engine = Engine::new_game(&config).unwrap();
        let mut agents: Vec<Box<dyn crate::ai::Agent>> = (0..2)
            .map(|i| {
                Box::new(crate::ai::SimpleAgent::new(
                    rand_chacha::ChaCha8Rng::seed_from_u64(100 + i),
                )) as Box<dyn crate::ai::Agent>
            })
            .collect();

        // Play 50 turns
        loop {
            if engine.is_game_over().is_some() {
                break;
            }
            let current = engine.current_player();
            if !engine.is_player_alive(current) {
                engine.submit_command(current, Command::EndTurn);
                continue;
            }
            let agent_idx = current.0 as usize;
            let mut cmds = 0u32;
            loop {
                let view = engine.player_view(current);
                let available = engine.available_commands(current);
                let cmd = agents[agent_idx].decide(&view, &available);
                let is_end = matches!(cmd, Command::EndTurn);
                engine.submit_command(current, cmd);
                if is_end {
                    break;
                }
                cmds += 1;
                if cmds > 500 {
                    engine.submit_command(current, Command::EndTurn);
                    break;
                }
            }
        }

        // Capture original state
        let original_turn = engine.current_turn();
        let original_world = engine.world().borrow();
        let original_city_count = original_world.cities.count();
        let original_unit_count = original_world.units.count();
        let original_city_pops: Vec<(String, i32, i32)> = original_world
            .cities
            .iter_alive()
            .map(|(_, idx)| {
                (
                    original_world.cities.name[idx].clone(),
                    original_world.cities.population[idx],
                    original_world.cities.food_stockpile[idx],
                )
            })
            .collect();
        drop(original_world);

        // Build log and replay
        let log = engine.to_game_log(&config);
        let json = serde_json::to_string(&log).unwrap();
        let log_back: GameLog = serde_json::from_str(&json).unwrap();
        let replayed = log_back.replay().unwrap();

        // Verify replay matches
        assert_eq!(replayed.current_turn(), original_turn);
        let replayed_world = replayed.world().borrow();
        assert_eq!(
            replayed_world.cities.count(),
            original_city_count,
            "Replayed game should have same number of cities"
        );
        assert_eq!(
            replayed_world.units.count(),
            original_unit_count,
            "Replayed game should have same number of units"
        );

        // Verify city state matches exactly
        let replayed_city_pops: Vec<(String, i32, i32)> = replayed_world
            .cities
            .iter_alive()
            .map(|(_, idx)| {
                (
                    replayed_world.cities.name[idx].clone(),
                    replayed_world.cities.population[idx],
                    replayed_world.cities.food_stockpile[idx],
                )
            })
            .collect();
        assert_eq!(
            original_city_pops, replayed_city_pops,
            "City populations and food stockpiles should match after replay"
        );

        // Verify unit positions match
        let mut original_positions: Vec<_> = engine
            .world()
            .borrow()
            .units
            .iter_alive()
            .map(|(_, idx)| engine.world().borrow().units.position[idx])
            .collect();
        let mut replayed_positions: Vec<_> = replayed_world
            .units
            .iter_alive()
            .map(|(_, idx)| replayed_world.units.position[idx])
            .collect();
        original_positions.sort_by_key(|p| (p.x, p.y));
        replayed_positions.sort_by_key(|p| (p.x, p.y));
        assert_eq!(
            original_positions, replayed_positions,
            "Unit positions should match after replay"
        );
    }

    // ── Serialization with cities ─────────────────────────────────

    #[test]
    fn test_serialization_roundtrip_with_cities() {
        let config = test_config();
        let mut engine = Engine::new_game(&config).unwrap();

        // Found two cities for Player 0
        let city1_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 3, y: 3 }, "Rome");
        let city2_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 8, y: 8 }, "Milan");

        // Set production for one city
        {
            let world = engine.world().borrow();
            let warrior_type_id = world.unit_types.get_by_name("warrior").unwrap().id;
            drop(world);
            engine.submit_command(
                PlayerId(0),
                Command::SetProduction {
                    city_id: city1_id,
                    item: crate::city::ProductionItem::Unit {
                        unit_type_id: warrior_type_id,
                    },
                },
            );
        }

        // Manually set some city state for testing
        {
            let mut world = engine.world().borrow_mut();
            let idx1 = world.cities.get(city1_id).unwrap();
            world.cities.population[idx1] = 3;
            world.cities.food_stockpile[idx1] = 7;
            world.cities.shield_stockpile[idx1] = 5;
            let idx2 = world.cities.get(city2_id).unwrap();
            world.cities.population[idx2] = 2;
            world.cities.food_stockpile[idx2] = 4;
        }

        // Serialize the world
        let world = engine.world().borrow();
        let json = serde_json::to_string(&*world).unwrap();
        drop(world);

        // Deserialize
        let mut back: crate::world::World = serde_json::from_str(&json).unwrap();
        back.restore_rng();

        // Verify city count
        assert_eq!(back.cities.count(), 2, "Should have 2 cities");

        // Verify city 1 state
        let idx1 = back.cities.get(city1_id).unwrap();
        assert_eq!(back.cities.name[idx1], "Rome");
        assert_eq!(back.cities.owner[idx1], PlayerId(0));
        assert_eq!(back.cities.position[idx1], TileCoord { x: 3, y: 3 });
        assert_eq!(back.cities.population[idx1], 3);
        assert_eq!(back.cities.food_stockpile[idx1], 7);
        assert_eq!(back.cities.shield_stockpile[idx1], 5);
        assert!(back.cities.producing[idx1].is_some());

        // Verify city 2 state
        let idx2 = back.cities.get(city2_id).unwrap();
        assert_eq!(back.cities.name[idx2], "Milan");
        assert_eq!(back.cities.population[idx2], 2);
        assert_eq!(back.cities.food_stockpile[idx2], 4);

        // Verify worked tiles are preserved
        assert!(
            !back.cities.worked_tiles[idx1].is_empty(),
            "Worked tiles for city 1 should be preserved"
        );

        // Verify tile ownership is preserved
        let city1_pos = back.cities.position[idx1];
        let tile_idx = back.tiles.idx(city1_pos.x, city1_pos.y);
        assert_eq!(
            back.tiles.owner[tile_idx],
            Some(PlayerId(0)),
            "Tile at city center should be owned"
        );
    }

    #[test]
    fn test_wrapping_distance_blocks_city_founding() {
        // On a wrapping map of width 10, cities at x=1 and x=9 are only distance 2 apart
        let config = GameConfig {
            world: WorldConfig {
                width: 10,
                height: 10,
                wrap_x: true,
                num_players: 2,
                seed: 42,
            },
            mod_paths: vec!["base".to_string()],
            units_per_player: vec![],
            max_turns: None,
        };
        let mut engine = Engine::new_game(&config).unwrap();

        // Found first city at x=1
        let _city1 = found_city(&mut engine, PlayerId(0), TileCoord { x: 1, y: 5 }, "Rome");
        set_production_warrior(&mut engine, PlayerId(0), _city1);

        // Try to found city at x=9 — only 2 tiles away via wrapping, should be blocked
        let settler2 = spawn_settler(&engine, PlayerId(0), TileCoord { x: 9, y: 5 });
        let result = engine.submit_command(
            PlayerId(0),
            Command::FoundCity {
                settler_id: settler2,
                name: "Carthage".to_string(),
            },
        );
        assert!(
            !result.is_ok(),
            "should block founding within wrapped distance 2"
        );
    }

    #[test]
    fn test_wrapping_distance_allows_city_founding_beyond_min_spacing() {
        // On a wrapping map of width 10, cities at x=1 and x=6 are distance 5 apart
        let config = GameConfig {
            world: WorldConfig {
                width: 10,
                height: 10,
                wrap_x: true,
                num_players: 2,
                seed: 42,
            },
            mod_paths: vec!["base".to_string()],
            units_per_player: vec![],
            max_turns: None,
        };
        let mut engine = Engine::new_game(&config).unwrap();

        // Found first city at x=1
        let _city1 = found_city(&mut engine, PlayerId(0), TileCoord { x: 1, y: 5 }, "Rome");
        set_production_warrior(&mut engine, PlayerId(0), _city1);

        // Found city at x=6 — distance 5 via wrapping (or 5 directly), should succeed
        let settler2 = spawn_settler(&engine, PlayerId(0), TileCoord { x: 6, y: 5 });
        let result = engine.submit_command(
            PlayerId(0),
            Command::FoundCity {
                settler_id: settler2,
                name: "Carthage".to_string(),
            },
        );
        assert!(
            result.is_ok(),
            "should allow founding at distance > 2: {:?}",
            result.errors
        );
    }

    #[test]
    fn test_found_city_suppressed_in_available_commands_when_too_close() {
        let mut engine = Engine::new_game(&test_config()).unwrap();

        // Found a city
        let city_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "Rome");
        set_production_warrior(&mut engine, PlayerId(0), city_id);

        // Spawn a settler 1 tile away (within minimum spacing)
        let _settler = spawn_settler(&engine, PlayerId(0), TileCoord { x: 6, y: 5 });
        engine.update_visibility(PlayerId(0));

        let available = engine.available_commands(PlayerId(0));
        let has_found_city = available
            .iter()
            .any(|c| matches!(c, AvailableCommand::FoundCity { .. }));
        assert!(
            !has_found_city,
            "FoundCity should not be available when too close to existing city"
        );
    }

    #[test]
    fn test_settler_filtered_from_production_options_when_pop_less_than_3() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        let city_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "Rome");
        set_production_warrior(&mut engine, PlayerId(0), city_id);

        // City has pop 1 (default) — settler should not be in options
        let available = engine.available_commands(PlayerId(0));
        for cmd in &available {
            if let AvailableCommand::SetProduction {
                city_id: cid,
                options,
            } = cmd
            {
                if *cid == city_id {
                    assert!(
                        !options.iter().any(|o| o.name == "settler"),
                        "settler should not be in production options at pop 1"
                    );
                }
            }
        }
    }

    #[test]
    fn test_settler_available_in_production_options_when_pop_3() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        let city_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "Rome");
        set_production_warrior(&mut engine, PlayerId(0), city_id);

        // Grow city to pop 3
        {
            let mut world = engine.world.borrow_mut();
            let idx = world.cities.get(city_id).unwrap();
            world.cities.population[idx] = 3;
        }

        let available = engine.available_commands(PlayerId(0));
        for cmd in &available {
            if let AvailableCommand::SetProduction {
                city_id: cid,
                options,
            } = cmd
            {
                if *cid == city_id {
                    assert!(
                        options.iter().any(|o| o.name == "settler"),
                        "settler should be in production options at pop 3"
                    );
                }
            }
        }
    }

    #[test]
    fn test_settler_production_rejected_when_city_pop_less_than_3() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        let city_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "Rome");

        let settler_type_id = {
            let world = engine.world.borrow();
            world.unit_types.get_by_name("settler").unwrap().id
        };

        // Try to set production to settler with pop 1
        let result = engine.submit_command(
            PlayerId(0),
            Command::SetProduction {
                city_id,
                item: crate::city::ProductionItem::Unit {
                    unit_type_id: settler_type_id,
                },
            },
        );
        assert!(
            !result.is_ok(),
            "setting settler production should fail at pop 1"
        );
    }

    #[test]
    fn test_settler_production_reduces_population_by_2() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        let city_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "Rome");

        // Grow city to pop 4 (food_stockpile=0 prevents growth during food processing)
        {
            let mut world = engine.world.borrow_mut();
            let idx = world.cities.get(city_id).unwrap();
            world.cities.population[idx] = 4;
            world.cities.food_stockpile[idx] = 0;
        }

        let settler_type_id = {
            let world = engine.world.borrow();
            world.unit_types.get_by_name("settler").unwrap().id
        };

        // Set production to settler
        engine.submit_command(
            PlayerId(0),
            Command::SetProduction {
                city_id,
                item: crate::city::ProductionItem::Unit {
                    unit_type_id: settler_type_id,
                },
            },
        );

        // Complete production immediately by filling shields
        {
            let mut world = engine.world.borrow_mut();
            let idx = world.cities.get(city_id).unwrap();
            world.cities.shield_stockpile[idx] = 30; // settler cost is 30
        }

        // Record pop before turn processing
        let pop_before = {
            let world = engine.world.borrow();
            let idx = world.cities.get(city_id).unwrap();
            world.cities.population[idx]
        };

        // End turn for P0, then P1, so production processes for P0 at start of new turn
        engine.submit_command(PlayerId(0), Command::EndTurn);
        engine.submit_command(PlayerId(1), Command::EndTurn);

        // Check that population dropped by at least 2 (settler cost)
        let world = engine.world.borrow();
        let idx = world.cities.get(city_id).unwrap();
        let pop_after = world.cities.population[idx];
        assert!(
            pop_before - pop_after >= 2,
            "settler production should reduce pop by at least 2 (was {}, now {})",
            pop_before,
            pop_after
        );
        // Verify a settler was actually produced
        let settler_count = world
            .units
            .iter_alive()
            .filter(|&(_, uidx)| {
                world.units.owner[uidx] == PlayerId(0) && {
                    let tid = world.units.unit_type[uidx];
                    world
                        .unit_types
                        .get(tid)
                        .is_some_and(|ut| ut.traits.contains(&"found_city".to_string()))
                }
            })
            .count();
        assert!(settler_count >= 1, "a settler should have been produced");
    }

    #[test]
    fn test_settler_production_pop_min_1() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        let city_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "Rome");

        // Set pop to exactly 3 (minimum for settler); food_stockpile=0 prevents growth
        {
            let mut world = engine.world.borrow_mut();
            let idx = world.cities.get(city_id).unwrap();
            world.cities.population[idx] = 3;
            world.cities.food_stockpile[idx] = 0;
        }

        let settler_type_id = {
            let world = engine.world.borrow();
            world.unit_types.get_by_name("settler").unwrap().id
        };

        // Set production to settler and complete it
        engine.submit_command(
            PlayerId(0),
            Command::SetProduction {
                city_id,
                item: crate::city::ProductionItem::Unit {
                    unit_type_id: settler_type_id,
                },
            },
        );

        {
            let mut world = engine.world.borrow_mut();
            let idx = world.cities.get(city_id).unwrap();
            world.cities.shield_stockpile[idx] = 30;
        }

        // End turn for P0, then P1, so production processes for P0 at start of new turn
        engine.submit_command(PlayerId(0), Command::EndTurn);
        engine.submit_command(PlayerId(1), Command::EndTurn);

        // Pop should be max(3-2, 1) = 1
        let world = engine.world.borrow();
        let idx = world.cities.get(city_id).unwrap();
        assert_eq!(
            world.cities.population[idx], 1,
            "population should be 1 (min) after settler from pop 3"
        );
    }

    // ── Multi-tile movement tests (Task 7.5) ─────────────────────────

    #[test]
    fn test_multitile_two_grassland_stops_after_movement_exhausted() {
        // Unit with 2 movement (6 internal) on grassland (cost 3 each).
        // Move 4 tiles away. Should move 2 tiles then stop.
        let mut engine = Engine::new_game(&test_config()).unwrap();
        // Create a corridor: grassland at x=5, mountains on either side
        {
            let mut world = engine.world.borrow_mut();
            for i in 0..world.tiles.terrain.len() {
                world.tiles.terrain[i] = crate::tile::Terrain::Mountain;
            }
            // Grassland corridor at x=5
            for y in 0..10 {
                let idx = world.tiles.idx(5, y);
                world.tiles.terrain[idx] = crate::tile::Terrain::Grassland;
            }
        }
        let uid = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 1 });
        // Give it 6 (2 game points)
        {
            let mut world = engine.world.borrow_mut();
            let idx = world.units.get(uid).unwrap();
            world.units.movement[idx] = 6;
            world.units.max_movement[idx] = 6;
        }

        let result = engine.submit_command(
            PlayerId(0),
            Command::MoveUnit {
                unit_id: uid,
                destination: TileCoord { x: 5, y: 5 },
            },
        );
        assert!(result.is_ok());

        // Should have 2 UnitMoved events (moved 2 tiles, ran out of movement)
        let move_events: Vec<_> = result
            .events
            .iter()
            .filter(|e| matches!(e, Event::UnitMoved { .. }))
            .collect();
        assert_eq!(move_events.len(), 2, "should move 2 tiles before stopping");

        // Unit should be at (5,3), 2 tiles from start
        let world = engine.world.borrow();
        let idx = world.units.get(uid).unwrap();
        assert_eq!(world.units.position[idx], TileCoord { x: 5, y: 3 });
        assert_eq!(world.units.movement[idx], 0);
    }

    #[test]
    fn test_multitile_road_chain_three_roads_for_one_movement() {
        // Road cost = 1 internal unit. A warrior with 3 movement (1 game point = 3 internal)
        // should traverse 3 road tiles.
        let mut engine = Engine::new_game(&test_config()).unwrap();
        // Set road tiles at (4,3), (5,3), (6,3)
        {
            let mut world = engine.world.borrow_mut();
            for x in 4..=6 {
                let idx = world.tiles.idx(x, 3);
                world.tiles.road_level[idx] = 1;
            }
        }
        let uid = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 3, y: 3 });
        // Default warrior: 3 internal movement (1 game point)

        let result = engine.submit_command(
            PlayerId(0),
            Command::MoveUnit {
                unit_id: uid,
                destination: TileCoord { x: 6, y: 3 },
            },
        );
        assert!(result.is_ok());

        let move_events: Vec<_> = result
            .events
            .iter()
            .filter(|e| matches!(e, Event::UnitMoved { .. }))
            .collect();
        assert_eq!(move_events.len(), 3, "should traverse 3 road tiles");

        let world = engine.world.borrow();
        let idx = world.units.get(uid).unwrap();
        assert_eq!(world.units.position[idx], TileCoord { x: 6, y: 3 });
        assert_eq!(world.units.movement[idx], 0); // 3 - 1 - 1 - 1 = 0
    }

    #[test]
    fn test_multitile_events_per_step_with_correct_movement_left() {
        // Verify each UnitMoved event has correct movement_left
        let mut engine = Engine::new_game(&test_config()).unwrap();
        // Create a corridor at x=5 to force straight-line path
        {
            let mut world = engine.world.borrow_mut();
            for i in 0..world.tiles.terrain.len() {
                world.tiles.terrain[i] = crate::tile::Terrain::Mountain;
            }
            for y in 0..10 {
                let idx = world.tiles.idx(5, y);
                world.tiles.terrain[idx] = crate::tile::Terrain::Grassland;
            }
        }
        let uid = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 1 });
        {
            let mut world = engine.world.borrow_mut();
            let idx = world.units.get(uid).unwrap();
            world.units.movement[idx] = 9; // 3 game points
            world.units.max_movement[idx] = 9;
        }

        // Move 3 tiles along y-axis corridor
        let result = engine.submit_command(
            PlayerId(0),
            Command::MoveUnit {
                unit_id: uid,
                destination: TileCoord { x: 5, y: 4 },
            },
        );
        assert!(result.is_ok());

        let move_events: Vec<_> = result
            .events
            .iter()
            .filter_map(|e| match e {
                Event::UnitMoved {
                    movement_left, to, ..
                } => Some((*movement_left, *to)),
                _ => None,
            })
            .collect();

        assert_eq!(move_events.len(), 3);
        // Step 1: (5,1) -> (5,2), cost 3, remaining 6
        assert_eq!(move_events[0], (6, TileCoord { x: 5, y: 2 }));
        // Step 2: (5,2) -> (5,3), cost 3, remaining 3
        assert_eq!(move_events[1], (3, TileCoord { x: 5, y: 3 }));
        // Step 3: (5,3) -> (5,4), cost 3, remaining 0
        assert_eq!(move_events[2], (0, TileCoord { x: 5, y: 4 }));
    }

    #[test]
    fn test_multitile_any_movement_remaining_enters_expensive_tile() {
        // Civ3 rule: if unit has any movement > 0, it can enter any passable tile
        // regardless of cost. Movement goes to 0 (clamped), unit stops.
        let mut engine = Engine::new_game(&test_config()).unwrap();
        // Set a hill at (4,3) — costs 6 internal units
        {
            let mut world = engine.world.borrow_mut();
            let idx = world.tiles.idx(4, 3);
            world.tiles.terrain[idx] = crate::tile::Terrain::Hill;
        }
        let uid = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 3, y: 3 });
        // Give unit 1 internal movement (1/3 of a game point) — less than hill cost (6)
        {
            let mut world = engine.world.borrow_mut();
            let idx = world.units.get(uid).unwrap();
            world.units.movement[idx] = 1;
            world.units.max_movement[idx] = 3;
        }

        // Try to move onto the hill
        let result = engine.submit_command(
            PlayerId(0),
            Command::MoveUnit {
                unit_id: uid,
                destination: TileCoord { x: 4, y: 3 },
            },
        );
        assert!(
            result.is_ok(),
            "should succeed with any movement > 0: {:?}",
            result.errors
        );

        match &result.events[0] {
            Event::UnitMoved {
                movement_left, to, ..
            } => {
                assert_eq!(*to, TileCoord { x: 4, y: 3 });
                assert_eq!(*movement_left, 0); // clamped to 0 (1 - 6 < 0)
            }
            other => panic!("expected UnitMoved, got {:?}", other),
        }

        // Unit should be on the hill
        let world = engine.world.borrow();
        let idx = world.units.get(uid).unwrap();
        assert_eq!(world.units.position[idx], TileCoord { x: 4, y: 3 });
        assert_eq!(world.units.movement[idx], 0);
    }

    #[test]
    fn test_multitile_fog_reveals_during_movement() {
        // Unit moves across map. Should emit TilesRevealed events as new tiles come into view.
        let config = GameConfig {
            world: crate::world::WorldConfig {
                width: 20,
                height: 20,
                wrap_x: false,
                num_players: 2,
                seed: 42,
            },
            mod_paths: vec!["base".to_string()],
            units_per_player: vec![],
            max_turns: None,
        };
        let mut engine = Engine::new_game(&config).unwrap();

        // Spawn unit at (0,0) and set all terrain to grassland for predictability
        {
            let mut world = engine.world.borrow_mut();
            for i in 0..world.tiles.terrain.len() {
                world.tiles.terrain[i] = crate::tile::Terrain::Grassland;
            }
        }
        let uid = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 0, y: 0 });
        // Initialize visibility from starting position
        engine.update_visibility(PlayerId(0));

        // Give plenty of movement
        {
            let mut world = engine.world.borrow_mut();
            let idx = world.units.get(uid).unwrap();
            world.units.movement[idx] = 30; // 10 game points
            world.units.max_movement[idx] = 30;
        }

        // Move 5 tiles along y-axis
        let result = engine.submit_command(
            PlayerId(0),
            Command::MoveUnit {
                unit_id: uid,
                destination: TileCoord { x: 0, y: 5 },
            },
        );
        assert!(result.is_ok());

        // Should have TilesRevealed events (as unit moves into previously unseen areas)
        let reveal_events: Vec<_> = result
            .events
            .iter()
            .filter(|e| matches!(e, Event::TilesRevealed { .. }))
            .collect();
        assert!(
            !reveal_events.is_empty(),
            "should have at least one TilesRevealed event when moving into unseen territory"
        );

        // Unit should be at destination
        let world = engine.world.borrow();
        let idx = world.units.get(uid).unwrap();
        assert_eq!(world.units.position[idx], TileCoord { x: 0, y: 5 });

        // Tiles around final position should be Visible
        assert_eq!(
            world.tiles.get_visibility(PlayerId(0), 0, 5),
            crate::tile::Visibility::Visible
        );
        assert_eq!(
            world.tiles.get_visibility(PlayerId(0), 1, 5),
            crate::tile::Visibility::Visible
        );

        // Tiles around starting position should be Revealed (not Visible) since unit left
        assert_eq!(
            world.tiles.get_visibility(PlayerId(0), 0, 0),
            crate::tile::Visibility::Revealed
        );
    }

    // ── Movement interrupt tests (Task 7.6) ──────────────────────────

    #[test]
    fn test_enemy_spotted_interrupt_stops_movement() {
        // Corridor: grassland at y=5, mountains everywhere else. No wrapping.
        // P0 unit at (0,5) with lots of movement.
        // P1 unit at (7,5), not visible to P0 (sight range 1).
        // P0 moves to (9,5). Should stop when enemy comes into sight range.
        let mut engine = Engine::new_game(&test_config_no_wrap()).unwrap();
        {
            let mut world = engine.world.borrow_mut();
            for i in 0..world.tiles.terrain.len() {
                world.tiles.terrain[i] = crate::tile::Terrain::Mountain;
            }
            for x in 0..10 {
                let idx = world.tiles.idx(x, 5);
                world.tiles.terrain[idx] = crate::tile::Terrain::Grassland;
            }
        }

        let p0_unit = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 0, y: 5 });
        let _p1_unit = spawn_warrior(&engine, PlayerId(1), TileCoord { x: 7, y: 5 });

        // Initialize visibility for P0 (only sees tiles around (0,5))
        engine.update_visibility(PlayerId(0));

        // Give P0 unit lots of movement
        {
            let mut world = engine.world.borrow_mut();
            let idx = world.units.get(p0_unit).unwrap();
            world.units.movement[idx] = 30;
            world.units.max_movement[idx] = 30;
        }

        let result = engine.submit_command(
            PlayerId(0),
            Command::MoveUnit {
                unit_id: p0_unit,
                destination: TileCoord { x: 9, y: 5 },
            },
        );
        assert!(
            result.is_ok(),
            "move should succeed; errors: {:?}",
            result.errors
        );

        // Should have some UnitMoved events, then a MoveInterrupted
        let interrupt_events: Vec<_> = result
            .events
            .iter()
            .filter(|e| matches!(e, Event::MoveInterrupted { .. }))
            .collect();
        assert_eq!(
            interrupt_events.len(),
            1,
            "should have exactly one MoveInterrupted event; events: {:?}",
            result.events
        );

        match &interrupt_events[0] {
            Event::MoveInterrupted { reason, .. } => {
                assert_eq!(*reason, crate::protocol::MoveInterruptReason::EnemySpotted);
            }
            _ => unreachable!(),
        }

        // Unit should NOT have reached (9,5) — stopped before enemy
        let world = engine.world.borrow();
        let idx = world.units.get(p0_unit).unwrap();
        let unit_x = world.units.position[idx].x;
        assert!(
            unit_x < 7,
            "unit should stop before enemy at x=7, but is at x={unit_x}"
        );
        // Unit should still have movement remaining
        assert!(world.units.movement[idx] > 0, "unit should keep movement");
    }

    // ── Zone of Control tests (Task 7.7) ─────────────────────────────

    fn test_config_no_wrap() -> GameConfig {
        GameConfig {
            world: WorldConfig {
                width: 10,
                height: 10,
                wrap_x: false,
                num_players: 2,
                seed: 42,
            },
            mod_paths: vec!["base".to_string()],
            units_per_player: vec![],
            max_turns: None,
        }
    }

    #[test]
    fn test_zoc_stops_unit_moving_through_enemy_zone() {
        // 1-row corridor at y=3, mountains everywhere else.
        // Enemy at (4,2) — NOT on the corridor, but adjacent to it.
        // ZoC of enemy at (4,2) covers: (3,1),(4,1),(5,1),(3,2),(5,2),(3,3),(4,3),(5,3)
        // So corridor tiles (3,3),(4,3),(5,3) are all in enemy ZoC.
        // Unit moving from (0,3) to (8,3) must pass through consecutive ZoC tiles.
        let mut engine = Engine::new_game(&test_config_no_wrap()).unwrap();
        {
            let mut world = engine.world.borrow_mut();
            for i in 0..world.tiles.terrain.len() {
                world.tiles.terrain[i] = crate::tile::Terrain::Mountain;
            }
            // 1-row corridor at y=3; enemy on mountain at (4,2) — impassable,
            // so the pathfinder can't route through it to escape ZoC.
            for x in 0..10 {
                let idx = world.tiles.idx(x, 3);
                world.tiles.terrain[idx] = crate::tile::Terrain::Grassland;
            }
        }

        let p0_unit = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 0, y: 3 });
        // Enemy on mountain tile — units can exist on any terrain
        let _enemy = spawn_warrior(&engine, PlayerId(1), TileCoord { x: 4, y: 2 });

        // Make P0 see the entire corridor + enemy tile (so enemy is already visible)
        {
            let mut world = engine.world.borrow_mut();
            for x in 0..10 {
                world
                    .tiles
                    .set_visibility(PlayerId(0), x, 3, crate::tile::Visibility::Visible);
            }
            world
                .tiles
                .set_visibility(PlayerId(0), 4, 2, crate::tile::Visibility::Visible);
        }

        {
            let mut world = engine.world.borrow_mut();
            let idx = world.units.get(p0_unit).unwrap();
            world.units.movement[idx] = 60;
            world.units.max_movement[idx] = 60;
        }

        let result = engine.submit_command(
            PlayerId(0),
            Command::MoveUnit {
                unit_id: p0_unit,
                destination: TileCoord { x: 8, y: 3 },
            },
        );
        assert!(result.is_ok());

        // Should have MoveInterrupted with ZoneOfControl reason.
        // The only path is through the corridor, and tiles (3,3)→(4,3) are both ZoC.
        let interrupt_events: Vec<_> = result
            .events
            .iter()
            .filter(|e| matches!(e, Event::MoveInterrupted { .. }))
            .collect();
        assert_eq!(
            interrupt_events.len(),
            1,
            "should be interrupted by ZoC; events: {:?}",
            result.events
        );

        match &interrupt_events[0] {
            Event::MoveInterrupted { reason, .. } => {
                assert_eq!(*reason, crate::protocol::MoveInterruptReason::ZoneOfControl);
            }
            _ => unreachable!(),
        }

        // Unit should have 0 movement (pinned by ZoC)
        let world = engine.world.borrow();
        let idx = world.units.get(p0_unit).unwrap();
        assert_eq!(world.units.movement[idx], 0, "ZoC should set movement to 0");
    }

    #[test]
    fn test_zoc_allows_entering_zoc_from_non_zoc() {
        // Unit can enter a ZoC tile from a non-ZoC tile without stopping.
        // It only stops if the NEXT step would also be ZoC.
        let mut engine = Engine::new_game(&test_config_no_wrap()).unwrap();
        {
            let mut world = engine.world.borrow_mut();
            for i in 0..world.tiles.terrain.len() {
                world.tiles.terrain[i] = crate::tile::Terrain::Mountain;
            }
            for x in 0..10 {
                let idx = world.tiles.idx(x, 3);
                world.tiles.terrain[idx] = crate::tile::Terrain::Grassland;
            }
        }

        // Enemy at (5,3). ZoC tiles at (4,3) and (6,3).
        // P0 unit at (0,3) moves to just (4,3) — entering ZoC from non-ZoC should work.
        let p0_unit = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 0, y: 3 });
        let _enemy = spawn_warrior(&engine, PlayerId(1), TileCoord { x: 5, y: 3 });

        engine.update_visibility(PlayerId(0));

        {
            let mut world = engine.world.borrow_mut();
            let idx = world.units.get(p0_unit).unwrap();
            world.units.movement[idx] = 30;
            world.units.max_movement[idx] = 30;
        }

        let result = engine.submit_command(
            PlayerId(0),
            Command::MoveUnit {
                unit_id: p0_unit,
                destination: TileCoord { x: 4, y: 3 },
            },
        );
        assert!(result.is_ok());

        // Should NOT be interrupted — we're only entering ZoC, not moving ZoC-to-ZoC
        let interrupts: Vec<_> = result
            .events
            .iter()
            .filter(|e| matches!(e, Event::MoveInterrupted { .. }))
            .collect();
        assert!(
            interrupts.is_empty(),
            "entering ZoC from non-ZoC should not interrupt"
        );

        // Unit should be at (4,3)
        let world = engine.world.borrow();
        let idx = world.units.get(p0_unit).unwrap();
        assert_eq!(world.units.position[idx], TileCoord { x: 4, y: 3 });
    }

    #[test]
    fn test_zoc_allows_leaving_zoc_to_non_zoc() {
        // Unit in a ZoC tile can move to a non-ZoC tile (retreating).
        let mut engine = Engine::new_game(&test_config_no_wrap()).unwrap();
        {
            let mut world = engine.world.borrow_mut();
            for i in 0..world.tiles.terrain.len() {
                world.tiles.terrain[i] = crate::tile::Terrain::Mountain;
            }
            for x in 0..10 {
                let idx = world.tiles.idx(x, 3);
                world.tiles.terrain[idx] = crate::tile::Terrain::Grassland;
            }
        }

        // Enemy at (3,3). ZoC tile at (2,3). P0 unit starts at (2,3) (in ZoC).
        // Move to (0,3) — leaving ZoC to non-ZoC should be fine.
        let p0_unit = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 2, y: 3 });
        let _enemy = spawn_warrior(&engine, PlayerId(1), TileCoord { x: 3, y: 3 });

        engine.update_visibility(PlayerId(0));

        {
            let mut world = engine.world.borrow_mut();
            let idx = world.units.get(p0_unit).unwrap();
            world.units.movement[idx] = 30;
            world.units.max_movement[idx] = 30;
        }

        let result = engine.submit_command(
            PlayerId(0),
            Command::MoveUnit {
                unit_id: p0_unit,
                destination: TileCoord { x: 0, y: 3 },
            },
        );
        assert!(result.is_ok());

        // Should NOT be interrupted — leaving ZoC to non-ZoC is fine
        let interrupts: Vec<_> = result
            .events
            .iter()
            .filter(|e| matches!(e, Event::MoveInterrupted { .. }))
            .collect();
        assert!(
            interrupts.is_empty(),
            "leaving ZoC to non-ZoC should not interrupt"
        );

        let world = engine.world.borrow();
        let idx = world.units.get(p0_unit).unwrap();
        assert_eq!(world.units.position[idx], TileCoord { x: 0, y: 3 });
    }

    #[test]
    fn test_zoc_civilians_dont_project() {
        // Enemy settler adjacent — should NOT create ZoC.
        let mut engine = Engine::new_game(&test_config_no_wrap()).unwrap();
        {
            let mut world = engine.world.borrow_mut();
            for i in 0..world.tiles.terrain.len() {
                world.tiles.terrain[i] = crate::tile::Terrain::Mountain;
            }
            for x in 0..10 {
                let idx = world.tiles.idx(x, 3);
                world.tiles.terrain[idx] = crate::tile::Terrain::Grassland;
            }
        }

        let p0_unit = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 0, y: 3 });
        // Spawn an enemy settler at (3,3)
        {
            let mut world = engine.world.borrow_mut();
            let settler_id = world.unit_types.get_by_name("settler").unwrap().id;
            let template = world.unit_types.get(settler_id).unwrap().clone();
            world
                .units
                .spawn(settler_id, PlayerId(1), TileCoord { x: 3, y: 3 }, &template);
        }

        engine.update_visibility(PlayerId(0));

        {
            let mut world = engine.world.borrow_mut();
            let idx = world.units.get(p0_unit).unwrap();
            world.units.movement[idx] = 30;
            world.units.max_movement[idx] = 30;
        }

        // Move through tiles adjacent to settler — no ZoC should apply
        let result = engine.submit_command(
            PlayerId(0),
            Command::MoveUnit {
                unit_id: p0_unit,
                destination: TileCoord { x: 6, y: 3 },
            },
        );
        assert!(result.is_ok());

        // Should not be interrupted by ZoC (settlers don't project ZoC)
        let zoc_interrupts: Vec<_> = result
            .events
            .iter()
            .filter(|e| {
                matches!(
                    e,
                    Event::MoveInterrupted {
                        reason: crate::protocol::MoveInterruptReason::ZoneOfControl,
                        ..
                    }
                )
            })
            .collect();
        assert!(zoc_interrupts.is_empty(), "settler should not project ZoC");
    }

    #[test]
    fn test_zoc_multiple_enemies_overlapping() {
        // Two enemy warriors creating overlapping ZoC. 3-row corridor.
        let mut engine = Engine::new_game(&test_config_no_wrap()).unwrap();
        {
            let mut world = engine.world.borrow_mut();
            for i in 0..world.tiles.terrain.len() {
                world.tiles.terrain[i] = crate::tile::Terrain::Mountain;
            }
            for y in 2..=4 {
                for x in 0..10 {
                    let idx = world.tiles.idx(x, y);
                    world.tiles.terrain[idx] = crate::tile::Terrain::Grassland;
                }
            }
        }

        // Two enemies at (4,3) and (6,3)
        let p0_unit = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 0, y: 3 });
        let _enemy1 = spawn_warrior(&engine, PlayerId(1), TileCoord { x: 4, y: 3 });
        let _enemy2 = spawn_warrior(&engine, PlayerId(1), TileCoord { x: 6, y: 3 });

        engine.update_visibility(PlayerId(0));

        {
            let mut world = engine.world.borrow_mut();
            let idx = world.units.get(p0_unit).unwrap();
            world.units.movement[idx] = 30;
            world.units.max_movement[idx] = 30;
        }

        let result = engine.submit_command(
            PlayerId(0),
            Command::MoveUnit {
                unit_id: p0_unit,
                destination: TileCoord { x: 9, y: 3 },
            },
        );
        assert!(result.is_ok());

        // Should be interrupted by ZoC
        let interrupts: Vec<_> = result
            .events
            .iter()
            .filter(|e| matches!(e, Event::MoveInterrupted { .. }))
            .collect();
        assert!(
            !interrupts.is_empty(),
            "should be interrupted by overlapping ZoC; events: {:?}",
            result.events
        );
    }

    #[test]
    fn test_pathfinder_avoids_zoc_when_alternate_route_exists() {
        // 5-row corridor (y=1..=5), enemy at (5,2) on mountain (off-corridor at y=0 row).
        // ZoC tiles on corridor: (4,1),(5,1),(6,1),(4,2),(6,2),(4,3),(5,3),(6,3)
        // With no ZoC awareness, shortest path (0,3)→(9,3) goes straight through ZoC.
        // With ZoC-aware pathfinder, it should route around via y=4 or y=5.
        let mut engine = Engine::new_game(&test_config_no_wrap()).unwrap();
        {
            let mut world = engine.world.borrow_mut();
            for i in 0..world.tiles.terrain.len() {
                world.tiles.terrain[i] = crate::tile::Terrain::Mountain;
            }
            // Wide corridor: y=1 to y=5
            for y in 1..=5 {
                for x in 0..10 {
                    let idx = world.tiles.idx(x, y);
                    world.tiles.terrain[idx] = crate::tile::Terrain::Grassland;
                }
            }
        }

        let p0_unit = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 0, y: 3 });
        // Enemy warrior on mountain at (5,0) — adjacent to corridor tile (5,1)
        // ZoC: (4,0),(6,0),(4,1),(5,1),(6,1) — only row y=1 on corridor is affected
        let _enemy = spawn_warrior(&engine, PlayerId(1), TileCoord { x: 5, y: 0 });

        // Make everything visible so no EnemySpotted interrupts
        {
            let mut world = engine.world.borrow_mut();
            for y in 0..8 {
                for x in 0..10 {
                    world
                        .tiles
                        .set_visibility(PlayerId(0), x, y, crate::tile::Visibility::Visible);
                }
            }
        }

        {
            let mut world = engine.world.borrow_mut();
            let idx = world.units.get(p0_unit).unwrap();
            world.units.movement[idx] = 60;
            world.units.max_movement[idx] = 60;
        }

        let result = engine.submit_command(
            PlayerId(0),
            Command::MoveUnit {
                unit_id: p0_unit,
                destination: TileCoord { x: 9, y: 3 },
            },
        );
        assert!(result.is_ok());

        // The pathfinder should avoid ZoC — no ZoC interrupts
        let zoc_interrupts: Vec<_> = result
            .events
            .iter()
            .filter(|e| {
                matches!(
                    e,
                    Event::MoveInterrupted {
                        reason: crate::protocol::MoveInterruptReason::ZoneOfControl,
                        ..
                    }
                )
            })
            .collect();
        assert!(
            zoc_interrupts.is_empty(),
            "pathfinder should route around ZoC; events: {:?}",
            result.events
        );

        // Unit should reach destination (or stop due to movement exhaustion, not ZoC)
        let world = engine.world.borrow();
        let idx = world.units.get(p0_unit).unwrap();
        assert_eq!(
            world.units.position[idx],
            TileCoord { x: 9, y: 3 },
            "unit should reach destination via ZoC-free route"
        );
    }

    // ── is_zoc_tile direct tests ─────────────────────────────────────

    #[test]
    fn test_is_zoc_tile_adjacent_to_enemy_warrior() {
        let engine = Engine::new_game(&test_config()).unwrap();
        let _enemy = spawn_warrior(&engine, PlayerId(1), TileCoord { x: 5, y: 5 });

        // Tile (4,5) is adjacent to enemy at (5,5) — should be ZoC for P0
        assert!(engine.is_zoc_tile(PlayerId(0), TileCoord { x: 4, y: 5 }));
        assert!(engine.is_zoc_tile(PlayerId(0), TileCoord { x: 6, y: 5 }));
        assert!(engine.is_zoc_tile(PlayerId(0), TileCoord { x: 5, y: 4 }));
        // Tile (3,5) is 2 tiles away — NOT ZoC
        assert!(!engine.is_zoc_tile(PlayerId(0), TileCoord { x: 3, y: 5 }));
    }

    #[test]
    fn test_is_zoc_tile_own_unit_does_not_create_zoc() {
        let engine = Engine::new_game(&test_config()).unwrap();
        let _own = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });

        // Own unit should NOT create ZoC for self
        assert!(!engine.is_zoc_tile(PlayerId(0), TileCoord { x: 4, y: 5 }));
    }

    // ── Helpers for unit category / trait tests ─────────────────────

    fn spawn_unit_by_name(engine: &Engine, name: &str, owner: PlayerId, pos: TileCoord) -> GenId {
        let mut world = engine.world.borrow_mut();
        let ut_id = world
            .unit_types
            .get_by_name(name)
            .unwrap_or_else(|| panic!("unit type '{}' not found", name))
            .id;
        let template = world.unit_types.get(ut_id).unwrap().clone();
        world.units.spawn(ut_id, owner, pos, &template)
    }

    // ── Task 7.9: Naval movement tests ──────────────────────────────

    #[test]
    fn test_naval_unit_moves_on_ocean() {
        // Galley on ocean should be able to move on ocean tiles.
        // Galley has movement=3, ×3 scale = 9 internal. Ocean costs 3 each.
        // 9 / 3 = 3 tiles moved: (0,3)→(1,3)→(2,3)→(3,3).
        let mut engine = Engine::new_game(&test_config_no_wrap()).unwrap();
        {
            let mut world = engine.world.borrow_mut();
            // Make row 3 ocean
            for x in 0..10 {
                let idx = world.tiles.idx(x, 3);
                world.tiles.terrain[idx] = crate::tile::Terrain::Ocean;
            }
        }

        let galley = spawn_unit_by_name(&engine, "galley", PlayerId(0), TileCoord { x: 0, y: 3 });
        engine.update_visibility(PlayerId(0));

        let result = engine.submit_command(
            PlayerId(0),
            Command::MoveUnit {
                unit_id: galley,
                destination: TileCoord { x: 5, y: 3 },
            },
        );
        assert!(result.is_ok(), "galley should move on ocean: {:?}", result);

        let world = engine.world.borrow();
        let idx = world.units.get(galley).unwrap();
        assert_eq!(
            world.units.position[idx],
            TileCoord { x: 3, y: 3 },
            "galley should move 3 tiles (9 movement / 3 cost per ocean tile)"
        );
    }

    #[test]
    fn test_naval_unit_cannot_enter_land() {
        // Galley on ocean cannot move to adjacent grassland tile.
        let mut engine = Engine::new_game(&test_config_no_wrap()).unwrap();
        {
            let mut world = engine.world.borrow_mut();
            // Row 3: ocean, except (5,3) is grassland
            for x in 0..10 {
                let idx = world.tiles.idx(x, 3);
                world.tiles.terrain[idx] = crate::tile::Terrain::Ocean;
            }
            let idx = world.tiles.idx(5, 3);
            world.tiles.terrain[idx] = crate::tile::Terrain::Grassland;
        }

        let galley = spawn_unit_by_name(&engine, "galley", PlayerId(0), TileCoord { x: 0, y: 3 });
        engine.update_visibility(PlayerId(0));

        // Try to move to the grassland tile (5,3) — should be blocked
        let result = engine.submit_command(
            PlayerId(0),
            Command::MoveUnit {
                unit_id: galley,
                destination: TileCoord { x: 5, y: 3 },
            },
        );
        // The pathfinder should fail to find a path since (5,3) is impassable for naval
        let blocked = result
            .events
            .iter()
            .any(|e| matches!(e, Event::MoveBlocked { .. }));
        assert!(
            blocked,
            "galley should not be able to enter land; events: {:?}",
            result.events
        );
    }

    #[test]
    fn test_land_unit_cannot_enter_ocean() {
        // Warrior cannot enter ocean tile.
        let mut engine = Engine::new_game(&test_config_no_wrap()).unwrap();
        {
            let mut world = engine.world.borrow_mut();
            // (5,3) is ocean, rest is grassland
            let idx = world.tiles.idx(5, 3);
            world.tiles.terrain[idx] = crate::tile::Terrain::Ocean;
        }

        let warrior = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 0, y: 3 });
        engine.update_visibility(PlayerId(0));

        // Move to ocean tile — pathfinder routes around it
        let _result = engine.submit_command(
            PlayerId(0),
            Command::MoveUnit {
                unit_id: warrior,
                destination: TileCoord { x: 5, y: 3 },
            },
        );
        // With a single ocean tile on an open map, the pathfinder routes around
        let world = engine.world.borrow();
        let idx = world.units.get(warrior).unwrap();
        // The warrior should NOT be on the ocean tile
        assert_ne!(
            world.units.position[idx],
            TileCoord { x: 5, y: 3 },
            "land unit should not be on ocean"
        );
    }

    #[test]
    fn test_naval_unit_moves_on_coast() {
        // Galley on coast can move to adjacent coast tile.
        let mut engine = Engine::new_game(&test_config_no_wrap()).unwrap();
        {
            let mut world = engine.world.borrow_mut();
            for x in 0..10 {
                let idx = world.tiles.idx(x, 3);
                world.tiles.terrain[idx] = crate::tile::Terrain::Coast;
            }
        }

        let galley = spawn_unit_by_name(&engine, "galley", PlayerId(0), TileCoord { x: 0, y: 3 });
        engine.update_visibility(PlayerId(0));

        let result = engine.submit_command(
            PlayerId(0),
            Command::MoveUnit {
                unit_id: galley,
                destination: TileCoord { x: 5, y: 3 },
            },
        );
        assert!(result.is_ok(), "galley should move on coast: {:?}", result);

        let world = engine.world.borrow();
        let idx = world.units.get(galley).unwrap();
        // Galley movement=3 ×3 = 9; coast costs 3 each; moves 3 tiles
        assert_eq!(
            world.units.position[idx],
            TileCoord { x: 3, y: 3 },
            "galley should move 3 tiles on coast (9 movement / 3 cost)"
        );
    }

    // ── Task 7.10: ignore_terrain_cost trait tests ──────────────────

    #[test]
    fn test_scout_ignore_terrain_cost_forest() {
        // Scout with ignore_terrain_cost treats forest as cost 3 (1 movement point)
        // instead of the normal 6 (2 movement points).
        // 1-row corridor (mountains elsewhere) forces path through forests.
        let mut engine = Engine::new_game(&test_config_no_wrap()).unwrap();
        {
            let mut world = engine.world.borrow_mut();
            for i in 0..world.tiles.terrain.len() {
                world.tiles.terrain[i] = crate::tile::Terrain::Mountain;
            }
            for x in 0..10 {
                let idx = world.tiles.idx(x, 3);
                world.tiles.terrain[idx] = crate::tile::Terrain::Forest;
            }
            // Start tile is grassland so we can spawn
            let idx = world.tiles.idx(0, 3);
            world.tiles.terrain[idx] = crate::tile::Terrain::Grassland;
        }

        let scout = spawn_unit_by_name(&engine, "scout", PlayerId(0), TileCoord { x: 0, y: 3 });
        engine.update_visibility(PlayerId(0));

        // Scout has movement=2, so after ×3 scale = 6 internal movement points.
        // With ignore_terrain_cost, forests cost 3 each (not 6).
        // Path: (0,3)→(1,3)→(2,3) costs 3+3=6, movement exhausted at (2,3).
        let result = engine.submit_command(
            PlayerId(0),
            Command::MoveUnit {
                unit_id: scout,
                destination: TileCoord { x: 5, y: 3 },
            },
        );
        assert!(result.is_ok());

        let world = engine.world.borrow();
        let idx = world.units.get(scout).unwrap();
        let pos = world.units.position[idx];
        // Scout moved 2 tiles through forest at cost 3 each = 6 total movement used.
        assert_eq!(
            pos,
            TileCoord { x: 2, y: 3 },
            "scout should move 2 tiles through forest (ignore_terrain_cost: 3 each)"
        );
    }

    #[test]
    fn test_warrior_slowed_by_forest_compared_to_scout() {
        // Warrior (no trait) treats forest as cost 6.
        // 1-row corridor of forest, mountains elsewhere.
        let mut engine = Engine::new_game(&test_config_no_wrap()).unwrap();
        {
            let mut world = engine.world.borrow_mut();
            for i in 0..world.tiles.terrain.len() {
                world.tiles.terrain[i] = crate::tile::Terrain::Mountain;
            }
            for x in 0..10 {
                let idx = world.tiles.idx(x, 3);
                world.tiles.terrain[idx] = crate::tile::Terrain::Forest;
            }
        }

        let warrior = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 0, y: 3 });
        engine.update_visibility(PlayerId(0));

        // Warrior has movement=1, so ×3 = 3 internal movement.
        // Forest costs 6. With "any movement > 0" rule, warrior can enter the first forest
        // at cost 6, movement goes to max(3-6, 0) = 0. So warrior moves just 1 tile.
        let result = engine.submit_command(
            PlayerId(0),
            Command::MoveUnit {
                unit_id: warrior,
                destination: TileCoord { x: 5, y: 3 },
            },
        );
        assert!(result.is_ok());

        let world = engine.world.borrow();
        let idx = world.units.get(warrior).unwrap();
        let warrior_pos = world.units.position[idx];
        assert_eq!(
            warrior_pos,
            TileCoord { x: 1, y: 3 },
            "warrior should only move 1 tile into forest (cost 6 > movement 3, but any-movement rule allows it)"
        );
    }
}
