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
