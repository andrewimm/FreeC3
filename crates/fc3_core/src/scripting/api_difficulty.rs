use mlua::{Lua, Result as LuaResult, Table, Value};

use crate::difficulty::DifficultyDef;
use crate::scripting::api_engine::shared_world;

/// Register the `Difficulty` Lua global table with `define`, `get`, `all`,
/// `current`, `set` and `forPlayer` functions.
///
/// A definition is the mod's own table. The engine reads its `id` and `name`
/// and keeps the table as it is. A game is played at one level, and a level
/// holds two sets of the constants that the rules play by: `human` for the
/// players that people play, and `ai` for those the computer plays.
/// `forPlayer` hands a rule the set that goes for a player.
pub fn register(lua: &Lua) -> LuaResult<()> {
    let difficulty_table = lua.create_table()?;
    lua.globals().set("__difficulties", lua.create_table()?)?;

    // Difficulty.define({ id, name, human = {...}, ai = {...}, ... })
    difficulty_table.set(
        "define",
        lua.create_function(|lua, table: Table| {
            let id: String = table
                .get("id")
                .map_err(|_| mlua::Error::external("Difficulty.define: 'id' field required"))?;
            let name: String = table.get("name").unwrap_or_else(|_| id.clone());
            table.set("name", name.as_str())?;

            let definitions: Table = lua.globals().get("__difficulties")?;
            definitions.set(id.as_str(), table)?;

            let world = shared_world(lua)?;
            let mut world = world.borrow_mut();
            world
                .difficulty_registry
                .register(DifficultyDef { id, name });
            Ok(())
        })?,
    )?;

    // Difficulty.get(id) -> the table it was defined with, or nil
    difficulty_table.set(
        "get",
        lua.create_function(|lua, id: Option<String>| definition(lua, id))?,
    )?;

    // Difficulty.all() -> array of the ids of the levels, in the order they were
    // defined
    difficulty_table.set(
        "all",
        lua.create_function(|lua, ()| {
            let world = shared_world(lua)?;
            let world = world.borrow();
            let levels = world.difficulty_registry.all();
            lua.create_sequence_from(levels.iter().map(|level| level.id.as_str()))
        })?,
    )?;

    // Difficulty.current() -> the table of the level the game is played at, or
    // nil while it has none
    difficulty_table.set(
        "current",
        lua.create_function(|lua, ()| {
            let id = shared_world(lua)?.borrow().difficulty.clone();
            definition(lua, id)
        })?,
    )?;

    // Difficulty.set(id) -> bool: the level the game is played at. False for a
    // level that does not exist. For before the game begins: what the rules have
    // worked out from the level by then is not worked out again.
    difficulty_table.set(
        "set",
        lua.create_function(|lua, id: String| {
            let world = shared_world(lua)?;
            let mut world = world.borrow_mut();
            if world.difficulty_registry.get(&id).is_none() {
                return Ok(false);
            }
            world.difficulty = Some(id);
            // What a player's units cost may hang on the level
            world.unit_support_stale = true;
            Ok(true)
        })?,
    )?;

    // Difficulty.forPlayer(player_id) -> the constants that a player plays by:
    // the `human` table of the game's level, or its `ai` table for a player that
    // the computer plays. Nil without a level, without such a player, and for a
    // level that has no such table.
    difficulty_table.set(
        "forPlayer",
        lua.create_function(|lua, player_id: i64| {
            let (id, human) = {
                let world = shared_world(lua)?;
                let world = world.borrow();
                let player = usize::try_from(player_id)
                    .ok()
                    .and_then(|index| world.players.get(index));
                match player {
                    Some(player) => (world.difficulty.clone(), player.human),
                    None => return Ok(Value::Nil),
                }
            };
            match definition(lua, id)? {
                Value::Table(level) => level.get(if human { "human" } else { "ai" }),
                _ => Ok(Value::Nil),
            }
        })?,
    )?;

    lua.globals().set("Difficulty", difficulty_table)?;
    Ok(())
}

/// The table a level was defined with, or nil.
fn definition(lua: &Lua, id: Option<String>) -> LuaResult<Value> {
    let definitions: Table = lua.globals().get("__difficulties")?;
    match id {
        Some(id) => definitions.get::<Value>(id),
        None => Ok(Value::Nil),
    }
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
                Difficulty.define({
                    id = "easy",
                    name = "Easy",
                    human = { cost_factor = 10 },
                    ai = { cost_factor = 20 },
                })
                Difficulty.define({
                    id = "hard",
                    human = { cost_factor = 10 },
                    ai = { cost_factor = 6 },
                    trade_rate = 160,
                })
                "#,
            )
            .exec()
            .unwrap();
        (engine, world)
    }

    #[test]
    fn test_difficulty_define_registers_id_and_name() {
        let (_engine, world) = setup();
        let world = world.borrow();
        let levels = world.difficulty_registry.all();
        let ids: Vec<&str> = levels.iter().map(|level| level.id.as_str()).collect();
        assert_eq!(ids, ["easy", "hard"]);
        assert_eq!(levels[0].name, "Easy");
        // Without a name, the id stands in
        assert_eq!(levels[1].name, "hard");
        assert_eq!(world.difficulty, None);
    }

    #[test]
    fn test_difficulty_get_and_all_give_what_the_mod_defined() {
        let (engine, _world) = setup();
        let results: String = engine
            .lua
            .load(
                r#"
                return table.concat(Difficulty.all(), ",") .. " "
                    .. Difficulty.get("hard").trade_rate .. " "
                    .. tostring(Difficulty.get("brutal")) .. " "
                    .. tostring(Difficulty.get(nil))
                "#,
            )
            .eval()
            .unwrap();
        assert_eq!(results, "easy,hard 160 nil nil");
    }

    #[test]
    fn test_difficulty_set_takes_a_level_that_exists() {
        let (engine, world) = setup();
        let results: String = engine
            .lua
            .load(
                r#"
                local before = Difficulty.current()
                local unknown = Difficulty.set("brutal")
                local set = Difficulty.set("hard")
                return tostring(before) .. " " .. tostring(unknown) .. " " .. tostring(set)
                    .. " " .. Difficulty.current().id
                "#,
            )
            .eval()
            .unwrap();
        assert_eq!(results, "nil false true hard");
        let world = world.borrow();
        assert_eq!(world.difficulty.as_deref(), Some("hard"));
        assert!(world.unit_support_stale);
    }

    #[test]
    fn test_difficulty_for_player_is_the_set_for_who_plays_it() {
        let (engine, world) = setup();
        world.borrow_mut().players[0].human = true;
        let ask = r#"
            local function factor(player)
                local constants = Difficulty.forPlayer(player)
                return constants and constants.cost_factor or "none"
            end
            return factor(0) .. " " .. factor(1) .. " " .. factor(7)
        "#;

        // No level yet: no constants
        let results: String = engine.lua.load(ask).eval().unwrap();
        assert_eq!(results, "none none none");

        world.borrow_mut().difficulty = Some("hard".to_string());
        let results: String = engine.lua.load(ask).eval().unwrap();
        assert_eq!(results, "10 6 none");

        world.borrow_mut().difficulty = Some("easy".to_string());
        let results: String = engine.lua.load(ask).eval().unwrap();
        assert_eq!(results, "10 20 none");
    }
}
