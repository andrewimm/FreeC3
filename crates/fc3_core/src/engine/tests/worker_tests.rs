use super::*;
use crate::protocol::Command;
use crate::tile::Terrain;
use crate::types::{ImprovementId, TileCoord};

fn spawn_worker(engine: &Engine, owner: PlayerId, pos: TileCoord) -> GenId {
    let mut world = engine.world.borrow_mut();
    let wid = world.unit_types.get_by_name("worker").unwrap().id;
    world.spawn_unit(wid, owner, pos).unwrap()
}

/// Helper: end turns for both players to advance one full round.
/// Skips all units for both players before ending their turns.
fn advance_one_round(engine: &mut Engine) {
    // Skip all P0 units that need handling
    skip_all_units(engine, PlayerId(0));
    let r = engine.submit_command(PlayerId(0), Command::EndTurn);
    assert!(r.is_ok(), "P0 EndTurn should succeed: {:?}", r.errors);
    // Skip all P1 units that need handling
    skip_all_units(engine, PlayerId(1));
    let r = engine.submit_command(PlayerId(1), Command::EndTurn);
    assert!(r.is_ok(), "P1 EndTurn should succeed: {:?}", r.errors);
}

/// Helper: skip all units with remaining movement for a player.
fn skip_all_units(engine: &mut Engine, player: PlayerId) {
    loop {
        let uids: Vec<GenId> = {
            let world = engine.world.borrow();
            world
                .units
                .iter_alive()
                .filter(|&(_, idx)| {
                    world.units.owner[idx] == player
                        && world.units.movement[idx] > 0
                        && !world.units.fortified[idx]
                        && !world.units.skipped[idx]
                        && world.units.current_action[idx].is_none()
                })
                .map(|(uid, _)| uid)
                .collect()
        };
        if uids.is_empty() {
            break;
        }
        for uid in uids {
            engine.submit_command(player, Command::SkipUnit { unit_id: uid });
        }
    }
}

// ── Build Road ─────────────────────────────────────────────────

#[test]
fn test_worker_builds_road() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    let pos = TileCoord { x: 5, y: 5 };

    // Ensure the tile is grassland with no road
    {
        let mut world = engine.world.borrow_mut();
        let idx = world.tiles.idx(pos.x, pos.y);
        world.tiles.terrain[idx] = Terrain::Grassland;
        world.tiles.road_level[idx] = 0;
    }

    let worker_id = spawn_worker(&engine, PlayerId(0), pos);
    // Need a unit for P1 so the game doesn't end
    spawn_warrior(&engine, PlayerId(1), TileCoord { x: 9, y: 9 });
    engine.update_visibility(PlayerId(0));
    engine.update_visibility(PlayerId(1));

    // Start building road (2-turn action)
    let result = engine.submit_command(
        PlayerId(0),
        Command::PerformAction {
            unit_id: worker_id,
            action_id: "build_road".to_string(),
        },
    );
    assert!(
        result.is_ok(),
        "build_road should start: {:?}",
        result.errors
    );

    // After 1 round: action in progress, not yet complete
    advance_one_round(&mut engine);
    {
        let world = engine.world.borrow();
        let idx = world.tiles.idx(pos.x, pos.y);
        assert_eq!(
            world.tiles.road_level[idx], 0,
            "road should not be built yet after 1 round"
        );
    }

    // After 2nd round: action completes
    advance_one_round(&mut engine);
    {
        let world = engine.world.borrow();
        let idx = world.tiles.idx(pos.x, pos.y);
        assert_eq!(
            world.tiles.road_level[idx], 1,
            "road should be built after 2 rounds"
        );
    }

    // Worker should still be alive (not consumed)
    {
        let world = engine.world.borrow();
        assert!(
            world.units.get(worker_id).is_some(),
            "worker should still be alive after building road"
        );
    }
}

// ── Build Mine ─────────────────────────────────────────────────

#[test]
fn test_worker_builds_mine_on_hill() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    let pos = TileCoord { x: 5, y: 5 };

    {
        let mut world = engine.world.borrow_mut();
        let idx = world.tiles.idx(pos.x, pos.y);
        world.tiles.terrain[idx] = Terrain::Hill;
        world.tiles.improvement[idx] = None;
    }

    let worker_id = spawn_worker(&engine, PlayerId(0), pos);
    spawn_warrior(&engine, PlayerId(1), TileCoord { x: 9, y: 9 });
    engine.update_visibility(PlayerId(0));
    engine.update_visibility(PlayerId(1));

    let result = engine.submit_command(
        PlayerId(0),
        Command::PerformAction {
            unit_id: worker_id,
            action_id: "build_mine".to_string(),
        },
    );
    assert!(
        result.is_ok(),
        "build_mine should start: {:?}",
        result.errors
    );

    // 3-turn action: need 3 rounds
    advance_one_round(&mut engine);
    advance_one_round(&mut engine);
    {
        let world = engine.world.borrow();
        let idx = world.tiles.idx(pos.x, pos.y);
        assert_eq!(
            world.tiles.improvement[idx], None,
            "mine should not be built yet after 2 rounds"
        );
    }

    advance_one_round(&mut engine);
    {
        let world = engine.world.borrow();
        let idx = world.tiles.idx(pos.x, pos.y);
        assert_eq!(
            world.tiles.improvement[idx],
            Some(ImprovementId(1)),
            "mine should be built after 3 rounds"
        );
    }

    // Worker should still be alive
    {
        let world = engine.world.borrow();
        assert!(
            world.units.get(worker_id).is_some(),
            "worker survives mine building"
        );
    }
}

// ── Build Irrigation ───────────────────────────────────────────

#[test]
fn test_worker_builds_irrigation_on_grassland() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    let pos = TileCoord { x: 5, y: 5 };

    {
        let mut world = engine.world.borrow_mut();
        let idx = world.tiles.idx(pos.x, pos.y);
        world.tiles.terrain[idx] = Terrain::Grassland;
        world.tiles.improvement[idx] = None;
    }

    let worker_id = spawn_worker(&engine, PlayerId(0), pos);
    spawn_warrior(&engine, PlayerId(1), TileCoord { x: 9, y: 9 });
    engine.update_visibility(PlayerId(0));
    engine.update_visibility(PlayerId(1));

    let result = engine.submit_command(
        PlayerId(0),
        Command::PerformAction {
            unit_id: worker_id,
            action_id: "build_irrigation".to_string(),
        },
    );
    assert!(
        result.is_ok(),
        "build_irrigation should start: {:?}",
        result.errors
    );

    // 3-turn action
    advance_one_round(&mut engine);
    advance_one_round(&mut engine);
    advance_one_round(&mut engine);

    {
        let world = engine.world.borrow();
        let idx = world.tiles.idx(pos.x, pos.y);
        assert_eq!(
            world.tiles.improvement[idx],
            Some(ImprovementId(2)),
            "irrigation should be built after 3 rounds"
        );
    }

    // Worker should still be alive
    {
        let world = engine.world.borrow();
        assert!(
            world.units.get(worker_id).is_some(),
            "worker survives irrigation building"
        );
    }
}

// ── Validation: blocked conditions ─────────────────────────────

#[test]
fn test_build_road_blocked_on_ocean() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    let pos = TileCoord { x: 5, y: 5 };

    {
        let mut world = engine.world.borrow_mut();
        let idx = world.tiles.idx(pos.x, pos.y);
        world.tiles.terrain[idx] = Terrain::Ocean;
    }

    let worker_id = spawn_worker(&engine, PlayerId(0), pos);
    engine.update_visibility(PlayerId(0));

    let result = engine.submit_command(
        PlayerId(0),
        Command::PerformAction {
            unit_id: worker_id,
            action_id: "build_road".to_string(),
        },
    );
    assert!(!result.is_ok(), "build_road should be blocked on ocean");
}

#[test]
fn test_build_road_blocked_on_existing_road() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    let pos = TileCoord { x: 5, y: 5 };

    {
        let mut world = engine.world.borrow_mut();
        let idx = world.tiles.idx(pos.x, pos.y);
        world.tiles.terrain[idx] = Terrain::Grassland;
        world.tiles.road_level[idx] = 1;
    }

    let worker_id = spawn_worker(&engine, PlayerId(0), pos);
    engine.update_visibility(PlayerId(0));

    let result = engine.submit_command(
        PlayerId(0),
        Command::PerformAction {
            unit_id: worker_id,
            action_id: "build_road".to_string(),
        },
    );
    assert!(
        !result.is_ok(),
        "build_road should be blocked when road already exists"
    );
}

#[test]
fn test_build_mine_blocked_on_non_hill() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    let pos = TileCoord { x: 5, y: 5 };

    {
        let mut world = engine.world.borrow_mut();
        let idx = world.tiles.idx(pos.x, pos.y);
        world.tiles.terrain[idx] = Terrain::Grassland;
    }

    let worker_id = spawn_worker(&engine, PlayerId(0), pos);
    engine.update_visibility(PlayerId(0));

    let result = engine.submit_command(
        PlayerId(0),
        Command::PerformAction {
            unit_id: worker_id,
            action_id: "build_mine".to_string(),
        },
    );
    assert!(
        !result.is_ok(),
        "build_mine should be blocked on non-hill terrain"
    );
}

#[test]
fn test_build_irrigation_blocked_on_hill() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    let pos = TileCoord { x: 5, y: 5 };

    {
        let mut world = engine.world.borrow_mut();
        let idx = world.tiles.idx(pos.x, pos.y);
        world.tiles.terrain[idx] = Terrain::Hill;
    }

    let worker_id = spawn_worker(&engine, PlayerId(0), pos);
    engine.update_visibility(PlayerId(0));

    let result = engine.submit_command(
        PlayerId(0),
        Command::PerformAction {
            unit_id: worker_id,
            action_id: "build_irrigation".to_string(),
        },
    );
    assert!(
        !result.is_ok(),
        "build_irrigation should be blocked on hill"
    );
}

#[test]
fn test_build_irrigation_blocked_on_mountain() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    let pos = TileCoord { x: 5, y: 5 };

    {
        let mut world = engine.world.borrow_mut();
        let idx = world.tiles.idx(pos.x, pos.y);
        world.tiles.terrain[idx] = Terrain::Mountain;
    }

    let worker_id = spawn_worker(&engine, PlayerId(0), pos);
    engine.update_visibility(PlayerId(0));

    let result = engine.submit_command(
        PlayerId(0),
        Command::PerformAction {
            unit_id: worker_id,
            action_id: "build_irrigation".to_string(),
        },
    );
    assert!(
        !result.is_ok(),
        "build_irrigation should be blocked on mountain"
    );
}

// ── Yield bonuses ──────────────────────────────────────────────

#[test]
fn test_mine_yields_plus_one_shield() {
    let engine = Engine::new_game(&test_config()).unwrap();

    // Set a hill tile without improvement
    {
        let mut world = engine.world.borrow_mut();
        let idx = world.tiles.idx(3, 3);
        world.tiles.terrain[idx] = Terrain::Hill;
        world.tiles.improvement[idx] = None;
    }
    let base_yield = engine.calculate_tile_yield(3, 3);

    // Add a mine
    {
        let mut world = engine.world.borrow_mut();
        let idx = world.tiles.idx(3, 3);
        world.tiles.improvement[idx] = Some(ImprovementId(1));
    }
    let mine_yield = engine.calculate_tile_yield(3, 3);

    assert_eq!(
        mine_yield.1,
        base_yield.1 + 1,
        "mine should add +1 shield: base={}, mine={}",
        base_yield.1,
        mine_yield.1
    );
    assert_eq!(mine_yield.0, base_yield.0, "mine should not change food");
}

#[test]
fn test_irrigation_yields_plus_one_food() {
    let engine = Engine::new_game(&test_config()).unwrap();

    // Set a grassland tile without improvement
    {
        let mut world = engine.world.borrow_mut();
        let idx = world.tiles.idx(3, 3);
        world.tiles.terrain[idx] = Terrain::Grassland;
        world.tiles.improvement[idx] = None;
    }
    let base_yield = engine.calculate_tile_yield(3, 3);

    // Add irrigation
    {
        let mut world = engine.world.borrow_mut();
        let idx = world.tiles.idx(3, 3);
        world.tiles.improvement[idx] = Some(ImprovementId(2));
    }
    let irr_yield = engine.calculate_tile_yield(3, 3);

    assert_eq!(
        irr_yield.0,
        base_yield.0 + 1,
        "irrigation should add +1 food: base={}, irrigation={}",
        base_yield.0,
        irr_yield.0
    );
    assert_eq!(
        irr_yield.1, base_yield.1,
        "irrigation should not change shields"
    );
}

// ── Tile.set improvement from Lua ──────────────────────────────

#[test]
fn test_tile_set_improvement_from_lua() {
    let engine = Engine::new_game(&test_config()).unwrap();

    // Verify Tile.set works for improvement
    let result: bool = engine
        .scripts
        .lua
        .load("return Tile.set(4, 4, 'improvement', 1)")
        .eval()
        .unwrap();
    assert!(result, "Tile.set improvement should return true");

    {
        let world = engine.world.borrow();
        let idx = world.tiles.idx(4, 4);
        assert_eq!(world.tiles.improvement[idx], Some(ImprovementId(1)));
    }

    // Set to nil to clear
    let result: bool = engine
        .scripts
        .lua
        .load("return Tile.set(4, 4, 'improvement', nil)")
        .eval()
        .unwrap();
    assert!(result, "Tile.set improvement nil should return true");

    {
        let world = engine.world.borrow();
        let idx = world.tiles.idx(4, 4);
        assert_eq!(world.tiles.improvement[idx], None);
    }
}

// ── What changes during a turn counts at once ──────────────────

/// A map of grassland with a city of player 0 in the middle, and a unit for
/// player 1 so that the game goes on.
fn engine_with_city() -> (Engine, crate::id::CityId) {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    let grassland = Terrain::Grassland;
    engine.world.borrow_mut().tiles.terrain.fill(grassland);
    let city_id = found_city(&mut engine, PlayerId(0), TileCoord { x: 5, y: 5 }, "");
    spawn_warrior(&engine, PlayerId(1), TileCoord { x: 9, y: 9 });
    (engine, city_id)
}

/// What player 0 is shown of their city.
fn own_city(engine: &Engine, city_id: crate::id::CityId) -> crate::protocol::CitySnapshot {
    let view = engine.player_view(PlayerId(0));
    let city = view.own_cities.into_iter().find(|city| city.id == city_id);
    city.unwrap()
}

fn run_lua(engine: &Engine, code: &str) {
    engine.scripts.lua.load(code).exec().unwrap();
}

#[test]
fn test_irrigation_feeds_the_city_from_the_turn_it_is_finished() {
    let (mut engine, city_id) = engine_with_city();
    let field = own_city(&engine, city_id).worked_tiles.unwrap()[1];
    let worker = spawn_worker(&engine, PlayerId(0), field);
    engine.update_visibility(PlayerId(0));
    let action_id = "build_irrigation".to_string();
    let irrigate = Command::PerformAction {
        unit_id: worker,
        action_id,
    };
    assert!(engine.submit_command(PlayerId(0), irrigate).is_ok());

    let irrigated = |engine: &Engine| {
        let world = engine.world.borrow();
        world.tiles.improvement[world.tiles.idx(field.x, field.y)].is_some()
    };
    for _ in 0..10 {
        if irrigated(&engine) {
            break;
        }
        advance_one_round(&mut engine);
    }
    assert!(irrigated(&engine));

    // The city is said to yield what its tiles yield now, the irrigated one among them
    let tiles = engine.query_city_tile_yields(PlayerId(0), city_id).unwrap();
    assert!(tiles.contains(&(field, 3, 1, 0)));
    let food: i32 = tiles.iter().map(|tile| tile.1).sum();
    assert_eq!(own_city(&engine, city_id).food_per_turn, Some(food));
}

#[test]
fn test_road_is_cheaper_to_enter_from_the_moment_it_is_built() {
    let (engine, _) = engine_with_city();
    let (from, to) = (TileCoord { x: 1, y: 1 }, TileCoord { x: 2, y: 1 });
    let warrior = spawn_warrior(&engine, PlayerId(0), from);
    let warrior_type = {
        let world = engine.world.borrow();
        world.units.unit_type[world.units.get(warrior).unwrap()]
    };
    let cost = |engine: &Engine| engine.tile_cost(warrior, warrior_type, from, to);
    // A road is of use from a tile that has one, as the warrior's does
    run_lua(&engine, "Tile.set(1, 1, 'road_level', 1)");
    engine.settle_changes();
    assert_eq!(cost(&engine), 3);

    run_lua(&engine, "Tile.set(2, 1, 'road_level', 1)");

    // Both before the engine has taken note of the change and after
    assert_eq!(cost(&engine), 1);
    engine.settle_changes();
    assert_eq!(cost(&engine), 1);
}

#[test]
fn test_city_changed_by_a_rule_is_up_to_date_after_the_command() {
    let (mut engine, city_id) = engine_with_city();
    let warrior = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 1, y: 1 });
    // A rule that makes a city of 3 whenever a unit is skipped
    let cid = crate::scripting::api_city::city_id_to_lua(city_id);
    let rule = format!(
        r#"register_hook("on_unit_skipped", function(ctx)
            City.set({cid}, "population", 3)
            return ctx
        end)"#
    );
    run_lua(&engine, &rule);
    assert_eq!(own_city(&engine, city_id).food_growth_threshold, Some(12));

    let skip = Command::SkipUnit { unit_id: warrior };
    assert!(engine.submit_command(PlayerId(0), skip).is_ok());

    let city = own_city(&engine, city_id);
    assert_eq!(city.population, 3);
    // Three citizens work three tiles besides the center, and need more food to grow
    assert_eq!(city.worked_tiles.map(|tiles| tiles.len()), Some(4));
    assert_eq!(city.food_per_turn, Some(8));
    assert_eq!(city.food_growth_threshold, Some(16));
}

#[test]
fn test_city_yields_follow_its_buildings_and_the_rules_of_the_day() {
    let (mut engine, city_id) = engine_with_city();
    let cid = crate::scripting::api_city::city_id_to_lua(city_id);
    run_lua(
        &engine,
        r#"FOOD_BONUS = 0
        register_hook("on_calculate_city_yields", function(ctx)
            if City.has_building(ctx.city_id, "granary") then
                ctx.shields = ctx.shields + 5
            end
            ctx.food = ctx.food + FOOD_BONUS
            return ctx
        end)"#,
    );
    let before = own_city(&engine, city_id);

    run_lua(&engine, &format!(r#"City.add_building({cid}, "granary")"#));
    engine.settle_changes();
    let with_granary = own_city(&engine, city_id);
    assert_eq!(
        with_granary.shields_per_turn,
        before.shields_per_turn.map(|shields| shields + 5)
    );

    // What the engine cannot see change, it asks about again when the owner's turn starts
    run_lua(&engine, "FOOD_BONUS = 3");
    advance_one_round(&mut engine);
    let next_turn = own_city(&engine, city_id);
    assert!(next_turn.food_per_turn >= before.food_per_turn.map(|food| food + 3));
}

// ── Rivers ──────────────────────────────────────────────────────────────────────

#[test]
fn test_tile_beside_a_river_yields_more_commerce() {
    let (mut engine, city_id) = engine_with_city();
    let field = own_city(&engine, city_id).worked_tiles.unwrap()[1];
    let before = engine.calculate_tile_yield(field.x, field.y);
    let commerce_before = own_city(&engine, city_id).commerce_per_turn.unwrap();

    // A river along one edge of the field: the field and the tile across the edge
    // gain, and no other
    run_lua(
        &engine,
        &format!(
            "Tile.setRiver({}, {}, 'north_east', true)",
            field.x, field.y
        ),
    );
    let after = engine.calculate_tile_yield(field.x, field.y);
    assert_eq!(after, (before.0, before.1, before.2 + 1));
    let across = engine.calculate_tile_yield(field.x, field.y - 1);
    let beyond = engine.calculate_tile_yield(field.x, field.y - 2);
    assert_eq!(across.2, beyond.2 + 1);

    // The city that works the field has the commerce from its owner's next command
    let unit = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 1, y: 1 });
    let fortify = Command::FortifyUnit { unit_id: unit };
    assert!(engine.submit_command(PlayerId(0), fortify).is_ok());
    let commerce_after = own_city(&engine, city_id).commerce_per_turn.unwrap();
    assert_eq!(commerce_after, commerce_before + 1);

    // A second river along the same tile adds nothing more
    run_lua(
        &engine,
        &format!(
            "Tile.setRiver({}, {}, 'south_west', true)",
            field.x, field.y
        ),
    );
    assert_eq!(engine.calculate_tile_yield(field.x, field.y), after);
}

#[test]
fn test_what_a_river_is_worth_is_the_rules_to_say() {
    let (engine, city_id) = engine_with_city();
    let field = own_city(&engine, city_id).worked_tiles.unwrap()[1];
    let before = engine.calculate_tile_yield(field.x, field.y);
    run_lua(
        &engine,
        &format!(
            "RIVER_COMMERCE = 3; Tile.setRiver({}, {}, 'north_west', true)",
            field.x, field.y
        ),
    );
    let after = engine.calculate_tile_yield(field.x, field.y);
    assert_eq!(after.2, before.2 + 3);

    // A mod's own rule sees the river and can make of it what it likes
    run_lua(
        &engine,
        r#"register_hook("on_calculate_tile_yield", function(ctx)
            if ctx.river then ctx.food = ctx.food + 2 end
            return ctx
        end, 900)"#,
    );
    let fed = engine.calculate_tile_yield(field.x, field.y);
    assert_eq!(fed, (after.0 + 2, after.1, after.2));
}
