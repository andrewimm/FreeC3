use mlua::{Table, Value};

use crate::id::{CityId, UnitId};
use crate::protocol::{CommandResult, Event, GameError};
use crate::scripting::api_city::city_id_to_lua;
use crate::scripting::api_unit::{lua_to_unit_id, unit_id_to_lua};
use crate::types::{PlayerId, TileCoord};

use super::{alive_players, terrain_to_str, vegetation_to_str, Engine};

/// How a fight ended, as the rules left it.
enum Fight {
    /// A rule called it off before a blow was struck.
    Cancelled(String),
    Fought {
        attacker_hp: i32,
        defender_hp: i32,
        /// The hit points of the attacker and the defender after each round.
        rounds: Vec<(i32, i32)>,
        /// What the attack takes of the attacker's movement.
        movement_cost: i32,
        /// Whether it was the defender that broke off a fight both have survived.
        defender_retreated: bool,
    },
}

impl Engine {
    /// A unit attacks a tile beside it. The rules say whether it may
    /// (`on_can_attack`), which of the enemy units there can defend themselves
    /// (`on_can_defend`) and which of those answers (`on_choose_defender`), and
    /// then fight it out. Where none can defend, there is no fight: the unit walks
    /// in and captures them. So it does when it has destroyed the last that could.
    pub(super) fn handle_attack(
        &mut self,
        player: PlayerId,
        attacker_id: UnitId,
        target: TileCoord,
    ) -> CommandResult {
        let attacker_pos = {
            let world = self.world.borrow();
            let Some(idx) = world.units.get(attacker_id) else {
                return CommandResult::err(GameError::InvalidUnit);
            };
            if world.units.owner[idx] != player {
                return CommandResult::err(GameError::InvalidUnit);
            }
            if world.units.movement[idx] <= 0 {
                return CommandResult::err(GameError::NotEnoughMovement);
            }
            let position = world.units.position[idx];
            if !world.tiles.in_bounds(target.x, target.y)
                || !world
                    .tiles
                    .neighbors(position.x, position.y)
                    .contains(&target)
            {
                return CommandResult::err(GameError::InvalidTarget);
            }
            position
        };

        if self.enemies_at(player, target).is_empty() {
            return CommandResult::err(GameError::InvalidTarget);
        }
        if let Some(reason) = self.attack_refusal(attacker_id, target) {
            return CommandResult::err(GameError::Custom(reason));
        }
        let defenders = self.defenders_at(player, target);
        let Some(defender_id) = self.choose_defender(attacker_id, target, &defenders) else {
            // Nobody to fight: the step onto the tile is all it takes
            let mut events = Vec::new();
            self.spend_step(attacker_id, attacker_pos, target);
            let losers = self.take_tile(player, attacker_id, attacker_pos, target, &mut events);
            self.update_visibility(player);
            for loser in losers {
                self.update_visibility(loser);
                self.check_elimination(loser, &mut events);
            }
            return CommandResult::with_events(events);
        };
        let (defender_owner, defender_hp) = {
            let world = self.world.borrow();
            let Some(idx) = world.units.get(defender_id) else {
                return CommandResult::err(GameError::InvalidUnit);
            };
            (world.units.owner[idx], world.units.hp[idx])
        };
        // Who fights, for the one that is left to be told whom it fought
        let attacker_side = self.side_of(attacker_id);
        let defender_side = self.side_of(defender_id);

        let (final_attacker_hp, final_defender_hp, rounds, movement_cost, defender_retreated) =
            match self.fight(attacker_id, defender_id) {
                Ok(Fight::Cancelled(reason)) => {
                    return CommandResult::ok(Event::MoveBlocked {
                        unit_id: attacker_id,
                        reason,
                    });
                }
                Ok(Fight::Fought {
                    attacker_hp,
                    defender_hp,
                    rounds,
                    movement_cost,
                    defender_retreated,
                }) => (
                    attacker_hp,
                    defender_hp,
                    rounds,
                    movement_cost,
                    defender_retreated,
                ),
                // Without rules to fight by, the attacker loses
                Err(_) => (0, defender_hp, Vec::new(), i32::MAX, false),
            };

        let mut events = vec![Event::CombatStarted {
            attacker: attacker_id,
            defender: defender_id,
            tile: target,
        }];
        for (i, (attacker_hp, defender_hp)) in rounds.iter().enumerate() {
            events.push(Event::CombatRound {
                round: (i + 1) as u32,
                attacker_hp: *attacker_hp,
                defender_hp: *defender_hp,
            });
        }

        // Both are left with what the fight left them, and the attacker with
        // what the attack left of its movement
        {
            let mut world = self.world.borrow_mut();
            if let Some(idx) = world.units.get(attacker_id) {
                world.units.hp[idx] = final_attacker_hp;
                let left = world.units.movement[idx].saturating_sub(movement_cost.max(0));
                world.units.movement[idx] = left.max(0);
                world.units.destination[idx] = None;
            }
            if let Some(idx) = world.units.get(defender_id) {
                world.units.hp[idx] = final_defender_hp;
            }
        }

        // The one that is out of hit points is destroyed. Where the rules ended
        // the fight with both standing, one of them has broken it off.
        let attacker_won = final_defender_hp <= 0;
        let loser = if attacker_won {
            Some((defender_id, attacker_id, final_attacker_hp, target))
        } else if final_attacker_hp <= 0 {
            Some((attacker_id, defender_id, final_defender_hp, attacker_pos))
        } else {
            None
        };
        let Some((loser_id, winner_id, winner_hp, loser_pos)) = loser else {
            let (unit_id, hp) = if defender_retreated {
                (defender_id, final_defender_hp)
            } else {
                (attacker_id, final_attacker_hp)
            };
            events.push(Event::UnitRetreated { unit_id, hp });
            // Both have come through it, and neither has won
            self.learn_from_fight(attacker_id, "attacker", false, &defender_side, &mut events);
            self.learn_from_fight(defender_id, "defender", false, &attacker_side, &mut events);
            return CommandResult::with_events(events);
        };
        events.push(Event::CombatResolved {
            winner: winner_id,
            loser: loser_id,
            winner_hp,
        });
        self.world.borrow_mut().units.destroy(loser_id);
        events.push(Event::UnitDestroyed {
            unit_id: loser_id,
            at: loser_pos,
        });
        let (role, beaten) = if attacker_won {
            ("attacker", &defender_side)
        } else {
            ("defender", &attacker_side)
        };
        self.learn_from_fight(winner_id, role, true, beaten, &mut events);

        // The attacker takes the tile once nobody is left to hold it, and with it
        // the units there that cannot defend themselves and a city that stands
        // there
        let mut losers = vec![defender_owner];
        if attacker_won && self.defenders_at(player, target).is_empty() {
            losers.extend(self.take_tile(player, attacker_id, attacker_pos, target, &mut events));
        }
        if !attacker_won {
            losers.push(player);
        }
        losers.sort_unstable();
        losers.dedup();

        self.update_visibility(player);
        for loser in losers {
            if loser != player {
                self.update_visibility(loser);
            }
            self.check_elimination(loser, &mut events);
        }

        CommandResult::with_events(events)
    }

    /// The name of a unit's type and its owner, for a unit that is there.
    fn side_of(&self, unit_id: UnitId) -> Option<(String, PlayerId)> {
        let world = self.world.borrow();
        let idx = world.units.get(unit_id)?;
        let unit_type = world.unit_types.get(world.units.unit_type[idx])?;
        Some((unit_type.name.clone(), world.units.owner[idx]))
    }

    /// Tells the rules that a unit has come out of a fight alive
    /// (`on_combat_experience`): as the attacker or the defender, having `won`
    /// it by destroying the `opponent` or not. What it has learned from the
    /// fight is theirs to say. Where they have raised its level of experience,
    /// the players are told.
    fn learn_from_fight(
        &self,
        unit_id: UnitId,
        role: &str,
        won: bool,
        opponent: &Option<(String, PlayerId)>,
        events: &mut Vec<Event>,
    ) {
        let level = || {
            let world = self.world.borrow();
            let idx = world.units.get(unit_id)?;
            Some(world.units.experience[idx])
        };
        let (Some(before), Some((unit_type, owner))) = (level(), self.side_of(unit_id)) else {
            return;
        };
        let context = || -> mlua::Result<Table> {
            let ctx = self.scripts.lua.create_table()?;
            ctx.set("unit_id", unit_id_to_lua(unit_id))?;
            ctx.set("unit_type", unit_type.as_str())?;
            ctx.set("player_id", owner.0)?;
            ctx.set("role", role)?;
            ctx.set("won", won)?;
            if let Some((opponent_type, opponent_owner)) = opponent {
                ctx.set("opponent_type", opponent_type.as_str())?;
                ctx.set("opponent_owner", opponent_owner.0)?;
            }
            ctx.set("turn", self.turn_state.turn_number)?;
            Ok(ctx)
        };
        // Errors in the rules are ignored, as for other hooks
        if let Ok(ctx) = context() {
            let _ = self.scripts.fire_hook("on_combat_experience", ctx);
        }

        let world = self.world.borrow();
        let promoted = level().filter(|&after| after > before);
        let promoted = promoted.and_then(|after| world.experience_levels.get(after.into()));
        if let Some(level) = promoted {
            events.push(Event::UnitPromoted {
                unit_id,
                experience: level.id.clone(),
            });
        }
    }

    /// A unit walks onto a tile beside it that no enemy holds against it any
    /// more. The enemy units still there are captured, and so is a city. Returns
    /// the players who lost something by it.
    fn take_tile(
        &mut self,
        player: PlayerId,
        unit_id: UnitId,
        from: TileCoord,
        target: TileCoord,
        events: &mut Vec<Event>,
    ) -> Vec<PlayerId> {
        let mut losers = Vec::new();
        for captive in self.enemies_at(player, target) {
            losers.extend(self.capture_unit(captive, unit_id, player, events));
        }

        let movement_left = {
            let mut world = self.world.borrow_mut();
            let Some(idx) = world.units.get(unit_id) else {
                return losers;
            };
            world.units.position[idx] = target;
            world.units.movement[idx]
        };
        events.push(Event::UnitMoved {
            unit_id,
            from,
            to: target,
            movement_left,
        });

        let city = {
            let world = self.world.borrow();
            let mut cities = world.cities.iter_alive();
            cities
                .find(|&(_, idx)| {
                    world.cities.position[idx] == target && world.cities.owner[idx] != player
                })
                .map(|(city_id, idx)| (city_id, world.cities.owner[idx]))
        };
        if let Some((city_id, old_owner)) = city {
            self.capture_city(city_id, old_owner, player, events);
            losers.push(old_owner);
        }
        losers
    }

    /// A unit that cannot defend itself falls to the player whose unit has
    /// reached it. It changes hands, unless the rules make something else of it
    /// (`on_capture_unit`, which clears `kept`): then it is gone. Returns the
    /// player who lost it.
    fn capture_unit(
        &mut self,
        unit_id: UnitId,
        captor_id: UnitId,
        new_owner: PlayerId,
        events: &mut Vec<Event>,
    ) -> Option<PlayerId> {
        let (old_owner, at, type_name) = {
            let world = self.world.borrow();
            let idx = world.units.get(unit_id)?;
            let unit_type = world.unit_types.get(world.units.unit_type[idx]);
            (
                world.units.owner[idx],
                world.units.position[idx],
                unit_type.map(|unit_type| unit_type.name.clone()),
            )
        };
        let ask = || -> mlua::Result<bool> {
            let ctx = self.scripts.lua.create_table()?;
            ctx.set("unit_id", unit_id_to_lua(unit_id))?;
            ctx.set("unit_type", type_name)?;
            ctx.set("captor_id", unit_id_to_lua(captor_id))?;
            ctx.set("old_owner", old_owner.0)?;
            ctx.set("new_owner", new_owner.0)?;
            ctx.set("x", at.x)?;
            ctx.set("y", at.y)?;
            ctx.set("kept", true)?;
            self.scripts.fire_hook("on_capture_unit", ctx)?.get("kept")
        };
        let kept = ask().unwrap_or(true);

        {
            let mut world = self.world.borrow_mut();
            let world = &mut *world;
            if !kept {
                world.units.destroy(unit_id);
            } else if let Some(idx) = world.units.get(unit_id) {
                // It is its new owner's from the next turn on, and drops what it
                // was doing
                world.units.owner[idx] = new_owner;
                world.units.movement[idx] = 0;
                world.units.fortified[idx] = false;
                world.units.skipped[idx] = false;
                world.units.current_action[idx] = None;
                world.units.action_turns_left[idx] = 0;
                world.units.destination[idx] = None;
            }
            world.unit_support_stale = true;
            world.sight_stale = true;
        }
        events.push(Event::UnitCaptured {
            unit_id,
            old_owner,
            new_owner,
            at,
            kept,
        });
        Some(old_owner)
    }

    /// Takes from a unit what a step onto a tile beside it costs, or what it has
    /// left.
    fn spend_step(&mut self, unit_id: UnitId, from: TileCoord, to: TileCoord) {
        let unit_type = {
            let world = self.world.borrow();
            let Some(idx) = world.units.get(unit_id) else {
                return;
            };
            world.units.unit_type[idx]
        };
        let cost = self.calculate_tile_cost(unit_id, unit_type, from, to);
        let mut world = self.world.borrow_mut();
        if let Some(idx) = world.units.get(unit_id) {
            let left = world.units.movement[idx].saturating_sub(cost.max(0));
            world.units.movement[idx] = left.max(0);
            world.units.has_moved[idx] = true;
            world.units.destination[idx] = None;
        }
    }

    /// The enemy units on a tile that can defend themselves: the `on_can_defend`
    /// hook. Without a rule all of them can.
    fn defenders_at(&self, player: PlayerId, tile: TileCoord) -> Vec<UnitId> {
        let mut enemies = self.enemies_at(player, tile);
        enemies.retain(|&unit_id| self.unit_rule("on_can_defend", "can_defend", unit_id));
        enemies
    }

    /// The units on a tile that a unit of `player` would have to fight there.
    pub(super) fn enemies_at(&self, player: PlayerId, tile: TileCoord) -> Vec<UnitId> {
        let world = self.world.borrow();
        let units = world.units.iter_alive();
        units
            .filter(|&(_, idx)| {
                world.units.position[idx] == tile && world.units.owner[idx] != player
            })
            .map(|(unit_id, _)| unit_id)
            .collect()
    }

    /// Why the rules will not have a unit attack a tile, if they will not: the
    /// `on_can_attack` hook, which sets `blocked` and a `reason`. It is told
    /// whether there is anybody on the tile to fight (`target_defended`). Without
    /// a rule any unit may attack any tile beside it.
    pub(super) fn attack_refusal(&self, attacker_id: UnitId, target: TileCoord) -> Option<String> {
        let (owner, position, type_name, class, strength, terrain) = {
            let world = self.world.borrow();
            let idx = world.units.get(attacker_id)?;
            let unit_type = world.unit_types.get(world.units.unit_type[idx])?;
            (
                world.units.owner[idx],
                world.units.position[idx],
                unit_type.name.clone(),
                unit_type.class.clone(),
                unit_type.attack,
                world.tiles.terrain[world.tiles.idx(target.x, target.y)],
            )
        };
        let defended = !self.defenders_at(owner, target).is_empty();
        let ask = || -> mlua::Result<Option<String>> {
            let ctx = self.scripts.lua.create_table()?;
            ctx.set("attacker_id", unit_id_to_lua(attacker_id))?;
            ctx.set("attacker_type", type_name)?;
            ctx.set("attacker_class", class)?;
            ctx.set("attacker_strength", strength)?;
            ctx.set("attacker_x", position.x)?;
            ctx.set("attacker_y", position.y)?;
            ctx.set("target_x", target.x)?;
            ctx.set("target_y", target.y)?;
            ctx.set("target_terrain", terrain_to_str(terrain))?;
            ctx.set("target_defended", defended)?;
            ctx.set("blocked", false)?;
            let ctx = self.scripts.fire_hook("on_can_attack", ctx)?;
            if !ctx.get::<bool>("blocked")? {
                return Ok(None);
            }
            let reason: Option<String> = ctx.get("reason")?;
            Ok(Some(reason.unwrap_or_else(|| "cannot attack".to_string())))
        };
        ask().unwrap_or(None)
    }

    /// Which of the enemy units on a tile answers an attack: the
    /// `on_choose_defender` hook, which is told what each would fight with and
    /// names one of them. Without a rule it is the first.
    fn choose_defender(
        &self,
        attacker_id: UnitId,
        target: TileCoord,
        candidates: &[UnitId],
    ) -> Option<UnitId> {
        let first = *candidates.first()?;
        if candidates.len() == 1 {
            return Some(first);
        }
        let ask = || -> mlua::Result<UnitId> {
            let lua = &self.scripts.lua;
            let list = lua.create_table()?;
            for &candidate in candidates {
                let fight = self.combat_strengths(attacker_id, candidate)?;
                let entry = lua.create_table()?;
                entry.set("unit_id", unit_id_to_lua(candidate))?;
                entry.set("hp", fight.get::<Value>("defender_hp")?)?;
                entry.set("max_hp", fight.get::<Value>("defender_max_hp")?)?;
                for strength in ["attacker_strength", "defender_strength"] {
                    entry.set(strength, fight.get::<Value>(strength)?)?;
                }
                list.push(entry)?;
            }
            let ctx = lua.create_table()?;
            ctx.set("attacker_id", unit_id_to_lua(attacker_id))?;
            ctx.set("x", target.x)?;
            ctx.set("y", target.y)?;
            ctx.set("candidates", list)?;
            ctx.set("defender_id", unit_id_to_lua(first))?;
            let ctx = self.scripts.fire_hook("on_choose_defender", ctx)?;
            Ok(lua_to_unit_id(ctx.get("defender_id")?))
        };
        let chosen = ask().unwrap_or(first);
        Some(if candidates.contains(&chosen) {
            chosen
        } else {
            first
        })
    }

    /// What two units would fight each other with: everything the rules are told
    /// about a fight, after `on_calculate_combat_strength` has made of the
    /// strengths of their types what the land and the rest make of them. Firing it
    /// changes nothing, so it serves to compare defenders as well as to fight.
    fn combat_strengths(&self, attacker_id: UnitId, defender_id: UnitId) -> mlua::Result<Table> {
        let ctx = self.scripts.lua.create_table()?;
        {
            let world = self.world.borrow();
            let (Some(a), Some(d)) = (world.units.get(attacker_id), world.units.get(defender_id))
            else {
                return Err(mlua::Error::external("a unit of the fight is gone"));
            };
            let attacker_type = world.unit_types.get(world.units.unit_type[a]);
            let defender_type = world.unit_types.get(world.units.unit_type[d]);
            let from = world.units.position[a];
            let at = world.units.position[d];
            let tile = world.tiles.idx(at.x, at.y);
            let mut cities = world.cities.iter_alive();
            let city = cities.find(|&(_, idx)| world.cities.position[idx] == at);

            ctx.set("attacker_id", unit_id_to_lua(attacker_id))?;
            ctx.set("defender_id", unit_id_to_lua(defender_id))?;
            ctx.set("attacker_type", attacker_type.map(|t| t.name.as_str()))?;
            ctx.set("defender_type", defender_type.map(|t| t.name.as_str()))?;
            ctx.set("attacker_class", attacker_type.map(|t| t.class.as_str()))?;
            ctx.set("defender_class", defender_type.map(|t| t.class.as_str()))?;
            // Where each stands, for what lies between them
            ctx.set("attacker_x", from.x)?;
            ctx.set("attacker_y", from.y)?;
            ctx.set("defender_x", at.x)?;
            ctx.set("defender_y", at.y)?;
            // The ids of their levels of experience
            let level = |idx: usize| {
                let level = world
                    .experience_levels
                    .get(world.units.experience[idx].into());
                level.map(|level| level.id.as_str())
            };
            ctx.set("attacker_experience", level(a))?;
            ctx.set("defender_experience", level(d))?;
            ctx.set("attacker_strength", attacker_type.map_or(0, |t| t.attack))?;
            ctx.set("defender_strength", defender_type.map_or(0, |t| t.defense))?;
            ctx.set("attacker_hp", world.units.hp[a])?;
            ctx.set("attacker_max_hp", world.units.max_hp[a])?;
            ctx.set("defender_hp", world.units.hp[d])?;
            ctx.set("defender_max_hp", world.units.max_hp[d])?;
            ctx.set(
                "defender_terrain",
                terrain_to_str(world.tiles.terrain[tile]),
            )?;
            ctx.set(
                "defender_vegetation",
                vegetation_to_str(world.tiles.vegetation[tile]),
            )?;
            ctx.set("defender_fortified", world.units.fortified[d])?;
            ctx.set("defender_in_city", city.is_some())?;
            ctx.set(
                "defender_city_id",
                city.map(|(city_id, _)| city_id_to_lua(city_id)),
            )?;
            ctx.set(
                "defender_city_population",
                city.map(|(_, idx)| world.cities.population[idx]),
            )?;
        }
        self.scripts.fire_hook("on_calculate_combat_strength", ctx)
    }

    /// Has two units fight. `on_pre_combat` may call it off, `on_resolve_combat`
    /// fights the rounds, and `on_post_combat` sees how it went. The rules also
    /// say what the attack costs the attacker in movement (`movement_cost`: all
    /// it has left, unless they say less) and, where they end the fight with both
    /// standing, which of them broke it off (`retreated`: "attacker" or
    /// "defender").
    fn fight(&self, attacker_id: UnitId, defender_id: UnitId) -> mlua::Result<Fight> {
        let ctx = self.combat_strengths(attacker_id, defender_id)?;
        let movement_left = {
            let world = self.world.borrow();
            let idx = world.units.get(attacker_id);
            idx.map_or(0, |idx| world.units.movement[idx])
        };
        ctx.set("movement_cost", movement_left)?;
        ctx.set("rounds", self.scripts.lua.create_table()?)?;

        let ctx = self.scripts.fire_hook("on_pre_combat", ctx)?;
        if ctx.get::<bool>("__cancelled")? {
            let reason: Option<String> = ctx.get("__cancel_reason")?;
            return Ok(Fight::Cancelled(
                reason.unwrap_or_else(|| "cancelled".to_string()),
            ));
        }
        let ctx = self.scripts.fire_hook("on_resolve_combat", ctx)?;
        let ctx = self.scripts.fire_hook("on_post_combat", ctx)?;

        let hp = |key: &str| ctx.get::<i64>(key).unwrap_or(0) as i32;
        let mut rounds = Vec::new();
        if let Ok(list) = ctx.get::<Table>("rounds") {
            for round in list.sequence_values::<Table>().flatten() {
                let after = |key: &str| round.get::<i64>(key).unwrap_or(0) as i32;
                rounds.push((after("attacker_hp"), after("defender_hp")));
            }
        }
        let movement_cost: Option<i64> = ctx.get("movement_cost").unwrap_or(None);
        let retreated: Option<String> = ctx.get("retreated").unwrap_or(None);
        Ok(Fight::Fought {
            attacker_hp: hp("attacker_hp"),
            defender_hp: hp("defender_hp"),
            rounds,
            movement_cost: movement_cost.map_or(movement_left, |cost| cost as i32),
            defender_retreated: retreated.as_deref() == Some("defender"),
        })
    }

    /// A city falls to the player whose unit has walked into it: the city and its
    /// land change hands, and the new owner has to choose what it builds.
    fn capture_city(
        &mut self,
        city_id: CityId,
        old_owner: PlayerId,
        new_owner: PlayerId,
        events: &mut Vec<Event>,
    ) {
        {
            let mut world = self.world.borrow_mut();
            let world = &mut *world;
            let Some(idx) = world.cities.get(city_id) else {
                return;
            };
            world.cities.owner[idx] = new_owner;
            world.unit_support_stale = true;
            world.cities.producing[idx] = None;
            world.cities.production_cost[idx] = 0;

            let city_pos = world.cities.position[idx];
            for tile in Self::city_radius_static(&world.tiles, city_pos) {
                let tile_idx = world.tiles.idx(tile.x, tile.y);
                if world.tiles.owner[tile_idx] == Some(old_owner) {
                    world.tiles.owner[tile_idx] = Some(new_owner);
                }
            }
        }

        // What else a conquest does to a city is up to the rules
        self.fire_hook_simple(
            "on_city_captured",
            &[
                ("city_id", city_id_to_lua(city_id)),
                ("old_owner", old_owner.0 as i64),
                ("new_owner", new_owner.0 as i64),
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
                old_owner,
                new_owner,
                new_population,
            });

            // The new owner's citizens are put to work anew
            self.arrange_citizens(city_id);
        }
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
