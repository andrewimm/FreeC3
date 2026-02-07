//! Integration test: programmatic game session.
//!
//! Tests the full game loop through the Engine API: spawn units, move,
//! block on insufficient movement, end turns, verify resets, move again.

use oc3_core::engine::{Engine, GameConfig};
use oc3_core::id::GenId;
use oc3_core::protocol::{Command, Event, GameError};
use oc3_core::types::{PlayerId, TileCoord};
use oc3_core::world::WorldConfig;

fn game_config() -> GameConfig {
    GameConfig {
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
    }
}

/// Spawn a warrior for a player at the given position.
fn spawn_warrior(engine: &Engine, owner: PlayerId, pos: TileCoord) -> GenId {
    let mut world = engine.world().borrow_mut();
    let wid = world.unit_types.get_by_name("warrior").unwrap().id;
    let template = world.unit_types.get(wid).unwrap().clone();
    world.units.spawn(wid, owner, pos, &template)
}

#[test]
fn test_programmatic_game() {
    let mut engine = Engine::new_game(&game_config()).unwrap();

    // ── Spawn warriors ──
    let p0_warrior = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 0, y: 0 });
    let p1_warrior = spawn_warrior(&engine, PlayerId(1), TileCoord { x: 9, y: 9 });

    // ── Player 0: move to (1,0) ──
    let result = engine.submit_command(
        PlayerId(0),
        Command::MoveUnit {
            unit_id: p0_warrior,
            destination: TileCoord { x: 1, y: 0 },
        },
    );
    assert!(result.is_ok(), "move should succeed");
    match &result.events[0] {
        Event::UnitMoved {
            unit_id,
            from,
            to,
            movement_left,
        } => {
            assert_eq!(*unit_id, p0_warrior);
            assert_eq!(*from, TileCoord { x: 0, y: 0 });
            assert_eq!(*to, TileCoord { x: 1, y: 0 });
            assert_eq!(*movement_left, 0);
        }
        other => panic!("expected UnitMoved, got {:?}", other),
    }

    // ── Player 0: try to move to (2,0) — should fail (no movement left) ──
    let result = engine.submit_command(
        PlayerId(0),
        Command::MoveUnit {
            unit_id: p0_warrior,
            destination: TileCoord { x: 2, y: 0 },
        },
    );
    assert!(!result.is_ok(), "move should fail — no movement left");
    assert_eq!(result.errors[0], GameError::NotEnoughMovement);

    // ── Player 0: EndTurn ──
    let result = engine.submit_command(PlayerId(0), Command::EndTurn);
    assert!(result.is_ok());
    match &result.events[0] {
        Event::TurnStarted { player, turn } => {
            assert_eq!(*player, PlayerId(1));
            assert_eq!(*turn, 1);
        }
        other => panic!("expected TurnStarted, got {:?}", other),
    }

    // ── Player 1: EndTurn — wraps to new turn ──
    let result = engine.submit_command(PlayerId(1), Command::EndTurn);
    assert!(result.is_ok());
    match &result.events[0] {
        Event::TurnStarted { player, turn } => {
            assert_eq!(*player, PlayerId(0));
            assert_eq!(*turn, 2);
        }
        other => panic!("expected TurnStarted, got {:?}", other),
    }

    // ── Player 0: verify movement is reset ──
    {
        let world = engine.world().borrow();
        let idx = world.units.get(p0_warrior).unwrap();
        // Movement uses integer-thirds: 1 movement point = 3 internal units
        assert_eq!(
            world.units.movement[idx], 3,
            "movement should be reset to max_movement (1 * MOVEMENT_SCALE = 3)"
        );
        assert!(!world.units.has_moved[idx], "has_moved should be reset");
    }

    // ── Player 0: move to (2,0) — now works ──
    let result = engine.submit_command(
        PlayerId(0),
        Command::MoveUnit {
            unit_id: p0_warrior,
            destination: TileCoord { x: 2, y: 0 },
        },
    );
    assert!(result.is_ok(), "move should succeed after turn reset");
    match &result.events[0] {
        Event::UnitMoved { to, .. } => {
            assert_eq!(*to, TileCoord { x: 2, y: 0 });
        }
        other => panic!("expected UnitMoved, got {:?}", other),
    }

    // ── Verify final positions ──
    {
        let world = engine.world().borrow();
        let idx0 = world.units.get(p0_warrior).unwrap();
        assert_eq!(world.units.position[idx0], TileCoord { x: 2, y: 0 });

        let idx1 = world.units.get(p1_warrior).unwrap();
        assert_eq!(world.units.position[idx1], TileCoord { x: 9, y: 9 });
    }

    // ── Verify fog of war was updated ──
    {
        let world = engine.world().borrow();
        // Player 0 should see tiles around (2,0)
        assert_eq!(
            world.tiles.get_visibility(PlayerId(0), 2, 0),
            oc3_core::tile::Visibility::Visible
        );
        assert_eq!(
            world.tiles.get_visibility(PlayerId(0), 3, 0),
            oc3_core::tile::Visibility::Visible
        );
    }

    // ── Verify event log ──
    // Commands logged: move(1,0), move_fail(2,0), endturn, endturn, move(2,0)
    assert_eq!(engine.event_log.len(), 5);
}
