use super::*;
use crate::protocol::{Event, UnitSupport};

const ROME: TileCoord = TileCoord { x: 5, y: 5 };

/// Spawns warriors for a player next to Rome and fortifies them, so that the
/// player can end the turn.
fn garrison(engine: &mut Engine, player: PlayerId, count: usize) -> Vec<GenId> {
    let warriors: Vec<GenId> = (0..count)
        .map(|_| spawn_warrior(engine, player, TileCoord { x: 5, y: 6 }))
        .collect();
    for &unit_id in &warriors {
        let result = engine.submit_command(player, Command::FortifyUnit { unit_id });
        assert!(result.is_ok(), "fortify failed: {:?}", result.errors);
    }
    warriors
}

fn gold(engine: &Engine, player: PlayerId) -> i32 {
    engine.world.borrow().players[player.0 as usize].gold
}

fn unit_count(engine: &Engine, player: PlayerId) -> usize {
    let world = engine.world.borrow();
    let units = world.units.iter_alive();
    units
        .filter(|&(_, idx)| world.units.owner[idx] == player)
        .count()
}

/// The commerce of the player's cities, which is what a turn brings in.
fn income(engine: &Engine, player: PlayerId) -> i32 {
    engine.world.borrow().commerce_and_maintenance(player).0
}

#[test]
fn test_players_start_under_despotism() {
    let engine = Engine::new_game(&test_config()).unwrap();
    for player in [PlayerId(0), PlayerId(1)] {
        let view = engine.player_view(player);
        assert_eq!(view.government.as_deref(), Some("despotism"));
        assert_eq!(view.government_name.as_deref(), Some("Despotism"));
    }
}

#[test]
fn test_without_rules_there_is_no_government_and_units_cost_nothing() {
    let engine = Engine::new_game(&_test_config_no_mods()).unwrap();
    let view = engine.player_view(PlayerId(0));
    assert_eq!(view.government, None);
    assert_eq!(view.government_name, None);
    assert_eq!(view.unit_support, UnitSupport::default());
}

#[test]
fn test_a_city_keeps_four_units_for_nothing_under_despotism() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    found_city(&mut engine, PlayerId(0), ROME, "Rome");

    garrison(&mut engine, PlayerId(0), 4);
    let support = engine.player_view(PlayerId(0)).unit_support;
    assert_eq!(
        support,
        UnitSupport {
            units: 4,
            free: 4,
            cost: 0
        }
    );

    garrison(&mut engine, PlayerId(0), 2);
    let support = engine.player_view(PlayerId(0)).unit_support;
    assert_eq!(
        support,
        UnitSupport {
            units: 6,
            free: 4,
            cost: 2
        }
    );
    // The other player has none of this
    let other = engine.player_view(PlayerId(1)).unit_support;
    assert_eq!(other, UnitSupport::default());
}

#[test]
fn test_every_city_keeps_units_of_its_own() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    found_city(&mut engine, PlayerId(0), TileCoord { x: 2, y: 2 }, "Rome");
    found_city(&mut engine, PlayerId(0), TileCoord { x: 7, y: 7 }, "Veii");
    garrison(&mut engine, PlayerId(0), 9);

    let support = engine.player_view(PlayerId(0)).unit_support;
    assert_eq!(
        support,
        UnitSupport {
            units: 9,
            free: 8,
            cost: 1
        }
    );
}

#[test]
fn test_a_player_without_a_city_pays_nothing_for_its_units() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    garrison(&mut engine, PlayerId(0), 3);

    let support = engine.player_view(PlayerId(0)).unit_support;
    assert_eq!(
        support,
        UnitSupport {
            units: 3,
            free: 3,
            cost: 0
        }
    );
}

#[test]
fn test_unit_support_is_counted_anew_when_a_settler_founds_a_city() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    garrison(&mut engine, PlayerId(0), 5);
    // The settler is the sixth unit, and is gone when the city stands
    found_city(&mut engine, PlayerId(0), ROME, "Rome");

    let support = engine.player_view(PlayerId(0)).unit_support;
    assert_eq!(
        support,
        UnitSupport {
            units: 5,
            free: 4,
            cost: 1
        }
    );
}

#[test]
fn test_settlements_are_towns_cities_and_metropolises_by_population() {
    let engine = Engine::new_game(&test_config()).unwrap();
    let sizes: String = engine
        .scripts
        .lua
        .load(
            r#"
            local sizes = {}
            for _, population in ipairs({1, 6, 7, 12, 13, 30}) do
                sizes[#sizes + 1] = settlement_size(population)
            end
            return table.concat(sizes, " ")
            "#,
        )
        .eval()
        .unwrap();
    assert_eq!(sizes, "town town city city metropolis metropolis");
}

#[test]
fn test_a_government_says_how_many_units_each_size_of_settlement_keeps() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    let city_id = found_city(&mut engine, PlayerId(0), ROME, "Rome");
    engine
        .scripts
        .lua
        .load(
            r#"
            Government.define({
                id = "monarchy",
                name = "Monarchy",
                free_units = {town = 2, city = 5, metropolis = 8},
                unit_cost = 3,
            })
            Government.set(0, "monarchy")
            "#,
        )
        .exec()
        .unwrap();
    garrison(&mut engine, PlayerId(0), 6);

    let view = engine.player_view(PlayerId(0));
    assert_eq!(view.government_name.as_deref(), Some("Monarchy"));
    assert_eq!(
        view.unit_support,
        UnitSupport {
            units: 6,
            free: 2,
            cost: 12
        }
    );

    // The town grows into a city
    {
        let mut world = engine.world.borrow_mut();
        let idx = world.cities.get(city_id).unwrap();
        world.cities.population[idx] = 7;
    }
    engine.update_city(city_id);
    assert_eq!(
        engine.player_view(PlayerId(0)).unit_support,
        UnitSupport {
            units: 6,
            free: 5,
            cost: 3
        }
    );
}

#[test]
fn test_unit_support_is_paid_from_the_treasury_at_the_end_of_the_turn() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    found_city(&mut engine, PlayerId(0), ROME, "Rome");
    garrison(&mut engine, PlayerId(0), 6);
    engine.world.borrow_mut().players[0].gold = 20;

    let income = income(&engine, PlayerId(0));
    assert_eq!(engine.player_view(PlayerId(0)).gold_per_turn, income - 2);

    let result = engine.submit_command(PlayerId(0), Command::EndTurn);
    assert!(result.is_ok(), "{:?}", result.errors);
    assert_eq!(gold(&engine, PlayerId(0)), 20 + income - 2);
    assert!(!result
        .events
        .iter()
        .any(|e| matches!(e, Event::TreasuryEmpty { .. })));
}

#[test]
fn test_an_empty_treasury_costs_the_player_its_cheapest_unit() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    found_city(&mut engine, PlayerId(0), ROME, "Rome");
    let income = income(&engine, PlayerId(0)) as usize;
    // Three more units than the city keeps and the income pays for
    let warriors = garrison(&mut engine, PlayerId(0), 4 + income + 2);
    let swordsman = spawn_unit_by_name(&engine, "swordsman", PlayerId(0), ROME);
    engine.submit_command(PlayerId(0), Command::FortifyUnit { unit_id: swordsman });

    let result = engine.submit_command(PlayerId(0), Command::EndTurn);
    assert!(result.is_ok(), "{:?}", result.errors);

    let shortfall = result.events.iter().find_map(|e| match e {
        Event::TreasuryEmpty { player, shortfall } => Some((*player, *shortfall)),
        _ => None,
    });
    assert_eq!(shortfall, Some((PlayerId(0), 3)));
    // The newest of the warriors goes: they are cheaper than the swordsman
    let disbanded: Vec<GenId> = result
        .events
        .iter()
        .filter_map(|e| match e {
            Event::UnitDisbanded { unit_id, .. } => Some(*unit_id),
            _ => None,
        })
        .collect();
    assert_eq!(disbanded, [*warriors.last().unwrap()]);
    assert_eq!(unit_count(&engine, PlayerId(0)), warriors.len());
    assert!(engine.world.borrow().units.is_alive(swordsman));
    // The debt is not carried
    assert_eq!(gold(&engine, PlayerId(0)), 0);
    // What the units cost is counted anew at once: one less to pay for
    let cost = engine.player_view(PlayerId(0)).unit_support.cost;
    assert_eq!(cost, income as i32 + 2);
}

#[test]
fn test_an_empty_treasury_costs_a_building_before_a_unit() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    let city_id = found_city(&mut engine, PlayerId(0), ROME, "Rome");
    {
        let mut world = engine.world.borrow_mut();
        let idx = world.cities.get(city_id).unwrap();
        world.cities.buildings[idx].push("granary".to_string());
    }
    let income = income(&engine, PlayerId(0)) as usize;
    let warriors = garrison(&mut engine, PlayerId(0), 4 + income);

    let result = engine.submit_command(PlayerId(0), Command::EndTurn);
    assert!(result.is_ok(), "{:?}", result.errors);

    // The granary's maintenance is what could not be paid
    let lost: Vec<&str> = result
        .events
        .iter()
        .filter_map(|e| match e {
            Event::BuildingRemoved { building_id, .. } => Some(building_id.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(lost, ["granary"]);
    assert!(!result
        .events
        .iter()
        .any(|e| matches!(e, Event::UnitDisbanded { .. })));
    assert_eq!(unit_count(&engine, PlayerId(0)), warriors.len());
    let world = engine.world.borrow();
    let idx = world.cities.get(city_id).unwrap();
    // The palace costs nothing to maintain, and stays
    assert_eq!(world.cities.buildings[idx], ["palace"]);
    assert_eq!(world.players[0].gold, 0);
}

#[test]
fn test_a_treasury_that_can_pay_loses_nothing() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    found_city(&mut engine, PlayerId(0), ROME, "Rome");
    let income = income(&engine, PlayerId(0)) as usize;
    let warriors = garrison(&mut engine, PlayerId(0), 4 + income + 3);
    engine.world.borrow_mut().players[0].gold = 3;

    let result = engine.submit_command(PlayerId(0), Command::EndTurn);
    assert!(result.is_ok(), "{:?}", result.errors);
    assert_eq!(gold(&engine, PlayerId(0)), 0);
    assert_eq!(unit_count(&engine, PlayerId(0)), warriors.len());
    assert!(!result
        .events
        .iter()
        .any(|e| matches!(e, Event::TreasuryEmpty { .. })));
}
