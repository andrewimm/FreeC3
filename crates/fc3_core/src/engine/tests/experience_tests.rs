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

// ── Promotion ───────────────────────────────────────────────────────────────

/// Two warriors side by side, the first player's to the west, and the fight
/// fixed: the `winner`, "attacker" or "defender", wins every round of it.
fn duel(winner: &str, attacker: &str, defender: &str) -> (Engine, UnitId, UnitId) {
    let scenario = format!(
        r#"{{
            "map": {{"width": 8, "height": 6}},
            "players": [{{}}, {{}}],
            "units": [
                {{"type": "warrior", "owner": 0, "at": [2, 2]{attacker}}},
                {{"type": "warrior", "owner": 1, "at": [3, 2]{defender}}}
            ]
        }}"#
    );
    let engine = Engine::load_json(&scenario).unwrap();
    fix_fights(&engine, winner);
    let units: Vec<UnitId> = {
        let world = engine.world.borrow();
        world.units.iter_alive().map(|(id, _)| id).collect()
    };
    (engine, units[0], units[1])
}

/// Has one side win every round of every fight from here on.
fn fix_fights(engine: &Engine, winner: &str) {
    let loser = if winner == "attacker" {
        "defender"
    } else {
        "attacker"
    };
    let rule = format!(
        r#"register_hook("on_calculate_combat_strength", function(ctx)
            ctx.{winner}_strength = 1
            ctx.{loser}_strength = 0
            return ctx
        end, COMBAT_BONUSES_APPLIED + 1)"#
    );
    engine.scripts.lua.load(rule).exec().unwrap();
}

/// Says how many won fights it takes a unit of a level to be promoted: one, so
/// that it always is, or so many that it never is.
fn set_odds(engine: &Engine, level: &str, odds: i64) {
    let chunk = format!(r#"Experience.get("{level}").promotion_odds = {odds}"#);
    engine.scripts.lua.load(chunk).exec().unwrap();
}

const NEVER: i64 = 1_000_000_000;

fn attack(engine: &mut Engine, attacker: UnitId, target: (u32, u32)) -> Vec<Event> {
    let target = TileCoord {
        x: target.0,
        y: target.1,
    };
    let order = Command::Attack {
        unit_id: attacker,
        target,
    };
    let result = engine.submit_command(PlayerId(0), order);
    assert!(result.is_ok(), "{:?}", result.errors);
    result.events
}

/// The promotions among some events: who was raised to what.
fn promotions(events: &[Event]) -> Vec<(UnitId, &str)> {
    let mut promotions = Vec::new();
    for event in events {
        if let Event::UnitPromoted {
            unit_id,
            experience,
        } = event
        {
            promotions.push((*unit_id, experience.as_str()));
        }
    }
    promotions
}

#[test]
fn test_a_unit_that_wins_a_fight_may_be_promoted() {
    let (mut engine, attacker, _) = duel("attacker", "", "");
    set_odds(&engine, "regular", 1);

    let events = attack(&mut engine, attacker, (3, 2));

    // With the hit point of the new level on top of those it had
    standing_is(&engine, attacker, "veteran", 4, 4);
    assert_eq!(promotions(&events), [(attacker, "veteran")]);
    // It is told after the fight is over, and before the unit takes the tile
    let place = |wanted: fn(&Event) -> bool| events.iter().position(wanted).unwrap();
    let destroyed = place(|event| matches!(event, Event::UnitDestroyed { .. }));
    let promoted = place(|event| matches!(event, Event::UnitPromoted { .. }));
    let moved = place(|event| matches!(event, Event::UnitMoved { .. }));
    assert!(destroyed < promoted && promoted < moved, "{events:?}");
}

#[test]
fn test_a_wounded_unit_that_is_promoted_gains_the_hit_point_at_once() {
    let (mut engine, attacker, _) = duel("attacker", r#", "hp": 1"#, "");
    set_odds(&engine, "regular", 1);

    attack(&mut engine, attacker, (3, 2));

    standing_is(&engine, attacker, "veteran", 2, 4);
}

#[test]
fn test_a_defender_that_wins_is_promoted_like_an_attacker() {
    let (mut engine, attacker, defender) = duel("defender", "", r#", "hp": 2"#);
    set_odds(&engine, "regular", 1);

    let events = attack(&mut engine, attacker, (3, 2));

    standing_is(&engine, defender, "veteran", 3, 4);
    assert_eq!(promotions(&events), [(defender, "veteran")]);
}

#[test]
fn test_a_win_does_not_always_bring_a_promotion() {
    let (mut engine, attacker, _) = duel("attacker", "", "");
    set_odds(&engine, "regular", NEVER);

    let events = attack(&mut engine, attacker, (3, 2));

    standing_is(&engine, attacker, "regular", 3, 3);
    assert_eq!(promotions(&events), []);
}

#[test]
fn test_every_level_is_promoted_from_at_its_own_odds() {
    let (engine, warrior) = game_with_a_warrior("");
    // Each win in a turn of its own, by a unit put back to where it was
    let promoted_of_400 = |level: &str| -> u32 {
        let chunk = format!(
            r#"local promoted = 0
            for turn = 1, 400 do
                Unit.set(unit, "experience", "{level}")
                Unit.set(unit, "unrewarded_win", -1)
                fire_hook("on_combat_experience", {{ unit_id = unit, won = true, turn = turn }})
                if Unit.get(unit, "experience") ~= "{level}" then
                    promoted = promoted + 1
                end
            end
            return promoted"#
        );
        with_unit(&engine, warrior, &chunk)
    };
    // One in two, one in four, one in eight, and nothing above the highest
    let conscript = promoted_of_400("conscript");
    let regular = promoted_of_400("regular");
    let veteran = promoted_of_400("veteran");
    assert!((160..=240).contains(&conscript), "{conscript} of 400");
    assert!((65..=135).contains(&regular), "{regular} of 400");
    assert!((25..=75).contains(&veteran), "{veteran} of 400");
    assert_eq!(promoted_of_400("elite"), 0);
}

#[test]
fn test_a_unit_at_the_highest_level_is_not_promoted() {
    let (mut engine, attacker, _) = duel("attacker", r#", "experience": "elite""#, "");

    let events = attack(&mut engine, attacker, (3, 2));

    standing_is(&engine, attacker, "elite", 5, 5);
    assert_eq!(promotions(&events), []);
}

#[test]
fn test_a_unit_rises_one_level_at_a_time() {
    let (mut engine, attacker, _) = duel("attacker", r#", "experience": "conscript""#, "");
    for level in ["conscript", "regular", "veteran"] {
        set_odds(&engine, level, 1);
    }

    let events = attack(&mut engine, attacker, (3, 2));

    standing_is(&engine, attacker, "regular", 3, 3);
    assert_eq!(promotions(&events), [(attacker, "regular")]);
}

#[test]
fn test_a_fight_that_is_not_won_brings_no_promotion() {
    let (engine, warrior) = game_with_a_warrior("");
    set_odds(&engine, "regular", 1);
    let level: String = with_unit(
        &engine,
        warrior,
        r#"fire_hook("on_combat_experience", { unit_id = unit, won = false, turn = 1 })
        return Unit.get(unit, "experience")"#,
    );
    assert_eq!(level, "regular");
}

/// A unit wins a fight in turn 1 without being promoted for it, and then comes
/// through another in the given turn without winning it. Returns its level.
fn level_after_an_unrewarded_win(next_fight_in_turn: u32) -> String {
    let (engine, warrior) = game_with_a_warrior("");
    set_odds(&engine, "regular", NEVER);
    let chunk = format!(
        r#"fire_hook("on_combat_experience", {{ unit_id = unit, won = true, turn = 1 }})
        assert(Unit.get(unit, "experience") == "regular")
        fire_hook("on_combat_experience", {{ unit_id = unit, won = false, turn = {next_fight_in_turn} }})
        return Unit.get(unit, "experience")"#
    );
    with_unit(&engine, warrior, &chunk)
}

#[test]
fn test_a_win_without_a_promotion_is_made_good_by_the_next_fight_of_the_turn() {
    assert_eq!(level_after_an_unrewarded_win(1), "veteran");
}

#[test]
fn test_a_win_without_a_promotion_is_forgotten_with_the_turn() {
    assert_eq!(level_after_an_unrewarded_win(2), "regular");
}

#[test]
fn test_a_promotion_that_was_owed_is_owed_no_longer() {
    let (engine, warrior) = game_with_a_warrior("");
    for level in ["regular", "veteran"] {
        set_odds(&engine, level, NEVER);
    }
    // Won, won and so promoted, and then a third fight that is not won
    let level: String = with_unit(
        &engine,
        warrior,
        r#"fire_hook("on_combat_experience", { unit_id = unit, won = true, turn = 1 })
        fire_hook("on_combat_experience", { unit_id = unit, won = true, turn = 1 })
        assert(Unit.get(unit, "experience") == "veteran")
        fire_hook("on_combat_experience", { unit_id = unit, won = false, turn = 1 })
        return Unit.get(unit, "experience")"#,
    );
    assert_eq!(level, "veteran");
}

#[test]
fn test_a_defender_that_beats_two_attackers_in_a_turn_is_promoted() {
    let scenario = r#"{
        "map": {"width": 8, "height": 6},
        "players": [{}, {}],
        "units": [
            {"type": "warrior", "owner": 0, "at": [2, 2]},
            {"type": "warrior", "owner": 0, "at": [2, 3]},
            {"type": "warrior", "owner": 1, "at": [3, 2]}
        ]
    }"#;
    let mut engine = Engine::load_json(scenario).unwrap();
    fix_fights(&engine, "defender");
    set_odds(&engine, "regular", NEVER);
    let units: Vec<UnitId> = {
        let world = engine.world.borrow();
        world.units.iter_alive().map(|(id, _)| id).collect()
    };
    let defender = units[2];

    let first = attack(&mut engine, units[0], (3, 2));
    assert_eq!(promotions(&first), []);
    let second = attack(&mut engine, units[1], (3, 2));
    assert_eq!(promotions(&second), [(defender, "veteran")]);
    standing_is(&engine, defender, "veteran", 4, 4);
}

#[test]
fn test_the_rules_are_told_who_came_out_of_a_fight_and_how() {
    let (mut engine, attacker, _) = duel("attacker", "", "");
    engine
        .scripts
        .lua
        .load(
            r#"told = {}
            register_hook("on_combat_experience", function(ctx)
                told[#told + 1] = string.format("%d %s %s %s %s %d %d", ctx.unit_id, ctx.unit_type,
                    ctx.role, tostring(ctx.won), ctx.opponent_type, ctx.opponent_owner, ctx.turn)
                return ctx
            end)"#,
        )
        .exec()
        .unwrap();

    attack(&mut engine, attacker, (3, 2));

    let told: Vec<String> = engine.scripts.lua.load("return told").eval().unwrap();
    let turn = engine.current_turn();
    let expected = format!(
        "{} warrior attacker true warrior 1 {turn}",
        lua_id(attacker)
    );
    assert_eq!(told, [expected]);
}

#[test]
fn test_both_units_of_a_fight_that_is_broken_off_come_out_of_it_without_a_win() {
    let scenario = r#"{
        "map": {"width": 8, "height": 6},
        "players": [{}, {}],
        "units": [
            {"type": "warrior", "owner": 0, "at": [2, 2]},
            {"type": "scout", "owner": 1, "at": [3, 2]}
        ]
    }"#;
    let mut engine = Engine::load_json(scenario).unwrap();
    // The scout holds its own just well enough to get away, which it always does
    engine
        .scripts
        .lua
        .load(
            r#"Experience.get("regular").retreat_chance = 100
            register_hook("on_calculate_combat_strength", function(ctx)
                ctx.attacker_strength = 1000000
                ctx.defender_strength = 1
                return ctx
            end, COMBAT_BONUSES_APPLIED + 1)
            told = {}
            register_hook("on_combat_experience", function(ctx)
                told[#told + 1] = ctx.role .. " " .. tostring(ctx.won) .. " " .. ctx.opponent_type
                return ctx
            end)"#,
        )
        .exec()
        .unwrap();
    set_odds(&engine, "regular", 1);
    let attacker = engine.world.borrow().units.iter_alive().next().unwrap().0;

    let events = attack(&mut engine, attacker, (3, 2));

    let retreated = |event: &Event| matches!(event, Event::UnitRetreated { .. });
    assert!(events.iter().any(retreated), "{events:?}");
    let told: Vec<String> = engine.scripts.lua.load("return told").eval().unwrap();
    assert_eq!(told, ["attacker false scout", "defender false warrior"]);
    assert_eq!(promotions(&events), []);
}

#[test]
fn test_a_mod_can_change_the_odds_of_a_promotion() {
    let (mut engine, attacker, _) = duel("attacker", "", "");
    set_odds(&engine, "regular", NEVER);
    // Say, for a people that learns faster from its fights
    engine
        .scripts
        .lua
        .load(
            r#"register_hook("on_combat_experience", function(ctx)
                if ctx.promotion_odds and ctx.player_id == 0 then
                    ctx.promotion_odds = ctx.promotion_odds // 1000000000
                end
                return ctx
            end, PROMOTION_DECIDED - 1)"#,
        )
        .exec()
        .unwrap();

    let events = attack(&mut engine, attacker, (3, 2));

    assert_eq!(promotions(&events), [(attacker, "veteran")]);
}

#[test]
fn test_a_win_that_is_owed_a_promotion_survives_saving_and_loading() {
    let (mut engine, attacker, _) = duel("attacker", "", "");
    set_odds(&engine, "regular", NEVER);
    attack(&mut engine, attacker, (3, 2));

    let saved = engine.save_game().unwrap();
    let loaded = Engine::load_game(&SavedGame::from_json(&saved.to_json()).unwrap()).unwrap();

    let (owed, turn): (i64, i64) = (
        with_unit(
            &loaded,
            attacker,
            r#"return Unit.get(unit, "unrewarded_win")"#,
        ),
        loaded.current_turn().into(),
    );
    assert_eq!(owed, turn);
}

// ── Barracks ────────────────────────────────────────────────────────────────

/// A game of one city of the first player's, at (2, 2) with the given
/// buildings, that is about to finish a unit. Plays until it has, and returns
/// the unit.
fn unit_built(buildings: &str, unit: &str) -> (Engine, UnitId) {
    let scenario = format!(
        r#"{{
            "map": {{"width": 8, "height": 6}},
            "players": [{{}}, {{}}],
            "cities": [
                {{"name": "Rome", "owner": 0, "at": [2, 2], "population": 3, "shields": 100,
                 "producing": {{"unit": "{unit}"}}, "buildings": [{buildings}]}},
                {{"name": "Athens", "owner": 1, "at": [6, 4]}}
            ]
        }}"#
    );
    let mut engine = Engine::load_json(&scenario).unwrap();
    for _ in 0..4 {
        let player = engine.turn_state.current_player();
        let result = engine.submit_command(player, Command::EndTurn);
        assert!(result.is_ok(), "{:?}", result.errors);
        let built = result.events.iter().find_map(|event| match event {
            Event::UnitProduced { unit_id, .. } => Some(*unit_id),
            _ => None,
        });
        if let Some(built) = built {
            return (engine, built);
        }
    }
    panic!("the city has built nothing");
}

#[test]
fn test_barracks_cost_forty_shields_and_a_gold_a_turn() {
    let engine = Engine::new_game(&test_config()).unwrap();
    let world = engine.world.borrow();
    let barracks = world.building_registry.get("barracks").unwrap();
    assert_eq!((barracks.cost, barracks.maintenance), (40, 1));
    assert!(barracks.requires.is_empty());
}

#[test]
fn test_a_city_builds_regulars() {
    let (engine, warrior) = unit_built("", "warrior");
    standing_is(&engine, warrior, "regular", 3, 3);
}

#[test]
fn test_a_city_with_barracks_builds_veterans() {
    let (engine, warrior) = unit_built(r#""barracks""#, "warrior");
    standing_is(&engine, warrior, "veteran", 4, 4);
}

#[test]
fn test_barracks_train_only_units_that_fight() {
    let (engine, worker) = unit_built(r#""barracks""#, "worker");
    standing_is(&engine, worker, "regular", 3, 3);
    let (engine, scout) = unit_built(r#""barracks""#, "scout");
    standing_is(&engine, scout, "regular", 3, 3);
}

#[test]
fn test_barracks_do_not_train_ships() {
    let (engine, unit) = unit_built(r#""barracks""#, "warrior");
    let trained: (bool, bool) = with_unit(
        &engine,
        unit,
        r#"local city = City.at(2, 2)
        return trains_units(city, "land"), trains_units(city, "sea")"#,
    );
    assert_eq!(trained, (true, false));
}

/// The hit points of a warrior that begins a turn on its last one, in a city
/// of the given owner with the given buildings, having rested.
fn hp_after_resting_in_a_city(city_owner: u8, buildings: &str) -> i32 {
    let scenario = format!(
        r#"{{
            "map": {{"width": 8, "height": 6}},
            "players": [{{}}, {{}}],
            "units": [{{"type": "warrior", "owner": 0, "at": [2, 2], "experience": "elite", "hp": 1}}],
            "cities": [{{"name": "Rome", "owner": {city_owner}, "at": [2, 2], "buildings": [{buildings}]}}]
        }}"#
    );
    let engine = Engine::load_json(&scenario).unwrap();
    let warrior = engine.world.borrow().units.iter_alive().next().unwrap().0;
    with_unit::<()>(
        &engine,
        warrior,
        "fire_hook('on_turn_start_unit', { unit_id = unit, player_id = 0 })",
    );
    standing(&engine, warrior).1
}

#[test]
fn test_a_wounded_unit_is_whole_after_a_turn_of_rest_in_a_city_with_barracks() {
    assert_eq!(hp_after_resting_in_a_city(0, r#""barracks""#), 5);
}

#[test]
fn test_a_wounded_unit_recovers_a_hit_point_in_a_city_without_barracks() {
    assert_eq!(hp_after_resting_in_a_city(0, ""), 2);
    assert_eq!(hp_after_resting_in_a_city(0, r#""walls""#), 2);
}

#[test]
fn test_city_at_finds_the_city_on_a_tile() {
    let (engine, unit) = unit_built("", "warrior");
    let found: (bool, bool, bool) = with_unit(
        &engine,
        unit,
        r#"return City.get(City.at(2, 2), "name") == "Rome", City.at(3, 2) == nil, City.at(-1, 99) == nil"#,
    );
    assert_eq!(found, (true, true, true));
}
