mod action;
mod calendar;
mod city;
mod combat;
mod movement;
mod save;
mod treasury;
mod visibility;

#[cfg(test)]
mod tests;

use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;

use serde::{Deserialize, Serialize};

use crate::id::{CityId, UnitId};
use crate::pathfinding::{MovementCostCache, PathResult};
use crate::protocol::{
    AvailableCommand, Command, CommandResult, Event, GameError, PlayerView, ProductionOption,
    TechOption,
};
use crate::scripting::api_unit::unit_id_to_lua;
use crate::scripting::ScriptEngine;
use crate::tile::{Terrain, Vegetation, Visibility};
use crate::turn::TurnStateMachine;
use crate::types::{PlayerId, TileCoord, UnitTypeId};
use crate::world::{World, WorldConfig};
use city::CitizenOrder;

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
    /// The id of the level of difficulty to play at. None leaves the choice to
    /// the mods.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub difficulty: Option<String>,
    /// The players that people play. The computer plays the others, and the
    /// rules may treat it differently.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub human_players: Vec<u8>,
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
        Terrain::Sea => "sea",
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

fn alive_players(world: &World) -> Vec<PlayerId> {
    let alive = world.players.iter().filter(|p| p.alive);
    alive.map(|p| p.id).collect()
}

/// Returns the alive player with the most units, the one with the lowest ID in a
/// tie. This is who wins when the turn limit is reached.
fn player_with_most_units(world: &World) -> Option<PlayerId> {
    let count_units = |player: &PlayerId| {
        let units = world.units.iter_alive();
        units
            .filter(|&(_, idx)| world.units.owner[idx] == *player)
            .count()
    };
    // max_by_key returns the last of equal elements
    alive_players(world)
        .into_iter()
        .rev()
        .max_by_key(count_units)
}

/// The main game engine. Owns the world, script engine, and turn state.
pub struct Engine {
    world: Rc<RefCell<World>>,
    scripts: ScriptEngine,
    turn_state: TurnStateMachine,
    pub event_log: Vec<(u32, PlayerId, Command)>,
    max_turns: Option<u32>,
    movement_cache: RefCell<MovementCostCache>,
    /// The revision of the unit store that the players' unit support was last
    /// worked out for
    units_supported: Cell<Option<u64>>,
    /// The tiles that the borders gave a player since the cities around them
    /// were last brought up to date, each with the player
    land_gained: RefCell<Vec<(TileCoord, PlayerId)>>,
    /// The mods of the game, as the game was given them
    mod_paths: Vec<String>,
}

impl Engine {
    /// An engine around a world, with the scripting API and the mods loaded: what
    /// a new game and a loaded one both start from. The turn order is the players
    /// of the world, the first of them to move.
    fn boot(
        world: World,
        mod_paths: &[String],
        max_turns: Option<u32>,
    ) -> Result<Self, mlua::Error> {
        let player_order: Vec<PlayerId> = world.players.iter().map(|p| p.id).collect();
        let turn_state = TurnStateMachine::new(player_order);
        let world = Rc::new(RefCell::new(world));

        let scripts = ScriptEngine::new()?;
        scripts.lua.set_app_data(Rc::clone(&world));
        crate::scripting::register_apis(&scripts.lua)?;
        for mod_path in mod_paths {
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
            max_turns,
            movement_cache: RefCell::default(),
            land_gained: RefCell::default(),
            units_supported: Cell::new(None),
            mod_paths: mod_paths.to_vec(),
        })
    }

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
        let engine = Self::boot(world, &config.mod_paths, config.max_turns)?;
        let player_order: Vec<PlayerId> =
            engine.world.borrow().players.iter().map(|p| p.id).collect();

        // Who plays, and at what level: the rules read both from the start
        {
            let mut w = engine.world.borrow_mut();
            if let Some(id) = &config.difficulty {
                if w.difficulty_registry.get(id).is_none() {
                    let unknown = format!("unknown difficulty '{id}'");
                    return Err(mlua::Error::external(unknown));
                }
                w.difficulty = Some(id.clone());
            }
            for &human in &config.human_players {
                match w.players.get_mut(human as usize) {
                    Some(player) => player.human = true,
                    None => {
                        let nobody = format!("human player {human}: there is no such player");
                        return Err(mlua::Error::external(nobody));
                    }
                }
            }
        }

        // Assign civilizations to players (after mods define civs)
        {
            use rand::seq::SliceRandom;
            let mut w = engine.world.borrow_mut();
            let w = &mut *w;
            let mut civs: Vec<_> = w.civilization_registry.all().iter().collect();
            civs.shuffle(&mut w.rng);
            for (player, civ) in w.players.iter_mut().zip(civs) {
                player.civilization = Some(civ.id.clone());
                player.name = civ.ruler_name.clone();
            }
        }

        // Spawn starting units if configured
        if !config.units_per_player.is_empty() {
            {
                let mut w = engine.world.borrow_mut();
                let w = &mut *w;
                let starting_positions = crate::mapgen::compute_starting_positions(
                    &w.tiles,
                    config.world.num_players,
                    &mut w.rng,
                );
                for (player_id, pos) in player_order.iter().zip(starting_positions) {
                    for unit_name in &config.units_per_player {
                        let unit_type = w.unit_types.get_by_name(unit_name);
                        if let Some(unit_type) = unit_type.map(|unit_type| unit_type.id) {
                            w.spawn_unit(unit_type, *player_id, pos);
                        }
                    }
                }
            }

            // Initialize fog of war for each player
            for player_id in &player_order {
                engine.update_visibility(*player_id);
            }
        }

        engine.settle_date();
        // Fire on_game_start hook
        engine.fire_hook_simple("on_game_start", &[]);
        engine.settle_changes();

        Ok(engine)
    }

    /// Returns the current player whose turn it is.
    pub fn current_player(&self) -> PlayerId {
        self.turn_state.current_player()
    }

    /// The name of the level of difficulty the game is played at, if it has one.
    pub fn difficulty_name(&self) -> Option<String> {
        let world = self.world.borrow();
        let level = world
            .difficulty_registry
            .get(world.difficulty.as_deref()?)?;
        Some(level.name.clone())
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
        if let [winner] = alive_players(&world)[..] {
            return Some(winner);
        }
        if self.max_turns.is_some_and(|max| world.turn > max) {
            return player_with_most_units(&world);
        }
        None
    }

    /// Builds the player view for the given player (fog-of-war filtered).
    pub fn player_view(&self, player: PlayerId) -> PlayerView {
        self.settle_unit_support();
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
        unit_id: UnitId,
        destination: TileCoord,
    ) -> Option<PathResult> {
        let (from, unit_type_id) = {
            let world = self.world.borrow();
            let idx = world.units.get(unit_id)?;
            if world.units.owner[idx] != player {
                return None;
            }
            (world.units.position[idx], world.units.unit_type[idx])
        };

        let zoc = self.zone_of_control(player, unit_id);
        self.find_unit_path(&zoc, unit_type_id, from, destination)
    }

    /// What a city may produce at the moment, by the rules: the choices for the
    /// `SetProduction` command. Empty for a city that is not the player's.
    pub fn production_options(&self, player: PlayerId, city_id: CityId) -> Vec<ProductionOption> {
        let owned = {
            let world = self.world.borrow();
            world
                .cities
                .get(city_id)
                .is_some_and(|idx| world.cities.owner[idx] == player)
        };
        if owned {
            self.buildable_options(city_id)
        } else {
            Vec::new()
        }
    }

    /// Returns the list of available commands for the given player.
    pub fn available_commands(&self, player: PlayerId) -> Vec<AvailableCommand> {
        let mut commands = Vec::new();
        // What the Lua callbacks below decide on, once the world is not borrowed
        let mut action_candidates: Vec<(UnitId, String)> = Vec::new();
        let mut move_candidates: Vec<(usize, UnitTypeId, TileCoord)> = Vec::new();
        let mut attack_candidates: Vec<usize> = Vec::new();
        let all_units_handled;

        {
            let world = self.world.borrow();

            // The tiles on which the player can see enemy units
            let mut has_enemy = vec![false; world.tiles.terrain.len()];
            for (_, idx) in world.units.iter_alive() {
                let pos = world.units.position[idx];
                if world.units.owner[idx] != player
                    && world.tiles.get_visibility(player, pos.x, pos.y) == Visibility::Visible
                {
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
                let neighbors = world.tiles.neighbors(pos.x, pos.y);

                // Attack targets: the adjacent tiles with enemy units, less those
                // the rules will not have the unit attack, below
                let (targets, free): (Vec<TileCoord>, Vec<TileCoord>) = neighbors
                    .iter()
                    .partition(|tile| has_enemy[world.tiles.idx(tile.x, tile.y)]);

                // Move destinations: the adjacent tiles that no enemy holds, less
                // those the movement rules rule out below
                move_candidates.push((commands.len(), world.units.unit_type[idx], pos));
                commands.push(AvailableCommand::Move {
                    unit_id: uid,
                    valid_destinations: free,
                });
                if !targets.is_empty() {
                    attack_candidates.push(commands.len());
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

            all_units_handled = !has_unhandled_unit(&world, player);
        }

        // Move: keep the destinations that the movement rules let the unit enter
        for (index, unit_type_id, from) in move_candidates {
            if let AvailableCommand::Move {
                unit_id,
                valid_destinations,
            } = &mut commands[index]
            {
                self.retain_passable(*unit_id, unit_type_id, from, valid_destinations);
            }
        }
        // Attack: keep the tiles that the rules let the unit attack
        for index in attack_candidates {
            if let AvailableCommand::Attack { unit_id, targets } = &mut commands[index] {
                targets.retain(|&target| self.attack_refusal(*unit_id, target).is_none());
            }
        }
        commands.retain(|command| match command {
            AvailableCommand::Move {
                valid_destinations, ..
            } => !valid_destinations.is_empty(),
            AvailableCommand::Attack { targets, .. } => !targets.is_empty(),
            _ => true,
        });

        // SetProduction: any city of the player may be told what to produce
        let city_ids = self.cities_of(player);
        for &city_id in &city_ids {
            commands.push(AvailableCommand::SetProduction { city_id });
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

        let result = match command {
            Command::EndTurn => self.handle_end_turn(player),
            Command::MoveUnit {
                unit_id,
                destination,
            } => self.handle_move_unit(player, unit_id, destination),
            Command::Attack { unit_id, target } => self.handle_attack(player, unit_id, target),
            Command::FortifyUnit { unit_id } => self.handle_fortify_unit(player, unit_id),
            Command::SkipUnit { unit_id } => self.handle_skip_unit(player, unit_id),
            Command::SetProduction { city_id, item } => {
                self.handle_set_production(player, city_id, item)
            }
            Command::PerformAction { unit_id, action_id } => {
                self.handle_perform_action(player, unit_id, action_id)
            }
            Command::SetResearch { tech_id } => self.handle_set_research(player, tech_id),
            Command::WorkTile { city_id, tile } => {
                self.handle_citizen_command(player, city_id, CitizenOrder::Work(tile))
            }
            Command::LeaveTile { city_id, tile } => {
                self.handle_citizen_command(player, city_id, CitizenOrder::Leave(tile))
            }
            Command::ArrangeCitizens { city_id } => {
                self.handle_citizen_command(player, city_id, CitizenOrder::Arrange)
            }
        };
        // Whatever the rules changed on the way, the next command and every view
        // find cities and movement costs that agree with it
        self.settle_changes();
        result
    }

    fn handle_end_turn(&mut self, player: PlayerId) -> CommandResult {
        if has_unhandled_unit(&self.world.borrow(), player) {
            return CommandResult::err(GameError::Custom(
                "all units must be moved, fortified, or skipped".to_string(),
            ));
        }

        let mut events = Vec::new();

        self.settle_accounts(player, &mut events);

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

        // Pass the turn to the next player who is still alive
        for _ in 0..self.turn_state.player_count() {
            self.turn_state.advance_player();
            let next_player = self.turn_state.current_player();
            if self.is_player_alive(next_player) {
                self.begin_turn(next_player, &mut events);
                break;
            }
        }

        CommandResult::with_events(events)
    }

    /// Starts a player's turn: fires the turn hooks, processes the player's cities
    /// and moves the units that are on their way somewhere.
    fn begin_turn(&mut self, player: PlayerId, events: &mut Vec<Event>) {
        let turn = self.turn_state.turn_number;
        {
            let mut world = self.world.borrow_mut();
            world.current_player = player;
            world.turn = turn;
        }
        self.settle_date();
        self.movement_cache.get_mut().invalidate();

        self.fire_hook_simple(
            "on_turn_start",
            &[("player_id", player.0 as i64), ("turn", turn as i64)],
        );

        let unit_ids: Vec<UnitId> = {
            let world = self.world.borrow();
            world
                .units
                .iter_alive()
                .filter(|&(_, idx)| world.units.owner[idx] == player)
                .map(|(unit_id, _)| unit_id)
                .collect()
        };
        for unit_id in unit_ids {
            self.fire_hook_simple(
                "on_turn_start_unit",
                &[
                    ("unit_id", unit_id_to_lua(unit_id)),
                    ("player_id", player.0 as i64),
                ],
            );
        }

        // The player's cities are processed with yields that are worked out now: the
        // rules may give something else than when the cities last changed
        self.settle_changes();
        for city_id in self.cities_of(player) {
            self.update_city(city_id);
        }

        events.extend(self.process_city_food(player));
        events.extend(self.process_city_culture(player));
        events.extend(self.process_city_production(player));
        events.extend(self.process_unit_actions(player));
        events.extend(self.auto_move_units(player));

        events.push(Event::TurnStarted { player, turn });

        if self.max_turns.is_some_and(|max| turn > max) {
            let world = self.world.borrow();
            if let Some(winner) = player_with_most_units(&world) {
                events.push(Event::GameOver { winner });
            }
        }
    }

    fn handle_fortify_unit(&mut self, player: PlayerId, unit_id: UnitId) -> CommandResult {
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

    fn handle_skip_unit(&mut self, player: PlayerId, unit_id: UnitId) -> CommandResult {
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
