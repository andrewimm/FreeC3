use super::*;
use crate::save::SavedGame;
use crate::tile::Visibility;

/// A game of two players on a map of grassland, 24 by 24, with the cities that
/// `cities` lists and the units that `units` does.
fn game_with(cities: &str, units: &str) -> Engine {
    let scenario = format!(
        r#"{{
            "map": {{"width": 24, "height": 24}},
            "players": [{{"gold": 500}}, {{"gold": 500}}],
            "cities": [{cities}],
            "units": [{units}]
        }}"#
    );
    Engine::load_json(&scenario).unwrap()
}

fn game_with_cities(cities: &str) -> Engine {
    game_with(cities, "")
}

/// A city of a player at a place, with as much culture.
fn city(name: &str, owner: u8, at: (u32, u32), culture: i32) -> String {
    let (x, y) = at;
    format!(r#"{{"name": "{name}", "owner": {owner}, "at": [{x}, {y}], "culture": {culture}}}"#)
}

fn owner_at(engine: &Engine, x: u32, y: u32) -> Option<u8> {
    let world = engine.world.borrow();
    world.tiles.owner[world.tiles.idx(x, y)].map(|owner| owner.0)
}

/// The tiles that a player owns, in the order of the map.
fn land_of(engine: &Engine, player: u8) -> Vec<(u32, u32)> {
    let world = engine.world.borrow();
    let tiles = &world.tiles;
    let owned = (0..tiles.owner.len()).filter(|&idx| tiles.owner[idx] == Some(PlayerId(player)));
    owned
        .map(|idx| tiles.coords(idx))
        .map(|at| (at.x, at.y))
        .collect()
}

/// The owners of the tiles of a row from `x` on: a letter for a player, a dot
/// for nobody.
fn row(engine: &Engine, y: u32, x: std::ops::RangeInclusive<u32>) -> String {
    x.map(|x| match owner_at(engine, x, y) {
        Some(player) => (b'a' + player) as char,
        None => '.',
    })
    .collect()
}

fn lua<T: mlua::FromLuaMulti>(engine: &Engine, chunk: &str) -> T {
    engine.scripts.lua.load(chunk).eval().unwrap()
}

/// Every player ends their turn, and what the turns brought.
fn pass_round(engine: &mut Engine) -> Vec<Event> {
    let players = engine.world.borrow().players.len();
    let mut events = Vec::new();
    for player in 0..players {
        let result = engine.submit_command(PlayerId(player as u8), Command::EndTurn);
        assert!(result.is_ok(), "the turn ends: {:?}", result.errors);
        events.extend(result.events);
    }
    events
}

// ── How far a border reaches ────────────────────────────────────────────────

#[test]
fn test_a_border_has_a_ring_more_for_each_threshold_of_culture_reached() {
    let engine = Engine::new_game(&test_config()).unwrap();
    let reach = |culture: i32| -> i64 { lua(&engine, &format!("return border_reach({culture})")) };
    let reaches: Vec<i64> = [0, 9, 10, 99, 100, 999, 1000, 9999, 10000, 19999, 20000]
        .into_iter()
        .map(reach)
        .collect();
    assert_eq!(reaches, [1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6]);
    // The last threshold is the last ring
    assert_eq!(reach(1_000_000), 6);
}

#[test]
fn test_a_mod_can_make_borders_grow_sooner() {
    let engine = Engine::new_game(&test_config()).unwrap();
    let reaches: Vec<i64> = lua(
        &engine,
        r#"BORDER_THRESHOLDS = { 5, 25, 40 }
        return { border_reach(4), border_reach(5), border_reach(25), border_reach(39), border_reach(40),
            border_reach(100000) }"#,
    );
    assert_eq!(reaches, [1, 2, 3, 3, 4, 4]);
}

#[test]
fn test_a_step_over_a_corner_counts_one_and_a_half_toward_the_ring() {
    let engine = Engine::new_game(&test_config()).unwrap();
    let ring =
        |dx: i32, dy: i32| -> i64 { lua(&engine, &format!("return border_ring({dx}, {dy})")) };
    // Along an edge, and the same the other way and backwards
    assert_eq!([ring(1, 0), ring(0, -2), ring(-3, 0)], [1, 2, 3]);
    // Over corners
    assert_eq!(
        [ring(1, 1), ring(-2, 2), ring(3, -3), ring(4, 4)],
        [1, 3, 4, 6]
    );
    // Both
    assert_eq!(
        [ring(2, 1), ring(-1, 3), ring(3, 2), ring(2, -4)],
        [2, 3, 4, 5]
    );
}

#[test]
fn test_a_city_has_as_many_tiles_as_its_culture_gives_it_rings() {
    let tiles = |culture: i32| {
        let engine = game_with_cities(&city("Ur", 0, (12, 12), culture));
        land_of(&engine, 0).len()
    };
    assert_eq!(tiles(0), 9);
    assert_eq!(tiles(9), 9);
    assert_eq!(tiles(10), 21);
    assert_eq!(tiles(100), 37);
    assert_eq!(tiles(1000), 61);
    assert_eq!(tiles(10000), 89);
    assert_eq!(tiles(20000), 121);
}

#[test]
fn test_a_city_without_culture_has_the_tiles_that_touch_it() {
    let engine = game_with_cities(&city("Ur", 0, (12, 12), 0));
    assert_eq!(row(&engine, 10, 9..=15), ".......");
    assert_eq!(row(&engine, 11, 9..=15), "..aaa..");
    assert_eq!(row(&engine, 12, 9..=15), "..aaa..");
    assert_eq!(row(&engine, 13, 9..=15), "..aaa..");
    assert_eq!(row(&engine, 14, 9..=15), ".......");
}

#[test]
fn test_the_first_two_rings_are_the_tiles_a_city_works() {
    let engine = game_with_cities(&city("Ur", 0, (12, 12), 10));
    let mut radius: Vec<(u32, u32)> = {
        let world = engine.world.borrow();
        let radius = Engine::city_radius_static(&world.tiles, TileCoord { x: 12, y: 12 });
        radius.into_iter().map(|at| (at.x, at.y)).collect()
    };
    radius.sort_by_key(|&(x, y)| (y, x));
    assert_eq!(land_of(&engine, 0), radius);
}

#[test]
fn test_the_third_ring_fills_the_corners_and_adds_three_tiles_a_side() {
    let engine = game_with_cities(&city("Ur", 0, (12, 12), 100));
    assert_eq!(row(&engine, 8, 8..=16), ".........");
    assert_eq!(row(&engine, 9, 8..=16), "...aaa...");
    assert_eq!(row(&engine, 10, 8..=16), "..aaaaa..");
    assert_eq!(row(&engine, 11, 8..=16), ".aaaaaaa.");
    assert_eq!(row(&engine, 12, 8..=16), ".aaaaaaa.");
    assert_eq!(row(&engine, 13, 8..=16), ".aaaaaaa.");
    assert_eq!(row(&engine, 14, 8..=16), "..aaaaa..");
    assert_eq!(row(&engine, 15, 8..=16), "...aaa...");
    assert_eq!(row(&engine, 16, 8..=16), ".........");
}

#[test]
fn test_a_city_at_the_rim_of_the_map_has_the_tiles_there_are() {
    let engine = game_with_cities(&city("Ur", 0, (0, 0), 10));
    assert_eq!(row(&engine, 0, 0..=3), "aaa.");
    assert_eq!(row(&engine, 1, 0..=3), "aaa.");
    assert_eq!(row(&engine, 2, 0..=3), "aa..");
    assert_eq!(row(&engine, 3, 0..=3), "....");
    // The map of a scenario does not wrap unless it says so
    assert_eq!(owner_at(&engine, 23, 0), None);
}

// ── Borders that grow ───────────────────────────────────────────────────────

#[test]
fn test_a_border_grows_in_the_turn_the_city_has_the_culture_for_it() {
    let ur =
        r#"{"name": "Ur", "owner": 0, "at": [12, 12], "culture": 4, "buildings": ["library"]}"#;
    let mut engine = game_with_cities(ur);
    let expanded = |events: &[Event]| {
        let expanded = |event: &&Event| matches!(event, Event::BorderExpanded { .. });
        events.iter().filter(expanded).count()
    };

    // 7 culture
    let events = pass_round(&mut engine);
    assert_eq!((land_of(&engine, 0).len(), expanded(&events)), (9, 0));
    // 10
    let events = pass_round(&mut engine);
    assert_eq!((land_of(&engine, 0).len(), expanded(&events)), (21, 1));
    // And it is told once
    let events = pass_round(&mut engine);
    assert_eq!((land_of(&engine, 0).len(), expanded(&events)), (21, 0));
}

#[test]
fn test_a_city_with_a_palace_has_its_second_ring_after_ten_turns() {
    let ur = r#"{"name": "Ur", "owner": 0, "at": [12, 12], "buildings": ["palace"], "producing": "wealth"}"#;
    let mut engine = game_with_cities(ur);
    assert_eq!(land_of(&engine, 0).len(), 9);
    for _ in 0..9 {
        pass_round(&mut engine);
    }
    assert_eq!(land_of(&engine, 0).len(), 9);
    pass_round(&mut engine);
    assert_eq!(land_of(&engine, 0).len(), 21);
}

#[test]
fn test_a_border_follows_the_culture_that_the_rules_give_a_city() {
    let engine = game_with_cities(&city("Ur", 0, (12, 12), 0));
    let set = |culture: i32| {
        let _: bool = lua(
            &engine,
            &format!("return City.set(City.at(12, 12), 'culture', {culture})"),
        );
        engine.settle_changes();
        land_of(&engine, 0).len()
    };
    assert_eq!(set(100), 37);
    // And back: a city has the land of the culture it has
    assert_eq!(set(10), 21);
}

// ── Tiles that two cities claim ─────────────────────────────────────────────

#[test]
fn test_the_nearer_city_has_the_tile_whatever_the_culture_of_the_other() {
    // Ur reaches four rings out, and Susa, four tiles away, one
    let cities = [city("Ur", 0, (8, 12), 5000), city("Susa", 1, (12, 12), 0)];
    let engine = game_with_cities(&cities.join(","));
    assert_eq!(row(&engine, 12, 3..=14), ".aaaaaaabbb.");
    assert_eq!(row(&engine, 11, 3..=14), ".aaaaaaabbb.");
    // Past the tiles that touch Susa, Ur has what is in its reach
    assert_eq!(row(&engine, 10, 3..=14), "..aaaaaaa...");
    assert_eq!(row(&engine, 14, 3..=14), "..aaaaaaa...");
}

#[test]
fn test_of_two_cities_as_near_the_one_with_more_culture_has_the_tile() {
    // The tile between them is in the second ring of both
    let between = |ur: i32, susa: i32| {
        let cities = [city("Ur", 0, (8, 12), ur), city("Susa", 1, (12, 12), susa)];
        let engine = game_with_cities(&cities.join(","));
        row(&engine, 12, 6..=14)
    };
    assert_eq!(between(20, 50), "aaaabbbbb");
    assert_eq!(between(50, 20), "aaaaabbbb");
    // A city that does not reach the tile does not contest it
    assert_eq!(between(9, 10), ".aaabbbbb");
    assert_eq!(between(9, 9), ".aaa.bbb.");
}

#[test]
fn test_of_two_cities_as_near_and_with_as_much_culture_the_older_has_the_tile() {
    let between = |ur_founded: u32, susa_founded: u32| {
        let ur = format!(
            r#"{{"name": "Ur", "owner": 0, "at": [8, 12], "culture": 30, "founded": {ur_founded}}}"#
        );
        let susa = format!(
            r#"{{"name": "Susa", "owner": 1, "at": [12, 12], "culture": 30, "founded": {susa_founded}}}"#
        );
        let engine = game_with_cities(&format!("{susa},{ur}"));
        owner_at(&engine, 10, 12)
    };
    assert_eq!(between(3, 8), Some(0));
    assert_eq!(between(8, 3), Some(1));
    // Founded in the same turn: the one the engine lists first
    assert_eq!(between(5, 5), Some(1));
}

#[test]
fn test_a_tile_that_touches_two_cities_is_the_one_with_more_culture() {
    let cities = [city("Ur", 0, (8, 12), 0), city("Susa", 1, (10, 12), 3)];
    let engine = game_with_cities(&cities.join(","));
    assert_eq!(row(&engine, 12, 6..=12), ".aabbb.");
    assert_eq!(row(&engine, 11, 6..=12), ".aabbb.");
}

#[test]
fn test_a_city_founded_beside_a_border_takes_the_tiles_it_is_nearer_to() {
    let ur = city("Ur", 0, (8, 12), 100);
    let mut engine = game_with(&ur, r#"{"type": "settler", "owner": 1, "at": [12, 12]}"#);
    assert_eq!(row(&engine, 12, 4..=14), ".aaaaaaa...");
    // The other player's turn
    let result = engine.submit_command(PlayerId(0), Command::EndTurn);
    assert!(result.is_ok(), "{:?}", result.errors);
    let settler = engine.world.borrow().units.iter_alive().next().unwrap().0;
    let found = Command::PerformAction {
        unit_id: settler,
        action_id: "build_city".to_string(),
    };
    let result = engine.submit_command(PlayerId(1), found);
    assert!(result.is_ok(), "{:?}", result.errors);

    // The tile that touches the new city was in Ur's third ring
    assert_eq!(row(&engine, 12, 4..=14), ".aaaaaabbb.");
}

// ── Tiles between the tiles of one player ───────────────────────────────────

#[test]
fn test_an_unclaimed_tile_between_two_tiles_of_a_player_is_theirs() {
    // The tiles in x between the two cities touch neither
    let cities = [city("Ur", 0, (8, 12), 0), city("Uruk", 0, (12, 12), 0)];
    let engine = game_with_cities(&cities.join(","));
    assert_eq!(row(&engine, 10, 6..=14), ".........");
    assert_eq!(row(&engine, 11, 6..=14), ".aaaaaaa.");
    assert_eq!(row(&engine, 12, 6..=14), ".aaaaaaa.");
    assert_eq!(row(&engine, 13, 6..=14), ".aaaaaaa.");
    assert_eq!(row(&engine, 14, 6..=14), ".........");
}

#[test]
fn test_the_tiles_may_lie_across_either_pair_of_edges() {
    let cities = [city("Ur", 0, (12, 8), 0), city("Uruk", 0, (12, 12), 0)];
    let engine = game_with_cities(&cities.join(","));
    assert_eq!(row(&engine, 9, 10..=14), ".aaa.");
    assert_eq!(row(&engine, 10, 10..=14), ".aaa.");
    assert_eq!(row(&engine, 11, 10..=14), ".aaa.");
}

#[test]
fn test_a_tile_between_the_tiles_of_two_players_is_nobodys() {
    let cities = [city("Ur", 0, (8, 12), 0), city("Susa", 1, (12, 12), 0)];
    let engine = game_with_cities(&cities.join(","));
    assert_eq!(row(&engine, 12, 6..=14), ".aaa.bbb.");
}

#[test]
fn test_only_tiles_that_cities_claim_close_a_gap() {
    // Two tiles lie between the borders: neither has a claimed tile on both sides
    let cities = [city("Ur", 0, (8, 12), 0), city("Uruk", 0, (13, 12), 0)];
    let engine = game_with_cities(&cities.join(","));
    assert_eq!(row(&engine, 12, 6..=15), ".aaa..aaa.");
}

// ── Cities that change hands ────────────────────────────────────────────────

#[test]
fn test_a_captured_city_takes_its_land_to_the_new_owner_and_loses_its_culture() {
    let susa = city("Susa", 1, (12, 12), 150);
    let units = r#"{"type": "warrior", "owner": 0, "at": [11, 12]},
        {"type": "worker", "owner": 1, "at": [12, 12]}"#;
    let mut engine = game_with(&susa, units);
    assert_eq!(
        (land_of(&engine, 0).len(), land_of(&engine, 1).len()),
        (0, 37)
    );

    let warrior = {
        let world = engine.world.borrow();
        let mut units = world.units.iter_alive();
        let warrior = units.find(|&(_, idx)| world.units.owner[idx] == PlayerId(0));
        warrior.unwrap().0
    };
    let attack = Command::Attack {
        unit_id: warrior,
        target: TileCoord { x: 12, y: 12 },
    };
    let result = engine.submit_command(PlayerId(0), attack);
    assert!(result.is_ok(), "{:?}", result.errors);

    // The city begins again, with the tiles that touch it
    assert_eq!(
        (land_of(&engine, 0).len(), land_of(&engine, 1).len()),
        (9, 0)
    );
    let world = engine.world.borrow();
    let idx = world.cities.iter_alive().next().unwrap().1;
    assert_eq!(world.cities.culture[idx], 0);
}

#[test]
fn test_a_city_is_told_the_culture_at_which_its_border_next_grows() {
    let goal_at = |culture: i32| {
        let engine = game_with_cities(&city("Ur", 0, (12, 12), culture));
        let city_id = first_city(&engine);
        // Its owner is told, and nobody else
        assert_eq!(engine.query_city_border_goal(PlayerId(1), city_id), None);
        engine.query_city_border_goal(PlayerId(0), city_id)
    };
    assert_eq!(goal_at(0), Some(10));
    assert_eq!(goal_at(10), Some(100));
    assert_eq!(goal_at(999), Some(1000));
    assert_eq!(goal_at(10_000), Some(20_000));
    // Past the last threshold there is nothing to wait for
    assert_eq!(goal_at(20_000), None);
}

#[test]
fn test_a_mod_can_say_when_a_border_next_grows() {
    let engine = game_with_cities(&city("Ur", 0, (12, 12), 0));
    lua::<()>(
        &engine,
        r#"register_hook("on_calculate_border_growth", function(ctx)
            ctx.goal = 7
            return ctx
        end, 900)"#,
    );
    let city_id = first_city(&engine);
    assert_eq!(engine.query_city_border_goal(PlayerId(0), city_id), Some(7));
}

// ── What the borders mean to a city's citizens ──────────────────────────────

/// The tiles that the citizens of the first city work, without its center.
fn citizen_tiles(engine: &Engine) -> Vec<(u32, u32)> {
    let world = engine.world.borrow();
    let worked = world.cities.worked_tiles[0].iter().skip(1);
    worked.map(|tile| (tile.x, tile.y)).collect()
}

fn first_city(engine: &Engine) -> crate::id::CityId {
    engine.world.borrow().cities.iter_alive().next().unwrap().0
}

#[test]
fn test_a_new_city_works_a_tile_that_touches_it() {
    let mut engine = game_with("", r#"{"type": "settler", "owner": 0, "at": [12, 12]}"#);
    let settler = engine.world.borrow().units.iter_alive().next().unwrap().0;
    let found = Command::PerformAction {
        unit_id: settler,
        action_id: "build_city".to_string(),
    };
    let result = engine.submit_command(PlayerId(0), found);
    assert!(result.is_ok(), "{:?}", result.errors);

    let worked = citizen_tiles(&engine);
    assert_eq!(worked.len(), 1);
    let (x, y) = worked[0];
    assert!(x.abs_diff(12) <= 1 && y.abs_diff(12) <= 1, "{worked:?}");
    assert_eq!(owner_at(&engine, x, y), Some(0));
}

#[test]
fn test_a_city_works_no_tile_of_its_radius_that_is_nobodys() {
    // The scenario has citizens two tiles from a city whose border is one away
    let ur = r#"{"name": "Ur", "owner": 0, "at": [12, 12], "population": 2, "worked_tiles": [[14, 12], [12, 10]]}"#;
    let mut engine = game_with_cities(ur);
    assert_eq!(owner_at(&engine, 14, 12), None);
    let worked = citizen_tiles(&engine);
    assert_eq!(worked.len(), 2);
    for &(x, y) in &worked {
        assert_eq!(owner_at(&engine, x, y), Some(0), "{worked:?}");
    }

    // And the owner cannot send one there
    let city_id = first_city(&engine);
    let (x, y) = worked[0];
    let tile = TileCoord { x, y };
    let leave = Command::LeaveTile { city_id, tile };
    assert!(engine.submit_command(PlayerId(0), leave).is_ok());
    let tile = TileCoord { x: 14, y: 12 };
    let work = Command::WorkTile { city_id, tile };
    let result = engine.submit_command(PlayerId(0), work);
    assert!(!result.is_ok());
    let reason = format!("{:?}", result.errors);
    assert!(reason.contains("outside your borders"), "{reason}");
}

#[test]
fn test_a_city_works_the_tiles_of_its_radius_that_its_border_has_reached() {
    let ur = r#"{"name": "Ur", "owner": 0, "at": [12, 12], "culture": 10, "population": 2, "worked_tiles": [[14, 12], [12, 10]]}"#;
    let engine = game_with_cities(ur);
    assert_eq!(owner_at(&engine, 14, 12), Some(0));
    assert_eq!(citizen_tiles(&engine), [(14, 12), (12, 10)]);
}

#[test]
fn test_citizens_with_no_land_to_work_take_the_land_a_growing_border_brings() {
    // Ten citizens and the eight tiles around the city
    let ur = r#"{"name": "Ur", "owner": 0, "at": [12, 12], "population": 10}"#;
    let engine = game_with_cities(ur);
    let idle = |engine: &Engine| engine.world.borrow().cities.idle_citizens[0];
    assert_eq!((citizen_tiles(&engine).len(), idle(&engine)), (8, 2));
    let before = citizen_tiles(&engine);

    lua::<()>(&engine, "City.set(City.all()[1], 'culture', 10)");
    engine.settle_changes();

    // The two that were idle have a tile, and the others the tile they had
    let after = citizen_tiles(&engine);
    assert_eq!((after.len(), idle(&engine)), (10, 0));
    assert!(before.iter().all(|tile| after.contains(tile)), "{after:?}");
}

#[test]
fn test_a_citizen_leaves_a_tile_that_has_become_another_players() {
    let ur =
        r#"{"name": "Ur", "owner": 0, "at": [8, 12], "culture": 10, "worked_tiles": [[10, 12]]}"#;
    let mut engine = game_with(ur, r#"{"type": "settler", "owner": 1, "at": [11, 12]}"#);
    let works = |engine: &Engine| {
        let world = engine.world.borrow();
        world.cities.worked_tiles[0].contains(&TileCoord { x: 10, y: 12 })
    };
    assert!(works(&engine));

    let result = engine.submit_command(PlayerId(0), Command::EndTurn);
    assert!(result.is_ok(), "{:?}", result.errors);
    let settler = engine.world.borrow().units.iter_alive().next().unwrap().0;
    let found = Command::PerformAction {
        unit_id: settler,
        action_id: "build_city".to_string(),
    };
    let result = engine.submit_command(PlayerId(1), found);
    assert!(result.is_ok(), "{:?}", result.errors);

    assert_eq!(owner_at(&engine, 10, 12), Some(1));
    assert!(!works(&engine));
}

// ── Borders on the water ────────────────────────────────────────────────────

/// Turns the map from the column `x` eastward into water of one depth, and has
/// the borders drawn again.
fn flood_east_of(engine: &Engine, x: u32, terrain: &str) {
    let flood = format!(
        r#"for y = 0, 23 do
            for x = {x}, 23 do
                Tile.set(x, y, "terrain", "{terrain}")
            end
        end"#
    );
    lua::<()>(engine, &flood);
    engine.settle_changes();
}

#[test]
fn test_a_border_reaches_two_rings_into_the_ocean_and_no_further() {
    let engine = game_with_cities(&city("Ur", 0, (12, 12), 1000));
    assert_eq!(row(&engine, 12, 7..=17), ".aaaaaaaaa.");
    // The ocean begins in the city's second ring
    flood_east_of(&engine, 14, "ocean");
    assert_eq!(row(&engine, 12, 7..=17), ".aaaaaaa...");
    // Two rows up the second ring ends a column sooner
    assert_eq!(row(&engine, 10, 7..=17), "..aaaaa....");
    assert_eq!(land_of(&engine, 0).len(), 47);
}

#[test]
fn test_a_border_crosses_coast_and_sea_as_it_does_land() {
    for shallow in ["coast", "sea"] {
        let engine = game_with_cities(&city("Ur", 0, (12, 12), 1000));
        flood_east_of(&engine, 14, shallow);
        assert_eq!(row(&engine, 12, 7..=17), ".aaaaaaaaa.", "{shallow}");
        assert_eq!(land_of(&engine, 0).len(), 61, "{shallow}");
    }
}

#[test]
fn test_ocean_in_the_first_rings_of_a_city_is_claimed_whatever_its_culture() {
    let engine = game_with_cities(&city("Ur", 0, (12, 12), 0));
    flood_east_of(&engine, 13, "ocean");
    assert_eq!(row(&engine, 12, 9..=15), "..aaa..");
}

#[test]
fn test_a_mod_says_how_far_a_border_reaches_into_a_terrain() {
    let engine = game_with_cities(&city("Ur", 0, (12, 12), 1000));
    lua::<()>(&engine, "BORDER_TERRAIN_REACH = { sea = 3 }");
    flood_east_of(&engine, 14, "sea");
    assert_eq!(row(&engine, 12, 7..=17), ".aaaaaaaa..");
    flood_east_of(&engine, 14, "ocean");
    assert_eq!(row(&engine, 12, 7..=17), ".aaaaaaaaa.");
}

// ── What a player sees of and from their land ───────────────────────────────

/// What the first player sees along a row from `x` on: `#` for a tile in view,
/// `+` for one seen before, a dot for one never seen.
fn sight_row(engine: &Engine, y: u32, x: std::ops::RangeInclusive<u32>) -> String {
    let world = engine.world.borrow();
    x.map(|x| match world.tiles.get_visibility(PlayerId(0), x, y) {
        Visibility::Visible => '#',
        Visibility::Revealed => '+',
        Visibility::Unseen => '.',
    })
    .collect()
}

#[test]
fn test_a_player_sees_their_land_and_one_tile_past_its_border() {
    let engine = game_with_cities(&city("Ur", 0, (12, 12), 0));
    // The three tiles across the city, and one more on each side
    assert_eq!(row(&engine, 12, 8..=16), "...aaa...");
    assert_eq!(sight_row(&engine, 12, 8..=16), "..#####..");
    assert_eq!(sight_row(&engine, 10, 8..=16), "..#####..");
    assert_eq!(sight_row(&engine, 9, 8..=16), ".........");
    // The other player has no land and sees none of it
    let world = engine.world.borrow();
    let theirs = world.tiles.player_visibility(PlayerId(1));
    assert!(theirs.iter().all(|vis| *vis == Visibility::Unseen));
}

#[test]
fn test_a_city_with_more_culture_sees_further() {
    let engine = game_with_cities(&city("Ur", 0, (12, 12), 100));
    assert_eq!(row(&engine, 12, 7..=17), "..aaaaaaa..");
    assert_eq!(sight_row(&engine, 12, 6..=18), "..#########..");
    // The third ring has one tile in the row three above, and the sight of it
    // is the three tiles of the row beyond
    assert_eq!(row(&engine, 9, 9..=15), "..aaa..");
    assert_eq!(sight_row(&engine, 8, 9..=15), ".#####.");
    assert_eq!(sight_row(&engine, 7, 9..=15), ".......");
}

#[test]
fn test_a_border_that_grows_lifts_the_fog_past_it() {
    let ur = r#"{"name": "Ur", "owner": 0, "at": [12, 12], "culture": 9,
        "buildings": ["palace"], "producing": "wealth"}"#;
    let mut engine = game_with_cities(ur);
    assert_eq!(sight_row(&engine, 12, 8..=16), "..#####..");
    pass_round(&mut engine);
    assert_eq!(sight_row(&engine, 12, 8..=16), ".#######.");
}

#[test]
fn test_land_that_is_lost_falls_into_the_fog() {
    let engine = game_with_cities(&city("Ur", 0, (12, 12), 100));
    assert_eq!(sight_row(&engine, 12, 6..=18), "..#########..");
    lua::<()>(&engine, r#"City.set(City.all()[1], "culture", 0)"#);
    engine.settle_changes();
    assert_eq!(sight_row(&engine, 12, 6..=18), "..++#####++..");
}

#[test]
fn test_a_mod_says_how_far_past_the_border_land_shows() {
    let engine = game_with_cities(&city("Ur", 0, (12, 12), 0));
    let rule = |range: i32| {
        format!(
            r#"register_hook("on_calculate_territory_sight", function(ctx)
                ctx.range = {range}
                return ctx
            end, 900)"#
        )
    };
    lua::<()>(&engine, &rule(3));
    engine.update_visibility(PlayerId(0));
    assert_eq!(sight_row(&engine, 12, 6..=18), "..#########..");

    // The land alone, and then not even that
    let engine = game_with_cities(&city("Ur", 0, (12, 12), 0));
    lua::<()>(&engine, &rule(0));
    engine.update_visibility(PlayerId(0));
    assert_eq!(sight_row(&engine, 12, 8..=16), "..+###+..");
    lua::<()>(&engine, &rule(-1));
    engine.update_visibility(PlayerId(0));
    assert_eq!(sight_row(&engine, 12, 8..=16), "..+++++..");
}

// ── Saved games, and rules of one's own ─────────────────────────────────────

#[test]
fn test_a_saved_game_has_the_borders_the_rules_drew() {
    let cities = [city("Ur", 0, (8, 12), 120), city("Susa", 1, (12, 12), 40)];
    let engine = game_with_cities(&cities.join(","));
    let saved = engine.save_game().unwrap();
    let loaded = Engine::load_game(&SavedGame::from_json(&saved.to_json()).unwrap()).unwrap();
    assert_eq!(land_of(&loaded, 0), land_of(&engine, 0));
    assert_eq!(land_of(&loaded, 1), land_of(&engine, 1));
    assert!(!land_of(&loaded, 1).is_empty());
}

#[test]
fn test_a_scenario_that_says_whose_the_land_is_keeps_it_until_borders_move() {
    let scenario = r#"{
        "map": {
            "width": 24,
            "height": 24,
            "tiles": [{"at": [20, 20], "owner": 1}, {"at": [13, 12], "owner": 1}]
        },
        "players": [{"gold": 500}, {"gold": 500}],
        "cities": [{"name": "Ur", "owner": 0, "at": [12, 12], "culture": 9, "buildings": ["palace"]}]
    }"#;
    let mut engine = Engine::load_json(scenario).unwrap();
    assert_eq!(land_of(&engine, 1), [(13, 12), (20, 20)]);
    assert_eq!(land_of(&engine, 0), []);

    // The city's border grows, and the rules draw every border again
    pass_round(&mut engine);
    assert_eq!(land_of(&engine, 1), []);
    assert_eq!(land_of(&engine, 0).len(), 21);
}

#[test]
fn test_a_mod_can_claim_land_of_its_own() {
    let engine = game_with_cities(&city("Ur", 0, (12, 12), 0));
    let _: () = lua(
        &engine,
        r#"register_hook("on_claim_territory", function(ctx)
            for _, tile in ipairs(Tile.around(20, 20, 0)) do
                ctx.owners[tile.index] = 1
            end
            ctx.owners[Tile.step(Tile.around(12, 12, 0)[1].index, 1, 0)] = nil
            return ctx
        end, 90)
        City.set(City.at(12, 12), "culture", 1)"#,
    );
    engine.settle_changes();
    assert_eq!(land_of(&engine, 1), [(20, 20)]);
    assert_eq!(owner_at(&engine, 13, 12), None);
    assert_eq!(land_of(&engine, 0).len(), 8);
}

#[test]
fn test_rules_that_name_no_player_leave_a_tile_to_nobody() {
    let engine = game_with_cities(&city("Ur", 0, (12, 12), 0));
    let _: () = lua(
        &engine,
        r#"register_hook("on_claim_territory", function(ctx)
            for index in pairs(ctx.owners) do
                ctx.owners[index] = 7
            end
            return ctx
        end, 90)
        City.set(City.at(12, 12), "culture", 1)"#,
    );
    engine.settle_changes();
    assert_eq!(land_of(&engine, 0), []);
}
