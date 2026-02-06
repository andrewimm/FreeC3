use std::cell::RefCell;
use std::rc::Rc;

use mlua::{Lua, Result as LuaResult, Table, Value};

use crate::types::UnitTypeId;
use crate::unit_type::UnitType;
use crate::world::World;

/// Register the `UnitType` Lua global table with its API functions.
pub fn register(lua: &Lua) -> LuaResult<()> {
    let ut_table = lua.create_table()?;

    ut_table.set(
        "define",
        lua.create_function(|lua, table: Table| {
            let world = lua
                .app_data_ref::<Rc<RefCell<World>>>()
                .ok_or_else(|| mlua::Error::external("world not initialized"))?
                .clone();
            let mut world = world.borrow_mut();

            let name: String = table
                .get("name")
                .or_else(|_| table.get::<String>("id"))
                .map_err(|_| {
                    mlua::Error::external("UnitType.define: 'name' or 'id' field required")
                })?;
            let attack: i32 = table.get("attack").unwrap_or(0);
            let defense: i32 = table.get("defense").unwrap_or(0);
            let movement: i32 = table.get("movement").unwrap_or(1);
            let max_hp: i32 = table.get("max_hp").unwrap_or(1);
            let cost: i32 = table.get("cost").unwrap_or(0);
            let category: String = table.get("category").unwrap_or_default();

            // Read traits array
            let traits: Vec<String> = match table.get::<Value>("traits") {
                Ok(Value::Table(t)) => {
                    let mut v = Vec::new();
                    for pair in t.sequence_values::<String>() {
                        v.push(pair?);
                    }
                    v
                }
                _ => Vec::new(),
            };

            // Optional fields
            let replaces: Option<UnitTypeId> = table
                .get::<Option<u16>>("replaces")
                .ok()
                .flatten()
                .map(UnitTypeId);
            let requires_civ: Option<String> = table.get("requires_civ").unwrap_or(None);

            let ut = UnitType {
                id: UnitTypeId(0), // will be overwritten by register()
                name,
                attack,
                defense,
                movement,
                max_hp,
                cost,
                category,
                traits,
                replaces,
                requires_civ,
            };

            let assigned_id = world.unit_types.register(ut);
            Ok(assigned_id.0 as i64)
        })?,
    )?;

    lua.globals().set("UnitType", ut_table)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scripting::ScriptEngine;
    use crate::world::WorldConfig;

    fn setup() -> ScriptEngine {
        let engine = ScriptEngine::new().unwrap();
        let world = World::new(&WorldConfig {
            width: 10,
            height: 10,
            wrap_x: true,
            num_players: 2,
            seed: 42,
        });
        let world = Rc::new(RefCell::new(world));
        engine.lua.set_app_data(world);
        register(&engine.lua).unwrap();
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
                    max_hp = 3,
                    cost = 10,
                    category = "melee",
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
        assert_eq!(ut.max_hp, 3);
        assert_eq!(ut.cost, 10);
        assert_eq!(ut.category, "melee");
    }

    #[test]
    fn test_define_two_types() {
        let engine = setup();
        engine
            .lua
            .load(
                r#"
                UnitType.define({ name = "warrior", attack = 1, defense = 1, movement = 1, max_hp = 3, cost = 10, category = "melee" })
                UnitType.define({ name = "settler", attack = 0, defense = 0, movement = 1, max_hp = 1, cost = 30, category = "civilian" })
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
                    max_hp = 1,
                    cost = 30,
                    category = "civilian",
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
                return UnitType.define({ name = "warrior", category = "melee" })
                "#,
            )
            .eval()
            .unwrap();
        assert_eq!(id, 0); // first type registered gets id 0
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
        assert_eq!(warrior.max_hp, 3);

        let settler = world.unit_types.get_by_name("settler").unwrap();
        assert_eq!(settler.attack, 0);
        assert_eq!(settler.cost, 30);
        assert_eq!(settler.traits, vec!["found_city"]);
    }
}
