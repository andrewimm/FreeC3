use super::*;

#[test]
fn test_combat_basic_warrior_vs_warrior() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    // Place warriors adjacent on grassland
    let attacker = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });
    let defender = spawn_warrior(&engine, PlayerId(1), TileCoord { x: 5, y: 6 });

    let result = engine.submit_command(PlayerId(0), attack_on(&engine, attacker, defender));
    assert!(result.is_ok(), "combat should succeed: {:?}", result.errors);

    // Should have CombatStarted, some CombatRound(s), CombatResolved, UnitDestroyed
    let has_combat_started = result
        .events
        .iter()
        .any(|e| matches!(e, Event::CombatStarted { .. }));
    let has_combat_resolved = result
        .events
        .iter()
        .any(|e| matches!(e, Event::CombatResolved { .. }));
    let has_unit_destroyed = result
        .events
        .iter()
        .any(|e| matches!(e, Event::UnitDestroyed { .. }));
    assert!(has_combat_started, "should have CombatStarted event");
    assert!(has_combat_resolved, "should have CombatResolved event");
    assert!(has_unit_destroyed, "should have UnitDestroyed event");

    // One unit should be dead, one alive
    let world = engine.world.borrow();
    let attacker_alive = world.units.is_alive(attacker);
    let defender_alive = world.units.is_alive(defender);
    assert!(
            attacker_alive != defender_alive,
            "exactly one unit should survive: attacker_alive={attacker_alive}, defender_alive={defender_alive}"
        );

    // Winner should be alive with valid HP
    if attacker_alive {
        let idx = world.units.get(attacker).unwrap();
        assert!(
            world.units.hp[idx] > 0 && world.units.hp[idx] <= world.units.max_hp[idx],
            "winner should have valid HP"
        );
        // Attacker movement should be 0
        assert_eq!(
            world.units.movement[idx], 0,
            "attacker movement should be 0 after combat"
        );
    }
}

#[test]
fn test_combat_attacker_moves_to_defender_tile_on_win() {
    // Use a seed where we know the outcome. We'll try and verify the
    // winner occupies the defender's former tile.
    let config = test_config();
    let mut engine = Engine::new_game(&config).unwrap();
    let attacker = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });
    let defender = spawn_warrior(&engine, PlayerId(1), TileCoord { x: 5, y: 6 });
    let defender_pos = TileCoord { x: 5, y: 6 };

    let result = engine.submit_command(PlayerId(0), attack_on(&engine, attacker, defender));
    assert!(result.is_ok());

    let world = engine.world.borrow();
    if world.units.is_alive(attacker) {
        // Attacker won — should be at defender's old position
        let idx = world.units.get(attacker).unwrap();
        assert_eq!(
            world.units.position[idx], defender_pos,
            "victorious attacker should move to defender's tile"
        );
    }
    // If defender won, attacker is dead — that's also valid
}

#[test]
fn test_combat_terrain_defense_bonus_hill() {
    // Run many combats: attacker on grassland vs defender on hill.
    // Defender should win significantly more often due to +50% defense.
    let mut defender_wins = 0;
    for seed in 100..200 {
        let config = GameConfig {
            world: WorldConfig {
                width: 10,
                height: 10,
                wrap_x: true,
                wrap_y: false,
                num_players: 2,
                seed,
            },
            mod_paths: vec!["base".to_string()],
            units_per_player: vec![],
            max_turns: None,
            difficulty: None,
            human_players: Vec::new(),
        };
        let mut engine = Engine::new_game(&config).unwrap();
        // Set defender tile to Hill
        {
            let mut world = engine.world.borrow_mut();
            let idx = world.tiles.idx(5, 6);
            world.tiles.terrain[idx] = crate::tile::Terrain::Hill;
        }
        let attacker = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });
        let defender = spawn_warrior(&engine, PlayerId(1), TileCoord { x: 5, y: 6 });

        engine.submit_command(PlayerId(0), attack_on(&engine, attacker, defender));

        let world = engine.world.borrow();
        if world.units.is_alive(defender) {
            defender_wins += 1;
        }
    }
    // With 1.0 atk vs 1.5 def, defender should win ~60% or more.
    assert!(
        defender_wins > 50,
        "defender on hill should win more than 50% of 100 fights, got {defender_wins}"
    );
}

#[test]
fn test_combat_fortification_bonus() {
    // Run many combats: attacker vs fortified defender on grassland.
    let mut defender_wins = 0;
    for seed in 200..300 {
        let config = GameConfig {
            world: WorldConfig {
                width: 10,
                height: 10,
                wrap_x: true,
                wrap_y: false,
                num_players: 2,
                seed,
            },
            mod_paths: vec!["base".to_string()],
            units_per_player: vec![],
            max_turns: None,
            difficulty: None,
            human_players: Vec::new(),
        };
        let mut engine = Engine::new_game(&config).unwrap();
        let attacker = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });
        let defender = spawn_warrior(&engine, PlayerId(1), TileCoord { x: 5, y: 6 });

        // Fortify the defender
        {
            let mut world = engine.world.borrow_mut();
            let idx = world.units.get(defender).unwrap();
            world.units.fortified[idx] = true;
        }

        engine.submit_command(PlayerId(0), attack_on(&engine, attacker, defender));

        let world = engine.world.borrow();
        if world.units.is_alive(defender) {
            defender_wins += 1;
        }
    }
    // With 1.0 atk vs 1.25 def, defender should win more than 50%.
    assert!(
        defender_wins > 45,
        "fortified defender should win more than 45% of 100 fights, got {defender_wins}"
    );
}

#[test]
fn test_combat_unequal_units_swordsman_vs_warrior() {
    // Define a swordsman inline via Lua, run combats
    let mut attacker_wins = 0;
    for seed in 300..400 {
        let config = GameConfig {
            world: WorldConfig {
                width: 10,
                height: 10,
                wrap_x: true,
                wrap_y: false,
                num_players: 2,
                seed,
            },
            mod_paths: vec!["base".to_string()],
            units_per_player: vec![],
            max_turns: None,
            difficulty: None,
            human_players: Vec::new(),
        };
        let mut engine = Engine::new_game(&config).unwrap();

        // Define swordsman via Lua
        engine
            .scripts()
            .lua
            .load(
                r#"UnitType.define({
                        name = "swordsman",
                        attack = 3,
                        defense = 2,
                        movement = 1,
                        cost = 20,
                        class = "land",
                    })"#,
            )
            .exec()
            .unwrap();

        // Spawn swordsman as attacker
        let attacker = {
            let mut world = engine.world().borrow_mut();
            let sid = world.unit_types.get_by_name("swordsman").unwrap().id;
            world
                .spawn_unit(sid, PlayerId(0), TileCoord { x: 5, y: 5 })
                .unwrap()
        };
        let defender = spawn_warrior(&engine, PlayerId(1), TileCoord { x: 5, y: 6 });

        engine.submit_command(PlayerId(0), attack_on(&engine, attacker, defender));

        let world = engine.world().borrow();
        if world.units.is_alive(attacker) {
            attacker_wins += 1;
        }
    }
    // Swordsman (3 atk) vs warrior (1 def) — swordsman should win most of the time
    assert!(
        attacker_wins > 65,
        "swordsman should win most fights vs warrior, got {attacker_wins}/100"
    );
}

#[test]
fn test_combat_attack_own_unit_rejected() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    let uid1 = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });
    let uid2 = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 6 });

    let result = engine.submit_command(PlayerId(0), attack_on(&engine, uid1, uid2));
    assert!(!result.is_ok());
    assert_eq!(result.errors[0], GameError::InvalidTarget);
}

#[test]
fn test_combat_attack_non_adjacent_rejected() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    let attacker = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 0, y: 0 });
    let defender = spawn_warrior(&engine, PlayerId(1), TileCoord { x: 5, y: 5 });

    let result = engine.submit_command(PlayerId(0), attack_on(&engine, attacker, defender));
    assert!(!result.is_ok());
    assert_eq!(result.errors[0], GameError::InvalidTarget);
}

#[test]
fn test_combat_attack_with_zero_movement_rejected() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    let attacker = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });
    let defender = spawn_warrior(&engine, PlayerId(1), TileCoord { x: 5, y: 6 });

    // Drain attacker movement
    {
        let mut world = engine.world.borrow_mut();
        let idx = world.units.get(attacker).unwrap();
        world.units.movement[idx] = 0;
    }

    let result = engine.submit_command(PlayerId(0), attack_on(&engine, attacker, defender));
    assert!(!result.is_ok());
    assert_eq!(result.errors[0], GameError::NotEnoughMovement);
}

#[test]
fn test_combat_attack_invalid_unit_rejected() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    let invalid_uid = GenId {
        index: 999,
        generation: 0,
    };
    let defender = spawn_warrior(&engine, PlayerId(1), TileCoord { x: 5, y: 6 });

    let result = engine.submit_command(PlayerId(0), attack_on(&engine, invalid_uid, defender));
    assert!(!result.is_ok());
    assert_eq!(result.errors[0], GameError::InvalidUnit);
}

#[test]
fn test_combat_destroyed_unit_not_in_player_view() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    let attacker = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });
    let defender = spawn_warrior(&engine, PlayerId(1), TileCoord { x: 5, y: 6 });

    // Set up visibility so both players can see the combat area
    engine.update_visibility(PlayerId(0));
    engine.update_visibility(PlayerId(1));

    engine.submit_command(PlayerId(0), attack_on(&engine, attacker, defender));

    let world = engine.world.borrow();
    let attacker_alive = world.units.is_alive(attacker);
    drop(world);

    // Check PlayerView for both players — the dead unit should not appear
    let p0_view = engine.player_view(PlayerId(0));
    let p1_view = engine.player_view(PlayerId(1));

    let dead_id = if attacker_alive { defender } else { attacker };
    assert!(
        !p0_view.known_units.iter().any(|u| u.id == dead_id),
        "dead unit should not be in player 0's view"
    );
    assert!(
        !p1_view.known_units.iter().any(|u| u.id == dead_id),
        "dead unit should not be in player 1's view"
    );
}

#[test]
fn test_combat_destroyed_unit_stale_id_returns_none() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    let attacker = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });
    let defender = spawn_warrior(&engine, PlayerId(1), TileCoord { x: 5, y: 6 });

    engine.submit_command(PlayerId(0), attack_on(&engine, attacker, defender));

    let world = engine.world.borrow();
    let dead_id = if world.units.is_alive(attacker) {
        defender
    } else {
        attacker
    };
    assert!(
        world.units.get(dead_id).is_none(),
        "stale ID of destroyed unit should return None"
    );
}

#[test]
fn test_combat_fog_of_war_updates_after_destruction() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    // Player 1 has only one unit — when it dies, their visibility degrades
    let attacker = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });
    let defender = spawn_warrior(&engine, PlayerId(1), TileCoord { x: 5, y: 6 });

    engine.update_visibility(PlayerId(1));

    // Verify defender's area is visible for player 1
    {
        let world = engine.world.borrow();
        assert_eq!(
            world.tiles.get_visibility(PlayerId(1), 5, 6),
            crate::tile::Visibility::Visible
        );
    }

    engine.submit_command(PlayerId(0), attack_on(&engine, attacker, defender));

    let world = engine.world.borrow();
    if !world.units.is_alive(defender) {
        // Defender destroyed — player 1's tiles should be Revealed (not Visible)
        // since they have no units left
        assert_eq!(
            world.tiles.get_visibility(PlayerId(1), 5, 6),
            crate::tile::Visibility::Revealed,
            "after unit destroyed, tiles should downgrade to Revealed"
        );
    }
}

#[test]
fn test_combat_deterministic_replay() {
    let config = test_config();
    let mut engine = Engine::new_game(&config).unwrap();
    let attacker = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });
    let defender = spawn_warrior(&engine, PlayerId(1), TileCoord { x: 5, y: 6 });

    // Attack
    let result1 = engine.submit_command(PlayerId(0), attack_on(&engine, attacker, defender));
    assert!(result1.is_ok());

    // Capture state
    let world = engine.world.borrow();
    let attacker_alive1 = world.units.is_alive(attacker);
    let defender_alive1 = world.units.is_alive(defender);
    let winner_hp1 = if attacker_alive1 {
        world.units.hp[world.units.get(attacker).unwrap()]
    } else {
        world.units.hp[world.units.get(defender).unwrap()]
    };
    drop(world);

    // Replay with same seed — spawn units again at same positions
    let mut engine2 = Engine::new_game(&config).unwrap();
    let attacker2 = spawn_warrior(&engine2, PlayerId(0), TileCoord { x: 5, y: 5 });
    let defender2 = spawn_warrior(&engine2, PlayerId(1), TileCoord { x: 5, y: 6 });

    let result2 = engine2.submit_command(PlayerId(0), attack_on(&engine2, attacker2, defender2));
    assert!(result2.is_ok());

    let world2 = engine2.world.borrow();
    let attacker_alive2 = world2.units.is_alive(attacker2);
    let defender_alive2 = world2.units.is_alive(defender2);
    let winner_hp2 = if attacker_alive2 {
        world2.units.hp[world2.units.get(attacker2).unwrap()]
    } else {
        world2.units.hp[world2.units.get(defender2).unwrap()]
    };

    assert_eq!(
        attacker_alive1, attacker_alive2,
        "same seed should produce same combat outcome"
    );
    assert_eq!(defender_alive1, defender_alive2);
    assert_eq!(winner_hp1, winner_hp2, "same seed should produce same HP");
}

#[test]
fn test_combat_movement_set_to_zero_after_attack() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    let attacker = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });
    let defender = spawn_warrior(&engine, PlayerId(1), TileCoord { x: 5, y: 6 });

    engine.submit_command(PlayerId(0), attack_on(&engine, attacker, defender));

    let world = engine.world.borrow();
    if world.units.is_alive(attacker) {
        let idx = world.units.get(attacker).unwrap();
        assert_eq!(
            world.units.movement[idx], 0,
            "attacker movement should be 0 after combat"
        );
    }
}

// ── Game setup tests (Phase 5.1) ────────────────────────────────

#[test]
fn test_game_setup_spawns_starting_units() {
    let config = GameConfig {
        world: WorldConfig {
            width: 20,
            height: 20,
            wrap_x: true,
            wrap_y: false,
            num_players: 2,
            seed: 42,
        },
        mod_paths: vec!["base".to_string()],
        units_per_player: vec!["warrior".to_string(), "warrior".to_string()],
        max_turns: None,
        difficulty: None,
        human_players: Vec::new(),
    };
    let engine = Engine::new_game(&config).unwrap();
    let world = engine.world.borrow();

    // Each player should have 2 warriors
    let p0_units: Vec<_> = world
        .units
        .iter_alive()
        .filter(|&(_, idx)| world.units.owner[idx] == PlayerId(0))
        .collect();
    let p1_units: Vec<_> = world
        .units
        .iter_alive()
        .filter(|&(_, idx)| world.units.owner[idx] == PlayerId(1))
        .collect();
    assert_eq!(p0_units.len(), 2, "player 0 should have 2 units");
    assert_eq!(p1_units.len(), 2, "player 1 should have 2 units");
}

#[test]
fn test_game_setup_units_on_valid_positions() {
    let config = GameConfig {
        world: WorldConfig {
            width: 20,
            height: 20,
            wrap_x: true,
            wrap_y: false,
            num_players: 2,
            seed: 42,
        },
        mod_paths: vec!["base".to_string()],
        units_per_player: vec!["warrior".to_string()],
        max_turns: None,
        difficulty: None,
        human_players: Vec::new(),
    };
    let engine = Engine::new_game(&config).unwrap();
    let world = engine.world.borrow();

    for (_, idx) in world.units.iter_alive() {
        let pos = world.units.position[idx];
        assert!(
            world.tiles.in_bounds(pos.x, pos.y),
            "unit should be at valid position"
        );
        let tile_idx = world.tiles.idx(pos.x, pos.y);
        assert!(
            !matches!(
                world.tiles.terrain[tile_idx],
                crate::tile::Terrain::Ocean | crate::tile::Terrain::Mountain
            ),
            "unit should be on land tile"
        );
    }
}

#[test]
fn test_game_setup_fog_initialized() {
    let config = GameConfig {
        world: WorldConfig {
            width: 20,
            height: 20,
            wrap_x: true,
            wrap_y: false,
            num_players: 2,
            seed: 42,
        },
        mod_paths: vec!["base".to_string()],
        units_per_player: vec!["warrior".to_string()],
        max_turns: None,
        difficulty: None,
        human_players: Vec::new(),
    };
    let engine = Engine::new_game(&config).unwrap();
    let world = engine.world.borrow();

    // Each player should have some visible tiles around their starting position
    for player_idx in 0..2u8 {
        let player = PlayerId(player_idx);
        let visible_count: usize = (0..world.tiles.height)
            .flat_map(|y| (0..world.tiles.width).map(move |x| (x, y)))
            .filter(|&(x, y)| {
                world.tiles.get_visibility(player, x, y) == crate::tile::Visibility::Visible
            })
            .count();
        assert!(
            visible_count > 0,
            "player {player_idx} should see some tiles around their starting position"
        );
    }
}

#[test]
fn test_game_config_serialization_roundtrip() {
    let config = GameConfig {
        world: WorldConfig {
            width: 40,
            height: 25,
            wrap_x: true,
            wrap_y: false,
            num_players: 2,
            seed: 42,
        },
        mod_paths: vec!["base".to_string()],
        units_per_player: vec!["warrior".to_string(), "warrior".to_string()],
        max_turns: Some(500),
        difficulty: None,
        human_players: Vec::new(),
    };
    let json = serde_json::to_string(&config).unwrap();
    let back: GameConfig = serde_json::from_str(&json).unwrap();
    assert_eq!(back.world.width, 40);
    assert_eq!(back.units_per_player.len(), 2);
    assert_eq!(back.max_turns, Some(500));
}

// ── Available commands tests (Phase 5.5) ────────────────────────

#[test]
fn test_available_commands_end_turn_always_present() {
    let engine = Engine::new_game(&test_config()).unwrap();
    let cmds = engine.available_commands(PlayerId(0));
    assert!(
        cmds.iter().any(|c| matches!(c, AvailableCommand::EndTurn)),
        "EndTurn should always be available"
    );
}

#[test]
fn test_available_commands_unit_with_no_movement() {
    let engine = Engine::new_game(&test_config()).unwrap();
    let uid = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });
    {
        let mut world = engine.world.borrow_mut();
        let idx = world.units.get(uid).unwrap();
        world.units.movement[idx] = 0;
    }
    let cmds = engine.available_commands(PlayerId(0));
    // Should not have Move, Attack, or Fortify for this unit
    assert!(
        !cmds.iter().any(|c| match c {
            AvailableCommand::Move { unit_id, .. } => *unit_id == uid,
            AvailableCommand::Attack { unit_id, .. } => *unit_id == uid,
            AvailableCommand::Fortify { unit_id } => *unit_id == uid,
            _ => false,
        }),
        "unit with 0 movement should have no commands"
    );
}

#[test]
fn test_available_commands_unit_surrounded_by_ocean() {
    let engine = Engine::new_game(&test_config()).unwrap();
    let uid = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });
    // Set all neighbors to ocean
    {
        let mut world = engine.world.borrow_mut();
        for dest in world.tiles.neighbors(5, 5).clone() {
            let idx = world.tiles.idx(dest.x, dest.y);
            world.tiles.terrain[idx] = crate::tile::Terrain::Ocean;
        }
    }
    // Init visibility
    engine.update_visibility(PlayerId(0));
    let cmds = engine.available_commands(PlayerId(0));
    // Should not have Move destinations
    assert!(
        !cmds
            .iter()
            .any(|c| matches!(c, AvailableCommand::Move { unit_id, .. } if *unit_id == uid)),
        "unit surrounded by ocean should have no move destinations"
    );
}

#[test]
fn test_available_commands_attack_adjacent_enemy() {
    let engine = Engine::new_game(&test_config()).unwrap();
    let uid = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });
    let enemy_tile = TileCoord { x: 5, y: 6 };
    spawn_warrior(&engine, PlayerId(1), enemy_tile);
    // Make enemy visible
    {
        let mut world = engine.world.borrow_mut();
        world
            .tiles
            .set_visibility(PlayerId(0), 5, 6, crate::tile::Visibility::Visible);
    }
    let cmds = engine.available_commands(PlayerId(0));
    let has_attack = cmds.iter().any(|c| match c {
        AvailableCommand::Attack { unit_id, targets } => {
            *unit_id == uid && targets == &[enemy_tile]
        }
        _ => false,
    });
    assert!(has_attack, "should have attack command for adjacent enemy");
}

#[test]
fn test_available_commands_no_fortify_when_already_fortified() {
    let engine = Engine::new_game(&test_config()).unwrap();
    let uid = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });
    {
        let mut world = engine.world.borrow_mut();
        let idx = world.units.get(uid).unwrap();
        world.units.fortified[idx] = true;
    }
    let cmds = engine.available_commands(PlayerId(0));
    assert!(
        !cmds
            .iter()
            .any(|c| matches!(c, AvailableCommand::Fortify { unit_id } if *unit_id == uid)),
        "already fortified unit should not have Fortify command"
    );
}

#[test]
fn test_available_commands_no_other_player_units() {
    let engine = Engine::new_game(&test_config()).unwrap();
    let _uid0 = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });
    let uid1 = spawn_warrior(&engine, PlayerId(1), TileCoord { x: 7, y: 7 });
    let cmds = engine.available_commands(PlayerId(0));
    // Should not include any commands for player 1's unit
    assert!(
        !cmds.iter().any(|c| match c {
            AvailableCommand::Move { unit_id, .. } => *unit_id == uid1,
            AvailableCommand::Attack { unit_id, .. } => *unit_id == uid1,
            AvailableCommand::Fortify { unit_id } => *unit_id == uid1,
            _ => false,
        }),
        "should not include commands for other player's units"
    );
}

// ── Elimination tests (Phase 5.6) ───────────────────────────────

#[test]
fn test_elimination_last_unit_killed() {
    // Use a specific seed where we can control the outcome
    let mut engine = Engine::new_game(&test_config()).unwrap();
    let attacker = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });
    let defender = spawn_warrior(&engine, PlayerId(1), TileCoord { x: 5, y: 6 });

    // Give attacker overwhelming advantage to ensure they win
    {
        let mut world = engine.world.borrow_mut();
        let idx = world.units.get(attacker).unwrap();
        world.units.hp[idx] = 100;
        world.units.max_hp[idx] = 100;
    }

    let result = engine.submit_command(PlayerId(0), attack_on(&engine, attacker, defender));
    assert!(result.is_ok());

    // Should have PlayerEliminated and GameOver events
    let has_eliminated = result
        .events
        .iter()
        .any(|e| matches!(e, Event::PlayerEliminated { player } if *player == PlayerId(1)));
    let has_game_over = result
        .events
        .iter()
        .any(|e| matches!(e, Event::GameOver { winner } if *winner == PlayerId(0)));
    assert!(has_eliminated, "should have PlayerEliminated for player 1");
    assert!(has_game_over, "should have GameOver with player 0 winning");
    assert_eq!(engine.is_game_over(), Some(PlayerId(0)));
}

#[test]
fn test_elimination_with_multiple_units() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    let attacker = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });
    let d1 = spawn_warrior(&engine, PlayerId(1), TileCoord { x: 5, y: 6 });
    let _d2 = spawn_warrior(&engine, PlayerId(1), TileCoord { x: 8, y: 8 });

    // Make attacker very strong
    {
        let mut world = engine.world.borrow_mut();
        let idx = world.units.get(attacker).unwrap();
        world.units.hp[idx] = 100;
        world.units.max_hp[idx] = 100;
    }

    let result = engine.submit_command(PlayerId(0), attack_on(&engine, attacker, d1));
    assert!(result.is_ok());

    // Should NOT have PlayerEliminated — player 1 still has d2
    let has_eliminated = result
        .events
        .iter()
        .any(|e| matches!(e, Event::PlayerEliminated { .. }));
    assert!(
        !has_eliminated,
        "should not eliminate player 1 when they still have units"
    );
    assert!(engine.is_game_over().is_none());
}

#[test]
fn test_eliminated_player_skipped_in_turns() {
    // 3 players, eliminate player 1, verify turns skip them
    let config = GameConfig {
        world: WorldConfig {
            width: 10,
            height: 10,
            wrap_x: true,
            wrap_y: false,
            num_players: 3,
            seed: 42,
        },
        mod_paths: vec!["base".to_string()],
        units_per_player: vec![],
        max_turns: None,
        difficulty: None,
        human_players: Vec::new(),
    };
    let mut engine = Engine::new_game(&config).unwrap();

    // Eliminate player 1 by marking them dead
    {
        let mut world = engine.world.borrow_mut();
        world.players[1].alive = false;
    }

    assert_eq!(engine.current_player(), PlayerId(0));

    // Player 0 ends turn -> should skip player 1, go to player 2
    let result = engine.submit_command(PlayerId(0), Command::EndTurn);
    assert!(result.is_ok());
    assert_eq!(engine.current_player(), PlayerId(2));

    // Player 2 ends turn -> should skip player 1, go to player 0 (new turn)
    let result = engine.submit_command(PlayerId(2), Command::EndTurn);
    assert!(result.is_ok());
    assert_eq!(engine.current_player(), PlayerId(0));
}

// ── Turn limit tests (Phase 5.7) ────────────────────────────────

#[test]
fn test_turn_limit_ends_game() {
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
        max_turns: Some(3),
        difficulty: None,
        human_players: Vec::new(),
    };
    let mut engine = Engine::new_game(&config).unwrap();
    // Spawn units so players aren't empty
    spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });
    spawn_warrior(&engine, PlayerId(1), TileCoord { x: 7, y: 7 });

    // Play through turns until max_turns is exceeded
    let mut game_over = false;
    for _ in 0..10 {
        let player = engine.current_player();
        // Skip all unhandled units before ending turn
        let available = engine.available_commands(player);
        for cmd in &available {
            if let AvailableCommand::Skip { unit_id } = cmd {
                engine.submit_command(player, Command::SkipUnit { unit_id: *unit_id });
            }
        }
        let result = engine.submit_command(player, Command::EndTurn);
        if result
            .events
            .iter()
            .any(|e| matches!(e, Event::GameOver { .. }))
        {
            game_over = true;
            break;
        }
    }
    assert!(game_over, "game should end when turn limit is reached");
    assert!(engine.is_game_over().is_some());
}

// ── Stack combat tests ───────────────────────────────────────────

#[test]
fn test_attacker_does_not_advance_into_remaining_enemy_stack() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    let attacker = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 6 });
    let defender1 = spawn_warrior(&engine, PlayerId(1), TileCoord { x: 5, y: 5 });
    let defender2 = spawn_warrior(&engine, PlayerId(1), TileCoord { x: 5, y: 5 });

    // Give attacker overwhelming HP to guarantee a win
    {
        let mut world = engine.world.borrow_mut();
        let idx = world.units.get(attacker).unwrap();
        world.units.hp[idx] = 100;
        world.units.max_hp[idx] = 100;
    }

    let result = engine.submit_command(PlayerId(0), attack_on(&engine, attacker, defender1));
    assert!(result.is_ok(), "combat should succeed: {:?}", result.errors);

    // Defender1 should be dead, defender2 still alive
    let world = engine.world.borrow();
    assert!(!world.units.is_alive(defender1));
    assert!(world.units.is_alive(defender2));

    // Attacker should NOT have advanced — defender2 still occupies (5,5)
    let attacker_idx = world.units.get(attacker).unwrap();
    assert_eq!(
        world.units.position[attacker_idx],
        TileCoord { x: 5, y: 6 },
        "attacker must not advance when enemy units remain on target tile"
    );
}

#[test]
fn test_attacker_advances_after_killing_last_unit_in_stack() {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    let attacker = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 6 });
    let defender = spawn_warrior(&engine, PlayerId(1), TileCoord { x: 5, y: 5 });

    // Give attacker overwhelming HP to guarantee a win
    {
        let mut world = engine.world.borrow_mut();
        let idx = world.units.get(attacker).unwrap();
        world.units.hp[idx] = 100;
        world.units.max_hp[idx] = 100;
    }

    let result = engine.submit_command(PlayerId(0), attack_on(&engine, attacker, defender));
    assert!(result.is_ok(), "combat should succeed: {:?}", result.errors);

    // Attacker should advance to the now-empty tile
    let world = engine.world.borrow();
    let attacker_idx = world.units.get(attacker).unwrap();
    assert_eq!(
        world.units.position[attacker_idx],
        TileCoord { x: 5, y: 5 },
        "attacker should advance when no enemies remain on target tile"
    );
}

// ── City founding tests (Phase 6.3) ─────────────────────────────

/// The strengths that the rules make of one against one, attacker's and
/// defender's, where the fight is as `given` says: fields of the context of
/// on_calculate_combat_strength, as Lua.
fn strengths_given(given: &str) -> (i64, i64) {
    let engine = Engine::new_game(&test_config()).unwrap();
    let ask = format!(
        r#"local ctx = {{ attacker_strength = 1, defender_strength = 1, {given} }}
        ctx = fire_hook("on_calculate_combat_strength", ctx)
        assert(math.type(ctx.defender_strength) == "integer")
        return ctx.attacker_strength, ctx.defender_strength"#
    );
    engine.scripts.lua.load(ask).eval().unwrap()
}

#[test]
fn test_every_tile_gives_its_defender_something_and_high_ground_more() {
    let on = |land: &str| strengths_given(land).1 - 100;
    assert_eq!(strengths_given("defender_terrain = 'grassland'").0, 100);
    for flat in ["grassland", "plains", "desert", "tundra", "coast", "ocean"] {
        assert_eq!(on(&format!("defender_terrain = '{flat}'")), 10, "{flat}");
    }
    assert_eq!(on("defender_terrain = 'hill'"), 50);
    assert_eq!(on("defender_terrain = 'mountain'"), 100);
    for trees in ["forest", "jungle"] {
        let land = format!("defender_terrain = 'grassland', defender_vegetation = '{trees}'");
        assert_eq!(on(&land), 25, "{trees}");
    }
    // Trees on a hill add nothing to the hill
    assert_eq!(
        on("defender_terrain = 'hill', defender_vegetation = 'forest'"),
        50
    );
}

#[test]
fn test_a_city_defends_its_units_by_its_size() {
    let in_city_of = |population: i32| {
        let given = format!(
            "defender_terrain = 'grassland', defender_in_city = true, \
             defender_city_population = {population}"
        );
        strengths_given(&given).1 - 100
    };
    // A town gives nothing beyond the land it stands on
    assert_eq!(in_city_of(1), 10);
    assert_eq!(in_city_of(6), 10);
    assert_eq!(in_city_of(7), 60);
    assert_eq!(in_city_of(12), 60);
    assert_eq!(in_city_of(13), 110);
}

#[test]
fn test_defense_bonuses_add_up() {
    // Hill 50, fortified 25, a city of seven 50: the defender fights with 225
    // percent of its strength, the attacker with its own
    let strengths = strengths_given(
        "defender_terrain = 'hill', defender_vegetation = 'forest', defender_fortified = true, \
         defender_in_city = true, defender_city_population = 7",
    );
    assert_eq!(strengths, (100, 225));
}

#[test]
fn test_a_mod_adds_a_bonus_of_its_own_to_either_side() {
    let engine = Engine::new_game(&test_config()).unwrap();
    let strengths: (i64, i64) = engine
        .scripts
        .lua
        .load(
            r#"register_hook("on_calculate_combat_strength", function(ctx)
                add_attack_bonus(ctx, 50)
                add_defense_bonus(ctx, 15)
                return ctx
            end)
            local ctx = fire_hook("on_calculate_combat_strength", {
                attacker_strength = 2, defender_strength = 1, defender_terrain = "plains",
            })
            return ctx.attacker_strength, ctx.defender_strength"#,
        )
        .eval()
        .unwrap();
    assert_eq!(strengths, (300, 125));
}

/// The strengths with which a warrior attacks a warrior in a city on grassland,
/// attacker's and defender's.
fn strengths_against_a_city(population: i32, buildings: &str) -> (i64, i64) {
    let scenario = format!(
        r#"{{
            "map": {{"width": 8, "height": 6}},
            "players": [{{}}, {{}}],
            "units": [
                {{"type": "warrior", "owner": 0, "at": [2, 2]}},
                {{"type": "warrior", "owner": 1, "at": [3, 2]}}
            ],
            "cities": [{{
                "name": "Athens", "owner": 1, "at": [3, 2],
                "population": {population}, "buildings": [{buildings}]
            }}]
        }}"#
    );
    let mut engine = Engine::load_json(&scenario).unwrap();
    engine
        .scripts
        .lua
        .load(
            r#"register_hook("on_pre_combat", function(ctx)
                ATTACKER, DEFENDER = ctx.attacker_strength, ctx.defender_strength
                return ctx
            end)"#,
        )
        .exec()
        .unwrap();
    let attacker = engine.world.borrow().units.iter_alive().next().unwrap().0;
    let attack = Command::Attack {
        unit_id: attacker,
        target: TileCoord { x: 3, y: 2 },
    };
    let result = engine.submit_command(PlayerId(0), attack);
    assert!(result.is_ok(), "{:?}", result.errors);

    let globals = engine.scripts.lua.globals();
    (
        globals.get("ATTACKER").unwrap(),
        globals.get("DEFENDER").unwrap(),
    )
}

#[test]
fn test_a_unit_in_a_city_fights_with_what_the_citys_size_gives() {
    // Grassland 10, and nothing from a town
    assert_eq!(strengths_against_a_city(6, ""), (100, 110));
    // Grassland 10 and the city 50
    assert_eq!(strengths_against_a_city(7, ""), (100, 160));
}

#[test]
fn test_walls_defend_a_town_and_add_nothing_to_a_city() {
    assert_eq!(strengths_against_a_city(6, r#""walls""#), (100, 160));
    assert_eq!(strengths_against_a_city(7, r#""walls""#), (100, 160));
    assert_eq!(strengths_against_a_city(13, r#""walls""#), (100, 210));
}

#[test]
fn test_walls_are_built_by_those_who_know_masonry() {
    let mut engine = open_field();
    let city = found_city(&mut engine, PlayerId(0), ATTACKER_AT, "Rome");
    let offered = |engine: &Engine| {
        let options = engine.production_options(PlayerId(0), city);
        options.iter().find(|o| o.name == "Walls").map(|o| o.cost)
    };
    assert_eq!(offered(&engine), None);
    {
        let mut world = engine.world.borrow_mut();
        world.players[0]
            .researched_techs
            .push("masonry".to_string());
    }
    assert_eq!(offered(&engine), Some(20));
}

// ── Rivers ──────────────────────────────────────────────────────────────────────

/// The strengths a fight between two warriors is resolved with, attacker's and
/// defender's, after `prepare` has changed the land.
fn strengths_in_a_fight(from: (u32, u32), to: (u32, u32), prepare: &str) -> (i64, i64) {
    let mut engine = Engine::new_game(&test_config()).unwrap();
    let grassland = crate::tile::Terrain::Grassland;
    engine.world.borrow_mut().tiles.terrain.fill(grassland);
    let lua = &engine.scripts.lua;
    lua.load(prepare).exec().unwrap();
    lua.load(
        r#"register_hook("on_pre_combat", function(ctx)
            ATTACKER, DEFENDER = ctx.attacker_strength, ctx.defender_strength
            return ctx
        end)"#,
    )
    .exec()
    .unwrap();
    let attacker = spawn_warrior(
        &engine,
        PlayerId(0),
        TileCoord {
            x: from.0,
            y: from.1,
        },
    );
    let defender = spawn_warrior(&engine, PlayerId(1), TileCoord { x: to.0, y: to.1 });
    let attack = attack_on(&engine, attacker, defender);
    assert!(engine.submit_command(PlayerId(0), attack).is_ok());
    let globals = engine.scripts.lua.globals();
    (
        globals.get("ATTACKER").unwrap(),
        globals.get("DEFENDER").unwrap(),
    )
}

/// Whether two pairs of strengths are in the same ratio.
fn same_odds(a: (i64, i64), b: (i64, i64)) -> bool {
    a.0 * b.1 == a.1 * b.0
}

#[test]
fn test_defender_across_a_river_is_a_quarter_stronger() {
    // Grassland gives a tenth
    let plain = strengths_in_a_fight((5, 5), (6, 5), "");
    assert!(same_odds(plain, (100, 110)), "{plain:?}");

    let river = "Tile.setRiver(5, 5, 'south_east', true)";
    let across = strengths_in_a_fight((5, 5), (6, 5), river);
    assert!(same_odds(across, (100, 135)), "{across:?}");
    // From either bank
    let back = strengths_in_a_fight((6, 5), (5, 5), river);
    assert!(same_odds(back, (100, 135)), "{back:?}");
}

#[test]
fn test_river_that_is_not_between_the_two_gives_the_defender_nothing() {
    let river = "Tile.setRiver(5, 5, 'south_east', true)";
    // Along the river, on the attacker's bank
    let along = strengths_in_a_fight((5, 5), (5, 6), river);
    assert!(same_odds(along, (100, 110)), "{along:?}");
    // Past the end of it, to a tile that touches the attacker's only at a corner
    let corner = strengths_in_a_fight((5, 5), (6, 6), river);
    assert!(same_odds(corner, (100, 110)), "{corner:?}");
}

#[test]
fn test_river_adds_to_what_the_defenders_land_gives() {
    let hill_and_river = "Tile.set(6, 5, 'terrain', 'hill'); \
                          Tile.setRiver(6, 5, 'north_west', true)";
    let odds = strengths_in_a_fight((5, 5), (6, 5), hill_and_river);
    // Half for the hill and a quarter for the river
    assert!(same_odds(odds, (4, 7)), "{odds:?}");
}

// ── Attacking a tile ────────────────────────────────────────────────────────────

const ATTACKER_AT: TileCoord = TileCoord { x: 5, y: 5 };
const TARGET: TileCoord = TileCoord { x: 6, y: 5 };

/// A game on open grassland, with nothing on the map.
fn open_field() -> Engine {
    let engine = Engine::new_game(&test_config()).unwrap();
    let grassland = crate::tile::Terrain::Grassland;
    engine.world.borrow_mut().tiles.terrain.fill(grassland);
    engine
}

/// Has a unit of the first player attack `TARGET`, and names the unit that
/// answered.
fn defender_of_an_attack(engine: &mut Engine, attacker: GenId) -> GenId {
    let attack = Command::Attack {
        unit_id: attacker,
        target: TARGET,
    };
    let result = engine.submit_command(PlayerId(0), attack);
    assert!(result.is_ok(), "{:?}", result.errors);
    let answered = result.events.iter().find_map(|event| match event {
        Event::CombatStarted { defender, tile, .. } if *tile == TARGET => Some(*defender),
        _ => None,
    });
    answered.expect("a fight on the target tile")
}

fn set_hp(engine: &Engine, unit: GenId, hp: i32) {
    let mut world = engine.world.borrow_mut();
    let idx = world.units.get(unit).unwrap();
    world.units.hp[idx] = hp;
}

#[test]
fn test_an_attack_on_a_tile_is_answered_by_the_best_defender_there() {
    let mut engine = open_field();
    let attacker = spawn_warrior(&engine, PlayerId(0), ATTACKER_AT);
    spawn_warrior(&engine, PlayerId(1), TARGET);
    let spearman = spawn_unit_by_name(&engine, "spearman", PlayerId(1), TARGET);
    spawn_warrior(&engine, PlayerId(1), TARGET);

    assert_eq!(defender_of_an_attack(&mut engine, attacker), spearman);
}

#[test]
fn test_a_wounded_defender_leaves_the_fight_to_one_that_stands_it_better() {
    let mut engine = open_field();
    let attacker = spawn_warrior(&engine, PlayerId(0), ATTACKER_AT);
    // A spearman with one hit point of three is worth less than a whole warrior
    let spearman = spawn_unit_by_name(&engine, "spearman", PlayerId(1), TARGET);
    set_hp(&engine, spearman, 1);
    let warrior = spawn_warrior(&engine, PlayerId(1), TARGET);

    assert_eq!(defender_of_an_attack(&mut engine, attacker), warrior);
}

#[test]
fn test_a_fortified_unit_answers_before_its_like_that_is_not() {
    let mut engine = open_field();
    let attacker = spawn_warrior(&engine, PlayerId(0), ATTACKER_AT);
    spawn_warrior(&engine, PlayerId(1), TARGET);
    let dug_in = spawn_warrior(&engine, PlayerId(1), TARGET);
    {
        let mut world = engine.world.borrow_mut();
        let idx = world.units.get(dug_in).unwrap();
        world.units.fortified[idx] = true;
    }

    assert_eq!(defender_of_an_attack(&mut engine, attacker), dug_in);
}

#[test]
fn test_among_equal_defenders_the_first_answers() {
    let mut engine = open_field();
    let attacker = spawn_warrior(&engine, PlayerId(0), ATTACKER_AT);
    let first = spawn_warrior(&engine, PlayerId(1), TARGET);
    spawn_warrior(&engine, PlayerId(1), TARGET);

    assert_eq!(defender_of_an_attack(&mut engine, attacker), first);
}

#[test]
fn test_a_unit_that_cannot_defend_does_not_answer_while_one_that_can_is_there() {
    let mut engine = open_field();
    let attacker = spawn_warrior(&engine, PlayerId(0), ATTACKER_AT);
    spawn_unit_by_name(&engine, "worker", PlayerId(1), TARGET);
    let warrior = spawn_warrior(&engine, PlayerId(1), TARGET);
    set_hp(&engine, warrior, 1);

    assert_eq!(defender_of_an_attack(&mut engine, attacker), warrior);
}

#[test]
fn test_the_rules_of_a_mod_can_choose_another_defender() {
    let mut engine = open_field();
    let attacker = spawn_warrior(&engine, PlayerId(0), ATTACKER_AT);
    spawn_unit_by_name(&engine, "spearman", PlayerId(1), TARGET);
    let last = spawn_warrior(&engine, PlayerId(1), TARGET);
    engine
        .scripts
        .lua
        .load(
            r#"register_hook("on_choose_defender", function(ctx)
                ctx.defender_id = ctx.candidates[#ctx.candidates].unit_id
                return ctx
            end, 200)"#,
        )
        .exec()
        .unwrap();

    assert_eq!(defender_of_an_attack(&mut engine, attacker), last);
}

#[test]
fn test_a_defender_that_is_not_on_the_tile_is_not_taken_from_the_rules() {
    let mut engine = open_field();
    let attacker = spawn_warrior(&engine, PlayerId(0), ATTACKER_AT);
    let first = spawn_warrior(&engine, PlayerId(1), TARGET);
    spawn_warrior(&engine, PlayerId(1), TARGET);
    let elsewhere = spawn_warrior(&engine, PlayerId(1), TileCoord { x: 1, y: 1 });
    let rule = format!(
        r#"register_hook("on_choose_defender", function(ctx)
            ctx.defender_id = {}
            return ctx
        end, 200)"#,
        crate::scripting::api_unit::unit_id_to_lua(elsewhere)
    );
    engine.scripts.lua.load(rule).exec().unwrap();

    assert_eq!(defender_of_an_attack(&mut engine, attacker), first);
}

#[test]
fn test_attacking_a_tile_without_enemies_is_refused() {
    let mut engine = open_field();
    let attacker = spawn_warrior(&engine, PlayerId(0), ATTACKER_AT);
    spawn_warrior(&engine, PlayerId(0), TARGET);
    let attack = |target| Command::Attack {
        unit_id: attacker,
        target,
    };

    // A tile with a unit of its own, an empty one, and one off the map
    for target in [TARGET, TileCoord { x: 5, y: 6 }, TileCoord { x: 500, y: 5 }] {
        let result = engine.submit_command(PlayerId(0), attack(target));
        assert_eq!(result.errors, vec![GameError::InvalidTarget], "{target:?}");
    }
}

/// The tiles a unit may attack, as the commands open to its owner list them.
fn attack_targets(engine: &Engine, unit: GenId) -> Vec<TileCoord> {
    let owner = {
        let world = engine.world.borrow();
        world.units.owner[world.units.get(unit).unwrap()]
    };
    engine.update_visibility(owner);
    let commands = engine.available_commands(owner);
    let targets = commands.into_iter().find_map(|command| match command {
        AvailableCommand::Attack { unit_id, targets } if unit_id == unit => Some(targets),
        _ => None,
    });
    targets.unwrap_or_default()
}

/// What the rules say when a unit of the first player is told to attack `TARGET`.
fn refusal(engine: &mut Engine, attacker: GenId) -> Option<String> {
    let attack = Command::Attack {
        unit_id: attacker,
        target: TARGET,
    };
    let result = engine.submit_command(PlayerId(0), attack);
    result.errors.first().map(|error| error.to_string())
}

#[test]
fn test_a_unit_without_strength_in_attack_attacks_nothing() {
    let mut engine = open_field();
    let settler = spawn_settler(&engine, PlayerId(0), ATTACKER_AT);
    let enemy = spawn_warrior(&engine, PlayerId(1), TARGET);

    assert_eq!(attack_targets(&engine, settler), vec![]);
    let said = refusal(&mut engine, settler);
    assert_eq!(said.as_deref(), Some("this unit cannot attack"));
    // Neither was touched
    let world = engine.world.borrow();
    assert!(world.units.is_alive(settler) && world.units.is_alive(enemy));
}

/// A game with a warrior of the first player on the shore and a strip of sea
/// east of it, from `TARGET` on.
fn shore() -> (Engine, GenId) {
    let engine = open_field();
    {
        let mut world = engine.world.borrow_mut();
        for x in TARGET.x..TARGET.x + 3 {
            for y in 4..7 {
                let idx = world.tiles.idx(x, y);
                world.tiles.terrain[idx] = crate::tile::Terrain::Coast;
            }
        }
    }
    let warrior = spawn_warrior(&engine, PlayerId(0), ATTACKER_AT);
    (engine, warrior)
}

#[test]
fn test_a_unit_of_the_land_cannot_attack_a_ship_at_sea() {
    let (mut engine, warrior) = shore();
    let galley = spawn_unit_by_name(&engine, "galley", PlayerId(1), TARGET);

    assert_eq!(attack_targets(&engine, warrior), vec![]);
    let said = refusal(&mut engine, warrior);
    assert_eq!(
        said.as_deref(),
        Some("units of the land cannot attack a unit at sea")
    );
    assert!(engine.world.borrow().units.is_alive(galley));
}

#[test]
fn test_a_ship_cannot_attack_a_unit_on_land() {
    let (mut engine, _) = shore();
    let galley = spawn_unit_by_name(&engine, "galley", PlayerId(0), TARGET);
    let on_land = TileCoord {
        x: ATTACKER_AT.x,
        y: ATTACKER_AT.y + 1,
    };
    let warrior = spawn_warrior(&engine, PlayerId(1), on_land);

    assert_eq!(attack_targets(&engine, galley), vec![]);
    let attack = Command::Attack {
        unit_id: galley,
        target: on_land,
    };
    let result = engine.submit_command(PlayerId(0), attack);
    let said = result.errors.first().map(|error| error.to_string());
    assert_eq!(said.as_deref(), Some("ships cannot attack a unit on land"));
    assert!(engine.world.borrow().units.is_alive(warrior));
}

#[test]
fn test_a_ship_attacks_a_ship() {
    let (mut engine, _) = shore();
    let ours = spawn_unit_by_name(&engine, "galley", PlayerId(0), TARGET);
    let beside = TileCoord {
        x: TARGET.x + 1,
        y: TARGET.y,
    };
    let theirs = spawn_unit_by_name(&engine, "galley", PlayerId(1), beside);

    assert_eq!(attack_targets(&engine, ours), vec![beside]);
    let attack = Command::Attack {
        unit_id: ours,
        target: beside,
    };
    let result = engine.submit_command(PlayerId(0), attack);
    assert!(result.is_ok(), "{:?}", result.errors);
    let world = engine.world.borrow();
    assert!(!world.units.is_alive(ours) || !world.units.is_alive(theirs));
}

#[test]
fn test_a_ship_in_a_city_is_attacked_from_the_land() {
    let mut engine = open_field();
    let warrior = spawn_warrior(&engine, PlayerId(0), ATTACKER_AT);
    let galley = spawn_unit_by_name(&engine, "galley", PlayerId(1), TARGET);

    assert_eq!(attack_targets(&engine, warrior), vec![TARGET]);
    assert_eq!(defender_of_an_attack(&mut engine, warrior), galley);
}

#[test]
fn test_the_rules_of_a_mod_can_forbid_an_attack() {
    let mut engine = open_field();
    let warrior = spawn_warrior(&engine, PlayerId(0), ATTACKER_AT);
    spawn_warrior(&engine, PlayerId(1), TARGET);
    engine
        .scripts
        .lua
        .load(
            r#"register_hook("on_can_attack", function(ctx)
                if ctx.attacker_type == "warrior" and ctx.target_x == 6 then
                    ctx.blocked = true
                    ctx.reason = "a truce holds here"
                end
                return ctx
            end)"#,
        )
        .exec()
        .unwrap();

    assert_eq!(attack_targets(&engine, warrior), vec![]);
    let said = refusal(&mut engine, warrior);
    assert_eq!(said.as_deref(), Some("a truce holds here"));
}

// ── What an attack costs, and how a fight ends ──────────────────────────────────

/// Gives a unit so many hit points that it loses no fight.
fn make_unbeatable(engine: &Engine, unit: GenId) {
    let mut world = engine.world.borrow_mut();
    let idx = world.units.get(unit).unwrap();
    world.units.hp[idx] = 1000;
    world.units.max_hp[idx] = 1000;
}

fn movement_of(engine: &Engine, unit: GenId) -> i32 {
    let world = engine.world.borrow();
    world.units.movement[world.units.get(unit).unwrap()]
}

/// A unit that moves two tiles a turn and fights, which the base rules have
/// none of yet.
fn spawn_rider(engine: &Engine, owner: PlayerId, pos: TileCoord) -> GenId {
    engine
        .scripts
        .lua
        .load(
            r#"if not UnitType.get("rider", "name") then
                UnitType.define({
                    name = "rider", attack = 1, defense = 1, movement = 2,
                })
            end"#,
        )
        .exec()
        .unwrap();
    spawn_unit_by_name(engine, "rider", owner, pos)
}

fn attack_target(unit_id: GenId) -> Command {
    let target = TARGET;
    Command::Attack { unit_id, target }
}

#[test]
fn test_an_attack_costs_one_movement_point() {
    let mut engine = open_field();
    let scout = spawn_rider(&engine, PlayerId(0), ATTACKER_AT);
    make_unbeatable(&engine, scout);
    spawn_warrior(&engine, PlayerId(1), TARGET);
    // Two movement points, in thirds
    assert_eq!(movement_of(&engine, scout), 6);

    assert!(engine
        .submit_command(PlayerId(0), attack_target(scout))
        .is_ok());
    assert_eq!(movement_of(&engine, scout), 3);
}

#[test]
fn test_an_attack_takes_what_is_left_of_a_movement_point() {
    let mut engine = open_field();
    let warrior = spawn_warrior(&engine, PlayerId(0), ATTACKER_AT);
    make_unbeatable(&engine, warrior);
    spawn_warrior(&engine, PlayerId(1), TARGET);
    {
        let mut world = engine.world.borrow_mut();
        let idx = world.units.get(warrior).unwrap();
        world.units.movement[idx] = 1;
    }

    assert!(engine
        .submit_command(PlayerId(0), attack_target(warrior))
        .is_ok());
    assert_eq!(movement_of(&engine, warrior), 0);
}

#[test]
fn test_a_unit_attacks_once_a_turn() {
    let mut engine = open_field();
    let scout = spawn_rider(&engine, PlayerId(0), ATTACKER_AT);
    make_unbeatable(&engine, scout);
    // Two to fight: the scout stays where it is while one of them stands
    spawn_warrior(&engine, PlayerId(1), TARGET);
    spawn_warrior(&engine, PlayerId(1), TARGET);

    assert_eq!(attack_targets(&engine, scout), vec![TARGET]);
    assert!(engine
        .submit_command(PlayerId(0), attack_target(scout))
        .is_ok());

    // It can still move, and not attack
    assert_eq!(movement_of(&engine, scout), 3);
    assert_eq!(attack_targets(&engine, scout), vec![]);
    let said = refusal(&mut engine, scout);
    assert_eq!(said.as_deref(), Some("this unit has attacked this turn"));

    // Until its next turn begins
    let begin_turn = format!(
        "fire_hook('on_turn_start_unit', {{ unit_id = {}, player_id = 0 }})",
        crate::scripting::api_unit::unit_id_to_lua(scout)
    );
    engine.scripts.lua.load(begin_turn).exec().unwrap();
    assert_eq!(attack_targets(&engine, scout), vec![TARGET]);
}

#[test]
fn test_a_unit_with_blitz_attacks_for_as_long_as_it_can_move() {
    let mut engine = open_field();
    engine
        .scripts
        .lua
        .load(
            r#"UnitType.define({
                name = "raider", attack = 2, defense = 1, movement = 2,
                traits = { "blitz" },
            })"#,
        )
        .exec()
        .unwrap();
    let raider = spawn_unit_by_name(&engine, "raider", PlayerId(0), ATTACKER_AT);
    make_unbeatable(&engine, raider);
    for _ in 0..3 {
        spawn_warrior(&engine, PlayerId(1), TARGET);
    }

    assert!(engine
        .submit_command(PlayerId(0), attack_target(raider))
        .is_ok());
    assert_eq!(attack_targets(&engine, raider), vec![TARGET]);
    assert!(engine
        .submit_command(PlayerId(0), attack_target(raider))
        .is_ok());
    // Out of movement
    let result = engine.submit_command(PlayerId(0), attack_target(raider));
    assert_eq!(result.errors, vec![GameError::NotEnoughMovement]);
}

/// Strengths with which the attacker loses every round, and with which it wins
/// them all but one in a thousand.
const LOSING: (i64, i64) = (1, 1_000_000);
const WINNING: (i64, i64) = (1_000_000, 1);

/// Fights so many fights between units of two types by the rules, with the
/// given strengths of the attacker and the defender, each with `hp` hit
/// points. Returns how often the attacker died, the defender died, the attacker
/// broke it off and the defender did.
fn fights(attacker: &str, defender: &str, strengths: (i64, i64), hp: (i32, i32)) -> [u32; 4] {
    fights_at(attacker, defender, strengths, hp, ("regular", "regular"))
}

/// The same, between units at the given levels of experience.
fn fights_at(
    attacker: &str,
    defender: &str,
    strengths: (i64, i64),
    hp: (i32, i32),
    experience: (&str, &str),
) -> [u32; 4] {
    let engine = Engine::new_game(&test_config()).unwrap();
    let fight = format!(
        r#"local counts = {{ 0, 0, 0, 0 }}
        for _ = 1, 400 do
            local ctx = fire_hook("on_resolve_combat", {{
                attacker_type = "{attacker}", defender_type = "{defender}",
                attacker_strength = {}, defender_strength = {},
                attacker_hp = {}, defender_hp = {},
                attacker_experience = "{}", defender_experience = "{}",
            }})
            local outcome
            if ctx.retreated == "attacker" then
                assert(ctx.attacker_hp == 1 and ctx.defender_hp > 0)
                outcome = 3
            elseif ctx.retreated == "defender" then
                assert(ctx.defender_hp == 1 and ctx.attacker_hp > 0)
                outcome = 4
            elseif ctx.attacker_hp == 0 then
                assert(ctx.defender_hp > 0)
                outcome = 1
            else
                assert(ctx.defender_hp == 0 and ctx.attacker_hp > 0)
                outcome = 2
            end
            assert(#ctx.rounds > 0)
            counts[outcome] = counts[outcome] + 1
        end
        return counts"#,
        strengths.0, strengths.1, hp.0, hp.1, experience.0, experience.1
    );
    let counts: Vec<u32> = engine.scripts.lua.load(fight).eval().unwrap();
    [counts[0], counts[1], counts[2], counts[3]]
}

#[test]
fn test_a_fast_attacker_breaks_off_half_the_fights_it_is_losing_to_a_slower_unit() {
    // The attacker hits nothing: it is down to its last hit point after two rounds
    let [died, won, broke_off, defender_broke_off] = fights("scout", "warrior", LOSING, (3, 3));
    assert_eq!((won, defender_broke_off), (0, 0));
    assert_eq!(died + broke_off, 400);
    assert!((150..=250).contains(&broke_off), "{broke_off} of 400");
}

#[test]
fn test_a_fast_defender_breaks_off_half_the_fights_it_is_losing_to_a_slower_unit() {
    let [died, won, broke_off, defender_broke_off] = fights("warrior", "scout", WINNING, (3, 3));
    assert_eq!((died, broke_off), (0, 0));
    assert_eq!(won + defender_broke_off, 400);
    assert!(
        (150..=250).contains(&defender_broke_off),
        "{defender_broke_off} of 400"
    );
}

#[test]
fn test_the_more_experienced_a_unit_the_likelier_it_is_to_break_off_a_fight() {
    let broken_off = |level| {
        let levels = (level, "regular");
        let [_, _, broke_off, _] = fights_at("scout", "warrior", LOSING, (3, 3), levels);
        broke_off
    };
    // 34, 58 and 66 of a hundred
    let conscript = broken_off("conscript");
    let veteran = broken_off("veteran");
    let elite = broken_off("elite");
    assert!((96..=176).contains(&conscript), "{conscript} of 400");
    assert!((192..=272).contains(&veteran), "{veteran} of 400");
    assert!((224..=304).contains(&elite), "{elite} of 400");

    // It is the experience of the one that gets away that counts
    let levels = ("regular", "elite");
    let [_, _, broke_off, _] = fights_at("scout", "warrior", LOSING, (3, 3), levels);
    assert!((150..=250).contains(&broke_off), "{broke_off} of 400");
}

#[test]
fn test_nobody_breaks_off_a_fight_between_units_of_the_same_pace() {
    assert_eq!(fights("warrior", "warrior", LOSING, (3, 3)), [400, 0, 0, 0]);
    assert_eq!(fights("scout", "scout", LOSING, (3, 3)), [400, 0, 0, 0]);
    assert_eq!(fights("galley", "scout", WINNING, (3, 3)), [0, 400, 0, 0]);
}

#[test]
fn test_a_slow_unit_never_breaks_off_a_fight() {
    assert_eq!(fights("warrior", "scout", LOSING, (3, 3)), [400, 0, 0, 0]);
    assert_eq!(fights("scout", "warrior", WINNING, (3, 3)), [0, 400, 0, 0]);
}

#[test]
fn test_a_unit_without_strength_does_not_break_off_a_fight() {
    assert_eq!(fights("scout", "warrior", (0, 1), (3, 3)), [400, 0, 0, 0]);
    assert_eq!(fights("warrior", "scout", (1, 0), (3, 3)), [0, 400, 0, 0]);
}

#[test]
fn test_a_unit_on_its_last_hit_point_has_nothing_to_break_off_a_fight_with() {
    assert_eq!(fights("scout", "warrior", LOSING, (1, 3)), [400, 0, 0, 0]);
    assert_eq!(fights("warrior", "scout", WINNING, (3, 1)), [0, 400, 0, 0]);
}

/// A fight on open ground that the rules of a mod end as `ending` says, which
/// sets fields of the context of on_resolve_combat. Returns the game, the
/// attacker, the defender and what the attack brought about.
fn fight_that_ends(ending: &str) -> (Engine, GenId, GenId, Vec<Event>) {
    let mut engine = open_field();
    let rule = format!(
        r#"register_hook("on_resolve_combat", function(ctx)
            {ending}
            return ctx
        end, 200)"#
    );
    engine.scripts.lua.load(rule).exec().unwrap();
    let attacker = spawn_warrior(&engine, PlayerId(0), ATTACKER_AT);
    let defender = spawn_warrior(&engine, PlayerId(1), TARGET);
    let result = engine.submit_command(PlayerId(0), attack_target(attacker));
    assert!(result.is_ok(), "{:?}", result.errors);
    (engine, attacker, defender, result.events)
}

fn hp_and_place(engine: &Engine, unit: GenId) -> (i32, TileCoord) {
    let world = engine.world.borrow();
    let idx = world.units.get(unit).expect("the unit is alive");
    (world.units.hp[idx], world.units.position[idx])
}

#[test]
fn test_a_fight_that_is_broken_off_leaves_both_where_they_were() {
    let (engine, attacker, defender, events) =
        fight_that_ends("ctx.attacker_hp, ctx.defender_hp, ctx.retreated = 1, 2, 'attacker'");

    assert_eq!(hp_and_place(&engine, attacker), (1, ATTACKER_AT));
    assert_eq!(hp_and_place(&engine, defender), (2, TARGET));
    let retreated = events.iter().find_map(|event| match event {
        Event::UnitRetreated { unit_id, hp } => Some((*unit_id, *hp)),
        _ => None,
    });
    assert_eq!(retreated, Some((attacker, 1)));
    let ended_otherwise = |event: &Event| {
        matches!(
            event,
            Event::CombatResolved { .. } | Event::UnitDestroyed { .. }
        )
    };
    assert!(!events.iter().any(ended_otherwise), "{events:?}");
    // The attack was made all the same
    assert_eq!(movement_of(&engine, attacker), 0);
}

#[test]
fn test_the_defender_that_breaks_off_a_fight_is_the_one_reported() {
    let (engine, attacker, defender, events) =
        fight_that_ends("ctx.attacker_hp, ctx.defender_hp, ctx.retreated = 3, 1, 'defender'");

    assert_eq!(hp_and_place(&engine, attacker), (3, ATTACKER_AT));
    assert_eq!(hp_and_place(&engine, defender), (1, TARGET));
    let retreated = events.iter().find_map(|event| match event {
        Event::UnitRetreated { unit_id, hp } => Some((*unit_id, *hp)),
        _ => None,
    });
    assert_eq!(retreated, Some((defender, 1)));
}

#[test]
fn test_the_rules_of_a_mod_say_what_an_attack_costs_in_movement() {
    let mut engine = open_field();
    engine
        .scripts
        .lua
        .load(
            r#"register_hook("on_pre_combat", function(ctx)
                ctx.movement_cost = 1
                return ctx
            end, 200)"#,
        )
        .exec()
        .unwrap();
    let warrior = spawn_warrior(&engine, PlayerId(0), ATTACKER_AT);
    make_unbeatable(&engine, warrior);
    spawn_warrior(&engine, PlayerId(1), TARGET);

    assert!(engine
        .submit_command(PlayerId(0), attack_target(warrior))
        .is_ok());
    assert_eq!(movement_of(&engine, warrior), 2);
}

// ── Healing ─────────────────────────────────────────────────────────────────────

/// The hit points of a wounded warrior of the first player after its next turn
/// has begun, where `before` has changed the game first.
fn hp_after_a_turn_begins(before: impl FnOnce(&mut Engine, GenId)) -> i32 {
    let mut engine = open_field();
    let warrior = spawn_warrior(&engine, PlayerId(0), ATTACKER_AT);
    set_hp(&engine, warrior, 1);
    before(&mut engine, warrior);
    let begin_turn = format!(
        "fire_hook('on_turn_start_unit', {{ unit_id = {}, player_id = 0 }})",
        crate::scripting::api_unit::unit_id_to_lua(warrior)
    );
    engine.scripts.lua.load(begin_turn).exec().unwrap();
    hp_and_place(&engine, warrior).0
}

fn set_owner_of_land(engine: &Engine, tile: TileCoord, owner: PlayerId) {
    let mut world = engine.world.borrow_mut();
    let idx = world.tiles.idx(tile.x, tile.y);
    world.tiles.owner[idx] = Some(owner);
}

#[test]
fn test_a_unit_that_did_nothing_recovers_a_hit_point() {
    assert_eq!(hp_after_a_turn_begins(|_, _| {}), 2);
}

#[test]
fn test_a_unit_recovers_on_its_owners_land_and_not_on_anothers() {
    let on_land_of = |owner: u8| {
        hp_after_a_turn_begins(|engine, _| set_owner_of_land(engine, ATTACKER_AT, PlayerId(owner)))
    };
    assert_eq!(on_land_of(0), 2);
    assert_eq!(on_land_of(1), 1);
}

#[test]
fn test_a_unit_that_moved_does_not_recover() {
    let hp = hp_after_a_turn_begins(|engine, warrior| {
        let step = Command::MoveUnit {
            unit_id: warrior,
            destination: TileCoord { x: 5, y: 6 },
        };
        assert!(engine.submit_command(PlayerId(0), step).is_ok());
    });
    assert_eq!(hp, 1);
}

#[test]
fn test_a_unit_that_attacked_does_not_recover() {
    let hp = hp_after_a_turn_begins(|engine, warrior| {
        // A fight that a rule ends at once, with the warrior as it was
        engine
            .scripts
            .lua
            .load(
                r#"register_hook("on_resolve_combat", function(ctx)
                    ctx.attacker_hp, ctx.defender_hp, ctx.retreated = 1, 1, "attacker"
                    return ctx
                end, 200)"#,
            )
            .exec()
            .unwrap();
        spawn_warrior(engine, PlayerId(1), TARGET);
        assert!(engine
            .submit_command(PlayerId(0), attack_target(warrior))
            .is_ok());
    });
    assert_eq!(hp, 1);
}

#[test]
fn test_a_unit_recovers_no_more_than_it_can_have() {
    let engine = open_field();
    let warrior = spawn_warrior(&engine, PlayerId(0), ATTACKER_AT);
    let begin_turn = format!(
        "fire_hook('on_turn_start_unit', {{ unit_id = {}, player_id = 0 }})",
        crate::scripting::api_unit::unit_id_to_lua(warrior)
    );
    engine.scripts.lua.load(begin_turn).exec().unwrap();
    assert_eq!(hp_and_place(&engine, warrior).0, 3);
}

// ── Capturing units ─────────────────────────────────────────────────────────────

fn owner_of(engine: &Engine, unit: GenId) -> PlayerId {
    let world = engine.world.borrow();
    world.units.owner[world.units.get(unit).expect("the unit is alive")]
}

/// The units that an attack captured, with whether each was kept.
fn captured(events: &[Event]) -> Vec<(GenId, bool)> {
    let capture = |event: &Event| match event {
        Event::UnitCaptured { unit_id, kept, .. } => Some((*unit_id, *kept)),
        _ => None,
    };
    events.iter().filter_map(capture).collect()
}

fn fought(events: &[Event]) -> bool {
    let fight = |event: &Event| matches!(event, Event::CombatStarted { .. });
    events.iter().any(fight)
}

/// The units of a player on a tile, by the name of their type.
fn units_at(engine: &Engine, owner: PlayerId, tile: TileCoord) -> Vec<String> {
    let world = engine.world.borrow();
    let units = world.units.iter_alive();
    let mut names: Vec<String> = units
        .filter(|&(_, idx)| world.units.owner[idx] == owner && world.units.position[idx] == tile)
        .map(|(_, idx)| {
            let unit_type = world.unit_types.get(world.units.unit_type[idx]).unwrap();
            unit_type.name.clone()
        })
        .collect();
    names.sort();
    names
}

#[test]
fn test_a_unit_left_without_a_defender_is_captured_and_the_attacker_moves_in() {
    let mut engine = open_field();
    let attacker = spawn_warrior(&engine, PlayerId(0), ATTACKER_AT);
    make_unbeatable(&engine, attacker);
    let worker = spawn_unit_by_name(&engine, "worker", PlayerId(1), TARGET);
    let guard = spawn_warrior(&engine, PlayerId(1), TARGET);

    let result = engine.submit_command(PlayerId(0), attack_target(attacker));
    assert!(result.is_ok(), "{:?}", result.errors);

    assert!(!engine.world.borrow().units.is_alive(guard));
    assert_eq!(captured(&result.events), vec![(worker, true)]);
    assert_eq!(owner_of(&engine, worker), PlayerId(0));
    assert_eq!(hp_and_place(&engine, worker).1, TARGET);
    assert_eq!(hp_and_place(&engine, attacker).1, TARGET);
    let moved_in = |event: &Event| {
        matches!(event, Event::UnitMoved { unit_id, from, to, .. }
            if *unit_id == attacker && *from == ATTACKER_AT && *to == TARGET)
    };
    assert!(result.events.iter().any(moved_in), "{:?}", result.events);
}

#[test]
fn test_nothing_is_captured_while_a_defender_stands() {
    let mut engine = open_field();
    let attacker = spawn_warrior(&engine, PlayerId(0), ATTACKER_AT);
    make_unbeatable(&engine, attacker);
    let worker = spawn_unit_by_name(&engine, "worker", PlayerId(1), TARGET);
    spawn_warrior(&engine, PlayerId(1), TARGET);
    spawn_warrior(&engine, PlayerId(1), TARGET);

    let result = engine.submit_command(PlayerId(0), attack_target(attacker));
    assert!(result.is_ok(), "{:?}", result.errors);

    assert_eq!(captured(&result.events), vec![]);
    assert_eq!(owner_of(&engine, worker), PlayerId(1));
    assert_eq!(hp_and_place(&engine, attacker).1, ATTACKER_AT);
}

#[test]
fn test_capturable_units_are_captured_without_a_fight() {
    let mut engine = open_field();
    let scout = spawn_rider(&engine, PlayerId(0), ATTACKER_AT);
    let workers = [
        spawn_unit_by_name(&engine, "worker", PlayerId(1), TARGET),
        spawn_unit_by_name(&engine, "worker", PlayerId(1), TARGET),
    ];
    assert_eq!(attack_targets(&engine, scout), vec![TARGET]);

    let result = engine.submit_command(PlayerId(0), attack_target(scout));
    assert!(result.is_ok(), "{:?}", result.errors);

    assert!(!fought(&result.events), "{:?}", result.events);
    assert_eq!(
        captured(&result.events),
        vec![(workers[0], true), (workers[1], true)]
    );
    assert_eq!(
        units_at(&engine, PlayerId(0), TARGET),
        ["rider", "worker", "worker"]
    );
    assert_eq!(units_at(&engine, PlayerId(1), TARGET), Vec::<String>::new());
    // It cost the step onto the tile, and was no attack
    assert_eq!(movement_of(&engine, scout), 3);
    let attacks: i64 = engine
        .scripts
        .lua
        .load(format!(
            "return Unit.get({}, 'attacks')",
            crate::scripting::api_unit::unit_id_to_lua(scout)
        ))
        .eval()
        .unwrap();
    assert_eq!(attacks, 0);
}

#[test]
fn test_a_unit_that_has_attacked_may_still_capture() {
    let mut engine = open_field();
    let scout = spawn_rider(&engine, PlayerId(0), ATTACKER_AT);
    make_unbeatable(&engine, scout);
    spawn_warrior(&engine, PlayerId(1), TARGET);
    spawn_warrior(&engine, PlayerId(1), TARGET);
    let elsewhere = TileCoord { x: 4, y: 5 };
    let worker = spawn_unit_by_name(&engine, "worker", PlayerId(1), elsewhere);

    assert!(engine
        .submit_command(PlayerId(0), attack_target(scout))
        .is_ok());
    // Not the warrior that is left, but the worker
    assert_eq!(attack_targets(&engine, scout), vec![elsewhere]);
    let capture = Command::Attack {
        unit_id: scout,
        target: elsewhere,
    };
    let result = engine.submit_command(PlayerId(0), capture);
    assert!(result.is_ok(), "{:?}", result.errors);
    assert_eq!(owner_of(&engine, worker), PlayerId(0));
}

#[test]
fn test_a_unit_that_cannot_attack_captures_nothing() {
    let mut engine = open_field();
    let ours = spawn_unit_by_name(&engine, "worker", PlayerId(0), ATTACKER_AT);
    let theirs = spawn_unit_by_name(&engine, "worker", PlayerId(1), TARGET);

    assert_eq!(attack_targets(&engine, ours), vec![]);
    let said = refusal(&mut engine, ours);
    assert_eq!(said.as_deref(), Some("this unit cannot attack"));
    assert_eq!(owner_of(&engine, theirs), PlayerId(1));
}

#[test]
fn test_a_captured_settler_becomes_a_worker_for_each_citizen_it_carries() {
    let mut engine = open_field();
    let warrior = spawn_warrior(&engine, PlayerId(0), ATTACKER_AT);
    let settler = spawn_settler(&engine, PlayerId(1), TARGET);

    let result = engine.submit_command(PlayerId(0), attack_target(warrior));
    assert!(result.is_ok(), "{:?}", result.errors);

    assert_eq!(captured(&result.events), vec![(settler, false)]);
    assert!(!engine.world.borrow().units.is_alive(settler));
    assert_eq!(
        units_at(&engine, PlayerId(0), TARGET),
        ["warrior", "worker", "worker"]
    );
    assert_eq!(units_at(&engine, PlayerId(1), TARGET), Vec::<String>::new());
}

#[test]
fn test_a_captured_unit_drops_what_it_was_doing_and_waits_for_its_new_owners_turn() {
    let mut engine = open_field();
    let warrior = spawn_warrior(&engine, PlayerId(0), ATTACKER_AT);
    let worker = spawn_unit_by_name(&engine, "worker", PlayerId(1), TARGET);
    {
        let mut world = engine.world.borrow_mut();
        let idx = world.units.get(worker).unwrap();
        world.units.current_action[idx] = Some("build_road".to_string());
        world.units.action_turns_left[idx] = 2;
        world.units.fortified[idx] = true;
        world.units.destination[idx] = Some(TileCoord { x: 1, y: 1 });
    }

    assert!(engine
        .submit_command(PlayerId(0), attack_target(warrior))
        .is_ok());

    let world = engine.world.borrow();
    let idx = world.units.get(worker).unwrap();
    assert_eq!(world.units.owner[idx], PlayerId(0));
    assert_eq!(world.units.current_action[idx], None);
    assert_eq!(world.units.action_turns_left[idx], 0);
    assert_eq!(world.units.destination[idx], None);
    assert!(!world.units.fortified[idx]);
    assert_eq!(world.units.movement[idx], 0);
}

#[test]
fn test_the_captor_pays_for_the_unit_and_sees_with_it() {
    let mut engine = open_field();
    let warrior = spawn_warrior(&engine, PlayerId(0), ATTACKER_AT);
    spawn_unit_by_name(&engine, "worker", PlayerId(1), TARGET);
    engine.update_visibility(PlayerId(0));
    engine.update_visibility(PlayerId(1));
    engine.settle_changes();
    let supported =
        |engine: &Engine, player: usize| engine.world.borrow().players[player].unit_support.units;
    let before = (supported(&engine, 0), supported(&engine, 1));

    assert!(engine
        .submit_command(PlayerId(0), attack_target(warrior))
        .is_ok());
    engine.settle_changes();

    assert_eq!(supported(&engine, 0), before.0 + 1);
    assert_eq!(supported(&engine, 1), before.1 - 1);
    // The player that lost its only unit there sees the tile no longer
    let world = engine.world.borrow();
    let seen = world.tiles.get_visibility(PlayerId(1), TARGET.x, TARGET.y);
    assert_ne!(seen, crate::tile::Visibility::Visible);
}

#[test]
fn test_a_player_whose_last_unit_is_captured_is_out_of_the_game() {
    let mut engine = open_field();
    let warrior = spawn_warrior(&engine, PlayerId(0), ATTACKER_AT);
    spawn_unit_by_name(&engine, "worker", PlayerId(1), TARGET);

    let result = engine.submit_command(PlayerId(0), attack_target(warrior));
    assert!(result.is_ok(), "{:?}", result.errors);

    let eliminated = |event: &Event| matches!(event, Event::PlayerEliminated { player } if *player == PlayerId(1));
    assert!(result.events.iter().any(eliminated), "{:?}", result.events);
    assert_eq!(engine.is_game_over(), Some(PlayerId(0)));
}

/// A game with a city of the second player beside a warrior of the first, and
/// the units named in the city.
fn beside_a_city(garrison: &str) -> (Engine, GenId) {
    let scenario = format!(
        r#"{{
            "map": {{"width": 8, "height": 6}},
            "players": [{{}}, {{}}],
            "units": [
                {{"type": "warrior", "owner": 0, "at": [2, 2], "hp": 1000, "max_hp": 1000}},
                {garrison}
            ],
            "cities": [{{"name": "Athens", "owner": 1, "at": [3, 2], "population": 3}}]
        }}"#
    );
    let engine = Engine::load_json(&scenario).unwrap();
    let warrior = engine.world.borrow().units.iter_alive().next().unwrap().0;
    (engine, warrior)
}

fn city_owner(engine: &Engine) -> PlayerId {
    let world = engine.world.borrow();
    let (_, idx) = world.cities.iter_alive().next().unwrap();
    world.cities.owner[idx]
}

#[test]
fn test_a_city_falls_with_its_last_defender_and_the_units_in_it_are_captured() {
    let (mut engine, warrior) = beside_a_city(
        r#"{"type": "warrior", "owner": 1, "at": [3, 2]},
           {"type": "worker", "owner": 1, "at": [3, 2]}"#,
    );
    let city = TileCoord { x: 3, y: 2 };
    let attack = Command::Attack {
        unit_id: warrior,
        target: city,
    };
    let result = engine.submit_command(PlayerId(0), attack);
    assert!(result.is_ok(), "{:?}", result.errors);

    assert_eq!(city_owner(&engine), PlayerId(0));
    assert_eq!(units_at(&engine, PlayerId(0), city), ["warrior", "worker"]);
    let fell = |event: &Event| matches!(event, Event::CityCaptured { .. });
    assert!(result.events.iter().any(fell), "{:?}", result.events);
}

#[test]
fn test_a_city_held_by_nobody_that_can_defend_falls_without_a_fight() {
    let (mut engine, warrior) = beside_a_city(r#"{"type": "worker", "owner": 1, "at": [3, 2]}"#);
    let city = TileCoord { x: 3, y: 2 };
    let attack = Command::Attack {
        unit_id: warrior,
        target: city,
    };
    let result = engine.submit_command(PlayerId(0), attack);
    assert!(result.is_ok(), "{:?}", result.errors);

    assert!(!fought(&result.events), "{:?}", result.events);
    assert_eq!(city_owner(&engine), PlayerId(0));
    assert_eq!(units_at(&engine, PlayerId(0), city), ["warrior", "worker"]);
}

#[test]
fn test_the_rules_of_a_mod_say_who_can_defend_and_what_becomes_of_a_captive() {
    // Workers that fight back
    let mut engine = open_field();
    let warrior = spawn_warrior(&engine, PlayerId(0), ATTACKER_AT);
    make_unbeatable(&engine, warrior);
    let worker = spawn_unit_by_name(&engine, "worker", PlayerId(1), TARGET);
    let rule = r#"register_hook("on_can_defend", function(ctx)
        ctx.can_defend = true
        return ctx
    end, 200)"#;
    engine.scripts.lua.load(rule).exec().unwrap();
    let result = engine.submit_command(PlayerId(0), attack_target(warrior));
    assert!(fought(&result.events), "{:?}", result.events);
    assert!(!engine.world.borrow().units.is_alive(worker));

    // Captives that are not kept
    let mut engine = open_field();
    let warrior = spawn_warrior(&engine, PlayerId(0), ATTACKER_AT);
    let worker = spawn_unit_by_name(&engine, "worker", PlayerId(1), TARGET);
    let rule = r#"register_hook("on_capture_unit", function(ctx)
        ctx.kept = false
        return ctx
    end, 200)"#;
    engine.scripts.lua.load(rule).exec().unwrap();
    let result = engine.submit_command(PlayerId(0), attack_target(warrior));
    assert_eq!(captured(&result.events), vec![(worker, false)]);
    assert!(!engine.world.borrow().units.is_alive(worker));
    assert_eq!(hp_and_place(&engine, warrior).1, TARGET);
}

#[test]
fn test_a_scout_cannot_defend_itself_and_is_destroyed_all_the_same() {
    // Only a unit whose type is capturable is captured
    let mut engine = open_field();
    let warrior = spawn_warrior(&engine, PlayerId(0), ATTACKER_AT);
    let scout = spawn_unit_by_name(&engine, "scout", PlayerId(1), TARGET);

    let result = engine.submit_command(PlayerId(0), attack_target(warrior));
    assert!(result.is_ok(), "{:?}", result.errors);

    assert!(fought(&result.events), "{:?}", result.events);
    assert_eq!(captured(&result.events), vec![]);
    assert!(!engine.world.borrow().units.is_alive(scout));
    assert_eq!(hp_and_place(&engine, warrior), (3, TARGET));
}

#[test]
fn test_a_scout_answers_for_the_worker_beside_it_which_is_then_captured() {
    let mut engine = open_field();
    let warrior = spawn_warrior(&engine, PlayerId(0), ATTACKER_AT);
    let worker = spawn_unit_by_name(&engine, "worker", PlayerId(1), TARGET);
    let scout = spawn_unit_by_name(&engine, "scout", PlayerId(1), TARGET);

    let result = engine.submit_command(PlayerId(0), attack_target(warrior));
    assert!(result.is_ok(), "{:?}", result.errors);

    assert!(!engine.world.borrow().units.is_alive(scout));
    assert_eq!(captured(&result.events), vec![(worker, true)]);
    assert_eq!(hp_and_place(&engine, warrior).1, TARGET);
}

#[test]
fn test_whether_a_unit_is_captured_is_a_trait_of_its_type_whatever_its_strength() {
    let mut engine = open_field();
    engine
        .scripts
        .lua
        .load(
            r#"UnitType.define({
                name = "wagon", attack = 0, defense = 3, movement = 1,
                traits = { "capturable" },
            })"#,
        )
        .exec()
        .unwrap();
    let warrior = spawn_warrior(&engine, PlayerId(0), ATTACKER_AT);
    let wagon = spawn_unit_by_name(&engine, "wagon", PlayerId(1), TARGET);

    let result = engine.submit_command(PlayerId(0), attack_target(warrior));
    assert!(result.is_ok(), "{:?}", result.errors);

    assert!(!fought(&result.events), "{:?}", result.events);
    assert_eq!(captured(&result.events), vec![(wagon, true)]);
    assert_eq!(owner_of(&engine, wagon), PlayerId(0));
}
