use super::*;

fn game_at_turn(turn: u32) -> Engine {
    let scenario = format!(
        r#"{{"map": {{"width": 8, "height": 6}}, "players": [{{}}, {{}}], "turn": {turn}}}"#
    );
    Engine::load_json(&scenario).unwrap()
}

fn lua<T: mlua::FromLuaMulti>(engine: &Engine, chunk: &str) -> T {
    engine.scripts.lua.load(chunk).eval().unwrap()
}

fn year_of_turn(engine: &Engine, turn: u32) -> i64 {
    lua(engine, &format!("return year_of_turn({turn})"))
}

/// Every player ends their turn.
fn pass_round(engine: &mut Engine) {
    let players = engine.world.borrow().players.len();
    for player in 0..players {
        let result = engine.submit_command(PlayerId(player as u8), Command::EndTurn);
        assert!(result.is_ok(), "the turn ends: {:?}", result.errors);
    }
}

fn date_of(engine: &Engine) -> (i32, String) {
    let view = engine.player_view(PlayerId(0));
    (view.year, view.date)
}

#[test]
fn test_the_first_turn_is_the_year_the_calendar_starts_in() {
    let engine = Engine::new_game(&test_config()).unwrap();
    assert_eq!(date_of(&engine), (-4000, "4000 BC".to_string()));
}

#[test]
fn test_a_city_knows_the_date_it_was_founded_on() {
    let scenario = r#"{
        "map": {"width": 8, "height": 6},
        "players": [{}, {}],
        "turn": 30,
        "cities": [
            {"name": "Ur", "owner": 0, "at": [2, 2], "founded": 3},
            {"name": "Uruk", "owner": 0, "at": [6, 4]}
        ]
    }"#;
    let engine = Engine::load_json(scenario).unwrap();
    let cities: Vec<_> = engine.world.borrow().cities.iter_alive().collect();
    let (ur, uruk) = (cities[0].0, cities[1].0);

    // The third turn, fifty years a turn from 4000 BC
    let founded = engine.query_city_founded(PlayerId(0), ur);
    assert_eq!(founded.as_deref(), Some("3900 BC"));
    // Another player is not told, and a city from before the game has no date
    assert_eq!(engine.query_city_founded(PlayerId(1), ur), None);
    assert_eq!(engine.query_city_founded(PlayerId(0), uruk), None);
}

#[test]
fn test_early_turns_take_decades_and_late_ones_a_year() {
    let engine = game_at_turn(1);
    // The first turn of each span, and the turn after it
    let starts = [1, 26, 51, 91, 141, 241, 341, 441];
    let years: Vec<(i64, i64)> = starts
        .into_iter()
        .map(|turn| (year_of_turn(&engine, turn), year_of_turn(&engine, turn + 1)))
        .collect();
    assert_eq!(
        years,
        [
            (-4000, -3950),
            (-2750, -2710),
            (-1750, -1725),
            (-750, -730),
            (250, 260),
            (1250, 1255),
            (1750, 1752),
            (1950, 1951)
        ]
    );
}

#[test]
fn test_a_game_of_540_turns_ends_in_2050() {
    let engine = game_at_turn(1);
    assert_eq!(year_of_turn(&engine, 540), 2049);
    assert_eq!(year_of_turn(&engine, 541), 2050);
    // Past the spans the years go on one by one
    assert_eq!(year_of_turn(&engine, 1000), 2509);
}

#[test]
fn test_years_before_the_year_nought_are_written_bc_and_the_others_ad() {
    let engine = game_at_turn(1);
    let name =
        |turn: u32| -> String { lua(&engine, &format!("return year_name(year_of_turn({turn}))")) };
    // The calendar steps over the year 0 here, from 10 BC to 10 AD
    assert_eq!([name(128), name(129)], ["10 BC", "10 AD"]);
    assert_eq!(name(441), "1950 AD");
    assert_eq!(lua::<String>(&engine, "return year_name(0)"), "0 AD");
}

#[test]
fn test_the_year_moves_on_when_every_player_has_had_their_turn() {
    let mut engine = game_at_turn(1);
    let end = |engine: &mut Engine, player: u8| {
        assert!(engine
            .submit_command(PlayerId(player), Command::EndTurn)
            .is_ok());
    };
    end(&mut engine, 0);
    assert_eq!(date_of(&engine), (-4000, "4000 BC".to_string()));
    end(&mut engine, 1);
    assert_eq!(date_of(&engine), (-3950, "3950 BC".to_string()));
    assert_eq!(
        lua::<(u32, i32)>(&engine, "return Engine.turn(), Engine.year()"),
        (2, -3950)
    );
}

#[test]
fn test_a_loaded_game_is_in_the_year_of_its_turn() {
    let mut engine = game_at_turn(141);
    assert_eq!(date_of(&engine), (250, "250 AD".to_string()));
    pass_round(&mut engine);
    assert_eq!(date_of(&engine), (260, "260 AD".to_string()));

    // And one that is saved and loaded again is where it was
    let saved = engine.save_game().unwrap();
    let loaded = Engine::load_game(&saved).unwrap();
    assert_eq!(date_of(&loaded), (260, "260 AD".to_string()));
}

#[test]
fn test_a_mod_can_have_a_calendar_of_its_own() {
    let mut engine = game_at_turn(1);
    lua::<()>(
        &engine,
        r#"CALENDAR = { start_year = 1900, spans = { { turns = 2, years = 10 } }, years_after = 3 }"#,
    );
    let years: Vec<i64> = (1..=5).map(|turn| year_of_turn(&engine, turn)).collect();
    assert_eq!(years, [1900, 1910, 1920, 1923, 1926]);
    pass_round(&mut engine);
    assert_eq!(date_of(&engine), (1910, "1910 AD".to_string()));
}

#[test]
fn test_a_mod_can_write_the_date_as_it_likes() {
    let mut engine = game_at_turn(1);
    lua::<()>(
        &engine,
        r#"register_hook("on_calculate_date", function(ctx)
            ctx.year = 1941
            ctx.date = "Week " .. ctx.turn .. ", 1941"
            return ctx
        end, 900)"#,
    );
    pass_round(&mut engine);
    assert_eq!(date_of(&engine), (1941, "Week 2, 1941".to_string()));
}

#[test]
fn test_a_date_that_no_rule_writes_is_the_year_as_a_number() {
    let mut engine = game_at_turn(1);
    lua::<()>(
        &engine,
        r#"register_hook("on_calculate_date", function(ctx)
            ctx.date = nil
            return ctx
        end, 900)"#,
    );
    pass_round(&mut engine);
    assert_eq!(date_of(&engine), (-3950, "-3950".to_string()));
}
