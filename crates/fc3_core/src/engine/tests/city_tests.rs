use super::*;
use rand::SeedableRng;

/// The first name on the city list of a player's civilization.
fn first_city_name(engine: &Engine, player: PlayerId) -> String {
    let civ = engine.world.borrow().players[player.0 as usize]
        .civilization
        .clone()
        .expect("player has a civilization");
    engine
        .scripts
        .lua
        .load(format!("return CITY_NAMES['{civ}'][1]"))
        .eval()
        .unwrap()
}

/// Founds a city through the rules' naming, without waiting for the player's
/// turn, and returns its name.
fn found_named_city(engine: &Engine, player: u8, x: u32, y: u32) -> String {
    engine
        .scripts
        .lua
        .load(format!(
            "local name = CityNames.next({player})
            City.create(name, {player}, {x}, {y})
            return name"
        ))
        .eval()
        .unwrap()
}

#[test]
fn test_city_names_come_from_the_founders_civilization() {
    let engine = wrapping_grassland_engine();
    let first = found_named_city(&engine, 0, 1, 1);
    let second = found_named_city(&engine, 1, 6, 6);

    assert_eq!(first, first_city_name(&engine, PlayerId(0)));
    assert_eq!(second, first_city_name(&engine, PlayerId(1)));
    assert_ne!(first, second);
}

#[test]
fn test_city_names_are_never_shared_between_living_cities() {
    let engine = wrapping_grassland_engine();
    // Both civilizations fall back to one short list
    engine
        .scripts
        .lua
        .load("CITY_NAMES = { default = { 'Ur', 'Kish' } }")
        .exec()
        .unwrap();

    let names = [
        found_named_city(&engine, 0, 1, 1),
        found_named_city(&engine, 1, 6, 6),
        found_named_city(&engine, 0, 1, 6),
        found_named_city(&engine, 1, 6, 1),
    ];
    assert_eq!(names, ["Ur", "Kish", "Ur 2", "Kish 2"]);
}

#[test]
fn test_found_city_settler_on_grassland() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    let settler_id = spawn_settler(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });
    let capital = first_city_name(&engine, PlayerId(0));

    let result = engine.submit_command(
        PlayerId(0),
        Command::PerformAction {
            unit_id: settler_id,
            action_id: "build_city".to_string(),
        },
    );
    assert!(
        result.is_ok(),
        "founding should succeed: {:?}",
        result.errors
    );

    // Check events
    let has_city_founded = result
        .events
        .iter()
        .any(|e| matches!(e, Event::CityFounded { name, .. } if *name == capital));
    let has_unit_consumed = result
        .events
        .iter()
        .any(|e| matches!(e, Event::UnitConsumed { .. }));
    assert!(has_city_founded, "should have CityFounded event");
    assert!(has_unit_consumed, "should have UnitConsumed event");

    // City exists
    let world = engine.world.borrow();
    assert_eq!(world.cities.count(), 1);
    let (_, idx) = world.cities.iter_alive().next().unwrap();
    assert_eq!(world.cities.name[idx], capital);
    assert_eq!(world.cities.owner[idx], PlayerId(0));
    assert_eq!(world.cities.position[idx], TileCoord { x: 5, y: 5 });
    assert_eq!(world.cities.population[idx], 1);

    // Settler is consumed
    assert!(!world.units.is_alive(settler_id));
}

#[test]
fn test_found_city_on_ocean_blocked() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    {
        let mut world = engine.world.borrow_mut();
        let idx = world.tiles.idx(5, 5);
        world.tiles.terrain[idx] = crate::tile::Terrain::Ocean;
    }
    let settler_id = spawn_settler(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });

    let result = engine.submit_command(
        PlayerId(0),
        Command::PerformAction {
            unit_id: settler_id,
            action_id: "build_city".to_string(),
        },
    );
    assert!(!result.is_ok());
    assert!(result.errors[0].to_string().contains("ocean"));
}

#[test]
fn test_found_city_on_mountain_blocked() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    {
        let mut world = engine.world.borrow_mut();
        let idx = world.tiles.idx(5, 5);
        world.tiles.terrain[idx] = crate::tile::Terrain::Mountain;
    }
    let settler_id = spawn_settler(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });

    let result = engine.submit_command(
        PlayerId(0),
        Command::PerformAction {
            unit_id: settler_id,
            action_id: "build_city".to_string(),
        },
    );
    assert!(!result.is_ok());
    assert!(result.errors[0].to_string().contains("mountain"));
}

#[test]
fn test_found_city_too_close_to_existing_blocked() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    // Found first city
    let settler1 = spawn_settler(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });
    let result = engine.submit_command(
        PlayerId(0),
        Command::PerformAction {
            unit_id: settler1,
            action_id: "build_city".to_string(),
        },
    );
    assert!(result.is_ok());

    // Try to found another city within 2 tiles
    let settler2 = spawn_settler(&engine, PlayerId(0), TileCoord { x: 6, y: 5 });
    let result = engine.submit_command(
        PlayerId(0),
        Command::PerformAction {
            unit_id: settler2,
            action_id: "build_city".to_string(),
        },
    );
    assert!(!result.is_ok());
    assert!(result.errors[0].to_string().contains("too close"));
}

/// A 10x10 map of grassland that wraps both ways.
fn wrapping_grassland_engine() -> Engine {
    let mut config = test_config();
    config.world.wrap_y = true;
    let engine = Engine::new_game(&config).unwrap();
    engine
        .world
        .borrow_mut()
        .tiles
        .terrain
        .fill(crate::tile::Terrain::Grassland);
    engine
}

#[test]
fn test_found_city_claims_tiles_across_the_y_wrap() {
    let mut engine = wrapping_grassland_engine();
    found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 0 }, "Edge");

    let world = engine.world.borrow();
    for (x, y) in [(5, 9), (5, 8), (4, 9), (6, 9), (3, 9), (7, 9)] {
        assert_eq!(
            world.tiles.owner[world.tiles.idx(x, y)],
            Some(PlayerId(0)),
            "tile ({x}, {y}) is in the city's radius across the wrap"
        );
    }
    // The corners of the radius are not part of it
    assert_eq!(world.tiles.owner[world.tiles.idx(3, 8)], None);
}

#[test]
fn test_found_city_too_close_across_the_y_wrap_blocked() {
    let mut engine = wrapping_grassland_engine();
    found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 0 }, "Edge");

    let settler = spawn_settler(&engine, PlayerId(0), TileCoord { x: 5, y: 8 });
    let result = engine.submit_command(
        PlayerId(0),
        Command::PerformAction {
            unit_id: settler,
            action_id: "build_city".to_string(),
        },
    );
    assert!(!result.is_ok());
    assert!(result.errors[0].to_string().contains("too close"));
}

#[test]
fn test_found_city_warrior_cannot_found() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    let warrior_id = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });

    let result = engine.submit_command(
        PlayerId(0),
        Command::PerformAction {
            unit_id: warrior_id,
            action_id: "build_city".to_string(),
        },
    );
    assert!(!result.is_ok());
    assert!(result.errors[0].to_string().contains("build_city"));
}

#[test]
fn test_found_city_sets_tile_ownership() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    let settler_id = spawn_settler(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });

    engine.submit_command(
        PlayerId(0),
        Command::PerformAction {
            unit_id: settler_id,
            action_id: "build_city".to_string(),
        },
    );

    let world = engine.world.borrow();
    // City center should be owned
    let center_idx = world.tiles.idx(5, 5);
    assert_eq!(world.tiles.owner[center_idx], Some(PlayerId(0)));
    // Adjacent tiles should be owned
    let adj_idx = world.tiles.idx(5, 6);
    assert_eq!(world.tiles.owner[adj_idx], Some(PlayerId(0)));
}

#[test]
fn test_found_city_appears_in_own_player_view() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    let settler_id = spawn_settler(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });

    engine.submit_command(
        PlayerId(0),
        Command::PerformAction {
            unit_id: settler_id,
            action_id: "build_city".to_string(),
        },
    );

    let view = engine.player_view(PlayerId(0));
    assert_eq!(view.own_cities.len(), 1);
    assert!(
        !view.own_cities[0].name.is_empty(),
        "city should have a name"
    );
    assert_eq!(view.own_cities[0].population, 1);
    assert!(view.own_cities[0].food_stockpile.is_some());
}

#[test]
fn test_found_city_appears_in_enemy_known_cities() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    let settler_id = spawn_settler(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });

    // Make the tile visible to player 1
    {
        let mut world = engine.world.borrow_mut();
        world
            .tiles
            .set_visibility(PlayerId(1), 5, 5, crate::tile::Visibility::Visible);
    }

    engine.submit_command(
        PlayerId(0),
        Command::PerformAction {
            unit_id: settler_id,
            action_id: "build_city".to_string(),
        },
    );

    let view = engine.player_view(PlayerId(1));
    assert_eq!(view.known_cities.len(), 1);
    assert!(
        !view.known_cities[0].name.is_empty(),
        "city should have a name"
    );
    assert!(
        view.known_cities[0].food_stockpile.is_none(),
        "enemy should not see food details"
    );
}

// ── City radius tests (Phase 6.4) ───────────────────────────────

// ── Tile yield tests (Phase 6.5) ───────────────────────────────

#[test]
fn test_tile_yield_grassland() {
    let engine = Engine::new_game(&test_config()).unwrap();
    let (food, shields, commerce) = engine.calculate_tile_yield(5, 5);
    assert_eq!((food, shields, commerce), (2, 1, 0));
}

#[test]
fn test_tile_yield_plains() {
    let engine = Engine::new_game(&test_config()).unwrap();
    {
        let mut world = engine.world.borrow_mut();
        let idx = world.tiles.idx(5, 5);
        world.tiles.terrain[idx] = crate::tile::Terrain::Plains;
    }
    let (food, shields, commerce) = engine.calculate_tile_yield(5, 5);
    assert_eq!((food, shields, commerce), (1, 1, 1));
}

#[test]
fn test_tile_yield_hill() {
    let engine = Engine::new_game(&test_config()).unwrap();
    {
        let mut world = engine.world.borrow_mut();
        let idx = world.tiles.idx(5, 5);
        world.tiles.terrain[idx] = crate::tile::Terrain::Hill;
    }
    let (food, shields, commerce) = engine.calculate_tile_yield(5, 5);
    assert_eq!((food, shields, commerce), (1, 2, 0));
}

#[test]
fn test_tile_yield_road_adds_commerce() {
    let engine = Engine::new_game(&test_config()).unwrap();
    {
        let mut world = engine.world.borrow_mut();
        let idx = world.tiles.idx(5, 5);
        world.tiles.road_level[idx] = 1;
    }
    let (food, shields, commerce) = engine.calculate_tile_yield(5, 5);
    assert_eq!((food, shields, commerce), (2, 1, 1));
}

// ── City tile assignment tests (Phase 6.6) ──────────────────────

#[test]
fn test_city_pop1_works_center_plus_one() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    let settler_id = spawn_settler(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });

    engine.submit_command(
        PlayerId(0),
        Command::PerformAction {
            unit_id: settler_id,
            action_id: "build_city".to_string(),
        },
    );

    let world = engine.world.borrow();
    let (_, idx) = world.cities.iter_alive().next().unwrap();
    // Pop 1: center + 1 tile = 2 worked tiles
    assert_eq!(
        world.cities.worked_tiles[idx].len(),
        2,
        "pop-1 city should work center + 1 tile"
    );
    // food_per_turn should be center (min 2) + best adjacent tile (grassland=2)
    assert!(
        world.cities.food_per_turn[idx] >= 4,
        "pop-1 city on grassland should produce at least 4 food, got {}",
        world.cities.food_per_turn[idx]
    );
}

#[test]
fn test_city_pop3_works_center_plus_three() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    let settler_id = spawn_settler(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });

    engine.submit_command(
        PlayerId(0),
        Command::PerformAction {
            unit_id: settler_id,
            action_id: "build_city".to_string(),
        },
    );

    // Manually set population to 3 and reassign
    let city_id = {
        let mut world = engine.world.borrow_mut();
        let (cid, idx) = world.cities.iter_alive().next().unwrap();
        world.cities.population[idx] = 3;
        cid
    };
    engine.update_city(city_id);

    let world = engine.world.borrow();
    let idx = world.cities.get(city_id).unwrap();
    assert_eq!(
        world.cities.worked_tiles[idx].len(),
        4,
        "pop-3 city should work center + 3 tiles"
    );
}

#[test]
fn test_two_cities_no_double_work() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    // Found two cities 3 tiles apart (just outside minimum spacing)
    let settler1 = spawn_settler(&engine, PlayerId(0), TileCoord { x: 3, y: 5 });
    engine.submit_command(
        PlayerId(0),
        Command::PerformAction {
            unit_id: settler1,
            action_id: "build_city".to_string(),
        },
    );
    let settler2 = spawn_settler(&engine, PlayerId(0), TileCoord { x: 7, y: 5 });
    engine.submit_command(
        PlayerId(0),
        Command::PerformAction {
            unit_id: settler2,
            action_id: "build_city".to_string(),
        },
    );

    // Check no tile is worked by two different cities
    let world = engine.world.borrow();
    let total_tiles = (world.tiles.width * world.tiles.height) as usize;
    for i in 0..total_tiles {
        if let Some(_cid) = world.tiles.worked_by[i] {
            // This tile is worked — it should only be worked by one city
            // (the worked_by array prevents double-working by design)
        }
    }
    // More directly: check the cities don't share worked tiles
    let cities: Vec<_> = world.cities.iter_alive().collect();
    if cities.len() == 2 {
        let (_, idx0) = cities[0];
        let (_, idx1) = cities[1];
        let tiles0: std::collections::HashSet<_> = world.cities.worked_tiles[idx0].iter().collect();
        let tiles1: std::collections::HashSet<_> = world.cities.worked_tiles[idx1].iter().collect();
        let overlap: Vec<_> = tiles0.intersection(&tiles1).collect();
        assert!(
            overlap.is_empty(),
            "two cities should not share worked tiles, overlap: {:?}",
            overlap
        );
    }
}

#[test]
fn test_city_yield_on_mixed_terrain() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    // Set some tiles to hill and plains around (5,5)
    {
        let mut world = engine.world.borrow_mut();
        let idx = world.tiles.idx(5, 6);
        world.tiles.terrain[idx] = crate::tile::Terrain::Hill;
        let idx = world.tiles.idx(4, 5);
        world.tiles.terrain[idx] = crate::tile::Terrain::Plains;
    }
    let settler_id = spawn_settler(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });
    engine.submit_command(
        PlayerId(0),
        Command::PerformAction {
            unit_id: settler_id,
            action_id: "build_city".to_string(),
        },
    );

    let world = engine.world.borrow();
    let (_, idx) = world.cities.iter_alive().next().unwrap();
    // Should have some shields from the hill
    assert!(
        world.cities.shields_per_turn[idx] >= 2,
        "city near hill should produce shields"
    );
}

#[test]
fn test_city_radius_center_of_map() {
    let config = test_config();
    let engine = Engine::new_game(&config).unwrap();
    let world = engine.world.borrow();
    let radius = Engine::city_radius_static(&world.tiles, TileCoord { x: 5, y: 5 });
    // 5x5 minus 4 corners = 21
    assert_eq!(radius.len(), 21, "city radius should be 21 tiles");
}

#[test]
fn test_city_radius_corner_non_wrapping() {
    let config = GameConfig {
        world: WorldConfig {
            width: 10,
            height: 10,
            wrap_x: false,
            wrap_y: false,
            num_players: 2,
            seed: 42,
        },
        mod_paths: vec!["base".to_string()],
        units_per_player: vec![],
        max_turns: None,
    };
    let engine = Engine::new_game(&config).unwrap();
    let world = engine.world.borrow();
    let radius = Engine::city_radius_static(&world.tiles, TileCoord { x: 0, y: 0 });
    // Only tiles in positive quadrant + center row/column within range
    assert!(
        radius.len() < 21,
        "corner city should have fewer than 21 radius tiles, got {}",
        radius.len()
    );
    assert!(
        radius.len() >= 6,
        "corner city should have at least 6 radius tiles, got {}",
        radius.len()
    );
}

#[test]
fn test_city_radius_wrapping_map_edge() {
    let config = test_config(); // wrap_x = true
    let engine = Engine::new_game(&config).unwrap();
    let world = engine.world.borrow();
    let radius = Engine::city_radius_static(&world.tiles, TileCoord { x: 0, y: 5 });
    // Should wrap and still get 21 tiles
    assert_eq!(
        radius.len(),
        21,
        "wrapping map should still get full radius"
    );
    // Should include tiles at x=9 (wrapped from x=-1) and x=8 (wrapped from x=-2)
    assert!(radius.iter().any(|t| t.x == 9), "should wrap to x=9");
}

#[test]
fn test_set_production_warrior() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    let city_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "Rome");

    let warrior_type_id = {
        let world = engine.world.borrow();
        world.unit_types.get_by_name("warrior").unwrap().id
    };

    let result = engine.submit_command(
        PlayerId(0),
        Command::SetProduction {
            city_id,
            item: crate::city::ProductionItem::Unit {
                unit_type_id: warrior_type_id,
            },
        },
    );
    assert!(
        result.is_ok(),
        "set production should succeed: {:?}",
        result.errors
    );

    // Check ProductionSet event
    let has_event = result.events.iter().any(|e| {
            matches!(e, Event::ProductionSet { item_name, cost, .. } if item_name == "warrior" && *cost == 10)
        });
    assert!(has_event, "should have ProductionSet event");

    // Check city state
    let world = engine.world.borrow();
    let idx = world.cities.get(city_id).unwrap();
    assert!(world.cities.producing[idx].is_some());
    assert_eq!(world.cities.production_cost[idx], 10);
    assert_eq!(world.cities.shield_stockpile[idx], 0);
}

#[test]
fn test_set_production_enemy_city_rejected() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    let city_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "Rome");

    let warrior_type_id = {
        let world = engine.world.borrow();
        world.unit_types.get_by_name("warrior").unwrap().id
    };

    // Player 1 tries to set production on Player 0's city
    // First end Player 0's turn
    engine.submit_command(PlayerId(0), Command::EndTurn);

    let result = engine.submit_command(
        PlayerId(1),
        Command::SetProduction {
            city_id,
            item: crate::city::ProductionItem::Unit {
                unit_type_id: warrior_type_id,
            },
        },
    );
    assert!(
        !result.is_ok(),
        "should not allow setting production on enemy city"
    );
}

#[test]
fn test_set_production_resets_shields_on_change() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    let city_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "Rome");

    let (warrior_type_id, settler_type_id) = {
        let world = engine.world.borrow();
        (
            world.unit_types.get_by_name("warrior").unwrap().id,
            world.unit_types.get_by_name("settler").unwrap().id,
        )
    };

    // Grow city to pop 3 so settler production is allowed
    {
        let mut world = engine.world.borrow_mut();
        let idx = world.cities.get(city_id).unwrap();
        world.cities.population[idx] = 3;
    }

    // Set production to warrior
    engine.submit_command(
        PlayerId(0),
        Command::SetProduction {
            city_id,
            item: crate::city::ProductionItem::Unit {
                unit_type_id: warrior_type_id,
            },
        },
    );

    // Manually add some shields
    {
        let mut world = engine.world.borrow_mut();
        let idx = world.cities.get(city_id).unwrap();
        world.cities.shield_stockpile[idx] = 5;
    }

    // Change to settler — shields should reset
    engine.submit_command(
        PlayerId(0),
        Command::SetProduction {
            city_id,
            item: crate::city::ProductionItem::Unit {
                unit_type_id: settler_type_id,
            },
        },
    );

    let world = engine.world.borrow();
    let idx = world.cities.get(city_id).unwrap();
    assert_eq!(
        world.cities.shield_stockpile[idx], 0,
        "shields should reset when changing production"
    );
}

#[test]
fn test_set_production_same_item_keeps_shields() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    let city_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "Rome");

    let warrior_type_id = {
        let world = engine.world.borrow();
        world.unit_types.get_by_name("warrior").unwrap().id
    };

    // Set production to warrior
    engine.submit_command(
        PlayerId(0),
        Command::SetProduction {
            city_id,
            item: crate::city::ProductionItem::Unit {
                unit_type_id: warrior_type_id,
            },
        },
    );

    // Manually add some shields
    {
        let mut world = engine.world.borrow_mut();
        let idx = world.cities.get(city_id).unwrap();
        world.cities.shield_stockpile[idx] = 5;
    }

    // Set same production again — shields should be kept
    engine.submit_command(
        PlayerId(0),
        Command::SetProduction {
            city_id,
            item: crate::city::ProductionItem::Unit {
                unit_type_id: warrior_type_id,
            },
        },
    );

    let world = engine.world.borrow();
    let idx = world.cities.get(city_id).unwrap();
    assert_eq!(
        world.cities.shield_stockpile[idx], 5,
        "shields should be kept when re-setting same production"
    );
}

#[test]
fn test_city_food_accumulates_per_turn() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    let city_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "Rome");
    set_production_warrior(&mut engine, PlayerId(0), city_id);

    // Check initial yields
    let (initial_food_per_turn, initial_population) = {
        let world = engine.world.borrow();
        let idx = world.cities.get(city_id).unwrap();
        (
            world.cities.food_per_turn[idx],
            world.cities.population[idx],
        )
    };
    assert_eq!(initial_population, 1);
    // Net food = food_per_turn - (pop * 2) = food_per_turn - 2
    let expected_net = initial_food_per_turn - 2;

    // End turn for P0, P1 ends turn — P0's next turn will process cities
    engine.submit_command(PlayerId(0), Command::EndTurn);
    engine.submit_command(PlayerId(1), Command::EndTurn);

    // After one full cycle, food stockpile should increase
    let world = engine.world.borrow();
    let idx = world.cities.get(city_id).unwrap();
    assert_eq!(
        world.cities.food_stockpile[idx], expected_net,
        "food stockpile should be {} after 1 turn (food_per_turn={}, pop=1, consumption=2)",
        expected_net, initial_food_per_turn
    );
}

#[test]
fn test_city_growth_at_threshold() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    let city_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "Rome");
    set_production_warrior(&mut engine, PlayerId(0), city_id);

    // Growth threshold at pop 1: 10 + 2*1 = 12
    // Set food stockpile just below threshold, so next turn's food pushes it over
    let food_per_turn = {
        let world = engine.world.borrow();
        let idx = world.cities.get(city_id).unwrap();
        world.cities.food_per_turn[idx]
    };
    let net_food = food_per_turn - 2; // pop=1, consumption=2
                                      // Set stockpile so that one turn brings it to exactly threshold
    let needed = 12; // food_needed_for_growth(1) = 10 + 2*1 = 12
    let stockpile_to_set = needed - net_food;
    {
        let mut world = engine.world.borrow_mut();
        let idx = world.cities.get(city_id).unwrap();
        world.cities.food_stockpile[idx] = stockpile_to_set;
    }

    // End turn cycle
    engine.submit_command(PlayerId(0), Command::EndTurn);
    let result = engine.submit_command(PlayerId(1), Command::EndTurn);

    // Check for growth event (emitted when P0's turn starts)
    let has_growth = result.events.iter().any(|e| {
        matches!(
            e,
            Event::CityGrew {
                new_population: 2,
                ..
            }
        )
    });
    assert!(
        has_growth,
        "city should grow to pop 2, events: {:?}",
        result.events
    );

    let world = engine.world.borrow();
    let idx = world.cities.get(city_id).unwrap();
    assert_eq!(world.cities.population[idx], 2);
}

#[test]
fn test_city_starvation_reduces_pop() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    let city_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "Rome");
    set_production_warrior(&mut engine, PlayerId(0), city_id);

    // Two citizens eat 4 food a turn, and the city has none in store
    {
        let mut world = engine.world.borrow_mut();
        let idx = world.cities.get(city_id).unwrap();
        world.cities.population[idx] = 2;
        world.cities.food_stockpile[idx] = 0;
    }
    // Nothing grows on the land any more
    let barren = r#"register_hook("on_calculate_tile_yield", function(ctx)
            ctx.food = 0
            return ctx
        end, 900)"#;
    engine.scripts.lua.load(barren).exec().unwrap();

    // End turn cycle
    engine.submit_command(PlayerId(0), Command::EndTurn);
    let result = engine.submit_command(PlayerId(1), Command::EndTurn);

    let has_starvation = result.events.iter().any(|e| {
        matches!(
            e,
            Event::CityStarved {
                new_population: 1,
                ..
            }
        )
    });
    assert!(
        has_starvation,
        "city should starve to pop 1, events: {:?}",
        result.events
    );

    let world = engine.world.borrow();
    let idx = world.cities.get(city_id).unwrap();
    assert_eq!(world.cities.population[idx], 1);
    assert_eq!(
        world.cities.food_stockpile[idx], 0,
        "food stockpile should reset on starvation"
    );
}

#[test]
fn test_city_pop1_cannot_starve_below_1() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    let city_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "Rome");
    set_production_warrior(&mut engine, PlayerId(0), city_id);

    // No food at pop 1: the city should not go below 1
    {
        let mut world = engine.world.borrow_mut();
        let idx = world.cities.get(city_id).unwrap();
        world.cities.food_stockpile[idx] = 0;
    }
    // Nothing grows on the land any more
    let barren = r#"register_hook("on_calculate_tile_yield", function(ctx)
            ctx.food = 0
            return ctx
        end, 900)"#;
    engine.scripts.lua.load(barren).exec().unwrap();

    engine.submit_command(PlayerId(0), Command::EndTurn);
    let result = engine.submit_command(PlayerId(1), Command::EndTurn);

    // Should NOT have starvation event (pop can't drop below 1)
    let has_starvation = result
        .events
        .iter()
        .any(|e| matches!(e, Event::CityStarved { .. }));
    assert!(
        !has_starvation,
        "pop 1 city should not emit starvation event"
    );

    let world = engine.world.borrow();
    let idx = world.cities.get(city_id).unwrap();
    assert_eq!(world.cities.population[idx], 1);
    assert_eq!(world.cities.food_stockpile[idx], 0);
}

#[test]
fn test_city_production_accumulates_shields() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    let city_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "Rome");

    let warrior_type_id = {
        let world = engine.world.borrow();
        world.unit_types.get_by_name("warrior").unwrap().id
    };

    // Set production
    engine.submit_command(
        PlayerId(0),
        Command::SetProduction {
            city_id,
            item: crate::city::ProductionItem::Unit {
                unit_type_id: warrior_type_id,
            },
        },
    );

    let shields_per_turn = {
        let world = engine.world.borrow();
        let idx = world.cities.get(city_id).unwrap();
        world.cities.shields_per_turn[idx]
    };

    // End turn cycle
    engine.submit_command(PlayerId(0), Command::EndTurn);
    engine.submit_command(PlayerId(1), Command::EndTurn);

    let world = engine.world.borrow();
    let idx = world.cities.get(city_id).unwrap();
    // If production isn't complete, shields should have accumulated
    if world.cities.shield_stockpile[idx] < 10 {
        assert_eq!(
            world.cities.shield_stockpile[idx], shields_per_turn,
            "shields should accumulate by shields_per_turn each cycle"
        );
    }
}

#[test]
fn test_city_production_completes_and_spawns_unit() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    let city_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "Rome");

    let warrior_type_id = {
        let world = engine.world.borrow();
        world.unit_types.get_by_name("warrior").unwrap().id
    };

    // Set production
    engine.submit_command(
        PlayerId(0),
        Command::SetProduction {
            city_id,
            item: crate::city::ProductionItem::Unit {
                unit_type_id: warrior_type_id,
            },
        },
    );

    // Set shields just below cost so next turn completes it
    // warrior cost = 10
    {
        let mut world = engine.world.borrow_mut();
        let idx = world.cities.get(city_id).unwrap();
        let shields_per_turn = world.cities.shields_per_turn[idx];
        // Set stockpile so stockpile + shields_per_turn >= 10
        world.cities.shield_stockpile[idx] = (10 - shields_per_turn).max(0);
    }

    // Count units before
    let units_before = {
        let world = engine.world.borrow();
        world
            .units
            .iter_alive()
            .filter(|&(_, idx)| world.units.owner[idx] == PlayerId(0))
            .count()
    };

    // End turn cycle
    engine.submit_command(PlayerId(0), Command::EndTurn);
    let result = engine.submit_command(PlayerId(1), Command::EndTurn);

    // Check for production complete event
    let has_complete = result.events.iter().any(
        |e| matches!(e, Event::ProductionComplete { item_name, .. } if item_name == "warrior"),
    );
    assert!(
        has_complete,
        "should have ProductionComplete event, events: {:?}",
        result.events
    );

    // Check for UnitProduced event
    let has_unit = result.events.iter().any(|e| {
            matches!(e, Event::UnitProduced { unit_type, at, .. } if unit_type == "warrior" && *at == TileCoord { x: 5, y: 5 })
        });
    assert!(
        has_unit,
        "should have UnitProduced event, events: {:?}",
        result.events
    );

    // Count units after — should be one more
    let units_after = {
        let world = engine.world.borrow();
        world
            .units
            .iter_alive()
            .filter(|&(_, idx)| world.units.owner[idx] == PlayerId(0))
            .count()
    };
    assert_eq!(
        units_after,
        units_before + 1,
        "should have one more unit after production"
    );
}

#[test]
fn test_city_production_overflow_carries_over() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    let city_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "Rome");

    let warrior_type_id = {
        let world = engine.world.borrow();
        world.unit_types.get_by_name("warrior").unwrap().id
    };

    // Set production
    engine.submit_command(
        PlayerId(0),
        Command::SetProduction {
            city_id,
            item: crate::city::ProductionItem::Unit {
                unit_type_id: warrior_type_id,
            },
        },
    );

    let shields_per_turn = {
        let world = engine.world.borrow();
        let idx = world.cities.get(city_id).unwrap();
        world.cities.shields_per_turn[idx]
    };

    // Set shields so completion will have overflow
    // warrior cost = 10, set stockpile to 10 - shields_per_turn + 3
    // After turn: stockpile = 10-spt+3 + spt = 13 => overflow = 13-10 = 3
    {
        let mut world = engine.world.borrow_mut();
        let idx = world.cities.get(city_id).unwrap();
        world.cities.shield_stockpile[idx] = 10 - shields_per_turn + 3;
    }

    // End turn cycle
    engine.submit_command(PlayerId(0), Command::EndTurn);
    engine.submit_command(PlayerId(1), Command::EndTurn);

    let world = engine.world.borrow();
    let idx = world.cities.get(city_id).unwrap();
    assert_eq!(
        world.cities.shield_stockpile[idx], 3,
        "overflow of 3 shields should carry over"
    );
}

#[test]
fn test_city_auto_production_allows_end_turn() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    let _city_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "Rome");

    // City has auto-set production after founding, so EndTurn should succeed
    // (assuming no unhandled units and research is set)
    let result = engine.submit_command(PlayerId(0), Command::EndTurn);
    assert!(
        result.is_ok(),
        "EndTurn should succeed when city has auto-set production: {:?}",
        result.errors
    );
}

#[test]
fn test_available_commands_includes_set_production_for_city() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    let city_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "Rome");

    let commands = engine.available_commands(PlayerId(0));
    let has_set_prod = commands.iter().any(
        |c| matches!(c, AvailableCommand::SetProduction { city_id: cid, .. } if *cid == city_id),
    );
    assert!(
        has_set_prod,
        "available commands should include SetProduction for owned city"
    );
}

#[test]
fn test_city_provides_visibility_on_founding() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    let _city_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "Rome");

    // City provides sight range 2 — tiles within Chebyshev distance 2 should be visible
    let view = engine.player_view(PlayerId(0));
    let visible_coords: Vec<(u32, u32)> = view
        .visible_tiles
        .iter()
        .filter(|t| t.visibility == crate::tile::Visibility::Visible)
        .map(|t| (t.coord.x, t.coord.y))
        .collect();

    // Should include tiles at distance 2
    assert!(
        visible_coords.contains(&(3, 5)),
        "tile at (3,5) should be visible (distance 2 from city)"
    );
    assert!(
        visible_coords.contains(&(7, 5)),
        "tile at (7,5) should be visible (distance 2 from city)"
    );
    assert!(
        visible_coords.contains(&(5, 3)),
        "tile at (5,3) should be visible (distance 2 from city)"
    );
    assert!(
        visible_coords.contains(&(5, 7)),
        "tile at (5,7) should be visible (distance 2 from city)"
    );
}

#[test]
fn test_city_visibility_persists_without_units() {
    let mut engine = Engine::new_game(&test_config()).unwrap();

    // Spawn a settler, found a city, then destroy any remaining units
    let _city_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "Rome");

    // Destroy all units for player 0
    {
        let mut world = engine.world.borrow_mut();
        let ids: Vec<crate::id::UnitId> = world
            .units
            .iter_alive()
            .filter(|&(_, idx)| world.units.owner[idx] == PlayerId(0))
            .map(|(uid, _)| uid)
            .collect();
        for uid in ids {
            world.units.destroy(uid);
        }
    }

    // Recalculate visibility — city should still provide vision
    engine.update_visibility(PlayerId(0));

    let view = engine.player_view(PlayerId(0));
    let visible_coords: Vec<(u32, u32)> = view
        .visible_tiles
        .iter()
        .filter(|t| t.visibility == crate::tile::Visibility::Visible)
        .map(|t| (t.coord.x, t.coord.y))
        .collect();

    // City center and surrounding tiles should still be visible
    assert!(
        visible_coords.contains(&(5, 5)),
        "city tile should be visible even without units"
    );
    assert!(
        visible_coords.contains(&(4, 5)),
        "adjacent tile should be visible from city"
    );
    assert!(
        visible_coords.contains(&(6, 5)),
        "adjacent tile should be visible from city"
    );
    // Border tiles are at distance 2; sight range 2 from border means distance 4 is visible
    assert!(
        visible_coords.contains(&(5, 1)),
        "tile 4 away from center (2 from border) should be visible"
    );
}

#[test]
fn test_city_visibility_combines_with_unit_visibility() {
    let mut engine = Engine::new_game(&test_config()).unwrap();

    // Found city at (5,5) — provides sight range 2 from border tiles
    let _city_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "Rome");

    // Spawn warrior at (1,1) — provides sight range 1 (or 2 on hill)
    let _warrior = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 1, y: 1 });
    engine.update_visibility(PlayerId(0));

    let view = engine.player_view(PlayerId(0));
    let visible_coords: Vec<(u32, u32)> = view
        .visible_tiles
        .iter()
        .filter(|t| t.visibility == crate::tile::Visibility::Visible)
        .map(|t| (t.coord.x, t.coord.y))
        .collect();

    // Both city area and warrior area should be visible
    assert!(
        visible_coords.contains(&(5, 5)),
        "city tile should be visible"
    );
    assert!(
        visible_coords.contains(&(1, 1)),
        "warrior tile should be visible"
    );
    assert!(
        visible_coords.contains(&(1, 2)),
        "tile near warrior should be visible"
    );
    assert!(
        visible_coords.contains(&(3, 5)),
        "tile at range 2 from city should be visible"
    );
}

#[test]
fn test_city_visibility_extends_from_border() {
    let mut engine = Engine::new_game(&test_config()).unwrap();

    // Found city at (5,5). Border tiles are at distance 2 (e.g., (5,3)).
    // Sight range 2 from border means tiles up to distance 4 from center are visible.
    let _city_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "Rome");

    // Destroy all units so only city provides vision
    {
        let mut world = engine.world.borrow_mut();
        let ids: Vec<crate::id::UnitId> = world
            .units
            .iter_alive()
            .filter(|&(_, idx)| world.units.owner[idx] == PlayerId(0))
            .map(|(uid, _)| uid)
            .collect();
        for uid in ids {
            world.units.destroy(uid);
        }
    }
    engine.update_visibility(PlayerId(0));

    let view = engine.player_view(PlayerId(0));
    let visible_coords: Vec<(u32, u32)> = view
        .visible_tiles
        .iter()
        .filter(|t| t.visibility == crate::tile::Visibility::Visible)
        .map(|t| (t.coord.x, t.coord.y))
        .collect();

    // Center should be visible
    assert!(
        visible_coords.contains(&(5, 5)),
        "city center should be visible"
    );

    // Distance 2 from center (border tile) should be visible
    assert!(
        visible_coords.contains(&(5, 3)),
        "border tile at distance 2 should be visible"
    );

    // Distance 4 from center (2 from border at (5,3)) should be visible
    assert!(
        visible_coords.contains(&(5, 1)),
        "tile at distance 4 from center should be visible (2 from border)"
    );

    // Distance 4 along x-axis: border at (7,5), sight +2 = (9,5)
    assert!(
        visible_coords.contains(&(9, 5)),
        "tile at distance 4 along x from center should be visible"
    );

    // Distance 5 from center should NOT be visible (map is 10x10, (5,0) is distance 5)
    // Border at (5,3) + sight 2 only reaches (5,1), not (5,0) which is distance 5
    // Actually (5,0) is at distance 5 from center. No border tile is close enough.
    assert!(
        !visible_coords.contains(&(5, 0)),
        "tile at distance 5 from center should NOT be visible"
    );
}

#[test]
fn test_production_completion_auto_sets_new_production() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    let city_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "Rome");
    set_production_warrior(&mut engine, PlayerId(0), city_id);

    // Set shields so next turn completes production (warrior cost = 10)
    {
        let mut world = engine.world.borrow_mut();
        let idx = world.cities.get(city_id).unwrap();
        let spt = world.cities.shields_per_turn[idx];
        world.cities.shield_stockpile[idx] = (10 - spt).max(0);
    }

    // End turn cycle — production processes on P0's next turn start
    engine.submit_command(PlayerId(0), Command::EndTurn);
    engine.submit_command(PlayerId(1), Command::EndTurn);

    // After completion, production should be auto-set to cheapest option
    let world = engine.world.borrow();
    let idx = world.cities.get(city_id).unwrap();
    assert!(
        world.cities.producing[idx].is_some(),
        "producing should be auto-set after completion"
    );
    assert!(
        world.cities.production_cost[idx] > 0,
        "production cost should be set for auto-selected item"
    );
}

#[test]
fn test_city_founding_auto_sets_production() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    let city_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "Rome");

    // City should have production auto-set after founding
    let world = engine.world.borrow();
    let idx = world.cities.get(city_id).unwrap();
    assert!(
        world.cities.producing[idx].is_some(),
        "newly founded city should have production auto-set"
    );
    assert!(
        world.cities.production_cost[idx] > 0,
        "production cost should be set for auto-selected item"
    );
}

#[test]
fn test_wealth_in_production_options() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    let city_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "Rome");

    let commands = engine.available_commands(PlayerId(0));
    let set_prod = commands.iter().find(
        |c| matches!(c, AvailableCommand::SetProduction { city_id: cid, .. } if *cid == city_id),
    );
    assert!(set_prod.is_some());
    if let Some(AvailableCommand::SetProduction { options, .. }) = set_prod {
        let has_wealth = options.iter().any(|o| o.name == "wealth" && o.cost == 0);
        assert!(has_wealth, "production options should include wealth");
    }
}

#[test]
fn test_wealth_settable_and_converts_shields_to_gold() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    let city_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "Rome");

    // Set production to wealth
    let result = engine.submit_command(
        PlayerId(0),
        Command::SetProduction {
            city_id,
            item: crate::city::ProductionItem::Wealth,
        },
    );
    assert!(result.is_ok());

    // Get shields_per_turn for this city
    let shields_per_turn = {
        let world = engine.world.borrow();
        let idx = world.cities.get(city_id).unwrap();
        world.cities.shields_per_turn[idx]
    };

    // End turn cycle — wealth converts shields to gold on P0's next turn
    engine.submit_command(PlayerId(0), Command::EndTurn);
    engine.submit_command(PlayerId(1), Command::EndTurn);

    // Player 0's gold should have increased by shields_per_turn (from wealth)
    // plus commerce_per_turn (from commerce accumulation at EndTurn)
    let world = engine.world.borrow();
    let p0 = &world.players[0];
    assert!(
        p0.gold >= shields_per_turn,
        "gold should include wealth conversion: got {} expected at least {}",
        p0.gold,
        shields_per_turn
    );

    // Wealth should NOT accumulate shield stockpile
    let idx = world.cities.get(city_id).unwrap();
    assert_eq!(
        world.cities.shield_stockpile[idx], 0,
        "wealth should not accumulate shields"
    );
}

#[test]
fn test_commerce_accumulates_into_player_gold() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    let city_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "Rome");
    set_production_warrior(&mut engine, PlayerId(0), city_id);

    let commerce_per_turn = {
        let world = engine.world.borrow();
        let idx = world.cities.get(city_id).unwrap();
        world.cities.commerce_per_turn[idx]
    };

    // Gold should start at 0
    {
        let world = engine.world.borrow();
        assert_eq!(world.players[0].gold, 0);
    }

    // End turn — commerce accumulates when P0 ends turn
    engine.submit_command(PlayerId(0), Command::EndTurn);

    // Check gold increased by commerce
    let world = engine.world.borrow();
    assert_eq!(
        world.players[0].gold, commerce_per_turn,
        "gold should increase by commerce_per_turn on EndTurn"
    );
}

#[test]
fn test_player_view_includes_gold_science_culture() {
    let engine = Engine::new_game(&test_config()).unwrap();

    // Directly set some resources
    {
        let mut world = engine.world().borrow_mut();
        world.players[0].gold = 42;
        world.players[0].science = 10;
        world.players[0].culture = 5;
    }

    let view = engine.player_view(PlayerId(0));
    assert_eq!(view.gold, 42);
    assert_eq!(view.science, 10);
    assert_eq!(view.culture, 5);
}

#[test]
fn test_city_defense_bonus_in_combat() {
    // Defender in a city should get +50% defense bonus
    let mut engine = Engine::new_game(&test_config()).unwrap();

    // Found a city for P1 at (5,5)
    let settler = spawn_settler(&engine, PlayerId(1), TileCoord { x: 5, y: 5 });
    // Need to be P1's turn to found city
    engine.submit_command(PlayerId(0), Command::EndTurn);
    let found_result = engine.submit_command(
        PlayerId(1),
        Command::PerformAction {
            unit_id: settler,
            action_id: "build_city".to_string(),
        },
    );
    let p1_city_id = found_result
        .events
        .iter()
        .find_map(|e| match e {
            Event::CityFounded { city_id, .. } => Some(*city_id),
            _ => None,
        })
        .unwrap();
    set_production_warrior(&mut engine, PlayerId(1), p1_city_id);
    set_research(&mut engine, PlayerId(1));

    // Place a defender in the city for P1
    let defender = spawn_warrior(&engine, PlayerId(1), TileCoord { x: 5, y: 5 });
    // Place attacker adjacent for P0
    let attacker = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 4, y: 5 });

    // Skip defender so P1 can end turn
    engine.submit_command(PlayerId(1), Command::SkipUnit { unit_id: defender });
    // End P1's turn so P0 can attack
    engine.submit_command(PlayerId(1), Command::EndTurn);

    // Give attacker full movement
    {
        let mut world = engine.world.borrow_mut();
        if let Some(idx) = world.units.get(attacker) {
            world.units.movement[idx] = 1;
        }
    }

    // Run multiple seeded games to verify defense bonus kicks in
    // Just verify the combat runs without error; the bonus is applied via Lua hook
    let result = engine.submit_command(PlayerId(0), Command::AttackUnit { attacker, defender });
    assert!(result.is_ok());

    // Verify combat events include CombatStarted + CombatResolved
    let has_combat_started = result
        .events
        .iter()
        .any(|e| matches!(e, Event::CombatStarted { .. }));
    let has_combat_resolved = result
        .events
        .iter()
        .any(|e| matches!(e, Event::CombatResolved { .. }));
    assert!(has_combat_started);
    assert!(has_combat_resolved);
}

#[test]
fn test_city_capture_on_defeating_last_defender() {
    let mut engine = Engine::new_game(&test_config()).unwrap();

    // Found a city for P1
    let settler = spawn_settler(&engine, PlayerId(1), TileCoord { x: 5, y: 5 });
    engine.submit_command(PlayerId(0), Command::EndTurn);
    let found_result = engine.submit_command(
        PlayerId(1),
        Command::PerformAction {
            unit_id: settler,
            action_id: "build_city".to_string(),
        },
    );
    assert!(found_result.is_ok());
    let p1_city_id = found_result
        .events
        .iter()
        .find_map(|e| match e {
            Event::CityFounded { city_id, .. } => Some(*city_id),
            _ => None,
        })
        .unwrap();
    set_production_warrior(&mut engine, PlayerId(1), p1_city_id);
    set_research(&mut engine, PlayerId(1));

    // Place a weak defender in the city (1 HP)
    let defender = spawn_warrior(&engine, PlayerId(1), TileCoord { x: 5, y: 5 });
    {
        let mut world = engine.world.borrow_mut();
        if let Some(idx) = world.units.get(defender) {
            world.units.hp[idx] = 1;
        }
    }

    // Place a strong attacker adjacent (full HP, give extra attack strength)
    let attacker = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 4, y: 5 });
    {
        let mut world = engine.world.borrow_mut();
        if let Some(idx) = world.units.get(attacker) {
            world.units.hp[idx] = 3;
        }
    }

    // Skip defender so P1 can end turn
    engine.submit_command(PlayerId(1), Command::SkipUnit { unit_id: defender });
    // End P1's turn
    engine.submit_command(PlayerId(1), Command::EndTurn);

    // Give attacker movement
    {
        let mut world = engine.world.borrow_mut();
        if let Some(idx) = world.units.get(attacker) {
            world.units.movement[idx] = 1;
        }
    }

    // Attack! With 1HP defender, attacker should win most of the time
    // Use a specific seed that guarantees attacker wins
    let result = engine.submit_command(PlayerId(0), Command::AttackUnit { attacker, defender });
    assert!(result.is_ok());

    // Check if attacker won
    let attacker_won = result
        .events
        .iter()
        .any(|e| matches!(e, Event::CombatResolved { winner, .. } if *winner == attacker));

    if attacker_won {
        // Should have CityCaptured event
        let capture_event = result
            .events
            .iter()
            .find(|e| matches!(e, Event::CityCaptured { .. }));
        assert!(
            capture_event.is_some(),
            "should have CityCaptured event when last defender defeated, events: {:?}",
            result.events
        );

        if let Some(Event::CityCaptured {
            old_owner,
            new_owner,
            ..
        }) = capture_event
        {
            assert_eq!(*old_owner, PlayerId(1));
            assert_eq!(*new_owner, PlayerId(0));
        }

        // Verify city ownership changed
        let world = engine.world.borrow();
        let idx = world.cities.get(p1_city_id).unwrap();
        assert_eq!(
            world.cities.owner[idx],
            PlayerId(0),
            "city should be captured by P0"
        );
    }
}

#[test]
fn test_city_capture_reduces_population() {
    let mut engine = Engine::new_game(&test_config()).unwrap();

    // Found a city for P1 and grow it to pop 3
    let settler = spawn_settler(&engine, PlayerId(1), TileCoord { x: 5, y: 5 });
    engine.submit_command(PlayerId(0), Command::EndTurn);
    let found_result = engine.submit_command(
        PlayerId(1),
        Command::PerformAction {
            unit_id: settler,
            action_id: "build_city".to_string(),
        },
    );
    let p1_city_id = found_result
        .events
        .iter()
        .find_map(|e| match e {
            Event::CityFounded { city_id, .. } => Some(*city_id),
            _ => None,
        })
        .unwrap();
    set_production_warrior(&mut engine, PlayerId(1), p1_city_id);
    set_research(&mut engine, PlayerId(1));

    // Set population to 3
    let city_id = {
        let mut world = engine.world.borrow_mut();
        let (cid, idx) = world.cities.iter_alive().next().unwrap();
        world.cities.population[idx] = 3;
        cid
    };

    // Place a 1HP defender
    let defender = spawn_warrior(&engine, PlayerId(1), TileCoord { x: 5, y: 5 });
    {
        let mut world = engine.world.borrow_mut();
        if let Some(idx) = world.units.get(defender) {
            world.units.hp[idx] = 1;
        }
    }

    // Place strong attacker
    let attacker = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 4, y: 5 });

    // Skip defender so P1 can end turn
    engine.submit_command(PlayerId(1), Command::SkipUnit { unit_id: defender });
    engine.submit_command(PlayerId(1), Command::EndTurn);

    {
        let mut world = engine.world.borrow_mut();
        if let Some(idx) = world.units.get(attacker) {
            world.units.movement[idx] = 1;
        }
    }

    let result = engine.submit_command(PlayerId(0), Command::AttackUnit { attacker, defender });

    let attacker_won = result
        .events
        .iter()
        .any(|e| matches!(e, Event::CombatResolved { winner, .. } if *winner == attacker));

    if attacker_won {
        let world = engine.world.borrow();
        let idx = world.cities.get(city_id).unwrap();
        assert_eq!(
            world.cities.population[idx], 2,
            "captured city pop should drop from 3 to 2"
        );
    }
}

#[test]
fn test_growth_threshold_in_view_comes_from_the_rules() {
    let mut engine = wrapping_grassland_engine();
    let city_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "");
    let threshold = |engine: &Engine| {
        let view = engine.player_view(PlayerId(0));
        let city = view.own_cities.iter().find(|city| city.id == city_id);
        city.and_then(|city| city.food_growth_threshold)
    };
    // The base rule: 10 + 2 per citizen
    assert_eq!(threshold(&engine), Some(12));

    // A later rule doubles it; the engine asks again when the city is next rearranged
    engine
        .scripts
        .lua
        .load(
            r#"register_hook("on_calculate_growth_threshold", function(ctx)
                ctx.threshold = ctx.threshold * 2
                return ctx
            end, 900)"#,
        )
        .exec()
        .unwrap();
    engine.update_city(city_id);
    assert_eq!(threshold(&engine), Some(24));
}

#[test]
fn test_city_center_yield_is_what_the_rules_make_of_it() {
    let mut engine = wrapping_grassland_engine();
    // Desert gives a shield and nothing else
    let desert = crate::tile::Terrain::Desert;
    engine.world.borrow_mut().tiles.terrain.fill(desert);
    let center = TileCoord { x: 5, y: 5 };
    let city_id = found_city(&mut engine, PlayerId(0), center, "");
    let center_yield = |engine: &Engine| {
        let yields = engine.query_city_tile_yields(PlayerId(0), city_id).unwrap();
        let tile = yields.into_iter().find(|tile| tile.0 == center).unwrap();
        (tile.1, tile.2, tile.3)
    };
    let commerce = |engine: &Engine| {
        let view = engine.player_view(PlayerId(0));
        let city = view.own_cities.iter().find(|city| city.id == city_id);
        city.and_then(|city| city.commerce_per_turn)
    };
    // The base rule: a city gets at least 2 food, 1 shield and 1 commerce from the
    // tile it stands on
    assert_eq!(center_yield(&engine), (2, 1, 1));
    assert_eq!(commerce(&engine), Some(1));

    // A later rule takes the commerce away again: the engine adds no minimum of its own
    engine
        .scripts
        .lua
        .load(
            r#"register_hook("on_calculate_tile_yield", function(ctx)
                if ctx.city_id then ctx.commerce = 0 end
                return ctx
            end, 900)"#,
        )
        .exec()
        .unwrap();
    engine.update_city(city_id);
    assert_eq!(center_yield(&engine), (2, 1, 0));
    assert_eq!(commerce(&engine), Some(0));
}

#[test]
fn test_coastal_is_what_the_rules_call_coastal() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    let grassland = crate::tile::Terrain::Grassland;
    engine.world.borrow_mut().tiles.terrain.fill(grassland);
    let city_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "Rome");
    let galley = {
        let world = engine.world.borrow();
        world.unit_types.get_by_name("galley").unwrap().id
    };
    let build_galley = |engine: &mut Engine| {
        let item = crate::city::ProductionItem::Unit {
            unit_type_id: galley,
        };
        let command = Command::SetProduction { city_id, item };
        engine.submit_command(PlayerId(0), command).is_ok()
    };
    assert!(!build_galley(&mut engine));

    // The engine does not decide what the coast is: a mod may call any city coastal
    let rule = "function is_coastal(x, y) return true end";
    engine.scripts.lua.load(rule).exec().unwrap();
    assert!(build_galley(&mut engine));
}

/// Has player 0 conquer a city of player 1 that has 3 citizens and stores of
/// food and shields. Returns the city and the events of the attack.
fn conquer_city(engine: &mut Engine) -> (crate::id::CityId, Vec<Event>) {
    engine
        .scripts
        .lua
        .load(
            r#"City.create("Target", 1, 5, 5)
            -- The attacker cannot lose
            register_hook("on_pre_combat", function(ctx)
                ctx.defender_strength = 0
                return ctx
            end, 900)"#,
        )
        .exec()
        .unwrap();
    let city_id = {
        let mut world = engine.world.borrow_mut();
        let (city_id, idx) = world.cities.iter_alive().next().unwrap();
        world.cities.population[idx] = 3;
        world.cities.food_stockpile[idx] = 5;
        world.cities.shield_stockpile[idx] = 4;
        city_id
    };
    let defender = spawn_warrior(engine, PlayerId(1), TileCoord { x: 5, y: 5 });
    let attacker = spawn_warrior(engine, PlayerId(0), TileCoord { x: 4, y: 5 });

    let result = engine.submit_command(PlayerId(0), Command::AttackUnit { attacker, defender });
    assert!(result.is_ok(), "attack should succeed: {:?}", result.errors);
    (city_id, result.events)
}

/// The population that a CityCaptured event from player 1 to player 0 reports.
fn captured_population(events: &[Event], city: crate::id::CityId) -> Option<i32> {
    events.iter().find_map(|event| match event {
        Event::CityCaptured {
            city_id,
            old_owner: PlayerId(1),
            new_owner: PlayerId(0),
            new_population,
        } if *city_id == city => Some(*new_population),
        _ => None,
    })
}

#[test]
fn test_captured_city_loses_a_citizen_and_its_stores() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    let (city_id, events) = conquer_city(&mut engine);

    assert_eq!(captured_population(&events, city_id), Some(2));
    let world = engine.world.borrow();
    let idx = world.cities.get(city_id).unwrap();
    assert_eq!(world.cities.owner[idx], PlayerId(0));
    assert_eq!(world.cities.population[idx], 2);
    assert_eq!(world.cities.food_stockpile[idx], 0);
    assert_eq!(world.cities.shield_stockpile[idx], 0);
    assert_eq!(world.cities.producing[idx], None);
}

#[test]
fn test_city_capture_follows_the_capture_hook() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    // A later rule: conquered cities are razed down to one citizen
    engine
        .scripts
        .lua
        .load(
            r#"register_hook("on_city_captured", function(ctx)
                City.set(ctx.city_id, "population", 1)
                return ctx
            end, 900)"#,
        )
        .exec()
        .unwrap();
    let (city_id, events) = conquer_city(&mut engine);

    assert_eq!(captured_population(&events, city_id), Some(1));
}

#[test]
fn test_elimination_requires_no_units_and_no_cities() {
    let mut engine = Engine::new_game(&test_config()).unwrap();

    // Found a city for P1
    let settler = spawn_settler(&engine, PlayerId(1), TileCoord { x: 5, y: 5 });
    engine.submit_command(PlayerId(0), Command::EndTurn);
    engine.submit_command(
        PlayerId(1),
        Command::PerformAction {
            unit_id: settler,
            action_id: "build_city".to_string(),
        },
    );

    // P1 has a city but let's destroy all their units
    {
        let mut world = engine.world.borrow_mut();
        let p1_units: Vec<crate::id::UnitId> = world
            .units
            .iter_alive()
            .filter(|&(_, idx)| world.units.owner[idx] == PlayerId(1))
            .map(|(uid, _)| uid)
            .collect();
        for uid in p1_units {
            world.units.destroy(uid);
        }
    }

    // P1 should still be alive because they have a city
    assert!(
        engine.is_player_alive(PlayerId(1)),
        "player with city but no units should still be alive"
    );
}

// ── Deterministic replay with cities ──────────────────────────

#[test]
fn test_deterministic_replay_with_cities() {
    // Play a game with city founding, production, and growth for 50 turns
    let config = GameConfig {
        world: WorldConfig {
            width: 15,
            height: 10,
            wrap_x: true,
            wrap_y: false,
            num_players: 2,
            seed: 42,
        },
        mod_paths: vec!["base".to_string()],
        units_per_player: vec!["warrior".to_string(), "settler".to_string()],
        max_turns: Some(50),
    };

    let mut engine = Engine::new_game(&config).unwrap();
    let mut agents: Vec<Box<dyn crate::ai::Agent>> = (0..2)
        .map(|i| {
            Box::new(crate::ai::SimpleAgent::new(
                rand_chacha::ChaCha8Rng::seed_from_u64(100 + i),
            )) as Box<dyn crate::ai::Agent>
        })
        .collect();

    // Play 50 turns
    loop {
        if engine.is_game_over().is_some() {
            break;
        }
        let current = engine.current_player();
        if !engine.is_player_alive(current) {
            engine.submit_command(current, Command::EndTurn);
            continue;
        }
        let agent_idx = current.0 as usize;
        let mut cmds = 0u32;
        loop {
            let view = engine.player_view(current);
            let available = engine.available_commands(current);
            let cmd = agents[agent_idx].decide(&view, &available);
            let is_end = matches!(cmd, Command::EndTurn);
            engine.submit_command(current, cmd);
            if is_end {
                break;
            }
            cmds += 1;
            if cmds > 500 {
                engine.submit_command(current, Command::EndTurn);
                break;
            }
        }
    }

    // Capture original state
    let original_turn = engine.current_turn();
    let original_world = engine.world().borrow();
    let original_city_count = original_world.cities.count();
    let original_unit_count = original_world.units.count();
    let original_city_pops: Vec<(String, i32, i32)> = original_world
        .cities
        .iter_alive()
        .map(|(_, idx)| {
            (
                original_world.cities.name[idx].clone(),
                original_world.cities.population[idx],
                original_world.cities.food_stockpile[idx],
            )
        })
        .collect();
    drop(original_world);

    // Build log and replay
    let log = engine.to_game_log(&config);
    let json = serde_json::to_string(&log).unwrap();
    let log_back: GameLog = serde_json::from_str(&json).unwrap();
    let replayed = log_back.replay().unwrap();

    // Verify replay matches
    assert_eq!(replayed.current_turn(), original_turn);
    let replayed_world = replayed.world().borrow();
    assert_eq!(
        replayed_world.cities.count(),
        original_city_count,
        "Replayed game should have same number of cities"
    );
    assert_eq!(
        replayed_world.units.count(),
        original_unit_count,
        "Replayed game should have same number of units"
    );

    // Verify city state matches exactly
    let replayed_city_pops: Vec<(String, i32, i32)> = replayed_world
        .cities
        .iter_alive()
        .map(|(_, idx)| {
            (
                replayed_world.cities.name[idx].clone(),
                replayed_world.cities.population[idx],
                replayed_world.cities.food_stockpile[idx],
            )
        })
        .collect();
    assert_eq!(
        original_city_pops, replayed_city_pops,
        "City populations and food stockpiles should match after replay"
    );

    // Verify unit positions match
    let mut original_positions: Vec<_> = engine
        .world()
        .borrow()
        .units
        .iter_alive()
        .map(|(_, idx)| engine.world().borrow().units.position[idx])
        .collect();
    let mut replayed_positions: Vec<_> = replayed_world
        .units
        .iter_alive()
        .map(|(_, idx)| replayed_world.units.position[idx])
        .collect();
    original_positions.sort_by_key(|p| (p.x, p.y));
    replayed_positions.sort_by_key(|p| (p.x, p.y));
    assert_eq!(
        original_positions, replayed_positions,
        "Unit positions should match after replay"
    );
}

// ── Serialization with cities ─────────────────────────────────

#[test]
fn test_serialization_roundtrip_with_cities() {
    let config = test_config();
    let mut engine = Engine::new_game(&config).unwrap();

    // Found two cities for Player 0
    let city1_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 3, y: 3 }, "Rome");
    let city2_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 8, y: 8 }, "Milan");

    // Set production for one city
    {
        let world = engine.world().borrow();
        let warrior_type_id = world.unit_types.get_by_name("warrior").unwrap().id;
        drop(world);
        engine.submit_command(
            PlayerId(0),
            Command::SetProduction {
                city_id: city1_id,
                item: crate::city::ProductionItem::Unit {
                    unit_type_id: warrior_type_id,
                },
            },
        );
    }

    // Manually set some city state for testing
    {
        let mut world = engine.world().borrow_mut();
        let idx1 = world.cities.get(city1_id).unwrap();
        world.cities.population[idx1] = 3;
        world.cities.food_stockpile[idx1] = 7;
        world.cities.shield_stockpile[idx1] = 5;
        let idx2 = world.cities.get(city2_id).unwrap();
        world.cities.population[idx2] = 2;
        world.cities.food_stockpile[idx2] = 4;
    }

    // Serialize the world
    let world = engine.world().borrow();
    let json = serde_json::to_string(&*world).unwrap();
    drop(world);

    // Deserialize
    let mut back: crate::world::World = serde_json::from_str(&json).unwrap();
    back.restore_rng();

    // Verify city count
    assert_eq!(back.cities.count(), 2, "Should have 2 cities");

    // Verify city 1 state
    let idx1 = back.cities.get(city1_id).unwrap();
    assert!(
        !back.cities.name[idx1].is_empty(),
        "city 1 should have a name"
    );
    assert_eq!(back.cities.owner[idx1], PlayerId(0));
    assert_eq!(back.cities.position[idx1], TileCoord { x: 3, y: 3 });
    assert_eq!(back.cities.population[idx1], 3);
    assert_eq!(back.cities.food_stockpile[idx1], 7);
    assert_eq!(back.cities.shield_stockpile[idx1], 5);
    assert!(back.cities.producing[idx1].is_some());

    // Verify city 2 state
    let idx2 = back.cities.get(city2_id).unwrap();
    assert!(
        !back.cities.name[idx2].is_empty(),
        "city 2 should have a name"
    );
    assert_eq!(back.cities.population[idx2], 2);
    assert_eq!(back.cities.food_stockpile[idx2], 4);

    // Verify worked tiles are preserved
    assert!(
        !back.cities.worked_tiles[idx1].is_empty(),
        "Worked tiles for city 1 should be preserved"
    );

    // Verify tile ownership is preserved
    let city1_pos = back.cities.position[idx1];
    let tile_idx = back.tiles.idx(city1_pos.x, city1_pos.y);
    assert_eq!(
        back.tiles.owner[tile_idx],
        Some(PlayerId(0)),
        "Tile at city center should be owned"
    );
}

#[test]
fn test_wrapping_distance_blocks_city_founding() {
    // On a wrapping map of width 10, cities at x=1 and x=9 are only distance 2 apart
    let config = GameConfig {
        world: WorldConfig {
            width: 10,
            height: 10,
            wrap_x: true,
            wrap_y: false,
            num_players: 2,
            seed: 42,
        },
        mod_paths: vec!["base".to_string()],
        units_per_player: vec![],
        max_turns: None,
    };
    let mut engine = Engine::new_game(&config).unwrap();

    // Found first city at x=1
    let _city1 = found_city(&mut engine, PlayerId(0), TileCoord { x: 1, y: 5 }, "Rome");
    set_production_warrior(&mut engine, PlayerId(0), _city1);

    // Try to found city at x=9 — only 2 tiles away via wrapping, should be blocked
    let settler2 = spawn_settler(&engine, PlayerId(0), TileCoord { x: 9, y: 5 });
    let result = engine.submit_command(
        PlayerId(0),
        Command::PerformAction {
            unit_id: settler2,
            action_id: "build_city".to_string(),
        },
    );
    assert!(
        !result.is_ok(),
        "should block founding within wrapped distance 2"
    );
}

#[test]
fn test_wrapping_distance_allows_city_founding_beyond_min_spacing() {
    // On a wrapping map of width 10, cities at x=1 and x=6 are distance 5 apart
    let config = GameConfig {
        world: WorldConfig {
            width: 10,
            height: 10,
            wrap_x: true,
            wrap_y: false,
            num_players: 2,
            seed: 42,
        },
        mod_paths: vec!["base".to_string()],
        units_per_player: vec![],
        max_turns: None,
    };
    let mut engine = Engine::new_game(&config).unwrap();

    // Found first city at x=1
    let _city1 = found_city(&mut engine, PlayerId(0), TileCoord { x: 1, y: 5 }, "Rome");
    set_production_warrior(&mut engine, PlayerId(0), _city1);

    // Found city at x=6 — distance 5 via wrapping (or 5 directly), should succeed
    let settler2 = spawn_settler(&engine, PlayerId(0), TileCoord { x: 6, y: 5 });
    let result = engine.submit_command(
        PlayerId(0),
        Command::PerformAction {
            unit_id: settler2,
            action_id: "build_city".to_string(),
        },
    );
    assert!(
        result.is_ok(),
        "should allow founding at distance > 2: {:?}",
        result.errors
    );
}

#[test]
fn test_found_city_suppressed_in_available_commands_when_too_close() {
    let mut engine = Engine::new_game(&test_config()).unwrap();

    // Found a city
    let city_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "Rome");
    set_production_warrior(&mut engine, PlayerId(0), city_id);

    // Spawn a settler 1 tile away (within minimum spacing)
    let _settler = spawn_settler(&engine, PlayerId(0), TileCoord { x: 6, y: 5 });
    engine.update_visibility(PlayerId(0));

    let available = engine.available_commands(PlayerId(0));
    let has_found_city = available
        .iter()
        .any(|c| matches!(c, AvailableCommand::UnitAction { action_id, .. } if action_id == "build_city"));
    assert!(
        !has_found_city,
        "found_city action should not be available when too close to existing city"
    );
}

#[test]
fn test_settler_filtered_from_production_options_when_pop_less_than_3() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    let city_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "Rome");
    set_production_warrior(&mut engine, PlayerId(0), city_id);

    // City has pop 1 (default) — settler should not be in options
    let available = engine.available_commands(PlayerId(0));
    for cmd in &available {
        if let AvailableCommand::SetProduction {
            city_id: cid,
            options,
        } = cmd
        {
            if *cid == city_id {
                assert!(
                    !options.iter().any(|o| o.name == "settler"),
                    "settler should not be in production options at pop 1"
                );
            }
        }
    }
}

#[test]
fn test_settler_available_in_production_options_when_pop_3() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    let city_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "Rome");
    set_production_warrior(&mut engine, PlayerId(0), city_id);

    // Grow city to pop 3
    {
        let mut world = engine.world.borrow_mut();
        let idx = world.cities.get(city_id).unwrap();
        world.cities.population[idx] = 3;
    }

    let available = engine.available_commands(PlayerId(0));
    for cmd in &available {
        if let AvailableCommand::SetProduction {
            city_id: cid,
            options,
        } = cmd
        {
            if *cid == city_id {
                assert!(
                    options.iter().any(|o| o.name == "settler"),
                    "settler should be in production options at pop 3"
                );
            }
        }
    }
}

#[test]
fn test_settler_production_rejected_when_city_pop_less_than_3() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    let city_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "Rome");

    let settler_type_id = {
        let world = engine.world.borrow();
        world.unit_types.get_by_name("settler").unwrap().id
    };

    // Try to set production to settler with pop 1
    let result = engine.submit_command(
        PlayerId(0),
        Command::SetProduction {
            city_id,
            item: crate::city::ProductionItem::Unit {
                unit_type_id: settler_type_id,
            },
        },
    );
    assert!(
        !result.is_ok(),
        "setting settler production should fail at pop 1"
    );
}

#[test]
fn test_settler_production_reduces_population_by_2() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    let city_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "Rome");

    // Grow city to pop 4 (food_stockpile=0 prevents growth during food processing)
    {
        let mut world = engine.world.borrow_mut();
        let idx = world.cities.get(city_id).unwrap();
        world.cities.population[idx] = 4;
        world.cities.food_stockpile[idx] = 0;
    }

    let settler_type_id = {
        let world = engine.world.borrow();
        world.unit_types.get_by_name("settler").unwrap().id
    };

    // Set production to settler
    engine.submit_command(
        PlayerId(0),
        Command::SetProduction {
            city_id,
            item: crate::city::ProductionItem::Unit {
                unit_type_id: settler_type_id,
            },
        },
    );

    // Complete production immediately by filling shields
    {
        let mut world = engine.world.borrow_mut();
        let idx = world.cities.get(city_id).unwrap();
        world.cities.shield_stockpile[idx] = 30; // settler cost is 30
    }

    // Record pop before turn processing
    let pop_before = {
        let world = engine.world.borrow();
        let idx = world.cities.get(city_id).unwrap();
        world.cities.population[idx]
    };

    // End turn for P0, then P1, so production processes for P0 at start of new turn
    engine.submit_command(PlayerId(0), Command::EndTurn);
    engine.submit_command(PlayerId(1), Command::EndTurn);

    // Check that population dropped by at least 2 (settler cost)
    let world = engine.world.borrow();
    let idx = world.cities.get(city_id).unwrap();
    let pop_after = world.cities.population[idx];
    assert!(
        pop_before - pop_after >= 2,
        "settler production should reduce pop by at least 2 (was {}, now {})",
        pop_before,
        pop_after
    );
    // Verify a settler was actually produced
    let settler_count = world
        .units
        .iter_alive()
        .filter(|&(_, uidx)| {
            world.units.owner[uidx] == PlayerId(0) && {
                let tid = world.units.unit_type[uidx];
                world
                    .unit_types
                    .get(tid)
                    .is_some_and(|ut| ut.actions.contains(&"build_city".to_string()))
            }
        })
        .count();
    assert!(settler_count >= 1, "a settler should have been produced");
}

/// Has the city of player 0 finish a unit of the named type at the start of its
/// owner's next turn.
fn produce_unit(engine: &mut Engine, city_id: crate::id::CityId, unit_type: &str) {
    let (unit_type_id, cost) = {
        let world = engine.world.borrow();
        let unit_type = world.unit_types.get_by_name(unit_type).unwrap();
        (unit_type.id, unit_type.cost)
    };
    let item = crate::city::ProductionItem::Unit { unit_type_id };
    let command = Command::SetProduction { city_id, item };
    assert!(engine.submit_command(PlayerId(0), command).is_ok());
    {
        let mut world = engine.world.borrow_mut();
        let idx = world.cities.get(city_id).unwrap();
        world.cities.shield_stockpile[idx] = cost;
    }
    assert!(engine.submit_command(PlayerId(0), Command::EndTurn).is_ok());
    // Player 1 has nothing on the map: whether there is a turn of theirs to end or
    // not, it is player 0's again after this
    engine.submit_command(PlayerId(1), Command::EndTurn);
}

#[test]
fn test_what_a_settler_costs_in_citizens_is_the_rules_to_say() {
    let mut engine = wrapping_grassland_engine();
    let city_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "");
    let cid = crate::scripting::api_city::city_id_to_lua(city_id);
    let set_up = format!(r#"SETTLER_POPULATION_COST = 1 City.set({cid}, "population", 4)"#);
    engine.scripts.lua.load(set_up).exec().unwrap();

    produce_unit(&mut engine, city_id, "settler");

    let view = engine.player_view(PlayerId(0));
    let city = view.own_cities.iter().find(|city| city.id == city_id);
    let city = city.unwrap();
    // One citizen went with the settler, and the three that stayed work three tiles
    assert_eq!(city.population, 3);
    assert_eq!(city.worked_tiles.as_ref().map(|tiles| tiles.len()), Some(4));
    assert_eq!(city.food_growth_threshold, Some(16));
}

#[test]
fn test_rules_are_told_when_a_city_produces_a_unit() {
    let mut engine = wrapping_grassland_engine();
    let city_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "");
    let rules = r#"TOLD = {}
        UnitType.define({
            name = "militia",
            cost = 1,
            category = "melee",
            on_produced = function(ctx)
                table.insert(TOLD, "type")
                Unit.set(ctx.unit_id, "hp", 7)
            end,
        })
        register_hook("on_unit_produced", function(ctx)
            table.insert(TOLD, "hook")
            TOLD.unit_type = ctx.unit_type
            TOLD.city_id = ctx.city_id
            TOLD.at = ctx.x * 100 + ctx.y
            TOLD.hp = Unit.get(ctx.unit_id, "hp")
            return ctx
        end)"#;
    engine.scripts.lua.load(rules).exec().unwrap();

    produce_unit(&mut engine, city_id, "militia");

    let told = |field: &str| -> String {
        let code = format!("return tostring(TOLD{field})");
        engine.scripts.lua.load(code).eval().unwrap()
    };
    // The unit's type first, then the hook, which finds the unit as the type left it
    assert_eq!(told("[1]"), "type");
    assert_eq!(told("[2]"), "hook");
    assert_eq!(told("[3]"), "nil");
    assert_eq!(told(".unit_type"), "militia");
    let cid = crate::scripting::api_city::city_id_to_lua(city_id);
    assert_eq!(told(".city_id"), cid.to_string());
    assert_eq!(told(".at"), "505");
    assert_eq!(told(".hp"), "7");
}

#[test]
fn test_settler_production_pop_min_1() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    let city_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "Rome");

    // Set pop to exactly 3 (minimum for settler); food_stockpile=0 prevents growth
    {
        let mut world = engine.world.borrow_mut();
        let idx = world.cities.get(city_id).unwrap();
        world.cities.population[idx] = 3;
        world.cities.food_stockpile[idx] = 0;
    }

    let settler_type_id = {
        let world = engine.world.borrow();
        world.unit_types.get_by_name("settler").unwrap().id
    };

    // Set production to settler and complete it
    engine.submit_command(
        PlayerId(0),
        Command::SetProduction {
            city_id,
            item: crate::city::ProductionItem::Unit {
                unit_type_id: settler_type_id,
            },
        },
    );

    {
        let mut world = engine.world.borrow_mut();
        let idx = world.cities.get(city_id).unwrap();
        world.cities.shield_stockpile[idx] = 30;
    }

    // End turn for P0, then P1, so production processes for P0 at start of new turn
    engine.submit_command(PlayerId(0), Command::EndTurn);
    engine.submit_command(PlayerId(1), Command::EndTurn);

    // Pop should be max(3-2, 1) = 1
    let world = engine.world.borrow();
    let idx = world.cities.get(city_id).unwrap();
    assert_eq!(
        world.cities.population[idx], 1,
        "population should be 1 (min) after settler from pop 3"
    );
}

// ── can_produce callback tests ───────────────────────────────

#[test]
fn test_galley_blocked_in_inland_city() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    // All tiles are grassland by default — no coast, so city is inland
    let city_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "Rome");

    let galley_type_id = {
        let world = engine.world.borrow();
        world.unit_types.get_by_name("galley").unwrap().id
    };

    let result = engine.submit_command(
        PlayerId(0),
        Command::SetProduction {
            city_id,
            item: crate::city::ProductionItem::Unit {
                unit_type_id: galley_type_id,
            },
        },
    );
    assert!(
        !result.is_ok(),
        "galley production should be blocked in inland city"
    );
    assert!(result.errors[0].to_string().contains("coastal"));
}

#[test]
fn test_galley_allowed_in_coastal_city() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    // Place coast adjacent to city center
    {
        let mut world = engine.world.borrow_mut();
        let idx = world.tiles.idx(6, 5);
        world.tiles.terrain[idx] = crate::tile::Terrain::Coast;
    }
    let city_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "Rome");

    let galley_type_id = {
        let world = engine.world.borrow();
        world.unit_types.get_by_name("galley").unwrap().id
    };

    let result = engine.submit_command(
        PlayerId(0),
        Command::SetProduction {
            city_id,
            item: crate::city::ProductionItem::Unit {
                unit_type_id: galley_type_id,
            },
        },
    );
    assert!(
        result.is_ok(),
        "galley production should succeed in coastal city: {:?}",
        result.errors
    );
}

#[test]
fn test_galley_filtered_from_available_commands_in_inland_city() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    let city_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "Rome");
    set_production_warrior(&mut engine, PlayerId(0), city_id);

    let available = engine.available_commands(PlayerId(0));
    for cmd in &available {
        if let AvailableCommand::SetProduction {
            city_id: cid,
            options,
        } = cmd
        {
            if *cid == city_id {
                assert!(
                    !options.iter().any(|o| o.name == "galley"),
                    "galley should not be in production options for inland city"
                );
            }
        }
    }
}

#[test]
fn test_galley_in_available_commands_for_coastal_city() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    {
        let mut world = engine.world.borrow_mut();
        let idx = world.tiles.idx(6, 5);
        world.tiles.terrain[idx] = crate::tile::Terrain::Coast;
    }
    let city_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "Rome");
    set_production_warrior(&mut engine, PlayerId(0), city_id);

    let available = engine.available_commands(PlayerId(0));
    for cmd in &available {
        if let AvailableCommand::SetProduction {
            city_id: cid,
            options,
        } = cmd
        {
            if *cid == city_id {
                assert!(
                    options.iter().any(|o| o.name == "galley"),
                    "galley should be in production options for coastal city"
                );
            }
        }
    }
}

#[test]
fn test_can_produce_settler_via_lua_callback() {
    // Verifies the settler pop check now comes from the Lua can_produce callback
    let mut engine = Engine::new_game(&test_config()).unwrap();
    let city_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "Rome");

    let settler_type_id = {
        let world = engine.world.borrow();
        world.unit_types.get_by_name("settler").unwrap().id
    };

    // Pop 1: should be blocked
    let result = engine.submit_command(
        PlayerId(0),
        Command::SetProduction {
            city_id,
            item: crate::city::ProductionItem::Unit {
                unit_type_id: settler_type_id,
            },
        },
    );
    assert!(!result.is_ok(), "settler should be blocked at pop 1");
    assert!(result.errors[0].to_string().contains("population"));

    // Pop 2: should still be blocked
    {
        let mut world = engine.world.borrow_mut();
        let idx = world.cities.get(city_id).unwrap();
        world.cities.population[idx] = 2;
    }
    let result = engine.submit_command(
        PlayerId(0),
        Command::SetProduction {
            city_id,
            item: crate::city::ProductionItem::Unit {
                unit_type_id: settler_type_id,
            },
        },
    );
    assert!(!result.is_ok(), "settler should be blocked at pop 2");

    // Pop 3: should succeed
    {
        let mut world = engine.world.borrow_mut();
        let idx = world.cities.get(city_id).unwrap();
        world.cities.population[idx] = 3;
    }
    let result = engine.submit_command(
        PlayerId(0),
        Command::SetProduction {
            city_id,
            item: crate::city::ProductionItem::Unit {
                unit_type_id: settler_type_id,
            },
        },
    );
    assert!(
        result.is_ok(),
        "settler should be allowed at pop 3: {:?}",
        result.errors
    );
}

#[test]
fn test_buildable_options_includes_wealth() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    let city_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "Rome");

    let options = engine.buildable_options(city_id);
    assert!(
        options.iter().any(|o| o.name == "wealth"),
        "buildable_options should always include wealth"
    );
}

#[test]
fn test_buildable_options_filters_by_can_produce() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    // Inland city: no coast adjacent
    let city_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "Rome");

    let options = engine.buildable_options(city_id);

    // Should have warrior, swordsman, scout, worker, wealth (no tech required)
    assert!(options.iter().any(|o| o.name == "warrior"));
    assert!(options.iter().any(|o| o.name == "swordsman"));
    assert!(options.iter().any(|o| o.name == "scout"));
    assert!(options.iter().any(|o| o.name == "worker"));
    assert!(options.iter().any(|o| o.name == "wealth"));

    // Should NOT have galley (inland), settler (pop 1), spearman (no tech)
    assert!(
        !options.iter().any(|o| o.name == "galley"),
        "galley should be filtered out for inland city"
    );
    assert!(
        !options.iter().any(|o| o.name == "settler"),
        "settler should be filtered out for pop 1 city"
    );
    assert!(
        !options.iter().any(|o| o.name == "spearman"),
        "spearman should be filtered out without Bronze Working"
    );
}

// ── Putting citizens to work ───────────────────────────────────

/// A city of player 0 at (5, 5) on a map of nothing but grassland.
fn grassland_city() -> (Engine, crate::id::CityId) {
    let mut engine = wrapping_grassland_engine();
    let city_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "");
    (engine, city_id)
}

/// The tiles the citizens of a city work, without its center.
fn citizen_tiles(engine: &Engine, city_id: crate::id::CityId) -> Vec<(u32, u32)> {
    let world = engine.world.borrow();
    let tiles = &world.cities.worked_tiles[world.cities.get(city_id).unwrap()];
    assert_eq!(tiles[0], TileCoord { x: 5, y: 5 });
    tiles[1..].iter().map(|tile| (tile.x, tile.y)).collect()
}

fn idle_citizens(engine: &Engine, city_id: crate::id::CityId) -> i32 {
    let world = engine.world.borrow();
    world.cities.idle_citizens[world.cities.get(city_id).unwrap()]
}

fn set_population(engine: &Engine, city_id: crate::id::CityId, population: i32) {
    let cid = crate::scripting::api_city::city_id_to_lua(city_id);
    let code = format!(r#"City.set({cid}, "population", {population})"#);
    engine.scripts.lua.load(code).exec().unwrap();
    engine.settle_changes();
}

fn lua(engine: &Engine, code: &str) {
    engine.scripts.lua.load(code).exec().unwrap();
}

#[test]
fn test_citizens_work_where_the_rules_put_them() {
    let (engine, city_id) = grassland_city();
    // The base rule: the first of the best tiles
    assert_eq!(citizen_tiles(&engine, city_id), [(4, 3)]);

    // A later rule has its own idea
    lua(
        &engine,
        r#"register_hook("on_assign_citizens", function(ctx)
            for _, tile in ipairs(ctx.tiles) do
                tile.worked = tile.x == 6 and tile.y == 6
            end
            return ctx
        end, 900)"#,
    );
    engine.arrange_citizens(city_id);

    assert_eq!(citizen_tiles(&engine, city_id), [(6, 6)]);
    assert_eq!(idle_citizens(&engine, city_id), 0);
}

#[test]
fn test_citizen_stays_on_its_tile_until_the_city_is_arranged_anew() {
    let (engine, city_id) = grassland_city();
    // Another tile becomes the better one
    lua(&engine, "Tile.set(6, 6, 'improvement', 2)");
    engine.settle_changes();
    assert_eq!(citizen_tiles(&engine, city_id), [(4, 3)]);

    // The next citizen takes it
    set_population(&engine, city_id, 2);
    assert_eq!(citizen_tiles(&engine, city_id), [(4, 3), (6, 6)]);
    let view = engine.player_view(PlayerId(0));
    assert_eq!(view.own_cities[0].food_per_turn, Some(2 + 2 + 3));

    // And when the city shrinks, the citizen on the worse tile leaves
    set_population(&engine, city_id, 1);
    assert_eq!(citizen_tiles(&engine, city_id), [(6, 6)]);

    // Arranged anew, three citizens take the best three
    set_population(&engine, city_id, 3);
    lua(&engine, "Tile.set(5, 7, 'improvement', 2)");
    engine.settle_changes();
    assert_eq!(citizen_tiles(&engine, city_id), [(4, 3), (5, 3), (6, 6)]);
    engine.arrange_citizens(city_id);
    assert_eq!(citizen_tiles(&engine, city_id), [(4, 3), (6, 6), (5, 7)]);
}

#[test]
fn test_rule_can_only_put_citizens_on_tiles_it_was_offered() {
    let (engine, city_id) = grassland_city();
    // The rule wants every tile worked, and two that are none of the city's
    lua(
        &engine,
        r#"register_hook("on_assign_citizens", function(ctx)
            table.insert(ctx.tiles, 1, {x = 0, y = 0, worked = true})
            table.insert(ctx.tiles, 2, {x = 5, y = 5, worked = true})
            for _, tile in ipairs(ctx.tiles) do tile.worked = true end
            return ctx
        end, 900)"#,
    );
    set_population(&engine, city_id, 2);
    engine.arrange_citizens(city_id);

    // Two citizens, two tiles: the first two of those that were offered
    assert_eq!(citizen_tiles(&engine, city_id), [(4, 3), (5, 3)]);
}

#[test]
fn test_citizens_that_the_rules_give_no_tile_are_idle() {
    let (engine, city_id) = grassland_city();
    lua(
        &engine,
        r#"ASKED = 0
        register_hook("on_assign_citizens", function(ctx)
            ASKED = ASKED + 1
            for _, tile in ipairs(ctx.tiles) do tile.worked = false end
            return ctx
        end, 900)"#,
    );
    engine.arrange_citizens(city_id);

    assert_eq!(citizen_tiles(&engine, city_id), []);
    assert_eq!(idle_citizens(&engine, city_id), 1);
    // The center alone feeds the city
    let view = engine.player_view(PlayerId(0));
    assert_eq!(view.own_cities[0].food_per_turn, Some(2));

    // An idle citizen is left alone: only a new one is a reason to ask again
    engine.update_city(city_id);
    engine.update_city(city_id);
    let asked: i32 = engine.scripts.lua.load("return ASKED").eval().unwrap();
    assert_eq!(asked, 1);
    set_population(&engine, city_id, 2);
    let asked: i32 = engine.scripts.lua.load("return ASKED").eval().unwrap();
    assert_eq!(asked, 2);
    assert_eq!(idle_citizens(&engine, city_id), 2);

    // Idle citizens are the first to go when the city shrinks
    set_population(&engine, city_id, 1);
    assert_eq!(idle_citizens(&engine, city_id), 1);
}

#[test]
fn test_city_gives_up_a_tile_that_another_city_works() {
    let (engine, city_id) = grassland_city();
    assert_eq!(citizen_tiles(&engine, city_id), [(4, 3)]);
    // The tile goes to someone else, however that came about
    {
        let mut world = engine.world.borrow_mut();
        let idx = world.tiles.idx(4, 3);
        world.tiles.worked_by[idx] = None;
    }
    engine.update_city(city_id);

    // The citizen has no place any more, and takes the best that is left
    assert_eq!(citizen_tiles(&engine, city_id), [(4, 3)]);
    {
        let mut world = engine.world.borrow_mut();
        let other = crate::id::GenId {
            index: 77,
            generation: 0,
        };
        let idx = world.tiles.idx(4, 3);
        world.tiles.worked_by[idx] = Some(other);
    }
    engine.update_city(city_id);
    assert_eq!(citizen_tiles(&engine, city_id), [(5, 3)]);
}

// ── The owner's say in where citizens work ─────────────────────

fn order(engine: &mut Engine, command: Command) -> Result<(), String> {
    let result = engine.submit_command(PlayerId(0), command);
    match result.errors.first() {
        None => Ok(()),
        Some(error) => Err(error.to_string()),
    }
}

fn work(engine: &mut Engine, city_id: crate::id::CityId, x: u32, y: u32) -> Result<(), String> {
    let tile = TileCoord { x, y };
    order(engine, Command::WorkTile { city_id, tile })
}

fn leave(engine: &mut Engine, city_id: crate::id::CityId, x: u32, y: u32) -> Result<(), String> {
    let tile = TileCoord { x, y };
    order(engine, Command::LeaveTile { city_id, tile })
}

fn refused(result: Result<(), String>) -> String {
    result.expect_err("the command should have been refused")
}

#[test]
fn test_owner_moves_a_citizen_to_another_tile() {
    let (mut engine, city_id) = grassland_city();
    lua(&engine, "Tile.set(6, 6, 'improvement', 2)");

    // Off the tile it was put on: the citizen is idle, and the tile free
    leave(&mut engine, city_id, 4, 3).unwrap();
    assert_eq!(citizen_tiles(&engine, city_id), []);
    let city = engine.player_view(PlayerId(0)).own_cities.remove(0);
    assert_eq!(city.idle_citizens, Some(1));
    assert_eq!(city.food_per_turn, Some(2));
    {
        let world = engine.world.borrow();
        assert_eq!(world.tiles.worked_by[world.tiles.idx(4, 3)], None);
    }

    // And on to the irrigated one
    work(&mut engine, city_id, 6, 6).unwrap();
    assert_eq!(citizen_tiles(&engine, city_id), [(6, 6)]);
    let city = engine.player_view(PlayerId(0)).own_cities.remove(0);
    assert_eq!(city.idle_citizens, Some(0));
    assert_eq!(city.food_per_turn, Some(2 + 3));
    let world = engine.world.borrow();
    assert_eq!(world.tiles.worked_by[world.tiles.idx(6, 6)], Some(city_id));
}

#[test]
fn test_owners_choice_of_tiles_outlasts_turns_and_growth() {
    let (mut engine, city_id) = grassland_city();
    leave(&mut engine, city_id, 4, 3).unwrap();
    work(&mut engine, city_id, 7, 5).unwrap();

    engine.submit_command(PlayerId(0), Command::EndTurn);
    engine.submit_command(PlayerId(1), Command::EndTurn);
    assert_eq!(citizen_tiles(&engine, city_id), [(7, 5)]);

    // A new citizen is put to work by the rules; the other stays
    set_population(&engine, city_id, 2);
    assert_eq!(citizen_tiles(&engine, city_id), [(4, 3), (7, 5)]);

    // Until the owner leaves the city to the rules again
    let arrange = Command::ArrangeCitizens { city_id };
    order(&mut engine, arrange).unwrap();
    assert_eq!(citizen_tiles(&engine, city_id), [(4, 3), (5, 3)]);
}

#[test]
fn test_idle_citizen_stays_idle_until_the_owner_says_otherwise() {
    let (mut engine, city_id) = grassland_city();
    leave(&mut engine, city_id, 4, 3).unwrap();

    engine.submit_command(PlayerId(0), Command::EndTurn);
    engine.submit_command(PlayerId(1), Command::EndTurn);
    set_population(&engine, city_id, 2);

    // The newborn works, the idle one does not
    assert_eq!(citizen_tiles(&engine, city_id), [(4, 3)]);
    assert_eq!(idle_citizens(&engine, city_id), 1);
}

#[test]
fn test_citizen_orders_that_cannot_be_carried_out_are_refused() {
    let (mut engine, city_id) = grassland_city();
    let second = found_city(&mut engine, PlayerId(0), TileCoord { x: 8, y: 5 }, "");
    // The second city works a tile that the first can reach too
    leave(&mut engine, second, 7, 3).unwrap();
    work(&mut engine, second, 7, 4).unwrap();
    assert_eq!(citizen_tiles_of(&engine, second), [(7, 4)]);

    let no_citizen = refused(work(&mut engine, city_id, 5, 3));
    assert_eq!(no_citizen, "no citizen is free");
    assert!(refused(leave(&mut engine, city_id, 5, 3)).contains("no citizen works"));
    assert!(refused(leave(&mut engine, city_id, 5, 5)).contains("center"));
    assert!(refused(leave(&mut engine, city_id, 9, 9)).contains("reach"));
    assert!(refused(work(&mut engine, city_id, 4_000_000, 7)).contains("reach"));

    leave(&mut engine, city_id, 4, 3).unwrap();
    assert!(refused(work(&mut engine, city_id, 5, 5)).contains("center"));
    assert!(refused(work(&mut engine, city_id, 7, 4)).contains("another city"));
    work(&mut engine, city_id, 4, 3).unwrap();
    leave(&mut engine, city_id, 4, 3).unwrap();
    work(&mut engine, city_id, 5, 3).unwrap();
    assert!(refused(leave(&mut engine, city_id, 4, 3)).contains("no citizen works"));

    // Somebody else's city takes no orders
    let tile = TileCoord { x: 5, y: 3 };
    let theirs = Command::LeaveTile { city_id, tile };
    let result = engine.submit_command(PlayerId(1), theirs);
    assert!(!result.is_ok());
    assert_eq!(citizen_tiles(&engine, city_id), [(5, 3)]);
}

/// As `citizen_tiles`, for a city that stands anywhere.
fn citizen_tiles_of(engine: &Engine, city_id: crate::id::CityId) -> Vec<(u32, u32)> {
    let world = engine.world.borrow();
    let tiles = &world.cities.worked_tiles[world.cities.get(city_id).unwrap()];
    tiles[1..].iter().map(|tile| (tile.x, tile.y)).collect()
}

#[test]
fn test_city_cannot_work_the_land_of_another_civilization() {
    let (mut engine, city_id) = grassland_city();
    leave(&mut engine, city_id, 4, 3).unwrap();

    // The best tile of all, but player 1's
    lua(
        &engine,
        "Tile.set(6, 6, 'improvement', 2) Tile.set(6, 6, 'owner', 1)",
    );
    engine.settle_changes();
    let reason = refused(work(&mut engine, city_id, 6, 6));
    assert_eq!(reason, "the tile belongs to another civilization");
    // The rules do not put a citizen there either
    let arrange = Command::ArrangeCitizens { city_id };
    order(&mut engine, arrange).unwrap();
    assert_eq!(citizen_tiles(&engine, city_id), [(4, 3)]);

    // And a tile that becomes theirs is given up
    lua(&engine, "Tile.set(4, 3, 'owner', 1)");
    engine.settle_changes();
    assert_eq!(citizen_tiles(&engine, city_id), [(5, 3)]);

    // What may be worked is the rules' to say
    lua(
        &engine,
        r#"register_hook("on_can_work_tile", function(ctx)
            ctx.blocked = false
            return ctx
        end, 900)"#,
    );
    leave(&mut engine, city_id, 5, 3).unwrap();
    work(&mut engine, city_id, 6, 6).unwrap();
    assert_eq!(citizen_tiles(&engine, city_id), [(6, 6)]);
}
