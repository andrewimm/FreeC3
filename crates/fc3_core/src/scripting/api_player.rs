use mlua::{Lua, Result as LuaResult, Value};

use crate::scripting::api_engine::{assign, shared_world};

/// Register the `Player` Lua global table with `all`, `get` and `set` functions.
pub fn register(lua: &Lua) -> LuaResult<()> {
    let player_table = lua.create_table()?;

    // Player.all() -> array of the ids of all players, the dead ones too
    player_table.set(
        "all",
        lua.create_function(|lua, ()| {
            let world = shared_world(lua)?;
            let world = world.borrow();
            lua.create_sequence_from(world.players.iter().map(|player| player.id.0 as i64))
        })?,
    )?;

    // Player.get(player_id, attr_name) -> value | nil
    player_table.set(
        "get",
        lua.create_function(|lua, (player_id, attr): (i64, String)| {
            let world = shared_world(lua)?;
            let world = world.borrow();
            let player = usize::try_from(player_id)
                .ok()
                .and_then(|index| world.players.get(index));
            let Some(player) = player else {
                return Ok(Value::Nil);
            };
            Ok(match attr.as_str() {
                "name" => Value::String(lua.create_string(&player.name)?),
                "alive" => Value::Boolean(player.alive),
                "human" => Value::Boolean(player.human),
                "gold" => Value::Integer(player.gold as i64),
                "science" => Value::Integer(player.science as i64),
                "culture" => Value::Integer(player.culture as i64),
                _ => Value::Nil,
            })
        })?,
    )?;

    // Player.set(player_id, attr_name, value) -> bool
    player_table.set(
        "set",
        lua.create_function(|lua, (player_id, attr, value): (i64, String, Value)| {
            let world = shared_world(lua)?;
            let mut world = world.borrow_mut();
            let player = usize::try_from(player_id)
                .ok()
                .and_then(|index| world.players.get_mut(index));
            let Some(player) = player else {
                return Ok(false);
            };
            let slot = match attr.as_str() {
                "gold" => &mut player.gold,
                "science" => &mut player.science,
                "culture" => &mut player.culture,
                _ => return Ok(false),
            };
            Ok(assign(slot, value.as_integer().map(|v| v as i32)))
        })?,
    )?;

    lua.globals().set("Player", player_table)?;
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
            num_players: 3,
            seed: 42,
        });
        let world = Rc::new(RefCell::new(world));
        engine.lua.set_app_data(Rc::clone(&world));
        register(&engine.lua).unwrap();
        (engine, world)
    }

    #[test]
    fn test_player_all_lists_every_player() {
        let (engine, _world) = setup();
        let ids: String = engine
            .lua
            .load(r#"return table.concat(Player.all(), ",")"#)
            .eval()
            .unwrap();
        assert_eq!(ids, "0,1,2");
    }

    #[test]
    fn test_player_get_and_set_gold() {
        let (engine, world) = setup();
        world.borrow_mut().players[1].gold = 25;
        let results: String = engine
            .lua
            .load(
                r#"
                local before = Player.get(1, "gold")
                local set = Player.set(1, "gold", before - 5)
                local wrong = Player.set(1, "gold", "plenty")
                local unknown = Player.set(1, "name", 3)
                return before .. " " .. tostring(set) .. " " .. tostring(wrong) .. " "
                    .. tostring(unknown) .. " " .. tostring(Player.get(7, "gold"))
                "#,
            )
            .eval()
            .unwrap();
        assert_eq!(results, "25 true false false nil");
        assert_eq!(world.borrow().players[1].gold, 20);
    }
}
