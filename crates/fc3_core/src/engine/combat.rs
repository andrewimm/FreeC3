use mlua::{Table, Value};

use crate::protocol::{CommandResult, Event, GameError};
use crate::scripting::api_city::city_id_to_lua;
use crate::scripting::api_unit::unit_id_to_lua;
use crate::types::PlayerId;

use super::{alive_players, Engine};

impl Engine {
    pub(super) fn handle_attack_unit(
        &mut self,
        player: PlayerId,
        attacker_id: crate::id::UnitId,
        defender_id: crate::id::UnitId,
    ) -> CommandResult {
        // Validate attacker
        let (attacker_pos, attacker_owner, attacker_attack) = {
            let world = self.world.borrow();
            let idx = match world.units.get(attacker_id) {
                Some(i) => i,
                None => return CommandResult::err(GameError::InvalidUnit),
            };
            if world.units.owner[idx] != player {
                return CommandResult::err(GameError::InvalidUnit);
            }
            if world.units.movement[idx] <= 0 {
                return CommandResult::err(GameError::NotEnoughMovement);
            }
            let unit_type = world.unit_types.get(world.units.unit_type[idx]);
            (
                world.units.position[idx],
                world.units.owner[idx],
                unit_type.map_or(0, |t| t.attack),
            )
        };

        // Validate defender
        let (defender_pos, defender_owner, defender_defense, defender_fortified) = {
            let world = self.world.borrow();
            let idx = match world.units.get(defender_id) {
                Some(i) => i,
                None => return CommandResult::err(GameError::InvalidUnit),
            };
            let unit_type = world.unit_types.get(world.units.unit_type[idx]);
            (
                world.units.position[idx],
                world.units.owner[idx],
                unit_type.map_or(0, |t| t.defense),
                world.units.fortified[idx],
            )
        };

        // Cannot attack own unit
        if attacker_owner == defender_owner {
            return CommandResult::err(GameError::InvalidTarget);
        }

        // Defender must be adjacent
        {
            let world = self.world.borrow();
            let neighbors = world.tiles.neighbors(attacker_pos.x, attacker_pos.y);
            if !neighbors.contains(&defender_pos) {
                return CommandResult::err(GameError::InvalidTarget);
            }
        }

        // Read combat stats from world
        let (
            attacker_hp,
            attacker_max_hp,
            defender_hp,
            defender_max_hp,
            defender_terrain,
            defender_vegetation,
            defender_in_city,
        ) = {
            let world = self.world.borrow();
            let (Some(a_idx), Some(d_idx)) =
                (world.units.get(attacker_id), world.units.get(defender_id))
            else {
                return CommandResult::err(GameError::InvalidUnit);
            };
            let d_tile = world.tiles.idx(defender_pos.x, defender_pos.y);
            let in_city = world
                .cities
                .iter_alive()
                .any(|(_, idx)| world.cities.position[idx] == defender_pos);
            (
                world.units.hp[a_idx],
                world.units.max_hp[a_idx],
                world.units.hp[d_idx],
                world.units.max_hp[d_idx],
                world.tiles.terrain[d_tile],
                world.tiles.vegetation[d_tile],
                in_city,
            )
        };

        let mut events = Vec::new();
        events.push(Event::CombatStarted {
            attacker: attacker_id,
            defender: defender_id,
            tile: defender_pos,
        });

        // on_pre_combat modifies the strengths (terrain/fortification bonuses) or
        // cancels the combat, on_resolve_combat runs the combat rounds
        let fight = || -> mlua::Result<Table> {
            let lua = &self.scripts.lua;
            let ctx = lua.create_table()?;
            ctx.set("attacker_id", unit_id_to_lua(attacker_id))?;
            ctx.set("defender_id", unit_id_to_lua(defender_id))?;
            // Where each stands, for what lies between them
            ctx.set("attacker_x", attacker_pos.x)?;
            ctx.set("attacker_y", attacker_pos.y)?;
            ctx.set("defender_x", defender_pos.x)?;
            ctx.set("defender_y", defender_pos.y)?;
            ctx.set("attacker_strength", attacker_attack)?;
            ctx.set("defender_strength", defender_defense)?;
            ctx.set("attacker_hp", attacker_hp)?;
            ctx.set("attacker_max_hp", attacker_max_hp)?;
            ctx.set("defender_hp", defender_hp)?;
            ctx.set("defender_max_hp", defender_max_hp)?;
            ctx.set("defender_terrain", super::terrain_to_str(defender_terrain))?;
            ctx.set(
                "defender_vegetation",
                super::vegetation_to_str(defender_vegetation),
            )?;
            ctx.set("defender_fortified", defender_fortified)?;
            ctx.set("defender_in_city", defender_in_city)?;
            ctx.set("rounds", lua.create_table()?)?;

            let ctx = self.scripts.fire_hook("on_pre_combat", ctx)?;
            if ctx.get::<bool>("__cancelled")? {
                let cancelled = lua.create_table()?;
                cancelled.set("cancelled", true)?;
                cancelled.set("reason", ctx.get::<Value>("__cancel_reason")?)?;
                return Ok(cancelled);
            }
            let ctx = self.scripts.fire_hook("on_resolve_combat", ctx)?;
            self.scripts.fire_hook("on_post_combat", ctx)
        };

        let (final_attacker_hp, final_defender_hp, combat_rounds) = match fight() {
            Ok(table) => {
                // Check if combat was cancelled
                if table.get::<bool>("cancelled").unwrap_or(false) {
                    let reason: String = table
                        .get::<String>("reason")
                        .unwrap_or_else(|_| "cancelled".to_string());
                    return CommandResult::ok(Event::MoveBlocked {
                        unit_id: attacker_id,
                        reason,
                    });
                }

                let a_hp = table.get::<i64>("attacker_hp").unwrap_or(0) as i32;
                let d_hp = table.get::<i64>("defender_hp").unwrap_or(0) as i32;

                // Extract combat rounds if available
                let rounds: Vec<(i32, i32)> =
                    if let Ok(rounds_table) = table.get::<mlua::Table>("rounds") {
                        let mut r = Vec::new();
                        let len = rounds_table.len().unwrap_or(0);
                        for i in 1..=len {
                            if let Ok(round) = rounds_table.get::<mlua::Table>(i) {
                                let ahp = round.get::<i64>("attacker_hp").unwrap_or(0) as i32;
                                let dhp = round.get::<i64>("defender_hp").unwrap_or(0) as i32;
                                r.push((ahp, dhp));
                            }
                        }
                        r
                    } else {
                        Vec::new()
                    };

                (a_hp, d_hp, rounds)
            }
            Err(_) => {
                // Fallback: no combat hooks, attacker loses
                (0, defender_hp, Vec::new())
            }
        };

        // Emit combat round events
        for (i, (ahp, dhp)) in combat_rounds.iter().enumerate() {
            events.push(Event::CombatRound {
                round: (i + 1) as u32,
                attacker_hp: *ahp,
                defender_hp: *dhp,
            });
        }

        // Determine winner/loser and apply results
        let attacker_won = final_defender_hp <= 0;
        let (winner_id, loser_id, winner_hp) = if attacker_won {
            (attacker_id, defender_id, final_attacker_hp)
        } else {
            (defender_id, attacker_id, final_defender_hp)
        };

        events.push(Event::CombatResolved {
            winner: winner_id,
            loser: loser_id,
            winner_hp,
        });

        // Apply HP changes and clear attacker destination
        {
            let mut world = self.world.borrow_mut();
            if let Some(idx) = world.units.get(attacker_id) {
                world.units.hp[idx] = final_attacker_hp;
                // Attacker movement set to 0 after combat
                world.units.movement[idx] = 0;
                world.units.destination[idx] = None;
            }
            if let Some(idx) = world.units.get(defender_id) {
                world.units.hp[idx] = final_defender_hp;
            }
        }

        // Destroy the loser
        let loser_pos = if attacker_won {
            defender_pos
        } else {
            attacker_pos
        };
        {
            let mut world = self.world.borrow_mut();
            world.units.destroy(loser_id);
        }
        events.push(Event::UnitDestroyed {
            unit_id: loser_id,
            at: loser_pos,
        });

        // If attacker won, move attacker to defender's tile (only if no other enemies remain)
        if attacker_won {
            let can_advance = {
                let world = self.world.borrow();
                let has_enemies = world.units.iter_alive().any(|(_, uidx)| {
                    world.units.position[uidx] == defender_pos
                        && world.units.owner[uidx] != attacker_owner
                });
                !has_enemies
            };

            if can_advance {
                {
                    let mut world = self.world.borrow_mut();
                    if let Some(idx) = world.units.get(attacker_id) {
                        world.units.position[idx] = defender_pos;
                    }
                }

                // Check for city capture: is there a city at defender_pos owned by the defender's owner?
                let capture_info = {
                    let world = self.world.borrow();
                    let mut found = None;
                    for (cid, idx) in world.cities.iter_alive() {
                        if world.cities.position[idx] == defender_pos
                            && world.cities.owner[idx] == defender_owner
                        {
                            // Check if there are any remaining defenders
                            let has_defenders = world.units.iter_alive().any(|(_, uidx)| {
                                world.units.owner[uidx] == defender_owner
                                    && world.units.position[uidx] == defender_pos
                            });
                            if !has_defenders {
                                found = Some(cid);
                            }
                            break;
                        }
                    }
                    found
                };

                if let Some(city_id) = capture_info {
                    // The city and its land change hands, and the new owner has to
                    // choose what it builds
                    {
                        let mut world = self.world.borrow_mut();
                        let world = &mut *world;
                        if let Some(idx) = world.cities.get(city_id) {
                            world.cities.owner[idx] = attacker_owner;
                            world.unit_support_stale = true;
                            world.cities.producing[idx] = None;
                            world.cities.production_cost[idx] = 0;

                            let city_pos = world.cities.position[idx];
                            for tile in Self::city_radius_static(&world.tiles, city_pos) {
                                let tile_idx = world.tiles.idx(tile.x, tile.y);
                                if world.tiles.owner[tile_idx] == Some(defender_owner) {
                                    world.tiles.owner[tile_idx] = Some(attacker_owner);
                                }
                            }
                        }
                    }

                    // What else a conquest does to a city is up to the rules
                    self.fire_hook_simple(
                        "on_city_captured",
                        &[
                            ("city_id", city_id_to_lua(city_id)),
                            ("old_owner", defender_owner.0 as i64),
                            ("new_owner", attacker_owner.0 as i64),
                        ],
                    );

                    let new_population = {
                        let world = self.world.borrow();
                        let idx = world.cities.get(city_id);
                        idx.map(|idx| world.cities.population[idx])
                    };
                    if let Some(new_population) = new_population {
                        events.push(Event::CityCaptured {
                            city_id,
                            old_owner: defender_owner,
                            new_owner: attacker_owner,
                            new_population,
                        });

                        // The new owner's citizens are put to work anew
                        self.arrange_citizens(city_id);
                    }
                }
            }
        }

        // Update fog of war for both players
        self.update_visibility(attacker_owner);
        self.update_visibility(defender_owner);

        // Check if the loser's owner has been eliminated
        let loser_owner = if attacker_won {
            defender_owner
        } else {
            attacker_owner
        };
        self.check_elimination(loser_owner, &mut events);

        CommandResult::with_events(events)
    }

    /// Checks if a player has been eliminated (0 units AND 0 cities).
    /// If so, marks them as dead and emits events.
    fn check_elimination(&self, player: PlayerId, events: &mut Vec<Event>) {
        let mut world = self.world.borrow_mut();
        let has_units = world
            .units
            .iter_alive()
            .any(|(_, idx)| world.units.owner[idx] == player);
        let has_cities = world
            .cities
            .iter_alive()
            .any(|(_, idx)| world.cities.owner[idx] == player);
        if !has_units && !has_cities {
            if let Some(p) = world.players.get_mut(player.0 as usize) {
                if p.alive {
                    p.alive = false;
                    drop(world);
                    events.push(Event::PlayerEliminated { player });

                    // Check if only one player remains
                    let world = self.world.borrow();
                    if let [winner] = alive_players(&world)[..] {
                        events.push(Event::GameOver { winner });
                    }
                }
            }
        }
    }
}
