use mlua::{Lua, Result as LuaResult, Table, Value};

use crate::scripting::api_engine::shared_world;
use crate::scripting::api_unit;
use crate::types::UnitTypeId;
use crate::unit_type::UnitType;

/// The class of a unit type whose definition names none.
const DEFAULT_CLASS: &str = "land";

/// Reads an optional array of strings from a definition table. A missing field, or one
/// that is not a table, is an empty list.
fn string_list(table: &Table, key: &str) -> LuaResult<Vec<String>> {
    match table.get::<Value>(key) {
        Ok(Value::Table(list)) => list.sequence_values().collect(),
        _ => Ok(Vec::new()),
    }
}

/// Register the `UnitType` Lua global table with its API functions.
pub fn register(lua: &Lua) -> LuaResult<()> {
    let ut_table = lua.create_table()?;

    // Initialize the __unit_type_handlers global table
    lua.load("__unit_type_handlers = __unit_type_handlers or {}")
        .exec()?;

    ut_table.set(
        "define",
        lua.create_function(|lua, table: Table| {
            let name: String = table
                .get("name")
                .or_else(|_| table.get::<String>("id"))
                .map_err(|_| {
                    mlua::Error::external("UnitType.define: 'name' or 'id' field required")
                })?;
            let attack: i32 = table.get("attack").unwrap_or(0);
            let defense: i32 = table.get("defense").unwrap_or(0);
            let movement: i32 = table.get("movement").unwrap_or(1);
            let hp_bonus: i32 = table.get("hp_bonus").unwrap_or(0);
            let cost: i32 = table.get("cost").unwrap_or(0);
            let class: String = table
                .get::<Option<String>>("class")?
                .unwrap_or_else(|| DEFAULT_CLASS.to_string());

            let traits = string_list(&table, "traits")?;
            let actions = string_list(&table, "actions")?;

            // Optional fields
            let replaces: Option<UnitTypeId> = table
                .get::<Option<u16>>("replaces")
                .ok()
                .flatten()
                .map(UnitTypeId);
            let requires_civ: Option<String> = table.get("requires_civ").unwrap_or(None);
            let art_ini: Option<String> = table.get("art_ini").unwrap_or(None);
            let icon: Option<u32> = table.get("icon").unwrap_or(None);

            // Store the callbacks in __unit_type_handlers[name]: can_produce, asked
            // before a city may build the unit, and on_produced, called when it has
            {
                let handlers: Table = lua.globals().get("__unit_type_handlers")?;
                let handler_entry = lua.create_table()?;
                for callback in ["can_produce", "on_produced"] {
                    if let Ok(function) = table.get::<mlua::Function>(callback) {
                        handler_entry.set(callback, function)?;
                    }
                }
                handlers.set(name.as_str(), handler_entry)?;
            }

            // Register the unit type in the world
            let assigned_id = {
                let world = shared_world(lua)?;
                let mut world = world.borrow_mut();

                let ut = UnitType {
                    id: UnitTypeId(0), // will be overwritten by register()
                    name,
                    attack,
                    defense,
                    movement,
                    hp_bonus,
                    cost,
                    class,
                    traits,
                    actions,
                    replaces,
                    requires_civ,
                    art_ini,
                    icon,
                };

                world.unit_types.register(ut)
            };
            Ok(assigned_id.0 as i64)
        })?,
    )?;

    // UnitType.get_traits(unit_id_int) -> array of trait strings
    // Takes a *unit* ID (not a unit type ID), looks up the unit's type
    // and returns its traits.
    ut_table.set(
        "get_traits",
        lua.create_function(|lua, uid_int: i64| {
            let world = shared_world(lua)?;
            let world = world.borrow();
            let uid = api_unit::lua_to_unit_id(uid_int);
            let idx = match world.units.get(uid) {
                Some(i) => i,
                None => return Ok(Value::Nil),
            };
            let type_id = world.units.unit_type[idx];
            let ut = match world.unit_types.get(type_id) {
                Some(t) => t,
                None => return Ok(Value::Nil),
            };
            let traits = lua.create_sequence_from(ut.traits.iter().map(String::as_str))?;
            Ok(Value::Table(traits))
        })?,
    )?;

    // UnitType.get(unit_type_name, field) -> value | nil
    // Looks up a unit type by name and returns the requested field.
    ut_table.set(
        "get",
        lua.create_function(|lua, (name, field): (String, String)| {
            let world = shared_world(lua)?;
            let world = world.borrow();
            let ut = match world.unit_types.get_by_name(&name) {
                Some(t) => t,
                None => return Ok(Value::Nil),
            };
            let val: Value = match field.as_str() {
                "name" => Value::String(lua.create_string(&ut.name)?),
                "attack" => Value::Integer(ut.attack as i64),
                "defense" => Value::Integer(ut.defense as i64),
                "movement" => Value::Integer(ut.movement as i64),
                "hp_bonus" => Value::Integer(ut.hp_bonus as i64),
                "cost" => Value::Integer(ut.cost as i64),
                "class" => Value::String(lua.create_string(&ut.class)?),
                "art_ini" => match &ut.art_ini {
                    Some(s) => Value::String(lua.create_string(s)?),
                    None => Value::Nil,
                },
                "icon" => ut
                    .icon
                    .map_or(Value::Nil, |icon| Value::Integer(icon as i64)),
                _ => Value::Nil,
            };
            Ok(val)
        })?,
    )?;

    lua.globals().set("UnitType", ut_table)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scripting::ScriptEngine;
    use crate::world::World;
    use crate::world::WorldConfig;
    use std::cell::RefCell;
    use std::rc::Rc;

    fn setup() -> ScriptEngine {
        let engine = ScriptEngine::new().unwrap();
        let world = World::new(&WorldConfig {
            width: 10,
            height: 10,
            wrap_x: true,
            wrap_y: false,
            num_players: 2,
            seed: 42,
        });
        let world = Rc::new(RefCell::new(world));
        engine.lua.set_app_data(world);
        crate::scripting::register_apis(&engine.lua).unwrap();
        engine
    }

    #[test]
    fn test_define_warrior_from_lua() {
        let engine = setup();
        engine
            .lua
            .load(
                r#"
                UnitType.define({
                    name = "warrior",
                    attack = 1,
                    defense = 1,
                    movement = 1,
                    hp_bonus = 3,
                    cost = 10,
                    class = "land",
                })
                "#,
            )
            .exec()
            .unwrap();

        let world = engine
            .lua
            .app_data_ref::<Rc<RefCell<World>>>()
            .unwrap()
            .clone();
        let world = world.borrow();
        let ut = world.unit_types.get_by_name("warrior").unwrap();
        assert_eq!(ut.attack, 1);
        assert_eq!(ut.defense, 1);
        assert_eq!(ut.movement, 1);
        assert_eq!(ut.hp_bonus, 3);
        assert_eq!(ut.cost, 10);
        assert_eq!(ut.class, "land");
    }

    #[test]
    fn test_a_unit_type_has_the_class_it_names_and_is_of_the_land_otherwise() {
        let engine = setup();
        let classes: (String, String) = engine
            .lua
            .load(
                r#"
                UnitType.define({ name = "galley", class = "sea" })
                UnitType.define({ name = "warrior" })
                return UnitType.get("galley", "class"), UnitType.get("warrior", "class")
                "#,
            )
            .eval()
            .unwrap();
        assert_eq!(classes, ("sea".to_string(), "land".to_string()));
    }

    #[test]
    fn test_define_two_types() {
        let engine = setup();
        engine
            .lua
            .load(
                r#"
                UnitType.define({ name = "warrior", attack = 1, defense = 1, movement = 1, hp_bonus = 3, cost = 10, class = "land" })
                UnitType.define({ name = "settler", attack = 0, defense = 0, movement = 1, hp_bonus = 1, cost = 30, class = "land" })
                "#,
            )
            .exec()
            .unwrap();

        let world = engine
            .lua
            .app_data_ref::<Rc<RefCell<World>>>()
            .unwrap()
            .clone();
        let world = world.borrow();
        assert!(world.unit_types.get_by_name("warrior").is_some());
        assert!(world.unit_types.get_by_name("settler").is_some());
    }

    #[test]
    fn test_define_type_with_traits() {
        let engine = setup();
        engine
            .lua
            .load(
                r#"
                UnitType.define({
                    name = "settler",
                    attack = 0,
                    defense = 0,
                    movement = 1,
                    hp_bonus = 1,
                    cost = 30,
                    class = "land",
                    traits = {"found_city", "no_combat"},
                })
                "#,
            )
            .exec()
            .unwrap();

        let world = engine
            .lua
            .app_data_ref::<Rc<RefCell<World>>>()
            .unwrap()
            .clone();
        let world = world.borrow();
        let ut = world.unit_types.get_by_name("settler").unwrap();
        assert_eq!(ut.traits, vec!["found_city", "no_combat"]);
    }

    #[test]
    fn test_define_returns_id() {
        let engine = setup();
        let id: i64 = engine
            .lua
            .load(
                r#"
                return UnitType.define({ name = "warrior", class = "land" })
                "#,
            )
            .eval()
            .unwrap();
        assert_eq!(id, 0); // first type registered gets id 0
    }

    #[test]
    fn test_get_traits_warrior_empty() {
        let engine = setup();
        let mod_dir = ScriptEngine::find_mod_dir("base");
        engine.load_mod(&mod_dir).unwrap();

        // Spawn a warrior
        let uid_lua = {
            let world = engine
                .lua
                .app_data_ref::<Rc<RefCell<World>>>()
                .unwrap()
                .clone();
            let mut world = world.borrow_mut();
            let wid = world.unit_types.get_by_name("warrior").unwrap().id;
            let uid = world
                .spawn_unit(
                    wid,
                    crate::types::PlayerId(0),
                    crate::types::TileCoord { x: 0, y: 0 },
                )
                .unwrap();
            api_unit::unit_id_to_lua(uid)
        };

        engine.lua.globals().set("test_uid", uid_lua).unwrap();
        let count: i64 = engine
            .lua
            .load("return #UnitType.get_traits(test_uid)")
            .eval()
            .unwrap();
        assert_eq!(count, 0, "warrior has no traits");
    }

    #[test]
    fn test_settler_has_build_city_action() {
        let engine = setup();
        let mod_dir = ScriptEngine::find_mod_dir("base");
        engine.load_mod(&mod_dir).unwrap();

        // Verify settler has build_city in its actions list (not traits)
        let world = engine
            .lua
            .app_data_ref::<Rc<RefCell<World>>>()
            .unwrap()
            .clone();
        let world = world.borrow();
        let settler = world.unit_types.get_by_name("settler").unwrap();
        assert!(
            settler.actions.contains(&"build_city".to_string()),
            "settler should have build_city in actions"
        );
        assert_eq!(
            settler.traits,
            vec!["capturable"],
            "founding a city is an action, not a trait"
        );
    }

    #[test]
    fn test_unit_type_get_by_name() {
        let engine = setup();
        let mod_dir = ScriptEngine::find_mod_dir("base");
        engine.load_mod(&mod_dir).unwrap();

        let attack: i64 = engine
            .lua
            .load(r#"return UnitType.get("warrior", "attack")"#)
            .eval()
            .unwrap();
        assert_eq!(attack, 1);

        let cost: i64 = engine
            .lua
            .load(r#"return UnitType.get("settler", "cost")"#)
            .eval()
            .unwrap();
        assert_eq!(cost, 30);
    }

    #[test]
    fn test_unit_type_get_nonexistent_returns_nil() {
        let engine = setup();
        let is_nil: bool = engine
            .lua
            .load(r#"return UnitType.get("nonexistent", "attack") == nil"#)
            .eval()
            .unwrap();
        assert!(is_nil);
    }

    #[test]
    fn test_base_mod_registers_warrior_and_settler() {
        let engine = setup();
        let mod_dir = ScriptEngine::find_mod_dir("base");
        engine.load_mod(&mod_dir).unwrap();

        let world = engine
            .lua
            .app_data_ref::<Rc<RefCell<World>>>()
            .unwrap()
            .clone();
        let world = world.borrow();

        let warrior = world.unit_types.get_by_name("warrior").unwrap();
        assert_eq!(warrior.attack, 1);
        assert_eq!(warrior.defense, 1);
        assert_eq!(warrior.hp_bonus, 0);

        let settler = world.unit_types.get_by_name("settler").unwrap();
        assert_eq!(settler.attack, 0);
        assert_eq!(settler.cost, 30);
        assert_eq!(
            settler.traits,
            vec!["capturable"],
            "founding a city is an action, not a trait"
        );
        assert_eq!(settler.actions, vec!["build_city"]);
    }

    #[test]
    fn test_can_produce_callback_stored_in_handlers() {
        let engine = setup();
        engine
            .lua
            .load(
                r#"
                UnitType.define({
                    name = "galley",
                    class = "sea",
                    can_produce = function(ctx)
                        if not ctx.by_the_sea then
                            ctx.blocked = true
                            ctx.reason = "requires a coastal city"
                        end
                        return ctx
                    end,
                })
                "#,
            )
            .exec()
            .unwrap();

        let has_callback: bool = engine
            .lua
            .load(r#"return type(__unit_type_handlers["galley"].can_produce) == "function""#)
            .eval()
            .unwrap();
        assert!(has_callback, "can_produce callback should be stored");
    }

    #[test]
    fn test_can_produce_callback_blocks_when_expected() {
        let engine = setup();
        engine
            .lua
            .load(
                r#"
                UnitType.define({
                    name = "test_unit",
                    can_produce = function(ctx)
                        ctx.blocked = true
                        ctx.reason = "always blocked"
                        return ctx
                    end,
                })
                "#,
            )
            .exec()
            .unwrap();

        let blocked: bool = engine
            .lua
            .load(
                r#"
                local ctx = { by_the_sea = false, blocked = false, reason = "" }
                local result = __unit_type_handlers["test_unit"].can_produce(ctx)
                return result.blocked
                "#,
            )
            .eval()
            .unwrap();
        assert!(blocked);
    }

    #[test]
    fn test_no_can_produce_means_no_handler_entry() {
        let engine = setup();
        engine
            .lua
            .load(
                r#"
                UnitType.define({
                    name = "warrior",
                    class = "land",
                })
                "#,
            )
            .exec()
            .unwrap();

        // Handler entry exists but has no can_produce
        let has_callback: bool = engine
            .lua
            .load(r#"return __unit_type_handlers["warrior"].can_produce ~= nil"#)
            .eval()
            .unwrap();
        assert!(
            !has_callback,
            "warrior should not have a can_produce callback"
        );
    }

    #[test]
    fn test_base_mod_settler_has_can_produce() {
        let engine = setup();
        let mod_dir = ScriptEngine::find_mod_dir("base");
        engine.load_mod(&mod_dir).unwrap();

        let has_callback: bool = engine
            .lua
            .load(r#"return type(__unit_type_handlers["settler"].can_produce) == "function""#)
            .eval()
            .unwrap();
        assert!(has_callback, "base mod settler should have can_produce");

        let has_galley: bool = engine
            .lua
            .load(r#"return type(__unit_type_handlers["galley"].can_produce) == "function""#)
            .eval()
            .unwrap();
        assert!(has_galley, "base mod galley should have can_produce");
    }
}
