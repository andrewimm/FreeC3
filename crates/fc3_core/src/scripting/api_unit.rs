use mlua::{Lua, Result as LuaResult, Value};

use crate::dynamic::AttrValue;
use crate::id::UnitId;
use crate::scripting::api_engine::{assign, shared_world};
use crate::types::TileCoord;

/// Encode a `UnitId` as a single Lua integer: `(generation << 32) | index`.
pub fn unit_id_to_lua(id: UnitId) -> i64 {
    ((id.generation as i64) << 32) | (id.index as i64)
}

/// Decode a Lua integer back to a `UnitId`.
pub fn lua_to_unit_id(val: i64) -> UnitId {
    UnitId {
        index: (val & 0xFFFF_FFFF) as u32,
        generation: ((val >> 32) & 0xFFFF_FFFF) as u32,
    }
}

/// Register the `Unit` Lua global table with `get`, `set`, `consume`, `disband`
/// and `ofPlayer` functions.
pub fn register(lua: &Lua) -> LuaResult<()> {
    let unit_table = lua.create_table()?;

    // Unit.get(unit_id_int, attr_name) -> value | nil
    unit_table.set(
        "get",
        lua.create_function(|lua, (uid_int, attr): (i64, String)| {
            let world = shared_world(lua)?;
            let world = world.borrow();
            let uid = lua_to_unit_id(uid_int);
            let idx = match world.units.get(uid) {
                Some(i) => i,
                None => return Ok(Value::Nil),
            };

            let val: Value = match attr.as_str() {
                "type" => Value::Integer(world.units.unit_type[idx].0 as i64),
                "type_name" => match world.unit_types.get(world.units.unit_type[idx]) {
                    Some(unit_type) => Value::String(lua.create_string(&unit_type.name)?),
                    None => Value::Nil,
                },
                "owner" => Value::Integer(world.units.owner[idx].0 as i64),
                "x" => Value::Integer(world.units.position[idx].x as i64),
                "y" => Value::Integer(world.units.position[idx].y as i64),
                "movement" => Value::Integer(world.units.movement[idx] as i64),
                "max_movement" => Value::Integer(world.units.max_movement[idx] as i64),
                "hp" => Value::Integer(world.units.hp[idx] as i64),
                "max_hp" => Value::Integer(world.units.max_hp[idx] as i64),
                // The id of the unit's level of experience
                "experience" => {
                    let place = world.units.experience[idx].into();
                    match world.experience_levels.get(place) {
                        Some(level) => Value::String(lua.create_string(&level.id)?),
                        None => Value::Nil,
                    }
                }
                "fortified" => Value::Boolean(world.units.fortified[idx]),
                "has_moved" => Value::Boolean(world.units.has_moved[idx]),
                "skipped" => Value::Boolean(world.units.skipped[idx]),
                "destination_x" => world.units.destination[idx]
                    .map_or(Value::Nil, |dest| Value::Integer(dest.x.into())),
                "destination_y" => world.units.destination[idx]
                    .map_or(Value::Nil, |dest| Value::Integer(dest.y.into())),
                _ => {
                    // Fallback to dynamic columns
                    match world.units.dynamic.get(&attr, idx) {
                        Some(AttrValue::Int(v)) => Value::Integer(v as i64),
                        Some(AttrValue::Float(v)) => Value::Number(v as f64),
                        Some(AttrValue::Bool(v)) => Value::Boolean(v),
                        None => Value::Nil,
                    }
                }
            };
            Ok(val)
        })?,
    )?;

    // Unit.set(unit_id_int, attr_name, value) -> bool
    unit_table.set(
        "set",
        lua.create_function(|lua, (uid_int, attr, value): (i64, String, Value)| {
            let world = shared_world(lua)?;
            let mut world = world.borrow_mut();
            let uid = lua_to_unit_id(uid_int);
            let idx = match world.units.get(uid) {
                Some(i) => i,
                None => return Ok(false),
            };

            // The level of experience, by its id. The hit points the unit can
            // have go with the level; what becomes of those it has is up to the
            // rules, but for those it can no longer have.
            if attr == "experience" {
                let level = value.as_string().and_then(|id| id.to_str().ok());
                let place = level.and_then(|id| world.experience_levels.place(&id));
                return Ok(place.is_some_and(|place| world.set_unit_experience(idx, place)));
            }

            let units = &mut world.units;
            let int = value.as_integer().map(|v| v as i32);
            let flag = value.as_boolean();
            let stored = match attr.as_str() {
                "movement" => assign(&mut units.movement[idx], int),
                "max_movement" => assign(&mut units.max_movement[idx], int),
                "hp" => assign(&mut units.hp[idx], int),
                "max_hp" => assign(&mut units.max_hp[idx], int),
                "fortified" => assign(&mut units.fortified[idx], flag),
                "has_moved" => assign(&mut units.has_moved[idx], flag),
                "skipped" => assign(&mut units.skipped[idx], flag),
                // Setting one coordinate creates the destination; nil clears both
                "destination_x" | "destination_y" => match value {
                    Value::Nil => {
                        units.destination[idx] = None;
                        true
                    }
                    Value::Integer(v) => {
                        let dest = units.destination[idx].get_or_insert(TileCoord { x: 0, y: 0 });
                        if attr == "destination_x" {
                            dest.x = v as u32;
                        } else {
                            dest.y = v as u32;
                        }
                        true
                    }
                    _ => false,
                },
                _ => {
                    // Fallback to dynamic columns
                    let attr_val = match value {
                        Value::Integer(v) => AttrValue::Int(v as i32),
                        Value::Number(v) => AttrValue::Float(v as f32),
                        Value::Boolean(v) => AttrValue::Bool(v),
                        _ => return Ok(false),
                    };
                    units.dynamic.set(&attr, idx, attr_val).is_ok()
                }
            };
            Ok(stored)
        })?,
    )?;

    // Unit.consume(unit_id_int, reason) -> bool
    // Destroys a unit and pushes events to pending queues.
    unit_table.set(
        "consume",
        lua.create_function(|lua, (uid_int, reason): (i64, String)| {
            let world = shared_world(lua)?;
            let mut world = world.borrow_mut();
            let uid = lua_to_unit_id(uid_int);
            if !world.units.destroy(uid) {
                return Ok(false);
            }
            world
                .pending_events
                .push(crate::protocol::Event::UnitConsumed {
                    unit_id: uid,
                    reason,
                });
            Ok(true)
        })?,
    )?;

    // Unit.disband(unit_id_int, reason) -> bool
    // Dismisses a unit and queues the event that tells of it.
    unit_table.set(
        "disband",
        lua.create_function(|lua, (uid_int, reason): (i64, String)| {
            let world = shared_world(lua)?;
            let mut world = world.borrow_mut();
            let uid = lua_to_unit_id(uid_int);
            let Some(idx) = world.units.get(uid) else {
                return Ok(false);
            };
            let at = world.units.position[idx];
            world.units.destroy(uid);
            world
                .pending_events
                .push(crate::protocol::Event::UnitDisbanded {
                    unit_id: uid,
                    at,
                    reason,
                });
            Ok(true)
        })?,
    )?;

    // Unit.create(unit_type_name, owner, x, y) -> unit_id integer | nil
    // Puts a new unit of a player's on the map. Nil for a type or a player that
    // does not exist, and for a place that is not on the map.
    unit_table.set(
        "create",
        lua.create_function(|lua, (type_name, owner, x, y): (String, i64, i64, i64)| {
            let world = shared_world(lua)?;
            let mut world = world.borrow_mut();
            let world = &mut *world;
            let owner = usize::try_from(owner)
                .ok()
                .and_then(|index| world.players.get(index))
                .map(|player| player.id);
            let on_map = |v: i64, size: u32| u32::try_from(v).ok().filter(|&v| v < size);
            let at = on_map(x, world.tiles.width).zip(on_map(y, world.tiles.height));
            let unit_type = world.unit_types.get_by_name(&type_name);
            let (Some(owner), Some((x, y)), Some(unit_type)) = (owner, at, unit_type) else {
                return Ok(None);
            };
            let position = crate::types::TileCoord { x, y };
            let Some(unit_id) = world.spawn_unit(unit_type.id, owner, position) else {
                return Ok(None);
            };
            // The unit sees from where it stands
            world.sight_stale = true;
            Ok(Some(unit_id_to_lua(unit_id)))
        })?,
    )?;

    // Unit.ofPlayer(player_id) -> array of unit_id integers, in the order of the
    // unit store
    unit_table.set(
        "ofPlayer",
        lua.create_function(|lua, player_id: i64| {
            let world = shared_world(lua)?;
            let world = world.borrow();
            let owned = world
                .units
                .iter_alive()
                .filter(|&(_, idx)| world.units.owner[idx].0 as i64 == player_id)
                .map(|(uid, _)| unit_id_to_lua(uid));
            lua.create_sequence_from(owned)
        })?,
    )?;

    lua.globals().set("Unit", unit_table)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scripting::ScriptEngine;
    use crate::types::{PlayerId, TileCoord, UnitTypeId};
    use crate::unit_type::UnitType;
    use crate::world::World;
    use crate::world::WorldConfig;
    use std::cell::RefCell;
    use std::rc::Rc;

    fn make_warrior() -> UnitType {
        UnitType {
            id: UnitTypeId(0),
            name: "warrior".to_string(),
            attack: 1,
            defense: 1,
            movement: 1,
            hp_bonus: 3,
            cost: 10,
            class: "land".to_string(),
            traits: vec![],
            actions: vec![],
            replaces: None,
            requires_civ: None,
            art_ini: None,
            icon: None,
        }
    }

    fn setup_with_unit() -> (ScriptEngine, i64) {
        let engine = ScriptEngine::new().unwrap();
        let mut world = World::new(&WorldConfig {
            width: 10,
            height: 10,
            wrap_x: true,
            wrap_y: false,
            num_players: 2,
            seed: 42,
        });

        let warrior = make_warrior();
        let wid = world.unit_types.register(warrior.clone());
        let uid = world
            .units
            .spawn(wid, PlayerId(0), TileCoord { x: 5, y: 5 }, &warrior);

        let uid_lua = unit_id_to_lua(uid);
        let world = Rc::new(RefCell::new(world));
        engine.lua.set_app_data(world);
        register(&engine.lua).unwrap();

        (engine, uid_lua)
    }

    #[test]
    fn test_unit_get_movement() {
        let (engine, uid) = setup_with_unit();
        engine.lua.globals().set("test_uid", uid).unwrap();
        let movement: i64 = engine
            .lua
            .load("return Unit.get(test_uid, 'movement')")
            .eval()
            .unwrap();
        // Movement is scaled: template.movement=1 → runtime = 1 * MOVEMENT_SCALE = 3
        assert_eq!(movement, 3);
    }

    #[test]
    fn test_unit_set_movement_then_read_from_rust() {
        let (engine, uid_lua) = setup_with_unit();
        engine.lua.globals().set("test_uid", uid_lua).unwrap();
        engine
            .lua
            .load("Unit.set(test_uid, 'movement', 5)")
            .exec()
            .unwrap();

        let world = engine
            .lua
            .app_data_ref::<Rc<RefCell<World>>>()
            .unwrap()
            .clone();
        let world = world.borrow();
        let uid = lua_to_unit_id(uid_lua);
        let idx = world.units.get(uid).unwrap();
        assert_eq!(world.units.movement[idx], 5);
    }

    #[test]
    fn test_unit_get_invalid_id_returns_nil() {
        let (engine, _) = setup_with_unit();
        let is_nil: bool = engine
            .lua
            .load("return Unit.get(9999999, 'movement') == nil")
            .eval()
            .unwrap();
        assert!(is_nil, "invalid unit id should return nil");
    }

    #[test]
    fn test_unit_get_position() {
        let (engine, uid) = setup_with_unit();
        engine.lua.globals().set("test_uid", uid).unwrap();
        let x: i64 = engine
            .lua
            .load("return Unit.get(test_uid, 'x')")
            .eval()
            .unwrap();
        let y: i64 = engine
            .lua
            .load("return Unit.get(test_uid, 'y')")
            .eval()
            .unwrap();
        assert_eq!(x, 5);
        assert_eq!(y, 5);
    }

    #[test]
    fn test_unit_dynamic_attribute() {
        let (engine, uid_lua) = setup_with_unit();
        engine.lua.globals().set("test_uid", uid_lua).unwrap();

        // Register a dynamic column from Rust
        {
            let world = engine
                .lua
                .app_data_ref::<Rc<RefCell<World>>>()
                .unwrap()
                .clone();
            let mut world = world.borrow_mut();
            use crate::dynamic::{AttrValue, ColType};
            world
                .units
                .dynamic
                .register("morale", ColType::Int, AttrValue::Int(50))
                .unwrap();
        }

        // Read default from Lua
        let morale: i64 = engine
            .lua
            .load("return Unit.get(test_uid, 'morale')")
            .eval()
            .unwrap();
        assert_eq!(morale, 50);

        // Set from Lua, read back
        engine
            .lua
            .load("Unit.set(test_uid, 'morale', 80)")
            .exec()
            .unwrap();
        let morale: i64 = engine
            .lua
            .load("return Unit.get(test_uid, 'morale')")
            .eval()
            .unwrap();
        assert_eq!(morale, 80);
    }

    fn world_of(engine: &ScriptEngine) -> Rc<RefCell<World>> {
        engine
            .lua
            .app_data_ref::<Rc<RefCell<World>>>()
            .unwrap()
            .clone()
    }

    #[test]
    fn test_unit_get_type_name() {
        let (engine, uid) = setup_with_unit();
        engine.lua.globals().set("test_uid", uid).unwrap();
        let name: String = engine
            .lua
            .load("return Unit.get(test_uid, 'type_name')")
            .eval()
            .unwrap();
        assert_eq!(name, "warrior");
    }

    #[test]
    fn test_unit_of_player_lists_the_units_of_that_player_only() {
        let (engine, uid) = setup_with_unit();
        let second = {
            let world = world_of(&engine);
            let mut world = world.borrow_mut();
            let warrior = make_warrior();
            let wid = world.unit_types.get_by_name("warrior").unwrap().id;
            world
                .units
                .spawn(wid, PlayerId(1), TileCoord { x: 1, y: 1 }, &warrior);
            let second = world
                .units
                .spawn(wid, PlayerId(0), TileCoord { x: 2, y: 2 }, &warrior);
            unit_id_to_lua(second)
        };

        let mine: Vec<i64> = engine.lua.load("return Unit.ofPlayer(0)").eval().unwrap();
        assert_eq!(mine, [uid, second]);
        let nobody: Vec<i64> = engine.lua.load("return Unit.ofPlayer(5)").eval().unwrap();
        assert!(nobody.is_empty());
    }

    #[test]
    fn test_unit_create_puts_a_unit_of_a_player_on_the_map() {
        let (engine, _uid) = setup_with_unit();
        let results: String = engine
            .lua
            .load(
                r#"
                local made = Unit.create("warrior", 1, 3, 4)
                local described = Unit.get(made, "type_name") .. " " .. Unit.get(made, "owner")
                    .. " " .. Unit.get(made, "x") .. "," .. Unit.get(made, "y")
                    .. " " .. #Unit.ofPlayer(1)
                -- No such type, no such player, and nowhere on the map
                local refused = tostring(Unit.create("dragon", 1, 3, 4))
                    .. " " .. tostring(Unit.create("warrior", 2, 3, 4))
                    .. " " .. tostring(Unit.create("warrior", 1, 10, 4))
                    .. " " .. tostring(Unit.create("warrior", 1, 3, -1))
                return described .. " " .. refused
                "#,
            )
            .eval()
            .unwrap();
        assert_eq!(results, "warrior 1 3,4 1 nil nil nil nil");

        let world = world_of(&engine);
        let world = world.borrow();
        assert_eq!(world.units.count(), 2);
        assert!(
            world.sight_stale,
            "what the players see is to be worked out"
        );
    }

    #[test]
    fn test_unit_disband_removes_the_unit_and_tells_of_it() {
        let (engine, uid) = setup_with_unit();
        engine.lua.globals().set("test_uid", uid).unwrap();
        let results: String = engine
            .lua
            .load(
                r#"
                local first = Unit.disband(test_uid, "no pay")
                local again = Unit.disband(test_uid, "no pay")
                return tostring(first) .. " " .. tostring(again)
                "#,
            )
            .eval()
            .unwrap();
        assert_eq!(results, "true false");

        let world = world_of(&engine);
        let world = world.borrow();
        assert!(!world.units.is_alive(lua_to_unit_id(uid)));
        match world.pending_events.as_slice() {
            [crate::protocol::Event::UnitDisbanded {
                unit_id,
                at,
                reason,
            }] => {
                assert_eq!(*unit_id, lua_to_unit_id(uid));
                assert_eq!(*at, TileCoord { x: 5, y: 5 });
                assert_eq!(reason, "no pay");
            }
            other => panic!("expected one UnitDisbanded event, got {other:?}"),
        }
    }

    #[test]
    fn test_unit_id_encoding_roundtrip() {
        let id = UnitId {
            index: 42,
            generation: 7,
        };
        let encoded = unit_id_to_lua(id);
        let decoded = lua_to_unit_id(encoded);
        assert_eq!(id, decoded);
    }
}
