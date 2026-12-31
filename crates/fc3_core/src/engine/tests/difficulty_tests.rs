use super::*;
use crate::city::ProductionItem;
use crate::save::LoadError;

const HUMAN: PlayerId = PlayerId(0);
const COMPUTER: PlayerId = PlayerId(1);

/// A game at a level, with a person playing the first of its two players.
fn game_at(level: &str) -> Engine {
    let mut config = test_config();
    config.difficulty = Some(level.to_string());
    config.human_players = vec![HUMAN.0];
    Engine::new_game(&config).unwrap()
}

/// A city for each of the two players, far enough apart to share no tile.
fn cities(engine: &mut Engine) -> (CityId, CityId) {
    let human = found_city(engine, HUMAN, TileCoord { x: 2, y: 2 }, "Rome");
    engine.submit_command(HUMAN, Command::EndTurn);
    let computer = found_city(engine, COMPUTER, TileCoord { x: 7, y: 7 }, "Athens");
    (human, computer)
}

fn cost_of(engine: &Engine, player: PlayerId, city: CityId, name: &str) -> i32 {
    let options = engine.production_options(player, city);
    let option = options.iter().find(|option| option.name == name);
    option.unwrap_or_else(|| panic!("{name} can be built")).cost
}

fn count_of(engine: &Engine, player: PlayerId, type_name: &str) -> usize {
    let world = engine.world.borrow();
    let wanted = world.unit_types.get_by_name(type_name).unwrap().id;
    let units = world.units.iter_alive();
    units
        .filter(|&(_, idx)| {
            world.units.owner[idx] == player && world.units.unit_type[idx] == wanted
        })
        .count()
}

#[test]
fn test_a_game_that_names_no_level_is_played_at_regent() {
    let engine = Engine::new_game(&test_config()).unwrap();
    assert_eq!(engine.world.borrow().difficulty.as_deref(), Some("regent"));
    assert_eq!(engine.difficulty_name().as_deref(), Some("Regent"));
}

#[test]
fn test_without_rules_a_game_has_no_level() {
    let engine = Engine::new_game(&_test_config_no_mods()).unwrap();
    assert_eq!(engine.world.borrow().difficulty, None);
    assert_eq!(engine.difficulty_name(), None);
}

#[test]
fn test_the_base_rules_have_eight_levels_from_the_easiest_up() {
    let engine = game_at("sid");
    assert_eq!(engine.difficulty_name().as_deref(), Some("Sid"));
    let world = engine.world.borrow();
    let levels = world.difficulty_registry.all();
    let ids: Vec<&str> = levels.iter().map(|level| level.id.as_str()).collect();
    let expected = [
        "chieftain",
        "warlord",
        "regent",
        "monarch",
        "emperor",
        "demigod",
        "deity",
        "sid",
    ];
    assert_eq!(ids, expected);
}

#[test]
fn test_a_level_or_a_player_that_does_not_exist_is_an_error() {
    let mut config = test_config();
    config.difficulty = Some("impossible".to_string());
    let error = Engine::new_game(&config)
        .err()
        .map(|error| error.to_string());
    assert!(error.is_some_and(|error| error.contains("unknown difficulty 'impossible'")));

    let mut config = test_config();
    config.human_players = vec![2];
    let error = Engine::new_game(&config)
        .err()
        .map(|error| error.to_string());
    assert!(error.is_some_and(|error| error.contains("there is no such player")));
}

#[test]
fn test_the_rules_know_who_is_played_by_a_person() {
    let engine = game_at("regent");
    let who: String = engine
        .scripts
        .lua
        .load(
            r#"return tostring(Player.get(0, "human")) .. " " .. tostring(Player.get(1, "human"))"#,
        )
        .eval()
        .unwrap();
    assert_eq!(who, "true false");
}

#[test]
fn test_every_level_has_constants_for_people_and_for_the_computer() {
    let engine = game_at("emperor");
    let constants: String = engine
        .scripts
        .lua
        .load(
            r#"
            local human, ai = Difficulty.forPlayer(0), Difficulty.forPlayer(1)
            return table.concat({
                human.cost_factor, human.content_citizens, human.free_units,
                human.start_units.defensive, human.optimal_cities_percent,
                ai.cost_factor, ai.content_citizens, ai.free_units, ai.free_units_per_city,
                ai.start_units.defensive, ai.start_units.settler, ai.start_units.worker,
                ai.optimal_cities_percent, ai.max_anarchy_turns,
                Difficulty.current().ai_trade_rate,
            }, " ")
            "#,
        )
        .eval()
        .unwrap();
    // A person pays the costs as they are and is given nothing; what a level
    // takes from people, the computer keeps as it is at Regent
    assert_eq!(constants, "10 1 0 0 80 8 2 8 2 4 0 1 90 3 150");
}

#[test]
fn test_things_cost_the_computer_what_the_level_makes_them() {
    for (level, warrior, granary) in [("chieftain", 20, 120), ("regent", 10, 60), ("deity", 6, 36)]
    {
        let mut engine = game_at(level);
        let (human_city, computer_city) = cities(&mut engine);
        for player in engine.world.borrow_mut().players.iter_mut() {
            player.researched_techs.push("pottery".to_string());
        }
        assert_eq!(
            cost_of(&engine, HUMAN, human_city, "warrior"),
            10,
            "{level}"
        );
        assert_eq!(
            cost_of(&engine, HUMAN, human_city, "Granary"),
            60,
            "{level}"
        );
        assert_eq!(
            cost_of(&engine, COMPUTER, computer_city, "warrior"),
            warrior,
            "{level}"
        );
        assert_eq!(
            cost_of(&engine, COMPUTER, computer_city, "Granary"),
            granary,
            "{level}"
        );
        assert_eq!(
            cost_of(&engine, COMPUTER, computer_city, "wealth"),
            0,
            "{level}"
        );
    }
}

#[test]
fn test_a_city_set_to_build_something_owes_the_cost_of_its_owner() {
    let mut engine = game_at("sid");
    let (_, computer_city) = cities(&mut engine);
    let warrior = engine
        .world
        .borrow()
        .unit_types
        .get_by_name("warrior")
        .unwrap()
        .id;
    let item = ProductionItem::Unit {
        unit_type_id: warrior,
    };
    let result = engine.submit_command(
        COMPUTER,
        Command::SetProduction {
            city_id: computer_city,
            item,
        },
    );
    assert!(result.is_ok(), "{:?}", result.errors);

    let world = engine.world.borrow();
    let idx = world.cities.get(computer_city).unwrap();
    assert_eq!(world.cities.production_cost[idx], 4);
}

#[test]
fn test_cities_of_the_computer_grow_on_what_the_level_asks() {
    for (level, threshold) in [("chieftain", 24), ("regent", 12), ("deity", 7), ("sid", 4)] {
        let mut engine = game_at(level);
        let (human_city, computer_city) = cities(&mut engine);
        let world = engine.world.borrow();
        let needs = |city| world.cities.growth_threshold[world.cities.get(city).unwrap()];
        assert_eq!(needs(human_city), 12, "{level}");
        assert_eq!(needs(computer_city), threshold, "{level}");
    }
}

#[test]
fn test_a_city_of_the_computer_grows_when_its_smaller_box_is_full() {
    let mut engine = game_at("sid");
    let (_, computer_city) = cities(&mut engine);
    {
        let mut world = engine.world.borrow_mut();
        let idx = world.cities.get(computer_city).unwrap();
        // One short of the four that a city of one needs at this level
        world.cities.food_stockpile[idx] = 3;
        assert!(
            world.cities.food_per_turn[idx] > 2,
            "the city has food to spare"
        );
    }
    engine.submit_command(COMPUTER, Command::EndTurn);
    engine.submit_command(HUMAN, Command::EndTurn);

    let world = engine.world.borrow();
    let idx = world.cities.get(computer_city).unwrap();
    assert_eq!(world.cities.population[idx], 2);
}

#[test]
fn test_the_computer_keeps_more_units_for_nothing_on_the_harder_levels() {
    for (level, free) in [("regent", 4), ("monarch", 4 + 4 + 1), ("sid", 4 + 24 + 8)] {
        let mut engine = game_at(level);
        cities(&mut engine);
        assert_eq!(engine.player_view(HUMAN).unit_support.free, 4, "{level}");
        assert_eq!(
            engine.player_view(COMPUTER).unit_support.free,
            free,
            "{level}"
        );
    }
}

#[test]
fn test_the_computer_begins_with_the_extra_units_of_the_level() {
    let game = |level: &str| {
        let mut config = test_config();
        config.world.width = 24;
        config.world.height = 16;
        config.units_per_player = vec!["settler".to_string(), "warrior".to_string()];
        config.difficulty = Some(level.to_string());
        config.human_players = vec![HUMAN.0];
        Engine::new_game(&config).unwrap()
    };
    let units = |engine: &Engine, player| {
        ["warrior", "settler", "worker"].map(|name| count_of(engine, player, name))
    };

    let regent = game("regent");
    assert_eq!(units(&regent, HUMAN), [1, 1, 0]);
    assert_eq!(units(&regent, COMPUTER), [1, 1, 0]);

    // Eight to defend with and four to attack, a settler and two workers
    let deity = game("deity");
    assert_eq!(units(&deity, HUMAN), [1, 1, 0]);
    assert_eq!(units(&deity, COMPUTER), [1 + 8 + 4, 1 + 1, 2]);

    // They stand where the player's own units do, and are counted and seen
    let world = deity.world.borrow();
    let mut places: Vec<TileCoord> = world
        .units
        .iter_alive()
        .filter(|&(_, idx)| world.units.owner[idx] == COMPUTER)
        .map(|(_, idx)| world.units.position[idx])
        .collect();
    places.dedup();
    assert_eq!(places.len(), 1);
    drop(world);
    let view = deity.player_view(COMPUTER);
    assert_eq!(view.unit_support.units, 17);
    let own = view
        .known_units
        .iter()
        .filter(|unit| unit.owner == COMPUTER);
    assert_eq!(own.count(), 17);
}

#[test]
fn test_a_game_without_starting_units_has_no_extra_ones_either() {
    let engine = game_at("deity");
    assert_eq!(engine.world.borrow().units.count(), 0);
}

#[test]
fn test_the_level_and_who_plays_are_saved() {
    let mut engine = game_at("emperor");
    cities(&mut engine);
    let saved = engine.save_game().unwrap();
    assert_eq!(saved.difficulty.as_deref(), Some("emperor"));
    assert_eq!(
        (saved.players[0].human, saved.players[1].human),
        (true, false)
    );

    let loaded = Engine::load_json(&saved.to_json()).unwrap();
    assert_eq!(loaded.save_game().unwrap(), saved);
    assert_eq!(loaded.difficulty_name().as_deref(), Some("Emperor"));
    // 4 of the government, 8 of the level, and 2 for the one city
    assert_eq!(loaded.player_view(COMPUTER).unit_support.free, 14);
    assert_eq!(loaded.player_view(HUMAN).unit_support.free, 4);
}

const SCENARIO: &str = r#"{
    "difficulty": "deity",
    "map": {"width": 12, "height": 8},
    "players": [{"human": true}, {}],
    "cities": [
        {"name": "Rome", "owner": 0, "at": [2, 2], "producing": {"unit": "warrior"}},
        {"name": "Athens", "owner": 1, "at": [8, 5], "producing": {"unit": "warrior"}},
        {"name": "Sparta", "owner": 1, "at": [8, 1], "producing": {"unit": "warrior"},
         "production_cost": 3}
    ]
}"#;

#[test]
fn test_a_scenario_is_priced_at_its_level() {
    let engine = Engine::load_json(SCENARIO).unwrap();
    let world = engine.world.borrow();
    assert!(world.players[0].human && !world.players[1].human);
    let by_name = |name: &str| {
        let mut cities = world.cities.iter_alive();
        cities
            .find(|&(_, idx)| world.cities.name[idx] == name)
            .unwrap()
            .1
    };
    let (rome, athens, sparta) = (by_name("Rome"), by_name("Athens"), by_name("Sparta"));
    // The price the rules give where the scenario gives none
    assert_eq!(world.cities.production_cost[rome], 10);
    assert_eq!(world.cities.production_cost[athens], 6);
    assert_eq!(world.cities.production_cost[sparta], 3);
    assert_eq!(world.cities.growth_threshold[rome], 12);
    assert_eq!(world.cities.growth_threshold[athens], 7);
}

#[test]
fn test_a_scenario_that_names_no_level_is_played_at_regent() {
    let scenario = SCENARIO.replace(r#""difficulty": "deity","#, "");
    let engine = Engine::load_json(&scenario).unwrap();
    assert_eq!(engine.difficulty_name().as_deref(), Some("Regent"));

    let scenario = SCENARIO.replace("deity", "nightmare");
    let error = Engine::load_json(&scenario).err();
    let expected = LoadError::Unknown {
        kind: "difficulty",
        name: "nightmare".to_string(),
    };
    assert_eq!(error, Some(expected));
}

/// A constant of the level the game is at, as the rules read it for a player.
fn constant(engine: &Engine, player: PlayerId, key: &str) -> i64 {
    let read = format!("return difficulty_constants({}).{key}", player.0);
    engine.scripts.lua.load(read).eval().unwrap()
}

#[test]
fn test_a_level_that_a_mod_adds_names_only_what_it_changes() {
    let engine = game_at("regent");
    let lua = &engine.scripts.lua;
    lua.load(
        r#"define_difficulty_level({
            id = "tough", name = "Tough",
            ai = { free_units = 7, start_units = { worker = 3 } },
        })
        Difficulty.set("tough")"#,
    )
    .exec()
    .unwrap();

    assert_eq!(engine.difficulty_name().as_deref(), Some("Tough"));
    assert_eq!(constant(&engine, COMPUTER, "free_units"), 7);
    assert_eq!(constant(&engine, COMPUTER, "start_units.worker"), 3);
    // What it does not mention is standard, for the computer and for people
    assert_eq!(constant(&engine, COMPUTER, "cost_factor"), 10);
    assert_eq!(constant(&engine, COMPUTER, "start_units.settler"), 0);
    assert_eq!(constant(&engine, HUMAN, "free_units"), 0);
    assert_eq!(constant(&engine, HUMAN, "content_citizens"), 2);
}

#[test]
fn test_a_mod_can_define_a_level_of_the_base_rules_again() {
    let engine = game_at("deity");
    assert_eq!(constant(&engine, COMPUTER, "cost_factor"), 6);
    let lua = &engine.scripts.lua;
    lua.load(
        r#"define_difficulty_level({ id = "deity", name = "Deity", ai = { cost_factor = 5 } })"#,
    )
    .exec()
    .unwrap();

    assert_eq!(constant(&engine, COMPUTER, "cost_factor"), 5);
    // The level is what was defined last, not that laid over what it was
    assert_eq!(constant(&engine, COMPUTER, "free_units"), 0);
    // It keeps its place among the levels
    let world = engine.world.borrow();
    let ids: Vec<&str> = world
        .difficulty_registry
        .all()
        .iter()
        .map(|level| level.id.as_str())
        .collect();
    assert_eq!(ids.len(), 8);
    assert_eq!(ids[6], "deity");
}
