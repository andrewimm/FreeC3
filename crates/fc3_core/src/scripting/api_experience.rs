use mlua::{Lua, Result as LuaResult, Table, Value};

use crate::experience::ExperienceLevel;
use crate::scripting::api_engine::shared_world;

/// Register the `Experience` Lua global table with `define`, `get` and `all`
/// functions.
///
/// A definition is the mod's own table. The engine reads its `id`, `name`,
/// `hit_points` and `initial` and keeps the table as it is, so that the rules
/// find in it whatever they put there: how likely a unit of the level is to be
/// promoted, say.
pub fn register(lua: &Lua) -> LuaResult<()> {
    let experience_table = lua.create_table()?;
    lua.globals()
        .set("__experience_levels", lua.create_table()?)?;

    // Experience.define({ id, name, hit_points, initial, ... })
    // The levels stand in the order they are defined in, the lowest first. The
    // one that is `initial` is the level of a new unit.
    experience_table.set(
        "define",
        lua.create_function(|lua, table: Table| {
            let id: String = table
                .get("id")
                .map_err(|_| mlua::Error::external("Experience.define: 'id' field required"))?;
            let name: String = table.get("name").unwrap_or_else(|_| id.clone());
            table.set("name", name.as_str())?;
            let hit_points: i32 = table.get("hit_points").map_err(|_| {
                mlua::Error::external("Experience.define: 'hit_points' field required")
            })?;
            let initial: bool = table.get("initial").unwrap_or(false);

            let definitions: Table = lua.globals().get("__experience_levels")?;
            definitions.set(id.as_str(), table)?;

            let world = shared_world(lua)?;
            let mut world = world.borrow_mut();
            let level = ExperienceLevel {
                id,
                name,
                hit_points,
            };
            world.experience_levels.register(level, initial);
            Ok(())
        })?,
    )?;

    // Experience.get(id) -> the table it was defined with, or nil
    experience_table.set(
        "get",
        lua.create_function(|lua, id: Option<String>| {
            let definitions: Table = lua.globals().get("__experience_levels")?;
            match id {
                Some(id) => definitions.get::<Value>(id),
                None => Ok(Value::Nil),
            }
        })?,
    )?;

    // Experience.all() -> array of level ids, from the lowest to the highest
    experience_table.set(
        "all",
        lua.create_function(|lua, ()| {
            let world = shared_world(lua)?;
            let world = world.borrow();
            let levels = world.experience_levels.all();
            lua.create_sequence_from(levels.iter().map(|level| level.id.as_str()))
        })?,
    )?;

    lua.globals().set("Experience", experience_table)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scripting::ScriptEngine;
    use crate::world::{World, WorldConfig};
    use std::cell::RefCell;
    use std::rc::Rc;

    fn setup() -> (ScriptEngine, Rc<RefCell<World>>) {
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
        engine.lua.set_app_data(Rc::clone(&world));
        register(&engine.lua).unwrap();
        engine
            .lua
            .load(
                r#"
                Experience.define({ id = "green", hit_points = 2, promotion_odds = 2 })
                Experience.define({ id = "seasoned", name = "Seasoned", hit_points = 4, initial = true })
                "#,
            )
            .exec()
            .unwrap();
        (engine, world)
    }

    #[test]
    fn test_experience_define_registers_the_levels_in_order() {
        let (_engine, world) = setup();
        let world = world.borrow();
        let levels = world.experience_levels.all();
        let known: Vec<(&str, &str, i32)> = levels
            .iter()
            .map(|level| (level.id.as_str(), level.name.as_str(), level.hit_points))
            .collect();
        // A level without a name is called by its id
        assert_eq!(known, [("green", "green", 2), ("seasoned", "Seasoned", 4)]);
        assert_eq!(world.experience_levels.initial(), 1);
    }

    #[test]
    fn test_experience_get_returns_the_table_a_level_was_defined_with() {
        let (engine, _world) = setup();
        let odds: i64 = engine
            .lua
            .load(r#"return Experience.get("green").promotion_odds"#)
            .eval()
            .unwrap();
        assert_eq!(odds, 2);
        let missing: bool = engine
            .lua
            .load(r#"return Experience.get("legendary") == nil and Experience.get(nil) == nil"#)
            .eval()
            .unwrap();
        assert!(missing);
    }

    #[test]
    fn test_experience_all_lists_the_ids_from_the_lowest() {
        let (engine, _world) = setup();
        let ids: Vec<String> = engine.lua.load("return Experience.all()").eval().unwrap();
        assert_eq!(ids, ["green", "seasoned"]);
    }

    #[test]
    fn test_experience_define_needs_an_id_and_hit_points() {
        let (engine, _world) = setup();
        let define = |level: &str| {
            let chunk = format!("Experience.define({level})");
            engine.lua.load(chunk).exec()
        };
        assert!(define("{ hit_points = 3 }").is_err());
        assert!(define(r#"{ id = "nameless" }"#).is_err());
    }
}
