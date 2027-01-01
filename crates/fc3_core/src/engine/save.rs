use std::collections::BTreeMap;

use mlua::LuaSerdeExt;

use crate::city::{CityStore, ProductionItem};
use crate::dynamic::AttrValue;
use crate::experience::ExperienceRegistry;
use crate::id::CityId;
use crate::save::{
    grid, At, LoadError, SavedAction, SavedAttr, SavedCity, SavedGame, SavedMap, SavedPlayer,
    SavedProduction, SavedTile, SavedUnit, SAVE_VERSION,
};
use crate::tile::{Edge, TileStore};
use crate::turn::TurnStateMachine;
use crate::types::{ImprovementId, PlayerId, ResourceId, TileCoord};
use crate::unit::UnitStore;
use crate::unit_type::UnitTypeRegistry;
use crate::world::{Player, World, WorldConfig};

use super::Engine;

fn unknown(kind: &'static str, name: &str) -> LoadError {
    LoadError::Unknown {
        kind,
        name: name.to_string(),
    }
}

fn invalid(what: impl Into<String>) -> LoadError {
    LoadError::Invalid(what.into())
}

impl Engine {
    /// Writes the game out, all of it: `load_game` makes of it a game that plays
    /// on as this one does. The `on_game_save` hook gives the mods a `state` table
    /// for what they keep outside the world. An error is the mods': a hook that
    /// failed, or state that cannot be written, such as a function.
    pub fn save_game(&self) -> Result<SavedGame, mlua::Error> {
        let mod_state = {
            let lua = &self.scripts.lua;
            let ctx = lua.create_table()?;
            ctx.set("state", lua.create_table()?)?;
            let state: mlua::Table = self.scripts.fire_hook("on_game_save", ctx)?.get("state")?;
            match state.is_empty() {
                true => serde_json::Value::Null,
                false => lua.from_value(mlua::Value::Table(state))?,
            }
        };

        // Every field of the engine and of the world is named here, and every
        // field of the stores where they are written out below. A new one does
        // not compile until it is saved, or left out for a reason that is given.
        let Engine {
            world,
            turn_state,
            max_turns,
            mod_paths,
            // The mods are loaded again, and have handed over what they keep
            scripts: _,
            // The commands that led here: a loaded game starts a log of its own
            event_log: _,
            // Worked out again when they are asked for
            movement_cache: _,
            units_supported: _,
            // Empty between commands: each ends with the cities brought up to date
            land_gained: _,
        } = self;
        let world = world.borrow();
        let World {
            tiles,
            units,
            cities,
            players,
            rng_seed,
            unit_types,
            experience_levels,
            difficulty,
            // Saved as how far it has gone from the seed
            rng: _,
            // What the mods define, and define again when they are loaded
            action_registry: _,
            tech_registry: _,
            building_registry: _,
            civilization_registry: _,
            government_registry: _,
            difficulty_registry: _,
            // The turn order has both
            turn: _,
            current_player: _,
            // The rules say which year the turn is when the game is loaded
            year: _,
            date: _,
            // Empty between commands
            pending_events: _,
            pending_city_ids: _,
            changed_tiles: _,
            changed_cities: _,
            // Unit support and sight are worked out again, and the borders are
            // saved as the rules last drew them
            unit_support_stale: _,
            borders_stale: _,
            sight_stale: _,
        } = &*world;

        Ok(SavedGame {
            version: SAVE_VERSION,
            mods: mod_paths.clone(),
            max_turns: *max_turns,
            difficulty: difficulty.clone(),
            turn: turn_state.turn_number,
            current_player: turn_state.current_player().0,
            seed: *rng_seed,
            rng_position: world.rng_position(),
            map: saved_map(tiles, players.len()),
            players: saved_players(players, tiles),
            units: saved_units(units, unit_types, experience_levels),
            cities: saved_cities(cities, unit_types),
            free_unit_slots: units.free_slots(),
            free_city_slots: cities.free_slots(),
            mod_state,
        })
    }

    /// Makes a game of a saved one. The mods the save names are loaded as for a
    /// new game, and what the save says of the world is checked against what they
    /// define. Then the `on_game_load` hook hands the mods the `state` they saved,
    /// and what the engine derives from the world is worked out: what the cities
    /// yield, what the players see, what their units cost.
    ///
    /// The log of commands starts empty: the game did not come about by commands
    /// alone, so it cannot be replayed from them.
    pub fn load_game(saved: &SavedGame) -> Result<Self, LoadError> {
        // Every field of the save is named here, and every field of its parts
        // where they are restored below: a new one does not compile until it is
        let SavedGame {
            version,
            mods,
            max_turns,
            difficulty,
            turn,
            current_player,
            seed,
            rng_position,
            map,
            players,
            units,
            cities,
            free_unit_slots,
            free_city_slots,
            mod_state,
        } = saved;
        if *version > SAVE_VERSION {
            return Err(LoadError::Version(*version));
        }
        if map.width == 0 || map.height == 0 {
            return Err(invalid("the map has no tiles"));
        }
        let num_players = u8::try_from(players.len())
            .ok()
            .filter(|&players| players > 0 && players < u8::MAX)
            .ok_or_else(|| invalid("a game has from 1 to 254 players"))?;

        let world = World::blank(&WorldConfig {
            width: map.width,
            height: map.height,
            wrap_x: map.wrap_x,
            wrap_y: map.wrap_y,
            num_players,
            seed: *seed,
        });
        let mut engine = Self::boot(world, mods, *max_turns)
            .map_err(|error| LoadError::Mods(error.to_string()))?;

        let (city_ids, unpriced) = {
            let mut world = engine.world.borrow_mut();
            let world = &mut *world;
            if let Some(id) = difficulty {
                if world.difficulty_registry.get(id).is_none() {
                    return Err(unknown("difficulty", id));
                }
            }
            world.difficulty = difficulty.clone();
            world.restore_rng(*seed, *rng_position);
            world.turn = *turn;
            world.current_player = PlayerId(*current_player);
            restore_map(world, map)?;
            restore_players(world, players)?;
            restore_units(world, units, free_unit_slots)?;
            restore_cities(world, cities, free_city_slots, map)?
        };
        let order = engine.world.borrow().players.iter().map(|p| p.id).collect();
        engine.turn_state = TurnStateMachine::resume(order, PlayerId(*current_player), *turn)
            .ok_or_else(|| invalid("current_player is not one of the players"))?;

        // The mods first: what the engine asks the rules below may hang on what
        // they kept
        let hand_back = || -> mlua::Result<()> {
            let lua = &engine.scripts.lua;
            let ctx = lua.create_table()?;
            match mod_state {
                serde_json::Value::Null => ctx.set("state", lua.create_table()?)?,
                state => ctx.set("state", lua.to_value(state)?)?,
            }
            engine.scripts.fire_hook("on_game_load", ctx).map(|_| ())
        };
        hand_back().map_err(|error| LoadError::Mods(error.to_string()))?;
        engine.settle_date();

        // What the save names no price for costs what the rules say
        for city_id in unpriced {
            engine.price_production(city_id);
        }
        for city_id in city_ids {
            engine.update_city(city_id);
        }
        for player in 0..num_players {
            engine.update_visibility(PlayerId(player));
        }
        engine.settle_changes();
        Ok(engine)
    }

    /// `load_game` for a saved game in JSON.
    pub fn load_json(json: &str) -> Result<Self, LoadError> {
        Self::load_game(&SavedGame::from_json(json)?)
    }
}

fn saved_map(tiles: &TileStore, players: usize) -> SavedMap {
    let TileStore {
        width,
        height,
        wrap_x,
        wrap_y,
        terrain,
        vegetation,
        river_edges,
        resource,
        improvement,
        road_level,
        owner,
        // Follows from the tiles that the cities work
        worked_by: _,
        // Written with each player, as what that player has seen
        visibility: _,
        // As many as the save has players
        num_players: _,
    } = tiles;
    // With more players than the grid has characters for, each tile says whose
    // it is
    let owners_fit = players <= grid::MAX_OWNERS;

    let mut extras = Vec::new();
    for idx in 0..terrain.len() {
        let at = tiles.coords(idx);
        // A river between two tiles is written on the one it is north of
        let written_here = |edge: &Edge| {
            let (dx, dy) = edge.step();
            let northern = matches!(edge, Edge::NorthEast | Edge::NorthWest);
            northern || tiles.offset(at.x, at.y, dx, dy).is_none()
        };
        let rivers = Edge::ALL
            .into_iter()
            .filter(|edge| river_edges[idx] & edge.bit() != 0)
            .filter(written_here);
        let tile = SavedTile {
            at: at.into(),
            improvement: improvement[idx].map(|improvement| improvement.0),
            road: road_level[idx],
            rivers: rivers.map(|edge| edge.name().to_string()).collect(),
            resource: resource[idx].map(|resource| resource.0),
            owner: owner[idx].filter(|_| !owners_fit).map(|owner| owner.0),
        };
        let bare = SavedTile {
            at: tile.at,
            improvement: None,
            road: 0,
            rivers: Vec::new(),
            resource: None,
            owner: None,
        };
        if tile != bare {
            extras.push(tile);
        }
    }

    let wooded = vegetation
        .iter()
        .any(|&v| grid::vegetation_letter(v) != '.');
    SavedMap {
        width: *width,
        height: *height,
        wrap_x: *wrap_x,
        wrap_y: *wrap_y,
        terrain: grid::rows(terrain, *width, grid::terrain_letter),
        vegetation: match wooded {
            true => grid::rows(vegetation, *width, grid::vegetation_letter),
            false => Vec::new(),
        },
        owners: match owners_fit {
            true => grid::rows(owner, *width, grid::owner_letter),
            false => Vec::new(),
        },
        tiles: extras,
    }
}

fn saved_players(players: &[Player], tiles: &TileStore) -> Vec<SavedPlayer> {
    let saved = |player: &Player| {
        let Player {
            id,
            name,
            alive,
            human,
            gold,
            science,
            culture,
            researching,
            researched_techs,
            civilization,
            government,
            // Worked out from the units and the cities
            unit_support: _,
        } = player;
        SavedPlayer {
            name: Some(name.clone()),
            alive: *alive,
            human: *human,
            civilization: civilization.clone(),
            government: government.clone(),
            gold: *gold,
            science: *science,
            culture: *culture,
            researching: researching.clone(),
            techs: researched_techs.clone(),
            seen: grid::rows(
                tiles.player_visibility(*id),
                tiles.width,
                grid::visibility_letter,
            ),
        }
    };
    players.iter().map(saved).collect()
}

fn saved_units(
    units: &UnitStore,
    unit_types: &UnitTypeRegistry,
    levels: &ExperienceRegistry,
) -> Vec<SavedUnit> {
    let UnitStore {
        unit_type,
        owner,
        position,
        movement,
        max_movement,
        hp,
        max_hp,
        experience,
        fortified,
        has_moved,
        skipped,
        current_action,
        action_turns_left,
        destination,
        direction,
        dynamic,
        // The handles: those of the units are written with them, and those to
        // come are `free_slots`
        generation: _,
        alive: _,
        free_list: _,
        count: _,
        // Counts changes, for those who keep what they worked out from the units
        revision: _,
    } = units;
    let columns = dynamic.columns();
    let saved = |(id, idx): (crate::id::UnitId, usize)| {
        let unit_type = unit_types.get(unit_type[idx]);
        let attr = |&(name, default): &(&str, &AttrValue)| {
            let value = dynamic.get(name, idx).filter(|value| value != default)?;
            let value = match value {
                AttrValue::Int(value) => SavedAttr::Int(value),
                AttrValue::Float(value) => SavedAttr::Float(value),
                AttrValue::Bool(value) => SavedAttr::Bool(value),
            };
            Some((name.to_string(), value))
        };
        SavedUnit {
            unit_type: unit_type.map(|t| t.name.clone()).unwrap_or_default(),
            owner: owner[idx].0,
            at: position[idx].into(),
            id: Some(id),
            hp: Some(hp[idx]),
            max_hp: Some(max_hp[idx]),
            experience: levels
                .get(experience[idx].into())
                .map(|level| level.id.clone()),
            movement: Some(movement[idx]),
            max_movement: Some(max_movement[idx]),
            fortified: fortified[idx],
            has_moved: has_moved[idx],
            skipped: skipped[idx],
            action: current_action[idx].clone().map(|id| SavedAction {
                id,
                turns_left: action_turns_left[idx],
            }),
            destination: destination[idx].map(At::from),
            facing: direction[idx],
            attrs: columns.iter().filter_map(attr).collect::<BTreeMap<_, _>>(),
        }
    };
    units.iter_alive().map(saved).collect()
}

fn saved_cities(cities: &CityStore, unit_types: &UnitTypeRegistry) -> Vec<SavedCity> {
    let CityStore {
        name,
        owner,
        position,
        population,
        food_stockpile,
        shield_stockpile,
        producing,
        production_cost,
        worked_tiles,
        idle_citizens,
        buildings,
        building_turns,
        culture,
        founded,
        // The handles, as for the units
        generation: _,
        alive: _,
        free_list: _,
        count: _,
        // What the rules make of the city and its tiles, worked out again
        food_per_turn: _,
        growth_threshold: _,
        shields_per_turn: _,
        commerce_per_turn: _,
        culture_per_turn: _,
        // Empty: mods have no way yet to give cities attributes. Once they
        // have, the attributes are saved as those of the units are.
        dynamic: _,
    } = cities;
    let saved = |(id, idx): (CityId, usize)| {
        let item = producing[idx].as_ref().map(|item| match item {
            ProductionItem::Unit { unit_type_id } => {
                let unit_type = unit_types.get(*unit_type_id);
                SavedProduction::Unit(unit_type.map(|t| t.name.clone()).unwrap_or_default())
            }
            ProductionItem::Building { building_id } => {
                SavedProduction::Building(building_id.clone())
            }
            ProductionItem::Wealth => SavedProduction::Wealth,
        });
        // The city's own tile leads the list, and is worked whatever happens
        let center = position[idx];
        let worked = worked_tiles[idx].iter();
        let worked = worked.filter(|&&tile| tile != center);
        SavedCity {
            name: name[idx].clone(),
            owner: owner[idx].0,
            at: center.into(),
            id: Some(id),
            population: population[idx],
            food: food_stockpile[idx],
            shields: shield_stockpile[idx],
            production_cost: item.as_ref().map(|_| production_cost[idx]),
            producing: item,
            worked_tiles: Some(worked.map(|&tile| tile.into()).collect()),
            idle_citizens: Some(idle_citizens[idx]),
            buildings: buildings[idx].clone(),
            built: building_turns[idx].clone(),
            culture: culture[idx],
            founded: founded[idx],
        }
    };
    cities.iter_alive().map(saved).collect()
}

/// A tile of the map, or an error that names what was to be there.
fn on_map(world: &World, at: At, what: &str) -> Result<TileCoord, LoadError> {
    match at.0 < world.tiles.width && at.1 < world.tiles.height {
        true => Ok(at.into()),
        false => Err(invalid(format!(
            "{what} is at [{}, {}], which is not on the map",
            at.0, at.1
        ))),
    }
}

/// One of the players, or an error that names what was to be theirs.
fn player(world: &World, owner: u8, what: &str) -> Result<PlayerId, LoadError> {
    match usize::from(owner) < world.players.len() {
        true => Ok(PlayerId(owner)),
        false => Err(invalid(format!(
            "{what} belongs to player {owner}, and there is no such player"
        ))),
    }
}

fn restore_map(world: &mut World, map: &SavedMap) -> Result<(), LoadError> {
    let SavedMap {
        width,
        height,
        terrain,
        vegetation,
        owners,
        tiles,
        // The world was made with them
        wrap_x: _,
        wrap_y: _,
    } = map;
    let size = (*width, *height);
    if let Some(terrain) = grid::cells("terrain", terrain, size, grid::terrain)? {
        world.tiles.terrain = terrain;
    }
    if let Some(vegetation) = grid::cells("vegetation", vegetation, size, grid::vegetation)? {
        world.tiles.vegetation = vegetation;
    }
    if let Some(owners) = grid::cells("owners", owners, size, grid::owner)? {
        for owner in owners.iter().flatten() {
            player(world, owner.0, "a tile")?;
        }
        world.tiles.owner = owners;
    }

    for tile in tiles {
        let SavedTile {
            at,
            improvement,
            road,
            rivers,
            resource,
            owner,
        } = tile;
        let at = on_map(world, *at, "a tile")?;
        let idx = world.tiles.idx(at.x, at.y);
        world.tiles.improvement[idx] = improvement.map(ImprovementId);
        world.tiles.road_level[idx] = *road;
        world.tiles.resource[idx] = resource.map(ResourceId);
        for river in rivers {
            let edge = Edge::from_name(river).ok_or_else(|| unknown("edge of a tile", river))?;
            world.tiles.set_river(at.x, at.y, edge, true);
        }
        if let Some(owner) = *owner {
            world.tiles.owner[idx] = Some(player(world, owner, "a tile")?);
        }
    }
    Ok(())
}

fn restore_players(world: &mut World, players: &[SavedPlayer]) -> Result<(), LoadError> {
    let size = (world.tiles.width, world.tiles.height);
    for (index, saved) in players.iter().enumerate() {
        let SavedPlayer {
            name,
            alive,
            human,
            civilization,
            government,
            gold,
            science,
            culture,
            researching,
            techs,
            seen,
        } = saved;
        let ruler = match civilization {
            Some(id) => {
                let civilization = world.civilization_registry.get(id);
                let civilization = civilization.ok_or_else(|| unknown("civilization", id))?;
                Some(civilization.ruler_name.clone())
            }
            None => None,
        };
        if let Some(id) = government {
            if world.government_registry.get(id).is_none() {
                return Err(unknown("government", id));
            }
        }
        let known = |tech: &String| {
            tech.starts_with("future_tech_") || world.tech_registry.get(tech).is_some()
        };
        if let Some(tech) = techs.iter().chain(researching).find(|t| !known(t)) {
            return Err(unknown("technology", tech));
        }
        let seen = grid::cells("seen", seen, size, grid::visibility)?;

        let id = PlayerId(index as u8);
        if let Some(seen) = seen {
            world.tiles.player_visibility_mut(id).copy_from_slice(&seen);
        }
        let player = &mut world.players[index];
        if let Some(name) = name.clone().or(ruler) {
            player.name = name;
        }
        player.alive = *alive;
        player.human = *human;
        player.civilization = civilization.clone();
        player.government = government.clone();
        player.gold = *gold;
        player.science = *science;
        player.culture = *culture;
        player.researching = researching.clone();
        player.researched_techs = techs.clone();
    }
    Ok(())
}

fn restore_units(
    world: &mut World,
    units: &[SavedUnit],
    free_slots: &[crate::id::UnitId],
) -> Result<(), LoadError> {
    // The units that say which handle they have take their slots first. Then
    // the slots left over are free in the order the save gives, and the other
    // units take them as new units would.
    let set_free_slots = |world: &mut World| match world.units.set_free_slots(free_slots) {
        true => Ok(()),
        false => Err(invalid(
            "free_unit_slots names a slot twice, or one that holds a unit",
        )),
    };
    for unit in units.iter().filter(|unit| unit.id.is_some()) {
        restore_unit(world, unit)?;
    }
    set_free_slots(world)?;
    for unit in units.iter().filter(|unit| unit.id.is_none()) {
        restore_unit(world, unit)?;
    }
    Ok(())
}

fn restore_unit(world: &mut World, unit: &SavedUnit) -> Result<(), LoadError> {
    let SavedUnit {
        unit_type: type_name,
        owner,
        at,
        id,
        hp,
        max_hp,
        experience,
        movement,
        max_movement,
        fortified,
        has_moved,
        skipped,
        action,
        destination,
        facing,
        attrs,
    } = unit;
    let what = format!("a {type_name}");
    let owner = player(world, *owner, &what)?;
    let at = on_map(world, *at, &what)?;
    let destination = match *destination {
        Some(destination) => Some(on_map(world, destination, "the destination of a unit")?),
        None => None,
    };
    if let Some(action) = action {
        if world.action_registry.get(&action.id).is_none() {
            return Err(unknown("action", &action.id));
        }
    }

    let level = match experience {
        Some(id) => {
            let place = world.experience_levels.place(id);
            place.ok_or_else(|| unknown("level of experience", id))?
        }
        None => world.experience_levels.initial(),
    };
    let unit_type = world
        .unit_types
        .get_by_name(type_name)
        .ok_or_else(|| unknown("unit type", type_name))?;
    let idx = match *id {
        Some(id) => {
            let units = &mut world.units;
            if !units.spawn_at(id, unit_type.id, owner, at, unit_type) {
                return Err(invalid(format!(
                    "two units have the handle {}/{}",
                    id.index, id.generation
                )));
            }
            id.index as usize
        }
        None => {
            let units = &mut world.units;
            units.spawn(unit_type.id, owner, at, unit_type).index as usize
        }
    };
    // The level and the hit points that come with it, where the mod has levels
    if world.set_unit_experience(idx, level) {
        world.units.hp[idx] = world.units.max_hp[idx];
    }

    let units = &mut world.units;
    units.hp[idx] = hp.unwrap_or(units.hp[idx]);
    units.max_hp[idx] = max_hp.unwrap_or(units.max_hp[idx]);
    units.movement[idx] = movement.unwrap_or(units.movement[idx]);
    units.max_movement[idx] = max_movement.unwrap_or(units.max_movement[idx]);
    units.fortified[idx] = *fortified;
    units.has_moved[idx] = *has_moved;
    units.skipped[idx] = *skipped;
    if let Some(SavedAction { id, turns_left }) = action {
        units.current_action[idx] = Some(id.clone());
        units.action_turns_left[idx] = *turns_left;
    }
    units.destination[idx] = destination;
    units.direction[idx] = *facing;

    for (name, &value) in attrs {
        // A whole number will do for an attribute that takes fractions
        let column = units.dynamic.get(name, idx);
        let value = match (column, value) {
            (None, _) => return Err(unknown("attribute of units", name)),
            (Some(AttrValue::Int(_)), SavedAttr::Int(value)) => AttrValue::Int(value),
            (Some(AttrValue::Float(_)), SavedAttr::Float(value)) => AttrValue::Float(value),
            (Some(AttrValue::Float(_)), SavedAttr::Int(value)) => AttrValue::Float(value as f32),
            (Some(AttrValue::Bool(_)), SavedAttr::Bool(value)) => AttrValue::Bool(value),
            (Some(_), _) => {
                return Err(invalid(format!(
                    "the attribute '{name}' of a unit has a value of the wrong type"
                )))
            }
        };
        // The column exists and takes the type: both were just checked
        let _ = units.dynamic.set(name, idx, value);
    }
    Ok(())
}

/// Restores the cities. Returns their handles in the order of the store, and
/// those of the cities that build something the save names no price for.
fn restore_cities(
    world: &mut World,
    cities: &[SavedCity],
    free_slots: &[CityId],
    map: &SavedMap,
) -> Result<(Vec<CityId>, Vec<CityId>), LoadError> {
    let mut unpriced = Vec::new();
    let mut restore = |world: &mut World, city: &SavedCity| -> Result<(), LoadError> {
        let city_id = restore_city(world, city)?;
        if city.producing.is_some() && city.production_cost.is_none() {
            unpriced.push(city_id);
        }
        Ok(())
    };
    // In the order of the units, for the reason given there
    let set_free_slots = |world: &mut World| match world.cities.set_free_slots(free_slots) {
        true => Ok(()),
        false => Err(invalid(
            "free_city_slots names a slot twice, or one that holds a city",
        )),
    };
    for city in cities.iter().filter(|city| city.id.is_some()) {
        restore(world, city)?;
    }
    set_free_slots(world)?;
    for city in cities.iter().filter(|city| city.id.is_none()) {
        restore(world, city)?;
    }

    let cities: Vec<(CityId, usize)> = world.cities.iter_alive().collect();
    // A save that says nothing of whose the land is leaves it to the rules, which
    // draw the borders of its cities
    if map.owners.is_empty() && map.tiles.iter().all(|tile| tile.owner.is_none()) {
        world.borders_stale = true;
    }
    let city_ids = cities.into_iter().map(|(city_id, _)| city_id).collect();
    Ok((city_ids, unpriced))
}

fn restore_city(world: &mut World, city: &SavedCity) -> Result<CityId, LoadError> {
    let SavedCity {
        name,
        owner,
        at,
        id,
        population,
        food,
        shields,
        producing,
        production_cost,
        worked_tiles,
        idle_citizens,
        buildings,
        built,
        culture,
        founded,
    } = city;
    let what = format!("the city {name}");
    let owner = player(world, *owner, &what)?;
    let at = on_map(world, *at, &what)?;
    if world
        .cities
        .iter_alive()
        .any(|(_, idx)| world.cities.position[idx] == at)
    {
        return Err(invalid(format!("{what} stands where another city does")));
    }
    if *population < 1 {
        return Err(invalid(format!("{what} has no citizens")));
    }
    if let Some(building) = buildings
        .iter()
        .find(|b| world.building_registry.get(b).is_none())
    {
        return Err(unknown("building", building));
    }
    if let Some(building) = built.keys().find(|b| !buildings.contains(b)) {
        return Err(invalid(format!(
            "{what} has no {building} to have been built in a turn"
        )));
    }
    let (producing, cost) = match producing {
        Some(SavedProduction::Unit(name)) => {
            let unit_type = world.unit_types.get_by_name(name);
            let unit_type = unit_type.ok_or_else(|| unknown("unit type", name))?;
            let item = ProductionItem::Unit {
                unit_type_id: unit_type.id,
            };
            (Some(item), unit_type.cost)
        }
        Some(SavedProduction::Building(id)) => {
            let building = world.building_registry.get(id);
            let building = building.ok_or_else(|| unknown("building", id))?;
            let item = ProductionItem::Building {
                building_id: id.clone(),
            };
            (Some(item), building.cost)
        }
        Some(SavedProduction::Wealth) => (Some(ProductionItem::Wealth), 0),
        None => (None, 0),
    };
    let worked = match worked_tiles {
        Some(tiles) => {
            let on_map = |&tile: &At| on_map(world, tile, "a tile that a city works");
            Some(tiles.iter().map(on_map).collect::<Result<Vec<_>, _>>()?)
        }
        None => None,
    };

    let city_id = match *id {
        Some(id) => {
            if !world.cities.spawn_at(id, name.clone(), owner, at) {
                return Err(invalid(format!(
                    "two cities have the handle {}/{}",
                    id.index, id.generation
                )));
            }
            id
        }
        None => world.cities.spawn(name.clone(), owner, at),
    };
    let idx = city_id.index as usize;
    let turn = world.turn;
    let cities = &mut world.cities;
    cities.population[idx] = *population;
    cities.food_stockpile[idx] = *food;
    cities.shield_stockpile[idx] = *shields;
    cities.producing[idx] = producing;
    cities.production_cost[idx] = production_cost.unwrap_or(cost);
    cities.buildings[idx] = buildings.clone();
    // A building that the save gives no turn is as good as built just now
    let built_in = |building: &String| built.get(building).copied().unwrap_or(turn);
    cities.building_turns[idx] = buildings
        .iter()
        .map(|building| (building.clone(), built_in(building)))
        .collect();
    cities.culture[idx] = *culture;
    cities.founded[idx] = *founded;

    // Citizens that the save gives no place are put to work by the rules, when
    // the engine brings the city up to date
    let placed = worked.as_ref().map_or(0, |tiles| tiles.len() as i32);
    let unplaced = match worked {
        Some(_) => *population - placed,
        None => 0,
    };
    cities.idle_citizens[idx] = idle_citizens.unwrap_or(unplaced).max(0);
    let mut worked_tiles = vec![at];
    worked_tiles.extend(worked.unwrap_or_default());
    for tile in &worked_tiles {
        let tile_idx = world.tiles.idx(tile.x, tile.y);
        if world.tiles.worked_by[tile_idx].is_some() {
            return Err(invalid(format!(
                "{what} works the tile [{}, {}], which is worked already",
                tile.x, tile.y
            )));
        }
        world.tiles.worked_by[tile_idx] = Some(city_id);
    }
    world.cities.worked_tiles[idx] = worked_tiles;
    Ok(city_id)
}
