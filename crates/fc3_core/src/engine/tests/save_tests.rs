use super::*;
use crate::ai::{Agent, SimpleAgent};
use crate::city::ProductionItem;
use crate::save::{At, LoadError, SavedGame, SavedProduction};
use crate::tile::{Edge, Terrain, Vegetation, Visibility};
use crate::world::World;
use rand::SeedableRng;
use rand_chacha::ChaCha8Rng;

/// A game on a generated map, with enough in it to found cities and fight.
fn game_config() -> GameConfig {
    GameConfig {
        world: WorldConfig {
            width: 24,
            height: 16,
            wrap_x: true,
            wrap_y: false,
            num_players: 3,
            seed: 11,
        },
        mod_paths: vec!["base".to_string()],
        units_per_player: vec![
            "settler".to_string(),
            "warrior".to_string(),
            "worker".to_string(),
        ],
        max_turns: None,
        difficulty: None,
        human_players: Vec::new(),
    }
}

fn agents(seed: u64) -> Vec<SimpleAgent> {
    (0..3)
        .map(|player| SimpleAgent::new(ChaCha8Rng::seed_from_u64(seed + player)))
        .collect()
}

/// Lets the agents play until the given turn begins. Returns every command with
/// what came of it.
fn play(engine: &mut Engine, agents: &mut [SimpleAgent], until_turn: u32) -> Vec<String> {
    let mut log = Vec::new();
    for _ in 0..200_000 {
        if engine.is_game_over().is_some() || engine.current_turn() >= until_turn {
            break;
        }
        let player = engine.current_player();
        if !engine.is_player_alive(player) {
            engine.submit_command(player, Command::EndTurn);
            continue;
        }
        let view = engine.player_view(player);
        let available = engine.available_commands(player);
        let command = agents[player.0 as usize].decide(&view, &available, &|city| {
            engine.production_options(player, city)
        });
        let result = engine.submit_command(player, command.clone());
        log.push(format!(
            "{command:?} -> {:?} {:?}",
            result.events, result.errors
        ));
    }
    log
}

/// A game that agents have played for a while.
fn played_game(turns: u32) -> Engine {
    let mut engine = Engine::new_game(&game_config()).unwrap();
    play(&mut engine, &mut agents(3), turns);
    engine
}

fn assert_same_save(left: &SavedGame, right: &SavedGame) {
    // Part by part, so that a difference shows where it is
    assert_eq!(left.units, right.units);
    assert_eq!(left.cities, right.cities);
    assert_eq!(left.players, right.players);
    assert_eq!(left.map, right.map);
    assert_eq!(left, right);
}

const SCENARIO: &str = r#"{
    "map": {
        "width": 8,
        "height": 6,
        "terrain": [
            "gggggggg",
            "ggghgggg",
            "ggggggmg",
            "ggpggggg",
            "gggggggg",
            "cccccccc"
        ]
    },
    "players": [{"civilization": "rome", "gold": 30}, {"civilization": "greece"}],
    "units": [
        {"type": "warrior", "owner": 0, "at": [2, 2]},
        {"type": "spearman", "owner": 1, "at": [5, 2], "hp": 1, "fortified": true}
    ],
    "cities": [{"name": "Athens", "owner": 1, "at": [5, 2], "population": 3}]
}"#;

#[test]
fn test_a_saved_game_loads_into_the_game_it_was() {
    let engine = played_game(40);
    let saved = engine.save_game().unwrap();
    assert!(saved.cities.len() >= 3, "the agents have founded cities");
    assert!(saved.units.len() >= 6);

    let loaded = Engine::load_json(&saved.to_json()).unwrap();
    assert_same_save(&loaded.save_game().unwrap(), &saved);
    assert_eq!(loaded.current_turn(), engine.current_turn());
    assert_eq!(loaded.current_player(), engine.current_player());
}

#[test]
fn test_a_game_on_a_map_that_wraps_both_ways_loads_whatever_its_size() {
    // A size that suits no display of a torus, which a generated map may have
    let mut config = game_config();
    config.world = WorldConfig {
        width: 20,
        height: 14,
        wrap_y: true,
        ..config.world
    };
    let mut engine = Engine::new_game(&config).unwrap();
    play(&mut engine, &mut agents(3), 15);

    let saved = engine.save_game().unwrap();
    let loaded = Engine::load_json(&saved.to_json()).unwrap();
    assert_same_save(&loaded.save_game().unwrap(), &saved);
}

/// All that a world holds of a game, written out: what is saved and what is
/// worked out alike.
fn state_of(engine: &Engine) -> String {
    let world = engine.world.borrow();
    // Every field is named, so that a new one is looked at here as well
    let World {
        tiles,
        units,
        cities,
        players,
        turn,
        year,
        date,
        current_player,
        rng_seed,
        difficulty,
        pending_events,
        pending_city_ids,
        unit_support_stale,
        borders_stale,
        sight_stale,
        changed_tiles,
        changed_cities,
        unit_types,
        // Where it has got to stands in for it
        rng: _,
        // What the mods define: both games have loaded the same mods
        action_registry: _,
        tech_registry: _,
        building_registry: _,
        civilization_registry: _,
        government_registry: _,
        difficulty_registry: _,
        experience_levels: _,
    } = &*world;
    // A slot that is free holds whatever its last unit or city left in it, and
    // in a loaded game nothing. Which slots are free is what matters, so they
    // are noted, and then filled with the same thing in every world.
    let (mut units, mut cities) = (units.clone(), cities.clone());
    let free = (units.free_slots(), cities.free_slots());
    let nowhere = TileCoord { x: 0, y: 0 };
    let filler = unit_types
        .get(UnitTypeId(0))
        .expect("the mods define units");
    for &slot in &free.0 {
        assert!(units.spawn_at(slot, filler.id, PlayerId(0), nowhere, filler));
    }
    for &slot in &free.1 {
        assert!(cities.spawn_at(slot, String::new(), PlayerId(0), nowhere));
    }
    // The count of changes to the units starts over in a loaded game
    units.revision = 0;
    format!(
        "{:#?}",
        (
            free,
            (tiles, units, cities, players),
            (
                turn,
                year,
                date,
                current_player,
                rng_seed,
                world.rng_position()
            ),
            difficulty,
            (
                pending_events,
                pending_city_ids,
                changed_tiles,
                changed_cities
            ),
            (unit_support_stale, borders_stale, sight_stale),
        )
    )
}

#[test]
fn test_the_world_of_a_loaded_game_is_the_world_that_was_saved() {
    // All of it, so that a field which loading leaves behind shows here without
    // this test knowing of it
    // Played until units have come and gone and left slots free, which a game
    // has at some turns and not at others
    let mut engine = Engine::new_game(&game_config()).unwrap();
    let mut players = agents(3);
    let mut saved = engine.save_game().unwrap();
    for turn in 60..160 {
        play(&mut engine, &mut players, turn);
        saved = engine.save_game().unwrap();
        if !saved.free_unit_slots.is_empty() {
            break;
        }
    }
    assert!(
        !saved.free_unit_slots.is_empty(),
        "units have come and gone"
    );
    let loaded = Engine::load_game(&saved).unwrap();

    let (before, after) = (state_of(&engine), state_of(&loaded));
    let differs = before.lines().zip(after.lines()).position(|(a, b)| a != b);
    if let Some(line) = differs {
        let part = |text: &str| -> String {
            let lines = text.lines().skip(line.saturating_sub(12)).take(16);
            lines.collect::<Vec<_>>().join("\n")
        };
        panic!(
            "the worlds differ.\nsaved:\n{}\nloaded:\n{}",
            part(&before),
            part(&after)
        );
    }
    assert_eq!(before.len(), after.len());
}

#[test]
fn test_a_loaded_game_shows_its_players_what_the_saved_one_did() {
    let engine = played_game(30);
    let loaded = Engine::load_game(&engine.save_game().unwrap()).unwrap();
    for player in [PlayerId(0), PlayerId(1), PlayerId(2)] {
        let before = serde_json::to_string(&engine.player_view(player)).unwrap();
        let after = serde_json::to_string(&loaded.player_view(player)).unwrap();
        assert_eq!(before, after, "the view of player {}", player.0);
    }
}

#[test]
fn test_a_loaded_game_plays_on_as_the_game_it_was_saved_from() {
    let mut engine = played_game(25);
    let mut loaded = Engine::load_game(&engine.save_game().unwrap()).unwrap();

    // The same agents play both games on from here
    let played = play(&mut engine, &mut agents(77), 45);
    let replayed = play(&mut loaded, &mut agents(77), 45);
    assert!(played.len() > 100);
    for (step, (one, other)) in played.iter().zip(&replayed).enumerate() {
        assert_eq!(one, other, "command {step} after loading");
    }
    assert_eq!(played.len(), replayed.len());
    assert_same_save(&loaded.save_game().unwrap(), &engine.save_game().unwrap());
}

#[test]
fn test_a_saved_game_can_be_saved_in_the_middle_of_a_turn() {
    let mut engine = played_game(12);
    // A few commands into the turn of the first player
    let mut movers = agents(5);
    for _ in 0..3 {
        let player = engine.current_player();
        let view = engine.player_view(player);
        let available = engine.available_commands(player);
        let command = movers[player.0 as usize].decide(&view, &available, &|city| {
            engine.production_options(player, city)
        });
        engine.submit_command(player, command);
    }

    let saved = engine.save_game().unwrap();
    let mut loaded = Engine::load_game(&saved).unwrap();
    assert_same_save(&loaded.save_game().unwrap(), &saved);

    let played = play(&mut engine, &mut agents(8), 20);
    let replayed = play(&mut loaded, &mut agents(8), 20);
    assert_eq!(played, replayed);
}

#[test]
fn test_the_rng_of_a_loaded_game_goes_on_where_it_was() {
    let engine = played_game(10);
    let loaded = Engine::load_game(&engine.save_game().unwrap()).unwrap();
    let draw = |engine: &Engine| -> Vec<i64> {
        let lua = &engine.scripts.lua;
        (0..5)
            .map(|_| lua.load("return Engine.random(1, 1000000)").eval().unwrap())
            .collect()
    };
    assert_eq!(draw(&loaded), draw(&engine));
}

#[test]
fn test_a_loaded_game_hands_out_the_handles_the_saved_one_would() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    let units: Vec<GenId> = (0..4)
        .map(|x| spawn_warrior(&engine, PlayerId(0), TileCoord { x, y: 1 }))
        .collect();
    found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "Rome");
    // Two units go, and leave their slots to the next ones in this order
    for gone in [units[2], units[0]] {
        engine.world.borrow_mut().units.destroy(gone);
    }

    let saved = engine.save_game().unwrap();
    assert_eq!(saved.free_unit_slots.len(), 3, "two warriors and a settler");
    let loaded = Engine::load_game(&saved).unwrap();
    for x in 0..5 {
        let at = TileCoord { x, y: 3 };
        let original = spawn_warrior(&engine, PlayerId(0), at);
        let restored = spawn_warrior(&loaded, PlayerId(0), at);
        assert_eq!(restored, original);
    }
    // Handles of units that are gone stay dead
    assert!(!loaded.world.borrow().units.is_alive(units[0]));
    assert!(loaded.world.borrow().units.is_alive(units[1]));
}

#[test]
fn test_a_scenario_written_by_hand_loads_with_the_rest_worked_out() {
    let engine = Engine::load_json(SCENARIO).unwrap();
    let world = engine.world.borrow();

    // The map
    let tile = |x, y| world.tiles.idx(x, y);
    assert_eq!(world.tiles.terrain[tile(3, 1)], Terrain::Hill);
    assert_eq!(world.tiles.terrain[tile(6, 2)], Terrain::Mountain);
    assert_eq!(world.tiles.terrain[tile(0, 5)], Terrain::Coast);
    assert_eq!(world.tiles.vegetation[tile(3, 1)], Vegetation::None);

    // The players
    assert_eq!(world.players[0].name, "Caesar");
    assert_eq!(world.players[0].gold, 30);
    assert_eq!(world.players[1].civilization.as_deref(), Some("greece"));
    assert!(world.players[1].alive);
    assert_eq!((world.turn, world.current_player), (1, PlayerId(0)));

    // The units: handles in the order they are written, the stats of their
    // types where the scenario gives none
    let units: Vec<(GenId, usize)> = world.units.iter_alive().collect();
    assert_eq!(units.len(), 2);
    let (warrior, spearman) = (units[0].1, units[1].1);
    assert_eq!(
        units[0].0,
        GenId {
            index: 0,
            generation: 0
        }
    );
    assert_eq!(world.units.position[warrior], TileCoord { x: 2, y: 2 });
    assert_eq!(
        (world.units.hp[warrior], world.units.max_hp[warrior]),
        (3, 3)
    );
    assert_eq!(world.units.movement[warrior], 3);
    assert!(!world.units.fortified[warrior]);
    assert_eq!(
        (world.units.hp[spearman], world.units.max_hp[spearman]),
        (1, 3)
    );
    assert!(world.units.fortified[spearman]);
    assert_eq!(world.units.owner[spearman], PlayerId(1));

    // The city: its citizens at work, its yields and its land worked out
    let (_, athens) = world.cities.iter_alive().next().unwrap();
    assert_eq!(world.cities.name[athens], "Athens");
    assert_eq!(world.cities.population[athens], 3);
    assert_eq!(world.cities.worked_tiles[athens].len(), 4);
    assert_eq!(world.cities.idle_citizens[athens], 0);
    assert!(world.cities.food_per_turn[athens] > 0);
    assert!(world.cities.growth_threshold[athens] > 0);
    assert_eq!(world.tiles.owner[tile(5, 2)], Some(PlayerId(1)));
    assert_eq!(world.tiles.owner[tile(4, 1)], Some(PlayerId(1)));
    assert_eq!(world.tiles.owner[tile(0, 0)], None);

    // What the players see
    let sees = |player, x, y| world.tiles.get_visibility(PlayerId(player), x, y);
    assert_eq!(sees(0, 2, 2), Visibility::Visible);
    assert_eq!(sees(0, 3, 3), Visibility::Visible);
    assert_eq!(sees(0, 7, 5), Visibility::Unseen);
    assert_eq!(sees(1, 5, 2), Visibility::Visible);
    assert_eq!(sees(1, 0, 0), Visibility::Unseen);
}

#[test]
fn test_a_loaded_scenario_takes_commands() {
    let mut engine = Engine::load_json(SCENARIO).unwrap();
    let warrior = engine.world.borrow().units.iter_alive().next().unwrap().0;
    let result = engine.submit_command(
        PlayerId(0),
        Command::MoveUnit {
            unit_id: warrior,
            destination: TileCoord { x: 3, y: 2 },
        },
    );
    assert!(result.is_ok(), "{:?}", result.errors);
    let result = engine.submit_command(PlayerId(0), Command::EndTurn);
    assert!(result.is_ok(), "{:?}", result.errors);
    assert_eq!(engine.current_player(), PlayerId(1));
}

#[test]
fn test_a_scenario_says_as_much_as_it_likes() {
    let engine = Engine::load_json(
        r#"{
            "turn": 12,
            "current_player": 1,
            "max_turns": 50,
            "map": {
                "width": 6,
                "height": 6,
                "wrap_x": true,
                "vegetation": ["......", "..f...", "......", "......", "....j.", "......"],
                "tiles": [
                    {"at": [1, 1], "road": 1, "improvement": 2},
                    {"at": [2, 3], "rivers": ["north_east", "south_east"]}
                ]
            },
            "players": [
                {"name": "Livia", "government": "despotism", "techs": ["pottery"],
                 "researching": "bronze_working", "science": 4},
                {"alive": false}
            ],
            "units": [
                {"type": "worker", "owner": 0, "at": [1, 1], "movement": 0,
                 "action": {"id": "build_road", "turns_left": 2}, "facing": "N"},
                {"type": "warrior", "owner": 0, "at": [4, 4], "destination": [0, 0],
                 "id": {"index": 5, "generation": 2}, "skipped": true}
            ],
            "cities": [
                {"name": "Rome", "owner": 0, "at": [3, 3], "population": 4, "food": 5,
                 "shields": 7, "producing": {"building": "granary"},
                 "buildings": ["palace"], "worked_tiles": [[2, 3], [4, 3]]}
            ]
        }"#,
    )
    .unwrap();
    assert_eq!(engine.current_turn(), 12);
    assert_eq!(engine.current_player(), PlayerId(1));

    let world = engine.world.borrow();
    let tile = |x, y| world.tiles.idx(x, y);
    assert!(world.tiles.wrap_x && !world.tiles.wrap_y);
    assert_eq!(world.tiles.vegetation[tile(2, 1)], Vegetation::Forest);
    assert_eq!(world.tiles.vegetation[tile(4, 4)], Vegetation::Jungle);
    assert_eq!(world.tiles.road_level[tile(1, 1)], 1);
    assert!(world.tiles.improvement[tile(1, 1)].is_some());
    // The river is on both sides of each edge
    assert!(world.tiles.has_river(2, 3, Edge::NorthEast));
    assert!(world.tiles.has_river(2, 2, Edge::SouthWest));
    assert!(world.tiles.has_river(3, 3, Edge::NorthWest));

    let livia = &world.players[0];
    assert_eq!(livia.name, "Livia");
    assert_eq!(livia.government.as_deref(), Some("despotism"));
    assert_eq!(livia.researched_techs, ["pottery"]);
    assert_eq!(livia.researching.as_deref(), Some("bronze_working"));
    assert!(!world.players[1].alive);

    let warrior = GenId {
        index: 5,
        generation: 2,
    };
    let idx = world
        .units
        .get(warrior)
        .expect("the warrior has its handle");
    assert_eq!(world.units.destination[idx], Some(TileCoord { x: 0, y: 0 }));
    assert!(world.units.skipped[idx]);
    let (_, worker) = world.units.iter_alive().next().unwrap();
    assert_eq!(
        world.units.current_action[worker].as_deref(),
        Some("build_road")
    );
    assert_eq!(world.units.action_turns_left[worker], 2);
    assert_eq!(world.units.movement[worker], 0);

    let (_, rome) = world.cities.iter_alive().next().unwrap();
    assert_eq!(world.cities.food_stockpile[rome], 5);
    assert_eq!(world.cities.shield_stockpile[rome], 7);
    assert_eq!(
        world.cities.producing[rome],
        Some(ProductionItem::Building {
            building_id: "granary".to_string()
        })
    );
    assert_eq!(world.cities.production_cost[rome], 60);
    assert_eq!(world.cities.buildings[rome], ["palace"]);
    // Two citizens stay where the scenario put them, and the rules place the
    // two it said nothing of
    let worked = &world.cities.worked_tiles[rome];
    assert_eq!(worked[0], TileCoord { x: 3, y: 3 });
    assert!(worked.contains(&TileCoord { x: 2, y: 3 }));
    assert!(worked.contains(&TileCoord { x: 4, y: 3 }));
    assert_eq!(
        worked.len() as i32 - 1 + world.cities.idle_citizens[rome],
        4
    );
    drop(world);

    // The one city keeps both units for nothing
    let view = engine.player_view(PlayerId(0));
    assert_eq!(view.government_name.as_deref(), Some("Despotism"));
    assert_eq!((view.unit_support.units, view.unit_support.free), (2, 4));
}

#[test]
fn test_what_a_save_gets_wrong_is_an_error_that_says_so() {
    let load = |change: &dyn Fn(&mut SavedGame)| {
        let mut saved = SavedGame::from_json(SCENARIO).unwrap();
        change(&mut saved);
        Engine::load_game(&saved).err()
    };
    let unknown = |kind: &'static str, name: &str| {
        Some(LoadError::Unknown {
            kind,
            name: name.to_string(),
        })
    };
    let is_invalid = |error: Option<LoadError>, part: &str| match error {
        Some(LoadError::Invalid(text)) => text.contains(part),
        _ => false,
    };

    assert_eq!(load(&|_| {}), None);
    assert_eq!(
        load(&|game| game.units[0].unit_type = "dragoon".to_string()),
        unknown("unit type", "dragoon")
    );
    assert_eq!(
        load(&|game| game.players[0].civilization = Some("atlantis".to_string())),
        unknown("civilization", "atlantis")
    );
    assert_eq!(
        load(&|game| game.players[1].government = Some("anarchy".to_string())),
        unknown("government", "anarchy")
    );
    assert_eq!(
        load(&|game| game.players[0].techs.push("warp_drive".to_string())),
        unknown("technology", "warp_drive")
    );
    assert_eq!(
        load(&|game| game.cities[0].buildings.push("spaceport".to_string())),
        unknown("building", "spaceport")
    );
    assert_eq!(
        load(&|game| game.cities[0].producing = Some(SavedProduction::Unit("ufo".to_string()))),
        unknown("unit type", "ufo")
    );
    assert_eq!(
        load(&|game| game.version = 99),
        Some(LoadError::Version(99))
    );
    assert!(matches!(
        load(&|game| game.mods = vec!["no_such_mod".to_string()]),
        Some(LoadError::Mods(_))
    ));

    assert!(is_invalid(
        load(&|game| game.units[0].at = At(8, 0)),
        "not on the map"
    ));
    assert!(is_invalid(
        load(&|game| game.units[1].owner = 2),
        "no such player"
    ));
    assert!(is_invalid(
        load(&|game| game.current_player = 5),
        "current_player"
    ));
    assert!(is_invalid(
        load(&|game| game.map.terrain.truncate(3)),
        "rows"
    ));
    assert!(is_invalid(
        load(&|game| game.cities[0].population = 0),
        "no citizens"
    ));
    assert!(is_invalid(load(&|game| game.players.clear()), "players"));
    assert!(is_invalid(
        load(&|game| {
            let id = Some(GenId {
                index: 0,
                generation: 0,
            });
            game.units[0].id = id;
            game.units[1].id = id;
        }),
        "two units"
    ));
    assert!(is_invalid(
        load(&|game| {
            let mut twin = game.cities[0].clone();
            twin.name = "Sparta".to_string();
            game.cities.push(twin);
        }),
        "another city"
    ));
}

#[test]
fn test_mods_save_what_they_keep_outside_the_world() {
    // A mod that counts something in a Lua table of its own
    let dir = std::env::temp_dir().join(format!("fc3_save_test_mod_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("mod.lua"),
        r#"
        Quests = { done = 0, names = {} }
        register_hook("on_game_save", function(ctx)
            ctx.state.quests = Quests
            return ctx
        end)
        register_hook("on_game_load", function(ctx)
            Quests = ctx.state.quests or Quests
            return ctx
        end)
        "#,
    )
    .unwrap();
    let mut config = test_config();
    config.mod_paths.push(dir.to_string_lossy().to_string());

    let engine = Engine::new_game(&config).unwrap();
    engine
        .scripts
        .lua
        .load(r#"Quests.done = 3; Quests.names = {"gold", "iron"}"#)
        .exec()
        .unwrap();
    let saved = engine.save_game().unwrap();
    assert_eq!(saved.mod_state["quests"]["done"], 3);

    let loaded = Engine::load_json(&saved.to_json());
    std::fs::remove_dir_all(&dir).unwrap();
    let loaded = loaded.unwrap();
    let quests: String = loaded
        .scripts
        .lua
        .load(r#"return Quests.done .. " " .. table.concat(Quests.names, ",")"#)
        .eval()
        .unwrap();
    assert_eq!(quests, "3 gold,iron");

    // A game whose mods keep nothing says nothing of it
    let plain = Engine::new_game(&test_config()).unwrap();
    assert!(plain.save_game().unwrap().mod_state.is_null());
}

#[test]
fn test_attributes_that_mods_give_units_are_saved() {
    let dir = std::env::temp_dir().join(format!("fc3_save_test_attrs_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("mod.lua"),
        r#"
        Engine.register_attribute("unit", "xp", "int", 0)
        Engine.register_attribute("unit", "blessed", "bool", false)
        Engine.register_attribute("unit", "morale", "float", 1.0)
        "#,
    )
    .unwrap();
    let mut config = test_config();
    config.mod_paths.push(dir.to_string_lossy().to_string());

    let engine = Engine::new_game(&config).unwrap();
    let plain = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 1, y: 1 });
    let veteran = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 2, y: 1 });
    engine
        .scripts
        .lua
        .globals()
        .set(
            "veteran",
            crate::scripting::api_unit::unit_id_to_lua(veteran),
        )
        .unwrap();
    engine
        .scripts
        .lua
        .load(
            r#"
            Unit.set(veteran, "xp", 7)
            Unit.set(veteran, "blessed", true)
            Unit.set(veteran, "morale", 0.5)
            "#,
        )
        .exec()
        .unwrap();

    let saved = engine.save_game().unwrap();
    assert!(saved.units[0].attrs.is_empty(), "defaults are left out");
    assert_eq!(saved.units[1].attrs.len(), 3);
    let loaded = Engine::load_json(&saved.to_json());
    std::fs::remove_dir_all(&dir).unwrap();
    let loaded = loaded.unwrap();

    let world = loaded.world.borrow();
    let attr = |unit: GenId, name: &str| {
        world
            .units
            .dynamic
            .get(name, world.units.get(unit).unwrap())
    };
    use crate::dynamic::AttrValue;
    assert_eq!(attr(veteran, "xp"), Some(AttrValue::Int(7)));
    assert_eq!(attr(veteran, "blessed"), Some(AttrValue::Bool(true)));
    assert_eq!(attr(veteran, "morale"), Some(AttrValue::Float(0.5)));
    assert_eq!(attr(plain, "xp"), Some(AttrValue::Int(0)));
    assert_eq!(attr(plain, "morale"), Some(AttrValue::Float(1.0)));
}

#[test]
fn test_a_unit_that_has_attacked_has_attacked_in_the_loaded_game_too() {
    // The base rules count a unit's attacks in an attribute of their own, which
    // is saved with the unit
    let mut engine = Engine::load_json(
        r#"{
            "map": {"width": 8, "height": 6},
            "players": [{}, {}],
            "units": [
                {"type": "warrior", "owner": 0, "at": [2, 2], "hp": 50, "max_hp": 50},
                {"type": "warrior", "owner": 1, "at": [3, 2]},
                {"type": "warrior", "owner": 1, "at": [3, 2]}
            ]
        }"#,
    )
    .unwrap();
    let warrior = engine.world.borrow().units.iter_alive().next().unwrap().0;
    let attack = Command::Attack {
        unit_id: warrior,
        target: TileCoord { x: 3, y: 2 },
    };
    let result = engine.submit_command(PlayerId(0), attack);
    assert!(result.is_ok(), "{:?}", result.errors);

    let loaded = Engine::load_game(&engine.save_game().unwrap()).unwrap();
    let attacks = format!(
        "return Unit.get({}, 'attacks')",
        crate::scripting::api_unit::unit_id_to_lua(warrior)
    );
    let attacks: i64 = loaded.scripts.lua.load(attacks).eval().unwrap();
    assert_eq!(attacks, 1);
}
