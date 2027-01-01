use super::*;
use crate::id::UnitId;
use crate::save::SavedGame;

/// The id of a unit's level of experience, and the hit points it has and can
/// have.
fn standing(engine: &Engine, unit: UnitId) -> (String, i32, i32) {
    let world = engine.world.borrow();
    let idx = world.units.get(unit).expect("the unit is alive");
    let level = world
        .experience_levels
        .get(world.units.experience[idx].into());
    let level = level.map(|level| level.id.clone()).unwrap_or_default();
    (level, world.units.hp[idx], world.units.max_hp[idx])
}

fn standing_is(engine: &Engine, unit: UnitId, level: &str, hp: i32, max_hp: i32) {
    assert_eq!(standing(engine, unit), (level.to_string(), hp, max_hp));
}

fn lua_id(unit: UnitId) -> i64 {
    crate::scripting::api_unit::unit_id_to_lua(unit)
}

/// Runs a chunk of Lua that is given the unit as `unit`.
fn with_unit<T: mlua::FromLuaMulti>(engine: &Engine, unit: UnitId, chunk: &str) -> T {
    let lua = &engine.scripts.lua;
    lua.globals().set("unit", lua_id(unit)).unwrap();
    lua.load(chunk).eval().unwrap()
}

/// A game of one warrior, wounded or not, and the warrior.
fn game_with_a_warrior(fields: &str) -> (Engine, UnitId) {
    let scenario = format!(
        r#"{{
            "map": {{"width": 8, "height": 6}},
            "players": [{{}}, {{}}],
            "units": [{{"type": "warrior", "owner": 0, "at": [2, 2]{fields}}}]
        }}"#
    );
    let engine = Engine::load_json(&scenario).unwrap();
    let unit = engine.world.borrow().units.iter_alive().next().unwrap().0;
    (engine, unit)
}

// ── The levels ──────────────────────────────────────────────────────────────

#[test]
fn test_the_base_rules_have_four_levels_of_experience() {
    let engine = Engine::new_game(&test_config()).unwrap();
    let world = engine.world.borrow();
    let levels: Vec<(&str, i32)> = world
        .experience_levels
        .all()
        .iter()
        .map(|level| (level.id.as_str(), level.hit_points))
        .collect();
    assert_eq!(
        levels,
        [
            ("conscript", 2),
            ("regular", 3),
            ("veteran", 4),
            ("elite", 5)
        ]
    );
}

#[test]
fn test_a_new_unit_is_a_regular_with_three_hit_points() {
    let engine = Engine::new_game(&test_config()).unwrap();
    for (x, name) in ["warrior", "scout", "settler", "worker"].iter().enumerate() {
        let at = TileCoord { x: x as u32, y: 2 };
        let unit = spawn_unit_by_name(&engine, name, PlayerId(0), at);
        standing_is(&engine, unit, "regular", 3, 3);
    }
}

#[test]
fn test_a_unit_that_the_rules_create_is_a_regular_too() {
    let engine = Engine::new_game(&test_config()).unwrap();
    let created: i64 = engine
        .scripts
        .lua
        .load(r#"return Unit.create("warrior", 0, 3, 3)"#)
        .eval()
        .unwrap();
    let unit = crate::scripting::api_unit::lua_to_unit_id(created);
    standing_is(&engine, unit, "regular", 3, 3);
}

#[test]
fn test_the_hit_points_of_a_type_come_on_top_of_those_of_the_level() {
    let engine = Engine::new_game(&test_config()).unwrap();
    engine
        .scripts
        .lua
        .load(r#"UnitType.define({ name = "guard", attack = 1, defense = 2, hp_bonus = 2 })"#)
        .exec()
        .unwrap();
    let guard = spawn_unit_by_name(&engine, "guard", PlayerId(0), TileCoord { x: 2, y: 2 });
    standing_is(&engine, guard, "regular", 5, 5);

    assert!(with_unit::<bool>(
        &engine,
        guard,
        r#"return set_unit_experience(unit, "elite")"#
    ));
    standing_is(&engine, guard, "elite", 7, 7);
}

#[test]
fn test_a_mod_can_say_what_a_level_gives() {
    let engine = Engine::new_game(&test_config()).unwrap();
    engine
        .scripts
        .lua
        .load(
            r#"Experience.define({ id = "regular", name = "Regular", hit_points = 6, retreat_chance = 50 })
            Experience.define({ id = "legend", name = "Legend", hit_points = 9, initial = true })"#,
        )
        .exec()
        .unwrap();
    // The level that was defined again is where it was, and the new one above
    let ids: Vec<String> = engine
        .scripts
        .lua
        .load("return Experience.all()")
        .eval()
        .unwrap();
    assert_eq!(ids, ["conscript", "regular", "veteran", "elite", "legend"]);

    let warrior = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 2, y: 2 });
    standing_is(&engine, warrior, "legend", 9, 9);
    assert!(with_unit::<bool>(
        &engine,
        warrior,
        r#"return set_unit_experience(unit, "regular")"#
    ));
    standing_is(&engine, warrior, "regular", 6, 6);
}

// ── Changing level ──────────────────────────────────────────────────────────

#[test]
fn test_the_rules_read_and_set_the_level_of_a_unit_by_its_id() {
    let (engine, warrior) = game_with_a_warrior("");
    let level: String = with_unit(&engine, warrior, r#"return Unit.get(unit, "experience")"#);
    assert_eq!(level, "regular");

    assert!(with_unit::<bool>(
        &engine,
        warrior,
        r#"return Unit.set(unit, "experience", "veteran")"#
    ));
    // The engine gives it room for the hit point, and the rules the hit point
    standing_is(&engine, warrior, "veteran", 3, 4);

    // No such level, and nothing changes
    for value in [r#""legend""#, "2", "nil"] {
        let chunk = format!(r#"return Unit.set(unit, "experience", {value})"#);
        assert!(!with_unit::<bool>(&engine, warrior, &chunk));
    }
    standing_is(&engine, warrior, "veteran", 3, 4);
}

#[test]
fn test_a_unit_keeps_its_wounds_when_its_level_changes() {
    let (engine, warrior) = game_with_a_warrior(r#", "hp": 2"#);
    standing_is(&engine, warrior, "regular", 2, 3);

    let set = |level: &str| {
        let chunk = format!(r#"return set_unit_experience(unit, "{level}")"#);
        assert!(with_unit::<bool>(&engine, warrior, &chunk));
    };
    set("veteran");
    standing_is(&engine, warrior, "veteran", 3, 4);
    set("elite");
    standing_is(&engine, warrior, "elite", 4, 5);
    set("regular");
    standing_is(&engine, warrior, "regular", 2, 3);
    set("conscript");
    standing_is(&engine, warrior, "conscript", 1, 2);
}

#[test]
fn test_a_unit_is_not_killed_by_losing_experience() {
    let (engine, warrior) = game_with_a_warrior(r#", "experience": "elite", "hp": 1"#);
    assert!(with_unit::<bool>(
        &engine,
        warrior,
        r#"return set_unit_experience(unit, "conscript")"#
    ));
    standing_is(&engine, warrior, "conscript", 1, 2);
}

#[test]
fn test_the_level_above_a_level() {
    let engine = Engine::new_game(&test_config()).unwrap();
    let above: Vec<Option<String>> = engine
        .scripts
        .lua
        .load(
            r#"return { next_experience("conscript"), next_experience("regular"),
                next_experience("veteran"), next_experience("elite") or false }"#,
        )
        .eval::<Vec<mlua::Value>>()
        .unwrap()
        .iter()
        .map(|value| value.as_string().map(|id| id.to_string_lossy()))
        .collect();
    let id = |id: &str| Some(id.to_string());
    assert_eq!(above, [id("regular"), id("veteran"), id("elite"), None]);
}

// ── What a player sees of it ────────────────────────────────────────────────

#[test]
fn test_a_player_sees_the_level_of_a_unit() {
    let (engine, warrior) = game_with_a_warrior(r#", "experience": "veteran""#);
    let view = engine.player_view(PlayerId(0));
    let seen = view.known_units.iter().find(|unit| unit.id == warrior);
    let seen = seen.expect("the player sees its own unit");
    assert_eq!(seen.experience.id, "veteran");
    assert_eq!(seen.experience.name, "Veteran");
    assert_eq!((seen.hp, seen.max_hp), (4, 4));
}

// ── Saved games ─────────────────────────────────────────────────────────────

#[test]
fn test_a_scenario_names_the_level_of_a_unit() {
    let (engine, warrior) = game_with_a_warrior(r#", "experience": "elite""#);
    standing_is(&engine, warrior, "elite", 5, 5);

    let (engine, warrior) = game_with_a_warrior(r#", "experience": "conscript""#);
    standing_is(&engine, warrior, "conscript", 2, 2);

    // Wounded, if it says so
    let (engine, warrior) = game_with_a_warrior(r#", "experience": "elite", "hp": 2"#);
    standing_is(&engine, warrior, "elite", 2, 5);
}

#[test]
fn test_a_scenario_cannot_name_a_level_that_the_mods_do_not_define() {
    let scenario = r#"{
        "map": {"width": 8, "height": 6},
        "players": [{}, {}],
        "units": [{"type": "warrior", "owner": 0, "at": [2, 2], "experience": "legend"}]
    }"#;
    let refusal = Engine::load_json(scenario).err().expect("no such level");
    assert!(refusal.to_string().contains("legend"), "{refusal}");
}

#[test]
fn test_the_level_of_a_unit_survives_saving_and_loading() {
    let (engine, warrior) = game_with_a_warrior(r#", "experience": "veteran", "hp": 1"#);
    let saved = engine.save_game().unwrap();
    assert_eq!(saved.units[0].experience.as_deref(), Some("veteran"));

    let loaded = Engine::load_game(&SavedGame::from_json(&saved.to_json()).unwrap()).unwrap();
    standing_is(&loaded, warrior, "veteran", 1, 4);
}
