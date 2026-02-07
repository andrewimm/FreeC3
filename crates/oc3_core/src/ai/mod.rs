use rand::Rng;
use rand_chacha::ChaCha8Rng;

use crate::id::UnitId;
use crate::protocol::{AvailableCommand, Command, PlayerView, UnitSnapshot};
use crate::types::TileCoord;

/// Trait for AI agents that can decide on commands.
pub trait Agent {
    fn decide(&mut self, view: &PlayerView, available: &[AvailableCommand]) -> Command;
}

/// A simple AI agent that explores, fights, and preserves wounded units.
pub struct SimpleAgent {
    rng: ChaCha8Rng,
}

impl SimpleAgent {
    pub fn new(rng: ChaCha8Rng) -> Self {
        Self { rng }
    }

    /// Find the unit snapshot for a given ID.
    fn find_unit<'a>(&self, view: &'a PlayerView, uid: UnitId) -> Option<&'a UnitSnapshot> {
        view.known_units.iter().find(|u| u.id == uid)
    }

    /// Chebyshev distance between two positions.
    fn distance(a: TileCoord, b: TileCoord) -> u32 {
        let dx = (a.x as i64 - b.x as i64).unsigned_abs() as u32;
        let dy = (a.y as i64 - b.y as i64).unsigned_abs() as u32;
        dx.max(dy)
    }

    /// Pick the best move destination toward a target.
    fn move_toward(
        &self,
        destinations: &[TileCoord],
        target: TileCoord,
    ) -> Option<TileCoord> {
        destinations
            .iter()
            .min_by_key(|d| Self::distance(**d, target))
            .copied()
    }

    /// Pick the best move destination away from a threat.
    fn move_away(
        &self,
        destinations: &[TileCoord],
        threat: TileCoord,
    ) -> Option<TileCoord> {
        destinations
            .iter()
            .max_by_key(|d| Self::distance(**d, threat))
            .copied()
    }

    /// Find unseen tiles near a unit's position by checking which visible tile
    /// snapshots are absent from the view. We approximate by looking at move
    /// destinations and preferring ones that are toward the edge of what we can see.
    fn pick_exploration_dest(
        &mut self,
        view: &PlayerView,
        unit_pos: TileCoord,
        destinations: &[TileCoord],
    ) -> TileCoord {
        // Build a set of known visible tile positions
        let visible_set: std::collections::HashSet<(u32, u32)> = view
            .visible_tiles
            .iter()
            .filter(|t| t.visibility == crate::tile::Visibility::Visible)
            .map(|t| (t.coord.x, t.coord.y))
            .collect();

        // Prefer destinations that are adjacent to tiles we can't see (unseen/revealed)
        let mut best_dests = Vec::new();
        for dest in destinations {
            // Check how many of dest's hypothetical neighbors are not visible
            let unseen_neighbors = [
                (dest.x.wrapping_sub(1), dest.y),
                (dest.x + 1, dest.y),
                (dest.x, dest.y.wrapping_sub(1)),
                (dest.x, dest.y + 1),
            ]
            .iter()
            .filter(|&&(x, y)| !visible_set.contains(&(x, y)))
            .count();

            if unseen_neighbors > 0 {
                best_dests.push(*dest);
            }
        }

        if !best_dests.is_empty() {
            let idx = self.rng.gen_range(0..best_dests.len());
            return best_dests[idx];
        }

        // Fallback: pick random destination
        let _ = unit_pos; // suppress unused warning in fallback
        let idx = self.rng.gen_range(0..destinations.len());
        destinations[idx]
    }
}

impl Agent for SimpleAgent {
    fn decide(&mut self, view: &PlayerView, available: &[AvailableCommand]) -> Command {
        // Find our units with available commands
        let my_player = view.player;

        // Collect all enemy units visible to us
        let enemies: Vec<&UnitSnapshot> = view
            .known_units
            .iter()
            .filter(|u| u.owner != my_player)
            .collect();

        // Process units: attack > pursue > explore
        for cmd in available {
            match cmd {
                AvailableCommand::Attack { unit_id, targets } => {
                    let unit = match self.find_unit(view, *unit_id) {
                        Some(u) => u,
                        None => continue,
                    };

                    // Self-preservation: if HP <= 1 and there's a retreat path, flee instead
                    if unit.hp <= 1 {
                        // Look for a Move command for this unit to flee
                        if let Some(AvailableCommand::Move {
                            unit_id: mid,
                            valid_destinations,
                        }) = available.iter().find(|c| {
                            matches!(c, AvailableCommand::Move { unit_id: m, .. } if *m == *unit_id)
                        })
                        {
                            let _ = mid;
                            // Find closest enemy to flee from
                            if let Some(target_snap) = targets
                                .iter()
                                .filter_map(|tid| self.find_unit(view, *tid))
                                .min_by_key(|e| Self::distance(unit.position, e.position))
                            {
                                if let Some(retreat) =
                                    self.move_away(valid_destinations, target_snap.position)
                                {
                                    return Command::MoveUnit {
                                        unit_id: *unit_id,
                                        destination: retreat,
                                    };
                                }
                            }
                        }
                    }

                    // Attack the weakest enemy (lowest HP)
                    let weakest = targets
                        .iter()
                        .filter_map(|tid| self.find_unit(view, *tid).map(|s| (*tid, s)))
                        .min_by_key(|(_, snap)| snap.hp);

                    if let Some((target_id, _)) = weakest {
                        return Command::AttackUnit {
                            attacker: *unit_id,
                            defender: target_id,
                        };
                    }
                }
                _ => continue,
            }
        }

        // No attack available: try to move each unit
        for cmd in available {
            match cmd {
                AvailableCommand::Move {
                    unit_id,
                    valid_destinations,
                } => {
                    let unit = match self.find_unit(view, *unit_id) {
                        Some(u) => u,
                        None => continue,
                    };

                    // Self-preservation: low HP and no enemies adjacent -> fortify
                    if unit.hp <= 1
                        && !unit.fortified
                        && available.iter().any(|c| {
                            matches!(c, AvailableCommand::Fortify { unit_id: fid } if *fid == *unit_id)
                        })
                    {
                        return Command::FortifyUnit { unit_id: *unit_id };
                    }

                    // Chase visible enemies within 5 tiles
                    if let Some(nearest_enemy) = enemies
                        .iter()
                        .filter(|e| Self::distance(unit.position, e.position) <= 5)
                        .min_by_key(|e| Self::distance(unit.position, e.position))
                    {
                        if let Some(dest) =
                            self.move_toward(valid_destinations, nearest_enemy.position)
                        {
                            return Command::MoveUnit {
                                unit_id: *unit_id,
                                destination: dest,
                            };
                        }
                    }

                    // Explore: move toward unseen tiles
                    let dest = self.pick_exploration_dest(
                        view,
                        unit.position,
                        valid_destinations,
                    );
                    return Command::MoveUnit {
                        unit_id: *unit_id,
                        destination: dest,
                    };
                }
                _ => continue,
            }
        }

        // Nothing else to do
        Command::EndTurn
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{Engine, GameConfig};
    use crate::types::PlayerId;
    use crate::world::WorldConfig;
    use rand::SeedableRng;

    fn test_config() -> GameConfig {
        GameConfig {
            world: WorldConfig {
                width: 10,
                height: 10,
                wrap_x: true,
                num_players: 2,
                seed: 42,
            },
            mod_paths: vec!["base".to_string()],
            units_per_player: vec![],
            max_turns: None,
        }
    }

    fn spawn_warrior(engine: &Engine, owner: PlayerId, pos: TileCoord) -> crate::id::GenId {
        let mut world = engine.world().borrow_mut();
        let wid = world.unit_types.get_by_name("warrior").unwrap().id;
        let template = world.unit_types.get(wid).unwrap().clone();
        world.units.spawn(wid, owner, pos, &template)
    }

    #[test]
    fn test_ai_produces_valid_commands() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });
        engine.update_visibility(PlayerId(0));

        let mut agent = SimpleAgent::new(ChaCha8Rng::seed_from_u64(42));

        let mut iterations = 0;
        loop {
            let view = engine.player_view(PlayerId(0));
            let available = engine.available_commands(PlayerId(0));
            let cmd = agent.decide(&view, &available);

            // Verify the command is valid (present in available commands)
            let is_valid = match &cmd {
                Command::EndTurn => true,
                Command::MoveUnit {
                    unit_id,
                    destination,
                } => available.iter().any(|c| match c {
                    AvailableCommand::Move {
                        unit_id: uid,
                        valid_destinations,
                    } => *uid == *unit_id && valid_destinations.contains(destination),
                    _ => false,
                }),
                Command::AttackUnit { attacker, defender } => available.iter().any(|c| match c {
                    AvailableCommand::Attack {
                        unit_id: uid,
                        targets,
                    } => *uid == *attacker && targets.contains(defender),
                    _ => false,
                }),
                Command::FortifyUnit { unit_id } => available.iter().any(|c| {
                    matches!(c, AvailableCommand::Fortify { unit_id: uid } if *uid == *unit_id)
                }),
                _ => false,
            };
            assert!(is_valid, "AI should only produce valid commands, got: {:?}", cmd);

            engine.submit_command(PlayerId(0), cmd.clone());
            if matches!(cmd, Command::EndTurn) {
                break;
            }
            iterations += 1;
            assert!(iterations < 1000, "AI should not loop forever");
        }
    }

    #[test]
    fn test_ai_explores() {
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
        let uid = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });
        spawn_warrior(&engine, PlayerId(1), TileCoord { x: 9, y: 9 });
        engine.update_visibility(PlayerId(0));
        engine.update_visibility(PlayerId(1));

        let initial_pos = { engine.world().borrow().units.position[engine.world().borrow().units.get(uid).unwrap()] };

        let mut agent0 = SimpleAgent::new(ChaCha8Rng::seed_from_u64(100));
        let mut agent1 = SimpleAgent::new(ChaCha8Rng::seed_from_u64(200));

        // Run 20 turns
        for _ in 0..20 {
            for player_idx in 0..2u8 {
                let player = PlayerId(player_idx);
                if engine.current_player() != player {
                    continue;
                }
                let agent: &mut dyn Agent = if player_idx == 0 {
                    &mut agent0
                } else {
                    &mut agent1
                };
                let mut iterations = 0;
                loop {
                    let view = engine.player_view(player);
                    let available = engine.available_commands(player);
                    let cmd = agent.decide(&view, &available);
                    engine.submit_command(player, cmd.clone());
                    if matches!(cmd, Command::EndTurn) {
                        break;
                    }
                    iterations += 1;
                    if iterations > 100 {
                        engine.submit_command(player, Command::EndTurn);
                        break;
                    }
                }
            }
        }

        // Verify the unit moved
        let world = engine.world().borrow();
        if let Some(idx) = world.units.get(uid) {
            let final_pos = world.units.position[idx];
            assert_ne!(final_pos, initial_pos, "AI unit should have moved from starting position");
        }
    }

    #[test]
    fn test_ai_attacks_adjacent_enemy() {
        let engine = Engine::new_game(&test_config()).unwrap();
        let _attacker = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });
        let _defender = spawn_warrior(&engine, PlayerId(1), TileCoord { x: 5, y: 6 });
        engine.update_visibility(PlayerId(0));

        let mut agent = SimpleAgent::new(ChaCha8Rng::seed_from_u64(42));
        let view = engine.player_view(PlayerId(0));
        let available = engine.available_commands(PlayerId(0));
        let cmd = agent.decide(&view, &available);

        assert!(
            matches!(cmd, Command::AttackUnit { .. }),
            "AI should attack adjacent enemy, got: {:?}",
            cmd
        );
    }
}
