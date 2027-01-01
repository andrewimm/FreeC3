use mlua::{Lua, Result as LuaResult, Value};

use crate::id::CityId;
use crate::scripting::api_engine::{assign, shared_world};
use crate::scripting::api_tile::coord_table;

/// Encode a `CityId` as a single Lua integer: `(generation << 32) | index`.
pub fn city_id_to_lua(id: CityId) -> i64 {
    ((id.generation as i64) << 32) | (id.index as i64)
}

/// Decode a Lua integer back to a `CityId`.
pub fn lua_to_city_id(val: i64) -> CityId {
    CityId {
        index: (val & 0xFFFF_FFFF) as u32,
        generation: ((val >> 32) & 0xFFFF_FFFF) as u32,
    }
}

/// Register the `City` Lua global table and its functions.
pub fn register(lua: &Lua) -> LuaResult<()> {
    let city_table = lua.create_table()?;

    // City.get(city_id_int, attr_name) -> value | nil
    city_table.set(
        "get",
        lua.create_function(|lua, (cid_int, attr): (i64, String)| {
            let world = shared_world(lua)?;
            let world = world.borrow();
            let cid = lua_to_city_id(cid_int);
            let idx = match world.cities.get(cid) {
                Some(i) => i,
                None => return Ok(Value::Nil),
            };

            let val: Value = match attr.as_str() {
                "name" => Value::String(lua.create_string(&world.cities.name[idx])?),
                "owner" => Value::Integer(world.cities.owner[idx].0 as i64),
                "x" => Value::Integer(world.cities.position[idx].x as i64),
                "y" => Value::Integer(world.cities.position[idx].y as i64),
                "population" => Value::Integer(world.cities.population[idx] as i64),
                "idle_citizens" => Value::Integer(world.cities.idle_citizens[idx] as i64),
                "food_stockpile" => Value::Integer(world.cities.food_stockpile[idx] as i64),
                "food_per_turn" => Value::Integer(world.cities.food_per_turn[idx] as i64),
                "shield_stockpile" => Value::Integer(world.cities.shield_stockpile[idx] as i64),
                "shields_per_turn" => Value::Integer(world.cities.shields_per_turn[idx] as i64),
                "commerce_per_turn" => Value::Integer(world.cities.commerce_per_turn[idx] as i64),
                "production_cost" => Value::Integer(world.cities.production_cost[idx] as i64),
                "culture" => Value::Integer(world.cities.culture[idx] as i64),
                "culture_per_turn" => Value::Integer(world.cities.culture_per_turn[idx] as i64),
                "founded" => Value::Integer(world.cities.founded[idx] as i64),
                "producing" => match &world.cities.producing[idx] {
                    Some(crate::city::ProductionItem::Unit { unit_type_id }) => {
                        match world.unit_types.get(*unit_type_id) {
                            Some(ut) => Value::String(lua.create_string(&ut.name)?),
                            None => Value::Nil,
                        }
                    }
                    Some(crate::city::ProductionItem::Building { building_id }) => {
                        Value::String(lua.create_string(building_id)?)
                    }
                    Some(crate::city::ProductionItem::Wealth) => {
                        Value::String(lua.create_string("wealth")?)
                    }
                    None => Value::Nil,
                },
                "buildings" => {
                    let buildings = &world.cities.buildings[idx];
                    Value::Table(lua.create_sequence_from(buildings.iter().map(String::as_str))?)
                }
                _ => Value::Nil,
            };
            Ok(val)
        })?,
    )?;

    // City.set(city_id_int, attr_name, value) -> bool
    city_table.set(
        "set",
        lua.create_function(|lua, (cid_int, attr, value): (i64, String, Value)| {
            let world = shared_world(lua)?;
            let mut world = world.borrow_mut();
            let cid = lua_to_city_id(cid_int);
            let idx = match world.cities.get(cid) {
                Some(i) => i,
                None => return Ok(false),
            };

            let cities = &mut world.cities;
            let slot = match attr.as_str() {
                "population" => &mut cities.population[idx],
                "food_stockpile" => &mut cities.food_stockpile[idx],
                "shield_stockpile" => &mut cities.shield_stockpile[idx],
                "culture" => &mut cities.culture[idx],
                _ => return Ok(false),
            };
            let stored = assign(slot, value.as_integer().map(|v| v as i32));
            if stored {
                world.changed_cities.push(cid);
                // How far a city's border reaches hangs on its culture
                world.borders_stale |= attr == "culture";
            }
            Ok(stored)
        })?,
    )?;

    // City.cities_for_player(player_id) -> array of city_id integers
    city_table.set(
        "cities_for_player",
        lua.create_function(|lua, player_id: i64| {
            let world = shared_world(lua)?;
            let world = world.borrow();
            let pid = crate::types::PlayerId(player_id as u8);
            let owned = world
                .cities
                .iter_alive()
                .filter(|&(_, idx)| world.cities.owner[idx] == pid)
                .map(|(cid, _)| city_id_to_lua(cid));
            lua.create_sequence_from(owned)
        })?,
    )?;

    // City.get_worked_tiles(city_id_int) -> array of {x, y} tables
    city_table.set(
        "get_worked_tiles",
        lua.create_function(|lua, cid_int: i64| {
            let world = shared_world(lua)?;
            let world = world.borrow();
            let cid = lua_to_city_id(cid_int);
            let idx = match world.cities.get(cid) {
                Some(i) => i,
                None => return Ok(Value::Nil),
            };

            let result = lua.create_table()?;
            for (i, &coord) in world.cities.worked_tiles[idx].iter().enumerate() {
                result.set(i + 1, coord_table(lua, coord)?)?;
            }
            Ok(Value::Table(result))
        })?,
    )?;

    // City.create(name, owner, x, y) -> city_id integer
    // Creates a new city and pushes events/ids to pending queues.
    city_table.set(
        "create",
        lua.create_function(|lua, (name, owner, x, y): (String, i64, i64, i64)| {
            let world = shared_world(lua)?;
            let mut world = world.borrow_mut();
            let player = crate::types::PlayerId(owner as u8);
            let pos = crate::types::TileCoord {
                x: x as u32,
                y: y as u32,
            };

            let city_id = world.cities.spawn(name.clone(), player, pos);
            world.cities.founded[city_id.index as usize] = world.turn;

            // What land the new city has, and takes from others, the rules say
            world.borders_stale = true;
            // And a tile with a city on it is not the tile it was, to the rules
            // that say what a tile yields or what it costs to cross
            world.changed_tiles.push(pos);

            // Push pending event and city_id
            world
                .pending_events
                .push(crate::protocol::Event::CityFounded {
                    city_id,
                    at: pos,
                    name,
                    owner: player,
                });
            world.pending_city_ids.push(city_id);

            Ok(city_id_to_lua(city_id))
        })?,
    )?;

    // City.all() -> array of city_id integers for all alive cities
    city_table.set(
        "all",
        lua.create_function(|lua, ()| {
            let world = shared_world(lua)?;
            let world = world.borrow();
            let cities = world.cities.iter_alive();
            lua.create_sequence_from(cities.map(|(cid, _)| city_id_to_lua(cid)))
        })?,
    )?;

    // City.all_positions() -> array of {x, y} tables for all alive cities
    city_table.set(
        "all_positions",
        lua.create_function(|lua, ()| {
            let world = shared_world(lua)?;
            let world = world.borrow();
            let result = lua.create_table()?;
            for (i, (_, idx)) in world.cities.iter_alive().enumerate() {
                result.set(i + 1, coord_table(lua, world.cities.position[idx])?)?;
            }
            Ok(result)
        })?,
    )?;

    // City.at(x, y) -> city_id integer | nil: the city that stands on a tile
    city_table.set(
        "at",
        lua.create_function(|lua, (x, y): (i64, i64)| {
            let world = shared_world(lua)?;
            let world = world.borrow();
            let mut cities = world.cities.iter_alive();
            let city = cities.find(|&(_, idx)| {
                let at = world.cities.position[idx];
                (i64::from(at.x), i64::from(at.y)) == (x, y)
            });
            Ok(city.map(|(city_id, _)| city_id_to_lua(city_id)))
        })?,
    )?;

    // City.has_building(city_id_int, building_id) -> bool
    city_table.set(
        "has_building",
        lua.create_function(|lua, (cid_int, building_id): (i64, String)| {
            let world = shared_world(lua)?;
            let world = world.borrow();
            let cid = lua_to_city_id(cid_int);
            let idx = match world.cities.get(cid) {
                Some(i) => i,
                None => return Ok(false),
            };
            Ok(world.cities.buildings[idx].contains(&building_id))
        })?,
    )?;

    // City.add_building(city_id_int, building_id) -> bool
    city_table.set(
        "add_building",
        lua.create_function(|lua, (cid_int, building_id): (i64, String)| {
            let world = shared_world(lua)?;
            let mut world = world.borrow_mut();
            let cid = lua_to_city_id(cid_int);
            let idx = match world.cities.get(cid) {
                Some(i) => i,
                None => return Ok(false),
            };
            let turn = world.turn;
            if !world.cities.add_building(idx, &building_id, turn) {
                return Ok(false);
            }
            world.changed_cities.push(cid);
            Ok(true)
        })?,
    )?;

    // City.buildingTurn(city_id_int, building_id) -> the turn in which the city's
    // building was built, or nil if it has none like it or nobody knows
    city_table.set(
        "buildingTurn",
        lua.create_function(|lua, (cid_int, building_id): (i64, String)| {
            let world = shared_world(lua)?;
            let world = world.borrow();
            let idx = world.cities.get(lua_to_city_id(cid_int));
            Ok(idx.and_then(|idx| world.cities.building_turns[idx].get(&building_id).copied()))
        })?,
    )?;

    // City.setBuildingTurn(city_id_int, building_id, turn) -> bool
    // Says in which turn a building of the city was built. False if the city
    // has none like it.
    city_table.set(
        "setBuildingTurn",
        lua.create_function(|lua, (cid_int, building_id, turn): (i64, String, u32)| {
            let world = shared_world(lua)?;
            let mut world = world.borrow_mut();
            let cid = lua_to_city_id(cid_int);
            let Some(idx) = world.cities.get(cid) else {
                return Ok(false);
            };
            if !world.cities.buildings[idx].contains(&building_id) {
                return Ok(false);
            }
            world.cities.building_turns[idx].insert(building_id, turn);
            // What the city gathers may hang on how old its buildings are
            world.changed_cities.push(cid);
            Ok(true)
        })?,
    )?;

    // City.removeBuilding(city_id_int, building_id, reason) -> bool
    // Takes a building from a city and queues the event that tells of it.
    city_table.set(
        "removeBuilding",
        lua.create_function(
            |lua, (cid_int, building_id, reason): (i64, String, Option<String>)| {
                let world = shared_world(lua)?;
                let mut world = world.borrow_mut();
                let cid = lua_to_city_id(cid_int);
                let Some(idx) = world.cities.get(cid) else {
                    return Ok(false);
                };
                if !world.cities.remove_building(idx, &building_id) {
                    return Ok(false);
                }
                world.changed_cities.push(cid);
                world
                    .pending_events
                    .push(crate::protocol::Event::BuildingRemoved {
                        city_id: cid,
                        building_id,
                        reason: reason.unwrap_or_default(),
                    });
                Ok(true)
            },
        )?,
    )?;

    lua.globals().set("City", city_table)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scripting::ScriptEngine;
    use crate::types::{PlayerId, TileCoord};
    use crate::world::World;
    use crate::world::WorldConfig;
    use std::cell::RefCell;
    use std::rc::Rc;

    fn setup() -> (ScriptEngine, Rc<RefCell<World>>) {
        let config = WorldConfig {
            width: 10,
            height: 10,
            wrap_x: true,
            wrap_y: false,
            num_players: 2,
            seed: 42,
        };
        let world = World::new(&config);
        let world = Rc::new(RefCell::new(world));

        let scripts = ScriptEngine::new().unwrap();
        scripts.lua.set_app_data(Rc::clone(&world));
        register(&scripts.lua).unwrap();

        (scripts, world)
    }

    #[test]
    fn test_city_get_population() {
        let (scripts, world) = setup();
        let city_id = world.borrow_mut().cities.spawn(
            "Rome".to_string(),
            PlayerId(0),
            TileCoord { x: 5, y: 5 },
        );
        let cid_lua = city_id_to_lua(city_id);

        let result: i64 = scripts
            .lua
            .load(format!("return City.get({cid_lua}, 'population')"))
            .eval()
            .unwrap();
        assert_eq!(result, 1);
    }

    #[test]
    fn test_city_get_name() {
        let (scripts, world) = setup();
        let city_id = world.borrow_mut().cities.spawn(
            "Athens".to_string(),
            PlayerId(0),
            TileCoord { x: 3, y: 3 },
        );
        let cid_lua = city_id_to_lua(city_id);

        let result: String = scripts
            .lua
            .load(format!("return City.get({cid_lua}, 'name')"))
            .eval()
            .unwrap();
        assert_eq!(result, "Athens");
    }

    #[test]
    fn test_city_set_population() {
        let (scripts, world) = setup();
        let city_id = world.borrow_mut().cities.spawn(
            "Rome".to_string(),
            PlayerId(0),
            TileCoord { x: 5, y: 5 },
        );
        let cid_lua = city_id_to_lua(city_id);

        scripts
            .lua
            .load(format!("City.set({cid_lua}, 'population', 5)"))
            .exec()
            .unwrap();

        let w = world.borrow();
        let idx = w.cities.get(city_id).unwrap();
        assert_eq!(w.cities.population[idx], 5);
    }

    #[test]
    fn test_city_get_invalid_returns_nil() {
        let (scripts, _world) = setup();
        // Invalid city ID
        let result: Value = scripts
            .lua
            .load("return City.get(99999999, 'population')")
            .eval()
            .unwrap();
        assert!(matches!(result, Value::Nil));
    }

    #[test]
    fn test_cities_for_player() {
        let (scripts, world) = setup();
        world
            .borrow_mut()
            .cities
            .spawn("Rome".to_string(), PlayerId(0), TileCoord { x: 5, y: 5 });
        world.borrow_mut().cities.spawn(
            "Athens".to_string(),
            PlayerId(0),
            TileCoord { x: 3, y: 3 },
        );
        world.borrow_mut().cities.spawn(
            "Thebes".to_string(),
            PlayerId(1),
            TileCoord { x: 7, y: 7 },
        );

        let count: i64 = scripts
            .lua
            .load("local t = City.cities_for_player(0); return #t")
            .eval()
            .unwrap();
        assert_eq!(count, 2, "P0 should have 2 cities");

        let count: i64 = scripts
            .lua
            .load("local t = City.cities_for_player(1); return #t")
            .eval()
            .unwrap();
        assert_eq!(count, 1, "P1 should have 1 city");
    }

    #[test]
    fn test_city_remove_building_takes_it_and_tells_of_it() {
        let (scripts, world) = setup();
        let city_id = world.borrow_mut().cities.spawn(
            "Rome".to_string(),
            PlayerId(0),
            TileCoord { x: 5, y: 5 },
        );
        let cid_lua = city_id_to_lua(city_id);
        let results: String = scripts
            .lua
            .load(format!(
                r#"
                City.add_building({cid_lua}, "palace")
                City.add_building({cid_lua}, "granary")
                local first = City.removeBuilding({cid_lua}, "granary", "sold")
                local again = City.removeBuilding({cid_lua}, "granary", "sold")
                return tostring(first) .. " " .. tostring(again)
                "#
            ))
            .eval()
            .unwrap();
        assert_eq!(results, "true false");

        let world = world.borrow();
        let idx = world.cities.get(city_id).unwrap();
        assert_eq!(world.cities.buildings[idx], ["palace"]);
        match world.pending_events.as_slice() {
            [crate::protocol::Event::BuildingRemoved {
                city_id: from,
                building_id,
                reason,
            }] => {
                assert_eq!(*from, city_id);
                assert_eq!(building_id, "granary");
                assert_eq!(reason, "sold");
            }
            other => panic!("expected one BuildingRemoved event, got {other:?}"),
        }
    }
}
