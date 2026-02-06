use oc3_core::engine::{Engine, GameConfig};
use oc3_core::protocol::{Command, Event};
use oc3_core::types::{PlayerId, TileCoord};
use oc3_core::world::WorldConfig;

fn main() {
    println!("OpenC3 headless client v{}", oc3_core::version());
    println!("Running a simple scripted game...\n");

    let config = GameConfig {
        world: WorldConfig {
            width: 10,
            height: 10,
            wrap_x: false,
            num_players: 2,
            seed: 42,
        },
        mod_paths: vec!["base".to_string()],
        units_per_player: vec![],
        max_turns: None,
    };

    let mut engine = Engine::new_game(&config).unwrap();
    println!("Game started: 10x10 map, 2 players, seed 42");

    // Spawn warriors
    let p0_warrior = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 2, y: 2 });
    let p1_warrior = spawn_warrior(&engine, PlayerId(1), TileCoord { x: 4, y: 2 });
    println!("Spawned P0 warrior at (2,2) and P1 warrior at (4,2)");

    // Turn 1: P0 moves toward P1
    println!("\n--- Turn 1 ---");
    let result = engine.submit_command(
        PlayerId(0),
        Command::MoveUnit {
            unit_id: p0_warrior,
            destination: TileCoord { x: 3, y: 2 },
        },
    );
    print_events(&result.events);
    engine.submit_command(PlayerId(0), Command::EndTurn);

    // P1 fortifies
    engine.submit_command(
        PlayerId(1),
        Command::FortifyUnit {
            unit_id: p1_warrior,
        },
    );
    println!("P1 warrior fortifies");
    engine.submit_command(PlayerId(1), Command::EndTurn);

    // Turn 2: P0 attacks P1
    println!("\n--- Turn 2 ---");
    let result = engine.submit_command(
        PlayerId(0),
        Command::AttackUnit {
            attacker: p0_warrior,
            defender: p1_warrior,
        },
    );
    print_events(&result.events);

    // Report outcome
    let world = engine.world().borrow();
    let p0_alive = world.units.is_alive(p0_warrior);
    let p1_alive = world.units.is_alive(p1_warrior);

    println!("\n--- Result ---");
    if p0_alive {
        let idx = world.units.get(p0_warrior).unwrap();
        println!(
            "P0 warrior survived with {}/{} HP at ({},{})",
            world.units.hp[idx],
            world.units.max_hp[idx],
            world.units.position[idx].x,
            world.units.position[idx].y,
        );
    }
    if p1_alive {
        let idx = world.units.get(p1_warrior).unwrap();
        println!(
            "P1 warrior survived with {}/{} HP at ({},{})",
            world.units.hp[idx],
            world.units.max_hp[idx],
            world.units.position[idx].x,
            world.units.position[idx].y,
        );
    }
    if !p0_alive {
        println!("P0 warrior was destroyed");
    }
    if !p1_alive {
        println!("P1 warrior was destroyed");
    }

    println!(
        "\nGame complete. {} commands logged.",
        engine.event_log.len()
    );
}

fn spawn_warrior(engine: &Engine, owner: PlayerId, pos: TileCoord) -> oc3_core::id::GenId {
    let mut world = engine.world().borrow_mut();
    let wid = world.unit_types.get_by_name("warrior").unwrap().id;
    let template = world.unit_types.get(wid).unwrap().clone();
    world.units.spawn(wid, owner, pos, &template)
}

fn print_events(events: &[Event]) {
    for event in events {
        match event {
            Event::UnitMoved {
                from,
                to,
                movement_left,
                ..
            } => {
                println!(
                    "  UnitMoved: ({},{}) -> ({},{}) [movement left: {movement_left}]",
                    from.x, from.y, to.x, to.y
                );
            }
            Event::CombatStarted { tile, .. } => {
                println!("  Combat at ({},{})", tile.x, tile.y);
            }
            Event::CombatRound {
                round,
                attacker_hp,
                defender_hp,
            } => {
                println!("  Round {round}: attacker HP={attacker_hp}, defender HP={defender_hp}");
            }
            Event::CombatResolved { winner_hp, .. } => {
                println!("  Combat resolved, winner HP={winner_hp}");
            }
            Event::UnitDestroyed { at, .. } => {
                println!("  Unit destroyed at ({},{})", at.x, at.y);
            }
            Event::TurnStarted { player, turn } => {
                println!("  Turn {turn} started for player {}", player.0);
            }
            _ => {}
        }
    }
}
