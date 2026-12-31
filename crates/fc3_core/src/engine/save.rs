use std::collections::BTreeMap;

use mlua::LuaSerdeExt;

use crate::city::ProductionItem;
use crate::dynamic::AttrValue;
use crate::id::CityId;
use crate::save::{
    grid, At, LoadError, SavedAction, SavedAttr, SavedCity, SavedGame, SavedMap, SavedPlayer,
    SavedProduction, SavedTile, SavedUnit, SAVE_VERSION,
};
use crate::tile::Edge;
use crate::turn::TurnStateMachine;
use crate::types::{ImprovementId, PlayerId, ResourceId, TileCoord};
use crate::world::{World, WorldConfig};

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

        let world = self.world.borrow();
        Ok(SavedGame {
            version: SAVE_VERSION,
            mods: self.mod_paths.clone(),
            max_turns: self.max_turns,
            turn: self.turn_state.turn_number,
            current_player: self.turn_state.current_player().0,
            seed: world.rng_seed,
            rng_position: world.rng_position(),
            map: saved_map(&world),
            players: saved_players(&world),
            units: saved_units(&world),
            cities: saved_cities(&world),
            free_unit_slots: world.units.free_slots(),
            free_city_slots: world.cities.free_slots(),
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
        if saved.version > SAVE_VERSION {
            return Err(LoadError::Version(saved.version));
        }
        let map = &saved.map;
        if map.width == 0 || map.height == 0 {
            return Err(invalid("the map has no tiles"));
        }
        let num_players = u8::try_from(saved.players.len())
            .ok()
            .filter(|&players| players > 0 && players < u8::MAX)
            .ok_or_else(|| invalid("a game has from 1 to 254 players"))?;

        let world = World::blank(&WorldConfig {
            width: map.width,
            height: map.height,
            wrap_x: map.wrap_x,
            wrap_y: map.wrap_y,
            num_players,
            seed: saved.seed,
        });
        let mut engine = Self::boot(world, &saved.mods, saved.max_turns)
            .map_err(|error| LoadError::Mods(error.to_string()))?;

        let cities = {
            let mut world = engine.world.borrow_mut();
            let world = &mut *world;
            world.restore_rng(saved.seed, saved.rng_position);
            world.turn = saved.turn;
            world.current_player = PlayerId(saved.current_player);
            restore_map(world, map)?;
            restore_players(world, &saved.players)?;
            restore_units(world, saved)?;
            restore_cities(world, saved)?
        };
        let order = engine.world.borrow().players.iter().map(|p| p.id).collect();
        engine.turn_state =
            TurnStateMachine::resume(order, PlayerId(saved.current_player), saved.turn)
                .ok_or_else(|| invalid("current_player is not one of the players"))?;

        // The mods first: what the engine asks the rules below may hang on what
        // they kept
        let hand_back = || -> mlua::Result<()> {
            let lua = &engine.scripts.lua;
            let ctx = lua.create_table()?;
            match &saved.mod_state {
                serde_json::Value::Null => ctx.set("state", lua.create_table()?)?,
                state => ctx.set("state", lua.to_value(state)?)?,
            }
            engine.scripts.fire_hook("on_game_load", ctx).map(|_| ())
        };
        hand_back().map_err(|error| LoadError::Mods(error.to_string()))?;

        for city_id in cities {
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

fn saved_map(world: &World) -> SavedMap {
    let tiles = &world.tiles;
    // With more players than the grid has characters for, each tile says whose
    // it is
    let owners_fit = world.players.len() <= grid::MAX_OWNERS;

    let mut extras = Vec::new();
    for idx in 0..tiles.terrain.len() {
        let at = tiles.coords(idx);
        // A river between two tiles is written on the one it is north of
        let written_here = |edge: &Edge| {
            let (dx, dy) = edge.step();
            let northern = matches!(edge, Edge::NorthEast | Edge::NorthWest);
            northern || tiles.offset(at.x, at.y, dx, dy).is_none()
        };
        let rivers = Edge::ALL
            .into_iter()
            .filter(|edge| tiles.river_edges[idx] & edge.bit() != 0)
            .filter(written_here);
        let tile = SavedTile {
            at: at.into(),
            improvement: tiles.improvement[idx].map(|improvement| improvement.0),
            road: tiles.road_level[idx],
            rivers: rivers.map(|edge| edge.name().to_string()).collect(),
            resource: tiles.resource[idx].map(|resource| resource.0),
            owner: tiles.owner[idx]
                .filter(|_| !owners_fit)
                .map(|owner| owner.0),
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

    let wooded = tiles
        .vegetation
        .iter()
        .any(|&v| grid::vegetation_letter(v) != '.');
    SavedMap {
        width: tiles.width,
        height: tiles.height,
        wrap_x: tiles.wrap_x,
        wrap_y: tiles.wrap_y,
        terrain: grid::rows(&tiles.terrain, tiles.width, grid::terrain_letter),
        vegetation: match wooded {
            true => grid::rows(&tiles.vegetation, tiles.width, grid::vegetation_letter),
            false => Vec::new(),
        },
        owners: match owners_fit {
            true => grid::rows(&tiles.owner, tiles.width, grid::owner_letter),
            false => Vec::new(),
        },
        tiles: extras,
    }
}

fn saved_players(world: &World) -> Vec<SavedPlayer> {
    let saved = |player: &crate::world::Player| SavedPlayer {
        name: Some(player.name.clone()),
        alive: player.alive,
        civilization: player.civilization.clone(),
        government: player.government.clone(),
        gold: player.gold,
        science: player.science,
        culture: player.culture,
        researching: player.researching.clone(),
        techs: player.researched_techs.clone(),
        seen: grid::rows(
            world.tiles.player_visibility(player.id),
            world.tiles.width,
            grid::visibility_letter,
        ),
    };
    world.players.iter().map(saved).collect()
}

fn saved_units(world: &World) -> Vec<SavedUnit> {
    let units = &world.units;
    let columns = units.dynamic.columns();
    let saved = |(id, idx): (crate::id::UnitId, usize)| {
        let unit_type = world.unit_types.get(units.unit_type[idx]);
        let attr = |&(name, default): &(&str, &AttrValue)| {
            let value = units
                .dynamic
                .get(name, idx)
                .filter(|value| value != default)?;
            let value = match value {
                AttrValue::Int(value) => SavedAttr::Int(value),
                AttrValue::Float(value) => SavedAttr::Float(value),
                AttrValue::Bool(value) => SavedAttr::Bool(value),
            };
            Some((name.to_string(), value))
        };
        SavedUnit {
            unit_type: unit_type.map(|t| t.name.clone()).unwrap_or_default(),
            owner: units.owner[idx].0,
            at: units.position[idx].into(),
            id: Some(id),
            hp: Some(units.hp[idx]),
            max_hp: Some(units.max_hp[idx]),
            movement: Some(units.movement[idx]),
            max_movement: Some(units.max_movement[idx]),
            fortified: units.fortified[idx],
            has_moved: units.has_moved[idx],
            skipped: units.skipped[idx],
            action: units.current_action[idx].clone().map(|id| SavedAction {
                id,
                turns_left: units.action_turns_left[idx],
            }),
            destination: units.destination[idx].map(At::from),
            facing: units.direction[idx],
            attrs: columns.iter().filter_map(attr).collect::<BTreeMap<_, _>>(),
        }
    };
    units.iter_alive().map(saved).collect()
}

fn saved_cities(world: &World) -> Vec<SavedCity> {
    let cities = &world.cities;
    let saved = |(id, idx): (CityId, usize)| {
        let producing = cities.producing[idx].as_ref().map(|item| match item {
            ProductionItem::Unit { .. } => SavedProduction::Unit(world.production_item_name(item)),
            ProductionItem::Building { building_id } => {
                SavedProduction::Building(building_id.clone())
            }
            ProductionItem::Wealth => SavedProduction::Wealth,
        });
        // The city's own tile leads the list, and is worked whatever happens
        let center = cities.position[idx];
        let worked = cities.worked_tiles[idx].iter();
        let worked = worked.filter(|&&tile| tile != center);
        SavedCity {
            name: cities.name[idx].clone(),
            owner: cities.owner[idx].0,
            at: center.into(),
            id: Some(id),
            population: cities.population[idx],
            food: cities.food_stockpile[idx],
            shields: cities.shield_stockpile[idx],
            producing,
            production_cost: cities.producing[idx]
                .as_ref()
                .map(|_| cities.production_cost[idx]),
            worked_tiles: Some(worked.map(|&tile| tile.into()).collect()),
            idle_citizens: Some(cities.idle_citizens[idx]),
            buildings: cities.buildings[idx].clone(),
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
    let size = (map.width, map.height);
    if let Some(terrain) = grid::cells("terrain", &map.terrain, size, grid::terrain)? {
        world.tiles.terrain = terrain;
    }
    if let Some(vegetation) = grid::cells("vegetation", &map.vegetation, size, grid::vegetation)? {
        world.tiles.vegetation = vegetation;
    }
    if let Some(owners) = grid::cells("owners", &map.owners, size, grid::owner)? {
        for owner in owners.iter().flatten() {
            player(world, owner.0, "a tile")?;
        }
        world.tiles.owner = owners;
    }

    for tile in &map.tiles {
        let at = on_map(world, tile.at, "a tile")?;
        let idx = world.tiles.idx(at.x, at.y);
        world.tiles.improvement[idx] = tile.improvement.map(ImprovementId);
        world.tiles.road_level[idx] = tile.road;
        world.tiles.resource[idx] = tile.resource.map(ResourceId);
        for river in &tile.rivers {
            let edge = Edge::from_name(river).ok_or_else(|| unknown("edge of a tile", river))?;
            world.tiles.set_river(at.x, at.y, edge, true);
        }
        if let Some(owner) = tile.owner {
            world.tiles.owner[idx] = Some(player(world, owner, "a tile")?);
        }
    }
    Ok(())
}

fn restore_players(world: &mut World, players: &[SavedPlayer]) -> Result<(), LoadError> {
    let size = (world.tiles.width, world.tiles.height);
    for (index, saved) in players.iter().enumerate() {
        let civilization = match &saved.civilization {
            Some(id) => Some(
                world
                    .civilization_registry
                    .get(id)
                    .ok_or_else(|| unknown("civilization", id))?,
            ),
            None => None,
        };
        if let Some(id) = &saved.government {
            if world.government_registry.get(id).is_none() {
                return Err(unknown("government", id));
            }
        }
        let known = |tech: &String| {
            tech.starts_with("future_tech_") || world.tech_registry.get(tech).is_some()
        };
        if let Some(tech) = saved
            .techs
            .iter()
            .chain(&saved.researching)
            .find(|t| !known(t))
        {
            return Err(unknown("technology", tech));
        }
        let ruler = civilization.map(|civilization| civilization.ruler_name.clone());
        let seen = grid::cells("seen", &saved.seen, size, grid::visibility)?;

        let id = PlayerId(index as u8);
        if let Some(seen) = seen {
            world.tiles.player_visibility_mut(id).copy_from_slice(&seen);
        }
        let player = &mut world.players[index];
        if let Some(name) = saved.name.clone().or(ruler) {
            player.name = name;
        }
        player.alive = saved.alive;
        player.civilization = saved.civilization.clone();
        player.government = saved.government.clone();
        player.gold = saved.gold;
        player.science = saved.science;
        player.culture = saved.culture;
        player.researching = saved.researching.clone();
        player.researched_techs = saved.techs.clone();
    }
    Ok(())
}

fn restore_units(world: &mut World, saved: &SavedGame) -> Result<(), LoadError> {
    // The units that say which handle they have take their slots first. Then
    // the slots left over are free in the order the save gives, and the other
    // units take them as new units would.
    let with_handle = saved.units.iter().filter(|unit| unit.id.is_some());
    let without = saved.units.iter().filter(|unit| unit.id.is_none());
    let mut slots_are_set = false;
    for unit in with_handle.chain(without) {
        if unit.id.is_none() && !slots_are_set {
            set_free_unit_slots(world, saved)?;
            slots_are_set = true;
        }
        restore_unit(world, unit)?;
    }
    if !slots_are_set {
        set_free_unit_slots(world, saved)?;
    }
    Ok(())
}

fn set_free_unit_slots(world: &mut World, saved: &SavedGame) -> Result<(), LoadError> {
    match world.units.set_free_slots(&saved.free_unit_slots) {
        true => Ok(()),
        false => Err(invalid(
            "free_unit_slots names a slot twice, or one that holds a unit",
        )),
    }
}

fn restore_unit(world: &mut World, unit: &SavedUnit) -> Result<(), LoadError> {
    let what = format!("a {}", unit.unit_type);
    let owner = player(world, unit.owner, &what)?;
    let at = on_map(world, unit.at, &what)?;
    let destination = match unit.destination {
        Some(destination) => Some(on_map(world, destination, "the destination of a unit")?),
        None => None,
    };
    if let Some(action) = &unit.action {
        if world.action_registry.get(&action.id).is_none() {
            return Err(unknown("action", &action.id));
        }
    }

    let World {
        units, unit_types, ..
    } = world;
    let unit_type = unit_types
        .get_by_name(&unit.unit_type)
        .ok_or_else(|| unknown("unit type", &unit.unit_type))?;
    let idx = match unit.id {
        Some(id) => {
            if !units.spawn_at(id, unit_type.id, owner, at, unit_type) {
                return Err(invalid(format!(
                    "two units have the handle {}/{}",
                    id.index, id.generation
                )));
            }
            id.index as usize
        }
        None => units.spawn(unit_type.id, owner, at, unit_type).index as usize,
    };

    units.hp[idx] = unit.hp.unwrap_or(units.hp[idx]);
    units.max_hp[idx] = unit.max_hp.unwrap_or(units.max_hp[idx]);
    units.movement[idx] = unit.movement.unwrap_or(units.movement[idx]);
    units.max_movement[idx] = unit.max_movement.unwrap_or(units.max_movement[idx]);
    units.fortified[idx] = unit.fortified;
    units.has_moved[idx] = unit.has_moved;
    units.skipped[idx] = unit.skipped;
    if let Some(action) = &unit.action {
        units.current_action[idx] = Some(action.id.clone());
        units.action_turns_left[idx] = action.turns_left;
    }
    units.destination[idx] = destination;
    units.direction[idx] = unit.facing;

    for (name, &value) in &unit.attrs {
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

/// Restores the cities, and returns their handles in the order of the store.
fn restore_cities(world: &mut World, saved: &SavedGame) -> Result<Vec<CityId>, LoadError> {
    let with_handle = saved.cities.iter().filter(|city| city.id.is_some());
    let without = saved.cities.iter().filter(|city| city.id.is_none());
    let mut slots_are_set = false;
    for city in with_handle.chain(without) {
        if city.id.is_none() && !slots_are_set {
            set_free_city_slots(world, saved)?;
            slots_are_set = true;
        }
        restore_city(world, city)?;
    }
    if !slots_are_set {
        set_free_city_slots(world, saved)?;
    }

    let cities: Vec<(CityId, usize)> = world.cities.iter_alive().collect();
    // A save that says nothing of whose the land is gives each city the land
    // around it, as founding the city would have
    let map = &saved.map;
    if map.owners.is_empty() && map.tiles.iter().all(|tile| tile.owner.is_none()) {
        for &(_, idx) in &cities {
            let owner = world.cities.owner[idx];
            for tile in Engine::city_radius_static(&world.tiles, world.cities.position[idx]) {
                let tile_idx = world.tiles.idx(tile.x, tile.y);
                world.tiles.owner[tile_idx].get_or_insert(owner);
            }
        }
    }
    Ok(cities.into_iter().map(|(city_id, _)| city_id).collect())
}

fn set_free_city_slots(world: &mut World, saved: &SavedGame) -> Result<(), LoadError> {
    match world.cities.set_free_slots(&saved.free_city_slots) {
        true => Ok(()),
        false => Err(invalid(
            "free_city_slots names a slot twice, or one that holds a city",
        )),
    }
}

fn restore_city(world: &mut World, city: &SavedCity) -> Result<(), LoadError> {
    let what = format!("the city {}", city.name);
    let owner = player(world, city.owner, &what)?;
    let at = on_map(world, city.at, &what)?;
    if world
        .cities
        .iter_alive()
        .any(|(_, idx)| world.cities.position[idx] == at)
    {
        return Err(invalid(format!("{what} stands where another city does")));
    }
    if city.population < 1 {
        return Err(invalid(format!("{what} has no citizens")));
    }
    if let Some(building) = city
        .buildings
        .iter()
        .find(|b| world.building_registry.get(b).is_none())
    {
        return Err(unknown("building", building));
    }
    let (producing, cost) = match &city.producing {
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
    let worked = match &city.worked_tiles {
        Some(tiles) => {
            let on_map = |&tile: &At| on_map(world, tile, "a tile that a city works");
            Some(tiles.iter().map(on_map).collect::<Result<Vec<_>, _>>()?)
        }
        None => None,
    };

    let city_id = match city.id {
        Some(id) => {
            if !world.cities.spawn_at(id, city.name.clone(), owner, at) {
                return Err(invalid(format!(
                    "two cities have the handle {}/{}",
                    id.index, id.generation
                )));
            }
            id
        }
        None => world.cities.spawn(city.name.clone(), owner, at),
    };
    let idx = city_id.index as usize;
    let cities = &mut world.cities;
    cities.population[idx] = city.population;
    cities.food_stockpile[idx] = city.food;
    cities.shield_stockpile[idx] = city.shields;
    cities.producing[idx] = producing;
    cities.production_cost[idx] = city.production_cost.unwrap_or(cost);
    cities.buildings[idx] = city.buildings.clone();

    // Citizens that the save gives no place are put to work by the rules, when
    // the engine brings the city up to date
    let placed = worked.as_ref().map_or(0, |tiles| tiles.len() as i32);
    let unplaced = match worked {
        Some(_) => city.population - placed,
        None => 0,
    };
    cities.idle_citizens[idx] = city.idle_citizens.unwrap_or(unplaced).max(0);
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
    Ok(())
}
