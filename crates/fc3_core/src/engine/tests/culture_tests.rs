use super::*;
use crate::id::CityId;

/// A game of two players with one city of player 0, which has the buildings and
/// whatever else `fields` says, and the city. The player has the gold to keep
/// the buildings.
fn game_with_a_city(fields: &str) -> (Engine, CityId) {
    let scenario = format!(
        r#"{{
            "map": {{"width": 12, "height": 12}},
            "players": [{{"gold": 500}}, {{}}],
            "cities": [{{"name": "Ur", "owner": 0, "at": [5, 5]{fields}}}]
        }}"#
    );
    let engine = Engine::load_json(&scenario).unwrap();
    let city = engine.world.borrow().cities.iter_alive().next().unwrap().0;
    (engine, city)
}

/// The culture a city has, and what a turn adds to it.
fn culture_of(engine: &Engine, city: CityId) -> (i32, i32) {
    let world = engine.world.borrow();
    let idx = world.cities.get(city).expect("the city stands");
    (
        world.cities.culture[idx],
        world.cities.culture_per_turn[idx],
    )
}

fn culture_of_player(engine: &Engine, player: u8) -> i32 {
    engine.world.borrow().players[player as usize].culture
}

/// Every player ends their turn, `rounds` times over.
fn pass_rounds(engine: &mut Engine, rounds: u32) {
    for _ in 0..rounds {
        let players = engine.world.borrow().players.len();
        for player in 0..players {
            let result = engine.submit_command(PlayerId(player as u8), Command::EndTurn);
            assert!(result.is_ok(), "the turn ends: {:?}", result.errors);
        }
    }
}

fn run_lua(engine: &Engine, code: &str) {
    engine.scripts.lua.load(code).exec().unwrap();
}

// ── What a turn adds ────────────────────────────────────────────────────────

#[test]
fn test_the_buildings_of_the_base_rules_have_their_culture() {
    let engine = Engine::new_game(&test_config()).unwrap();
    let world = engine.world.borrow();
    let culture = |id: &str| world.building_registry.get(id).map(|b| b.culture);
    assert_eq!(culture("palace"), Some(1));
    assert_eq!(culture("temple"), Some(2));
    assert_eq!(culture("library"), Some(3));
    assert_eq!(culture("granary"), Some(0));
    assert_eq!(culture("barracks"), Some(0));
}

#[test]
fn test_a_turn_adds_the_culture_of_a_citys_buildings() {
    let (engine, city) = game_with_a_city(r#", "buildings": ["palace", "temple", "granary"]"#);
    assert_eq!(culture_of(&engine, city), (0, 3));
}

#[test]
fn test_a_city_without_buildings_gathers_no_culture() {
    let (mut engine, city) = game_with_a_city("");
    assert_eq!(culture_of(&engine, city), (0, 0));
    pass_rounds(&mut engine, 3);
    assert_eq!(culture_of(&engine, city), (0, 0));
}

#[test]
fn test_a_city_gathers_culture_at_the_start_of_each_turn_of_its_owner() {
    let (mut engine, city) = game_with_a_city(r#", "buildings": ["temple", "library"]"#);
    pass_rounds(&mut engine, 1);
    assert_eq!(culture_of(&engine, city), (5, 5));
    pass_rounds(&mut engine, 3);
    assert_eq!(culture_of(&engine, city), (20, 5));
}

#[test]
fn test_a_new_building_adds_its_culture_from_the_next_turn() {
    let (mut engine, city) = game_with_a_city(r#", "buildings": ["palace"]"#);
    pass_rounds(&mut engine, 2);
    assert_eq!(culture_of(&engine, city), (2, 1));

    let lua_id = crate::scripting::api_city::city_id_to_lua(city);
    run_lua(&engine, &format!("City.add_building({lua_id}, 'temple')"));
    engine.settle_changes();
    assert_eq!(culture_of(&engine, city), (2, 3));
    pass_rounds(&mut engine, 1);
    assert_eq!(culture_of(&engine, city), (5, 3));
}

#[test]
fn test_the_first_city_of_a_player_has_the_culture_of_its_palace() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    let city = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "Rome");
    assert_eq!(culture_of(&engine, city), (0, 1));
}

// ── The culture of a player ─────────────────────────────────────────────────

#[test]
fn test_a_player_has_the_culture_their_cities_have_gathered() {
    let scenario = r#"{
        "map": {"width": 16, "height": 12},
        "players": [{"gold": 500}, {"gold": 500}],
        "cities": [
            {"name": "Ur", "owner": 0, "at": [3, 3], "buildings": ["palace", "temple"]},
            {"name": "Uruk", "owner": 0, "at": [8, 3], "buildings": ["library"]},
            {"name": "Susa", "owner": 1, "at": [12, 8], "buildings": ["temple"]}
        ]
    }"#;
    let mut engine = Engine::load_json(scenario).unwrap();
    pass_rounds(&mut engine, 4);
    assert_eq!(culture_of_player(&engine, 0), 4 * (3 + 3));
    assert_eq!(culture_of_player(&engine, 1), 4 * 2);
}

#[test]
fn test_a_player_keeps_the_culture_of_a_city_that_is_no_more() {
    let (mut engine, city) = game_with_a_city(r#", "buildings": ["temple"]"#);
    pass_rounds(&mut engine, 2);
    assert_eq!(culture_of_player(&engine, 0), 4);

    // The rules take the city's culture from it: the player's stays
    let lua_id = crate::scripting::api_city::city_id_to_lua(city);
    run_lua(&engine, &format!("City.set({lua_id}, 'culture', 0)"));
    assert_eq!(culture_of(&engine, city).0, 0);
    assert_eq!(culture_of_player(&engine, 0), 4);
    pass_rounds(&mut engine, 1);
    assert_eq!(culture_of_player(&engine, 0), 6);
}

// ── What the rules may change ───────────────────────────────────────────────

#[test]
fn test_a_mod_can_change_what_a_turn_adds_to_a_city() {
    let (mut engine, city) = game_with_a_city(r#", "buildings": ["temple"]"#);
    run_lua(
        &engine,
        r#"register_hook("on_calculate_city_culture", function(ctx)
            ctx.culture = ctx.culture * 2
            return ctx
        end, 90)"#,
    );
    engine.update_city(city);
    assert_eq!(culture_of(&engine, city), (0, 4));
    pass_rounds(&mut engine, 1);
    assert_eq!(culture_of(&engine, city), (4, 4));
}

#[test]
fn test_the_rules_read_the_culture_of_a_city_and_of_a_building() {
    let (mut engine, city) = game_with_a_city(r#", "buildings": ["temple"], "founded": 7"#);
    pass_rounds(&mut engine, 2);
    let lua = &engine.scripts.lua;
    lua.globals()
        .set("city", crate::scripting::api_city::city_id_to_lua(city))
        .unwrap();
    let read: (i64, i64, i64, i64) = lua
        .load(
            r#"return City.get(city, "culture"), City.get(city, "culture_per_turn"),
                City.get(city, "founded"), Building.get("library").culture"#,
        )
        .eval()
        .unwrap();
    assert_eq!(read, (4, 2, 7, 3));
}

#[test]
fn test_a_founded_city_knows_the_turn_it_was_founded_in() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    let turn = engine.world.borrow().turn;
    let city = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "Rome");
    let world = engine.world.borrow();
    assert_eq!(world.cities.founded[world.cities.get(city).unwrap()], turn);
}

// ── What players are shown, and what is saved ───────────────────────────────

#[test]
fn test_only_its_owner_is_shown_the_culture_of_a_city() {
    let (mut engine, city) = game_with_a_city(r#", "buildings": ["temple"]"#);
    pass_rounds(&mut engine, 3);
    reveal_all(&engine, PlayerId(1));

    let own = engine.player_view(PlayerId(0)).own_cities;
    let own = own.iter().find(|c| c.id == city).unwrap();
    assert_eq!((own.culture, own.culture_per_turn), (Some(6), Some(2)));
    assert_eq!(engine.player_view(PlayerId(0)).culture, 6);

    let foreign = engine.player_view(PlayerId(1)).known_cities;
    let foreign = foreign.iter().find(|c| c.id == city).unwrap();
    assert_eq!((foreign.culture, foreign.culture_per_turn), (None, None));
}

// ── Buildings that have stood a thousand years ──────────────────────────────

/// A game that has reached a turn, with one city of player 0 that has whatever
/// `fields` says, and the city. Turn 141 is the year 250 AD, and the turns
/// before it take 20 years each: turn 91 is 750 BC.
fn game_in_turn(turn: u32, fields: &str) -> (Engine, CityId) {
    let scenario = format!(
        r#"{{
            "map": {{"width": 12, "height": 12}},
            "players": [{{"gold": 500}}, {{}}],
            "turn": {turn},
            "cities": [{{"name": "Ur", "owner": 0, "at": [5, 5]{fields}}}]
        }}"#
    );
    let engine = Engine::load_json(&scenario).unwrap();
    let city = engine.world.borrow().cities.iter_alive().next().unwrap().0;
    (engine, city)
}

fn building_turn(engine: &Engine, city: CityId, building: &str) -> Option<u32> {
    let lua_id = crate::scripting::api_city::city_id_to_lua(city);
    let chunk = format!("return City.buildingTurn({lua_id}, '{building}')");
    engine.scripts.lua.load(&chunk).eval().unwrap()
}

#[test]
fn test_a_building_that_has_stood_a_thousand_years_adds_twice_its_culture() {
    let temple =
        |built: u32| format!(r#", "buildings": ["temple"], "built": {{"temple": {built}}}"#);
    // Built in 750 BC, and it is 250 AD
    let (engine, city) = game_in_turn(141, &temple(91));
    assert_eq!(culture_of(&engine, city), (0, 4));
    // Built a turn later, in 730 BC
    let (engine, city) = game_in_turn(141, &temple(92));
    assert_eq!(culture_of(&engine, city), (0, 2));
}

#[test]
fn test_a_building_doubles_in_the_turn_it_is_a_thousand_years_old() {
    let fields = r#", "buildings": ["temple"], "built": {"temple": 92}"#;
    let (mut engine, city) = game_in_turn(141, fields);
    // 260 AD: 990 years
    pass_rounds(&mut engine, 1);
    assert_eq!(culture_of(&engine, city), (2, 2));
    // 270 AD: the city gathers twice as much from this turn on
    pass_rounds(&mut engine, 1);
    assert_eq!(culture_of(&engine, city), (6, 4));
    pass_rounds(&mut engine, 1);
    assert_eq!(culture_of(&engine, city), (10, 4));
}

#[test]
fn test_each_building_doubles_by_its_own_age() {
    let fields = r#", "buildings": ["palace", "temple", "library", "granary"],
        "built": {"palace": 1, "temple": 140, "library": 91, "granary": 1}"#;
    let (engine, city) = game_in_turn(141, fields);
    // The palace and the library twice over, the temple once, the granary never
    assert_eq!(culture_of(&engine, city), (0, 2 + 2 + 6));
}

#[test]
fn test_a_building_is_as_old_as_the_turn_it_was_built_in() {
    let (mut engine, city) = game_in_turn(141, r#", "buildings": ["palace"]"#);
    // A building that a scenario gives no turn is as good as new
    assert_eq!(building_turn(&engine, city, "palace"), Some(141));
    assert_eq!(building_turn(&engine, city, "temple"), None);

    pass_rounds(&mut engine, 2);
    let lua_id = crate::scripting::api_city::city_id_to_lua(city);
    run_lua(&engine, &format!("City.add_building({lua_id}, 'temple')"));
    assert_eq!(building_turn(&engine, city, "temple"), Some(143));
    assert_eq!(building_turn(&engine, city, "palace"), Some(141));

    // A building that is gone has no age, and one built again is new
    pass_rounds(&mut engine, 1);
    run_lua(&engine, &format!("City.removeBuilding({lua_id}, 'temple')"));
    assert_eq!(building_turn(&engine, city, "temple"), None);
    run_lua(&engine, &format!("City.add_building({lua_id}, 'temple')"));
    assert_eq!(building_turn(&engine, city, "temple"), Some(144));
}

#[test]
fn test_the_rules_read_how_long_a_building_has_stood() {
    let fields = r#", "buildings": ["temple"], "built": {"temple": 91}"#;
    let (engine, city) = game_in_turn(141, fields);
    let lua_id = crate::scripting::api_city::city_id_to_lua(city);
    let ages: (Option<i64>, Option<i64>, i64) = engine
        .scripts
        .lua
        .load(&format!(
            "return building_age({lua_id}, 'temple'), building_age({lua_id}, 'library'),
                building_culture({lua_id}, 'temple')"
        ))
        .eval()
        .unwrap();
    assert_eq!(ages, (Some(1000), None, 4));
}

#[test]
fn test_a_mod_says_after_how_many_years_culture_doubles() {
    let fields = r#", "buildings": ["temple"], "built": {"temple": 136}"#;
    let (mut engine, city) = game_in_turn(141, fields);
    assert_eq!(culture_of(&engine, city), (0, 2));
    run_lua(&engine, "CULTURE_DOUBLES_AFTER_YEARS = 100");
    // 250 AD is 100 years after the temple was built; the city is asked again
    // when its turn comes
    pass_rounds(&mut engine, 1);
    assert_eq!(culture_of(&engine, city), (4, 4));
}

#[test]
fn test_the_buildings_of_a_captured_city_are_new_to_those_who_took_it() {
    let scenario = r#"{
        "map": {"width": 12, "height": 12},
        "players": [{"gold": 500}, {"gold": 500}],
        "turn": 141,
        "cities": [{"name": "Susa", "owner": 1, "at": [5, 5],
            "buildings": ["temple", "granary"], "built": {"temple": 91, "granary": 91}}],
        "units": [{"type": "warrior", "owner": 0, "at": [4, 5]},
            {"type": "worker", "owner": 1, "at": [5, 5]}]
    }"#;
    let mut engine = Engine::load_json(scenario).unwrap();
    let (city, warrior) = {
        let world = engine.world.borrow();
        let city = world.cities.iter_alive().next().unwrap().0;
        let mut units = world.units.iter_alive();
        let warrior = units.find(|&(_, idx)| world.units.owner[idx] == PlayerId(0));
        (city, warrior.unwrap().0)
    };
    assert_eq!(culture_of(&engine, city), (0, 4));

    // Nobody in the city can fight: the warrior takes it
    let attack = Command::Attack {
        unit_id: warrior,
        target: TileCoord { x: 5, y: 5 },
    };
    let result = engine.submit_command(PlayerId(0), attack);
    assert!(result.is_ok(), "{:?}", result.errors);
    assert_eq!(
        engine.world.borrow().cities.owner[city.index as usize],
        PlayerId(0)
    );

    assert_eq!(building_turn(&engine, city, "temple"), Some(141));
    assert_eq!(building_turn(&engine, city, "granary"), Some(141));
    assert_eq!(culture_of(&engine, city), (0, 2));
    // And it is a thousand years again before the temple counts twice
    // The player who lost their only city is out of the game, so the turns
    // are the captor's alone
    for _ in 0..2 {
        let units: Vec<_> = engine.world.borrow().units.iter_alive().collect();
        for (unit_id, _) in units {
            engine.submit_command(PlayerId(0), Command::SkipUnit { unit_id });
        }
        let result = engine.submit_command(PlayerId(0), Command::EndTurn);
        assert!(result.is_ok(), "the turn ends: {:?}", result.errors);
    }
    assert_eq!(culture_of(&engine, city), (4, 2));
}

#[test]
fn test_the_rules_can_say_when_a_building_was_built() {
    let (engine, city) = game_in_turn(141, r#", "buildings": ["temple"]"#);
    let lua_id = crate::scripting::api_city::city_id_to_lua(city);
    let set: (bool, bool) = engine
        .scripts
        .lua
        .load(&format!(
            "return City.setBuildingTurn({lua_id}, 'temple', 91), City.setBuildingTurn({lua_id}, 'library', 91)"
        ))
        .eval()
        .unwrap();
    assert_eq!(set, (true, false));
    assert_eq!(building_turn(&engine, city, "temple"), Some(91));
    assert_eq!(building_turn(&engine, city, "library"), None);
    // The city gathers by the new age at once
    engine.settle_changes();
    assert_eq!(culture_of(&engine, city), (0, 4));
}

#[test]
fn test_the_age_of_a_building_is_saved_with_it() {
    let fields = r#", "buildings": ["palace", "temple"], "built": {"temple": 92}"#;
    let (mut engine, city) = game_in_turn(141, fields);
    pass_rounds(&mut engine, 1);

    let saved = engine.save_game().unwrap();
    let built: Vec<(&str, u32)> = saved.cities[0]
        .built
        .iter()
        .map(|(building, turn)| (building.as_str(), *turn))
        .collect();
    assert_eq!(built, [("palace", 141), ("temple", 92)]);

    let mut loaded = Engine::load_game(&saved).unwrap();
    assert_eq!(building_turn(&loaded, city, "temple"), Some(92));
    assert_eq!(culture_of(&loaded, city), (3, 3));
    pass_rounds(&mut loaded, 1);
    assert_eq!(culture_of(&loaded, city), (8, 5));
}

#[test]
fn test_a_scenario_cannot_date_a_building_that_the_city_lacks() {
    let scenario = r#"{
        "map": {"width": 12, "height": 12},
        "players": [{}, {}],
        "cities": [{"name": "Ur", "owner": 0, "at": [5, 5],
            "buildings": ["palace"], "built": {"temple": 3}}]
    }"#;
    let error = Engine::load_json(scenario)
        .err()
        .map(|error| error.to_string());
    let error = error.expect("the scenario does not load");
    assert!(error.contains("temple"), "{error}");
}

#[test]
fn test_the_culture_of_a_city_is_saved_with_it() {
    let (mut engine, city) =
        game_with_a_city(r#", "buildings": ["temple"], "culture": 40, "founded": 3"#);
    assert_eq!(culture_of(&engine, city), (40, 2));
    pass_rounds(&mut engine, 1);

    let saved = engine.save_game().unwrap();
    assert_eq!((saved.cities[0].culture, saved.cities[0].founded), (42, 3));
    let loaded = Engine::load_game(&saved).unwrap();
    assert_eq!(culture_of(&loaded, city), (42, 2));
    assert_eq!(culture_of_player(&loaded, 0), 2);
}
