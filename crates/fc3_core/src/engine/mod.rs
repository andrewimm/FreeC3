mod action;
mod city;
mod combat;
mod movement;
mod visibility;

#[cfg(test)]
mod tests;

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

use serde::{Deserialize, Serialize};

use crate::id::{CityId, UnitId};
use crate::pathfinding::MovementCostCache;
use crate::protocol::{
    AvailableCommand, Command, CommandResult, Event, GameError, PlayerView, TechOption,
};
use crate::scripting::ScriptEngine;
use crate::tile::{Terrain, Vegetation, Visibility};
use crate::turn::{TurnStateMachine, TurnTransition};
use crate::types::{PlayerId, TileCoord};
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
        Terrain::Ice => "ice",
    }
}

/// Converts a Vegetation enum to the lowercase string used in Lua hooks.
pub fn vegetation_to_str(v: Vegetation) -> &'static str {
    match v {
        Vegetation::None => "none",
        Vegetation::Forest => "forest",
        Vegetation::Jungle => "jungle",
    }
}

/// Reads the verdict of a validation callback or hook: the reason if it set
/// `blocked`, or None if it did not or if it failed.
fn blocked_reason(verdict: mlua::Result<mlua::Table>, default_reason: &str) -> Option<String> {
    let verdict = verdict.ok()?;
    if !verdict.get::<bool>("blocked").unwrap_or(false) {
        return None;
    }
    Some(
        verdict
            .get("reason")
            .unwrap_or_else(|_| default_reason.to_string()),
    )
}

/// Whether `player` has a unit that must still be given an order this turn. Units
/// with a destination count as handled: they auto-move.
fn has_unhandled_unit(world: &World, player: PlayerId) -> bool {
    world.units.iter_alive().any(|(_, idx)| {
        world.units.owner[idx] == player
            && world.units.movement[idx] > 0
            && !world.units.fortified[idx]
            && !world.units.skipped[idx]
            && world.units.current_action[idx].is_none()
            && world.units.destination[idx].is_none()
    })
}

/// The main game engine. Owns the world, script engine, and turn state.
pub struct Engine {
    world: Rc<RefCell<World>>,
    scripts: ScriptEngine,
    turn_state: TurnStateMachine,
    pub event_log: Vec<(u32, PlayerId, Command)>,
    max_turns: Option<u32>,
    movement_cache: RefCell<MovementCostCache>,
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
        crate::scripting::api_action::register(&scripts.lua)?;
        crate::scripting::api_tech::register(&scripts.lua)?;
        crate::scripting::api_building::register(&scripts.lua)?;
        crate::scripting::api_civilization::register(&scripts.lua)?;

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

        // Assign civilizations to players (after mods define civs)
        {
            use rand::seq::SliceRandom;
            let mut w = world.borrow_mut();
            let mut civ_ids: Vec<String> = w
                .civilization_registry
                .all()
                .iter()
                .map(|c| c.id.clone())
                .collect();
            civ_ids.shuffle(&mut w.rng);
            // Pre-lookup ruler names to avoid borrow conflict
            let assignments: Vec<(String, String)> = civ_ids
                .iter()
                .filter_map(|cid| {
                    w.civilization_registry
                        .get(cid)
                        .map(|def| (cid.clone(), def.ruler_name.clone()))
                })
                .collect();
            for (i, player) in w.players.iter_mut().enumerate() {
                if let Some((civ_id, ruler_name)) = assignments.get(i) {
                    player.civilization = Some(civ_id.clone());
                    player.name = ruler_name.clone();
                }
            }
        }

        let engine = Engine {
            world,
            scripts,
            turn_state,
            event_log: Vec::new(),
            max_turns: config.max_turns,
            movement_cache: RefCell::default(),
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

    /// Builds a debug view with all tiles visible and all units shown.
    /// Uses the given player for economy/research data but ignores fog of war.
    pub fn debug_view(&self, player: PlayerId) -> PlayerView {
        self.world.borrow().build_debug_view(player)
    }

    /// Returns (unit_type_name, art_ini_path) for all unit types that have art defined.
    pub fn unit_art_paths(&self) -> Vec<(String, String)> {
        let world = self.world.borrow();
        world
            .unit_types
            .iter()
            .filter_map(|ut| {
                ut.art_ini
                    .as_ref()
                    .map(|ini| (ut.name.clone(), ini.clone()))
            })
            .collect()
    }

    /// Returns a reference to the shared world.
    pub fn world(&self) -> &Rc<RefCell<World>> {
        &self.world
    }

    /// Returns a reference to the script engine.
    pub fn scripts(&self) -> &ScriptEngine {
        &self.scripts
    }

    /// Queries the pathfinder for a path from a unit to a destination without
    /// modifying game state. Returns the path result including per-tile costs.
    pub fn query_path(
        &mut self,
        player: PlayerId,
        unit_id: crate::id::UnitId,
        destination: crate::types::TileCoord,
    ) -> Option<crate::pathfinding::PathResult> {
        let (from, unit_type_id) = {
            let world = self.world.borrow();
            let idx = world.units.get(unit_id)?;
            if world.units.owner[idx] != player {
                return None;
            }
            (world.units.position[idx], world.units.unit_type[idx])
        };

        self.find_unit_path(player, unit_id, unit_type_id, from, destination)
    }

    /// Returns the list of available commands for the given player.
    pub fn available_commands(&self, player: PlayerId) -> Vec<AvailableCommand> {
        let mut commands = Vec::new();
        // What the Lua callbacks below decide on, once the world is not borrowed
        let mut action_candidates: Vec<(UnitId, String)> = Vec::new();
        let city_ids: Vec<CityId>;
        let all_units_handled;

        {
            let world = self.world.borrow();

            // Enemy units the player can see, and which tiles they are on
            let mut enemies: Vec<(UnitId, TileCoord)> = Vec::new();
            let mut has_enemy = vec![false; world.tiles.terrain.len()];
            for (uid, idx) in world.units.iter_alive() {
                let pos = world.units.position[idx];
                if world.units.owner[idx] != player
                    && world.tiles.get_visibility(player, pos.x, pos.y) == Visibility::Visible
                {
                    enemies.push((uid, pos));
                    has_enemy[world.tiles.idx(pos.x, pos.y)] = true;
                }
            }

            for (uid, idx) in world.units.iter_alive() {
                if world.units.owner[idx] != player
                    || world.units.movement[idx] <= 0
                    || world.units.skipped[idx]
                    || world.units.current_action[idx].is_some()
                {
                    continue;
                }

                let pos = world.units.position[idx];
                let unit_type = world.unit_types.get(world.units.unit_type[idx]);
                let is_naval = unit_type.is_some_and(|ut| ut.category == "naval");
                let neighbors = world.tiles.neighbors(pos.x, pos.y);

                // Attack targets: adjacent enemy units
                let mut targets = Vec::new();
                if neighbors
                    .iter()
                    .any(|n| has_enemy[world.tiles.idx(n.x, n.y)])
                {
                    targets.extend(
                        enemies
                            .iter()
                            .filter(|(_, pos)| neighbors.contains(pos))
                            .map(|(uid, _)| *uid),
                    );
                }

                // Move destinations: adjacent passable tiles (category-aware)
                let mut valid_destinations = neighbors;
                valid_destinations.retain(|dest| {
                    let terrain = world.tiles.terrain[world.tiles.idx(dest.x, dest.y)];
                    match terrain {
                        Terrain::Ocean | Terrain::Coast => is_naval,
                        Terrain::Mountain | Terrain::Ice => false,
                        _ => !is_naval,
                    }
                });

                if !valid_destinations.is_empty() {
                    commands.push(AvailableCommand::Move {
                        unit_id: uid,
                        valid_destinations,
                    });
                }
                if !targets.is_empty() {
                    commands.push(AvailableCommand::Attack {
                        unit_id: uid,
                        targets,
                    });
                }
                if !world.units.fortified[idx] {
                    commands.push(AvailableCommand::Fortify { unit_id: uid });
                }
                commands.push(AvailableCommand::Skip { unit_id: uid });

                if let Some(ut) = unit_type {
                    // An action a unit type lists may not be defined
                    let defined = ut
                        .actions
                        .iter()
                        .filter(|id| world.action_registry.get(id).is_some());
                    action_candidates.extend(defined.map(|id| (uid, id.clone())));
                }
            }

            city_ids = world
                .cities
                .iter_alive()
                .filter(|&(_, idx)| world.cities.owner[idx] == player)
                .map(|(cid, _)| cid)
                .collect();
            all_units_handled = !has_unhandled_unit(&world, player);
        }

        // SetProduction: build options per city using can_produce callbacks
        for &city_id in &city_ids {
            commands.push(AvailableCommand::SetProduction {
                city_id,
                options: self.buildable_options(city_id),
            });
        }

        // SetResearch: offer tech options when player has cities and no research set
        let needs_research = !city_ids.is_empty() && {
            let world = self.world.borrow();
            world
                .players
                .get(player.0 as usize)
                .is_some_and(|p| p.researching.is_none())
        };
        if needs_research {
            let techs = self.available_techs(player);
            if !techs.is_empty() {
                commands.push(AvailableCommand::SetResearch { options: techs });
            }
        }

        // EndTurn is only available when all units have been handled
        if all_units_handled {
            commands.push(AvailableCommand::EndTurn);
        }

        // UnitAction: check valid_conditions for each action candidate
        for (unit_id, action_id) in action_candidates {
            if self.check_action_valid(unit_id, &action_id).is_some() {
                continue;
            }
            if let Some(def) = self.world.borrow().action_registry.get(&action_id) {
                commands.push(AvailableCommand::UnitAction {
                    unit_id,
                    action_id,
                    name: def.name.clone(),
                    hotkey: def.hotkey.clone(),
                    animation_name: def.animation_name.clone(),
                    icon_atlas_pos: def.icon_atlas_pos,
                });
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
            Command::SkipUnit { unit_id } => self.handle_skip_unit(player, unit_id),
            Command::SetProduction { city_id, item } => {
                self.handle_set_production(player, city_id, item)
            }
            Command::PerformAction { unit_id, action_id } => {
                self.handle_perform_action(player, unit_id, action_id)
            }
            Command::SetResearch { tech_id } => self.handle_set_research(player, tech_id),
        }
    }

    fn handle_end_turn(&mut self, player: PlayerId) -> CommandResult {
        if has_unhandled_unit(&self.world.borrow(), player) {
            return CommandResult::err(GameError::Custom(
                "all units must be moved, fortified, or skipped".to_string(),
            ));
        }

        let mut events = Vec::new();

        // Accumulate commerce → gold and science for the ending player,
        // then deduct building maintenance
        {
            let mut world = self.world.borrow_mut();
            let mut total_commerce = 0i32;
            let mut total_maintenance = 0i32;
            for (_, idx) in world.cities.iter_alive() {
                if world.cities.owner[idx] == player {
                    total_commerce += world.cities.commerce_per_turn[idx];
                    for bid in &world.cities.buildings[idx] {
                        if let Some(def) = world.building_registry.get(bid) {
                            total_maintenance += def.maintenance;
                        }
                    }
                }
            }
            if let Some(p) = world.players.get_mut(player.0 as usize) {
                p.gold += total_commerce - total_maintenance;
                if p.researching.is_some() {
                    p.science += total_commerce;
                }
            }
        }

        // Check tech completion
        {
            let mut world = self.world.borrow_mut();
            // Read the tech cost first to avoid borrow conflict
            let tech_info = world
                .players
                .get(player.0 as usize)
                .and_then(|p| p.researching.clone())
                .and_then(|tech_id| {
                    if tech_id.starts_with("future_tech_") {
                        Some((tech_id, Self::FUTURE_TECH_COST))
                    } else {
                        world.tech_registry.get(&tech_id).map(|t| (tech_id, t.cost))
                    }
                });
            if let Some((tech_id, tech_cost)) = tech_info {
                if let Some(p) = world.players.get_mut(player.0 as usize) {
                    if p.science >= tech_cost {
                        p.science -= tech_cost;
                        p.researched_techs.push(tech_id.clone());
                        p.researching = None;
                        events.push(Event::TechResearched { player, tech_id });
                    }
                }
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
                self.movement_cache.get_mut().invalidate();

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

                // Process multi-turn actions
                let action_events = self.process_unit_actions(next_player);
                events.extend(action_events);

                // Auto-move units with destinations
                let auto_events = self.auto_move_units(next_player);
                events.extend(auto_events);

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
            world.units.destination[idx] = None;
        }

        // Fire on_unit_fortified hook
        self.fire_hook_simple("on_unit_fortified", &[("unit_id", unit_id_to_lua(unit_id))]);

        CommandResult::ok(Event::UnitFortified { unit_id })
    }

    fn handle_skip_unit(&mut self, player: PlayerId, unit_id: crate::id::UnitId) -> CommandResult {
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
            world.units.skipped[idx] = true;
            world.units.destination[idx] = None;
        }

        // Fire on_unit_skipped hook
        self.fire_hook_simple("on_unit_skipped", &[("unit_id", unit_id_to_lua(unit_id))]);

        CommandResult::ok(Event::UnitSkipped { unit_id })
    }

    /// Cost of each Future Tech level.
    const FUTURE_TECH_COST: i32 = 300;

    /// Returns the list of technologies available for a player to research.
    pub(super) fn available_techs(&self, player: PlayerId) -> Vec<TechOption> {
        let world = self.world.borrow();
        let p = match world.players.get(player.0 as usize) {
            Some(p) => p,
            None => return Vec::new(),
        };
        let researched = &p.researched_techs;
        let techs: Vec<TechOption> = world
            .tech_registry
            .all()
            .iter()
            .filter(|tech| {
                // Not already researched
                !researched.contains(&tech.id)
                    // All prerequisites met
                    && tech.requires.iter().all(|req| researched.contains(req))
            })
            .map(|tech| TechOption {
                id: tech.id.clone(),
                name: tech.name.clone(),
                cost: tech.cost,
            })
            .collect();

        // If no regular techs available but player has researched at least one,
        // inject a synthetic Future Tech.
        if techs.is_empty() && !researched.is_empty() {
            let n = researched
                .iter()
                .filter(|t| t.starts_with("future_tech_"))
                .count()
                + 1;
            vec![TechOption {
                id: format!("future_tech_{n}"),
                name: format!("Future Tech {n}"),
                cost: Self::FUTURE_TECH_COST,
            }]
        } else {
            techs
        }
    }

    fn handle_set_research(&mut self, player: PlayerId, tech_id: String) -> CommandResult {
        // Future techs are synthetic — validate via available_techs instead of registry
        if tech_id.starts_with("future_tech_") {
            let available = self.available_techs(player);
            if !available.iter().any(|t| t.id == tech_id) {
                return CommandResult::err(GameError::Custom(format!(
                    "future tech not available: {tech_id}"
                )));
            }
        } else {
            // Validate tech exists and is available
            let world = self.world.borrow();
            let p = match world.players.get(player.0 as usize) {
                Some(p) => p,
                None => return CommandResult::err(GameError::Custom("invalid player".to_string())),
            };
            let tech = match world.tech_registry.get(&tech_id) {
                Some(t) => t,
                None => {
                    return CommandResult::err(GameError::Custom(format!(
                        "unknown tech: {tech_id}"
                    )))
                }
            };
            if p.researched_techs.contains(&tech_id) {
                return CommandResult::err(GameError::Custom(format!(
                    "already researched: {tech_id}"
                )));
            }
            if !tech
                .requires
                .iter()
                .all(|req| p.researched_techs.contains(req))
            {
                return CommandResult::err(GameError::Custom(format!(
                    "prerequisites not met for: {tech_id}"
                )));
            }
        }

        // Set researching
        {
            let mut world = self.world.borrow_mut();
            if let Some(p) = world.players.get_mut(player.0 as usize) {
                p.researching = Some(tech_id.clone());
            }
        }

        CommandResult::ok(Event::ResearchSet { player, tech_id })
    }

    /// Fires a hook that only notifies: its context holds the given fields and
    /// its result is not used.
    fn fire_hook_simple(&self, hook_name: &str, pairs: &[(&str, i64)]) {
        // Errors in hooks are ignored: they shouldn't crash the engine
        let _ = self
            .scripts
            .lua
            .create_table_from(pairs.iter().copied())
            .and_then(|context| self.scripts.fire_hook(hook_name, context));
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
