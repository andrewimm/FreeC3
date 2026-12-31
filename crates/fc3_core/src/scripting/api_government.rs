use mlua::{Lua, Result as LuaResult, Table, Value};

use crate::government::GovernmentDef;
use crate::scripting::api_engine::shared_world;

/// Register the `Government` Lua global table with `define`, `get`, `all`,
/// `ofPlayer` and `set` functions.
///
/// A definition is the mod's own table. The engine reads its `id` and `name`
/// and keeps the table as it is, so that the rules find in it whatever they put
/// there: how many units a town supports, say.
pub fn register(lua: &Lua) -> LuaResult<()> {
    let government_table = lua.create_table()?;
    lua.globals().set("__governments", lua.create_table()?)?;

    // Government.define({ id, name, ... })
    government_table.set(
        "define",
        lua.create_function(|lua, table: Table| {
            let id: String = table
                .get("id")
                .map_err(|_| mlua::Error::external("Government.define: 'id' field required"))?;
            let name: String = table.get("name").unwrap_or_else(|_| id.clone());
            table.set("name", name.as_str())?;

            let definitions: Table = lua.globals().get("__governments")?;
            definitions.set(id.as_str(), table)?;

            let world = shared_world(lua)?;
            let mut world = world.borrow_mut();
            world
                .government_registry
                .register(GovernmentDef { id, name });
            Ok(())
        })?,
    )?;

    // Government.get(id) -> the table it was defined with, or nil
    government_table.set(
        "get",
        lua.create_function(|lua, id: Option<String>| {
            let definitions: Table = lua.globals().get("__governments")?;
            match id {
                Some(id) => definitions.get::<Value>(id),
                None => Ok(Value::Nil),
            }
        })?,
    )?;

    // Government.all() -> array of government ids, in the order they were defined
    government_table.set(
        "all",
        lua.create_function(|lua, ()| {
            let world = shared_world(lua)?;
            let world = world.borrow();
            let governments = world.government_registry.all();
            lua.create_sequence_from(governments.iter().map(|g| g.id.as_str()))
        })?,
    )?;

    // Government.ofPlayer(player_id) -> government id or nil
    government_table.set(
        "ofPlayer",
        lua.create_function(|lua, player_id: i64| {
            let world = shared_world(lua)?;
            let world = world.borrow();
            let player = usize::try_from(player_id)
                .ok()
                .and_then(|index| world.players.get(index));
            Ok(player.and_then(|player| player.government.clone()))
        })?,
    )?;

    // Government.set(player_id, id) -> bool: put a player under a government.
    // False for a player or a government that does not exist.
    government_table.set(
        "set",
        lua.create_function(|lua, (player_id, id): (i64, String)| {
            let world = shared_world(lua)?;
            let mut world = world.borrow_mut();
            if world.government_registry.get(&id).is_none() {
                return Ok(false);
            }
            let player = usize::try_from(player_id)
                .ok()
                .and_then(|index| world.players.get_mut(index));
            let set = player.map(|player| player.government = Some(id)).is_some();
            // What the player's units cost may hang on its government
            world.unit_support_stale |= set;
            Ok(set)
        })?,
    )?;

    lua.globals().set("Government", government_table)?;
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
                Government.define({
                    id = "despotism",
                    name = "Despotism",
                    unit_support = { town = 4 },
                })
                Government.define({ id = "anarchy" })
                "#,
            )
            .exec()
            .unwrap();
        (engine, world)
    }

    #[test]
    fn test_government_define_registers_id_and_name() {
        let (_engine, world) = setup();
        let world = world.borrow();
        let ids: Vec<&str> = world
            .government_registry
            .all()
            .iter()
            .map(|g| g.id.as_str())
            .collect();
        assert_eq!(ids, ["despotism", "anarchy"]);
        assert_eq!(
            world.government_registry.get("despotism").unwrap().name,
            "Despotism"
        );
        // Without a name, the id stands in
        assert_eq!(
            world.government_registry.get("anarchy").unwrap().name,
            "anarchy"
        );
    }

    #[test]
    fn test_government_get_returns_the_fields_the_mod_defined() {
        let (engine, _world) = setup();
        let towns: i64 = engine
            .lua
            .load(r#"return Government.get("despotism").unit_support.town"#)
            .eval()
            .unwrap();
        assert_eq!(towns, 4);

        let missing: bool = engine
            .lua
            .load(r#"return Government.get("republic") == nil and Government.get(nil) == nil"#)
            .eval()
            .unwrap();
        assert!(missing);
    }

    #[test]
    fn test_government_all_lists_ids_in_order() {
        let (engine, _world) = setup();
        let ids: String = engine
            .lua
            .load(r#"return table.concat(Government.all(), ",")"#)
            .eval()
            .unwrap();
        assert_eq!(ids, "despotism,anarchy");
    }

    #[test]
    fn test_government_set_puts_a_player_under_a_known_government() {
        let (engine, world) = setup();
        let results: String = engine
            .lua
            .load(
                r#"
                local before = Government.ofPlayer(1)
                local set = Government.set(1, "despotism")
                local unknown = Government.set(1, "republic")
                local nobody = Government.set(9, "despotism")
                return tostring(before) .. " " .. tostring(set) .. " " .. tostring(unknown)
                    .. " " .. tostring(nobody) .. " " .. tostring(Government.ofPlayer(1))
                "#,
            )
            .eval()
            .unwrap();
        assert_eq!(results, "nil true false false despotism");
        assert_eq!(
            world.borrow().players[1].government.as_deref(),
            Some("despotism")
        );
        assert_eq!(world.borrow().players[0].government, None);
    }
}
