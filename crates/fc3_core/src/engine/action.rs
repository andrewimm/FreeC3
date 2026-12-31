use mlua::Table;

use crate::id::UnitId;
use crate::protocol::{CommandResult, Event, GameError};
use crate::scripting::api_city::city_id_to_lua;
use crate::scripting::api_unit::unit_id_to_lua;
use crate::types::{PlayerId, TileCoord};

use super::{blocked_reason, Engine};

impl Engine {
    pub(super) fn handle_perform_action(
        &mut self,
        player: PlayerId,
        unit_id: UnitId,
        action_id: String,
    ) -> CommandResult {
        // Validate unit exists, alive, owned by player
        let (pos, unit_type_id) = {
            let world = self.world.borrow();
            let idx = match world.units.get(unit_id) {
                Some(i) => i,
                None => return CommandResult::err(GameError::InvalidUnit),
            };
            if world.units.owner[idx] != player {
                return CommandResult::err(GameError::InvalidUnit);
            }
            let movement = world.units.movement[idx];
            if movement <= 0 {
                return CommandResult::err(GameError::NotEnoughMovement);
            }
            if world.units.skipped[idx] || world.units.fortified[idx] {
                return CommandResult::err(GameError::Custom(
                    "unit is skipped or fortified".to_string(),
                ));
            }
            if world.units.current_action[idx].is_some() {
                return CommandResult::err(GameError::Custom(
                    "unit already has an active action".to_string(),
                ));
            }
            (world.units.position[idx], world.units.unit_type[idx])
        };

        // Check action_id is in unit type's actions list
        {
            let world = self.world.borrow();
            let has_action = world
                .unit_types
                .get(unit_type_id)
                .is_some_and(|ut| ut.actions.contains(&action_id));
            if !has_action {
                return CommandResult::err(GameError::Custom(format!(
                    "unit type does not have action '{action_id}'"
                )));
            }
        }

        // Check action exists in ActionRegistry and get its properties
        let (turns, consumes_unit) = {
            let world = self.world.borrow();
            match world.action_registry.get(&action_id) {
                Some(def) => (def.turns, def.consumes_unit),
                None => {
                    return CommandResult::err(GameError::Custom(format!(
                        "action '{action_id}' not defined"
                    )))
                }
            }
        };

        if let Some(reason) = self.check_action_valid(unit_id, &action_id) {
            return CommandResult::err(GameError::Custom(reason));
        }

        // Clear destination when performing any action
        {
            let mut world = self.world.borrow_mut();
            if let Some(idx) = world.units.get(unit_id) {
                world.units.destination[idx] = None;
            }
        }

        if turns == 0 {
            // Instant action
            let _ = self.action_on_complete(unit_id, player, &action_id, pos);

            // Post-process
            self.post_process_action(player, unit_id, &action_id, pos, consumes_unit)
        } else {
            // Multi-turn action: set tracking state
            {
                let mut world = self.world.borrow_mut();
                let idx = match world.units.get(unit_id) {
                    Some(i) => i,
                    None => return CommandResult::err(GameError::InvalidUnit),
                };
                world.units.current_action[idx] = Some(action_id.clone());
                world.units.action_turns_left[idx] = turns;
                world.units.movement[idx] = 0;
            }

            CommandResult::ok(Event::ActionStarted {
                unit_id,
                action_id,
                turns_remaining: turns,
                at: pos,
            })
        }
    }

    /// Post-processes an action after on_complete has run.
    /// Drains pending events/cities/consumed units and handles consumes_unit flag.
    pub(super) fn post_process_action(
        &mut self,
        player: PlayerId,
        unit_id: UnitId,
        action_id: &str,
        pos: TileCoord,
        consumes_unit: bool,
    ) -> CommandResult {
        let mut events = Vec::new();

        // Drain pending events from Lua
        {
            let mut world = self.world.borrow_mut();
            events.append(&mut world.pending_events);
        }

        // If consumes_unit and Lua didn't already consume it
        if consumes_unit {
            let mut world = self.world.borrow_mut();
            if world.units.is_alive(unit_id) {
                world.units.destroy(unit_id);
                events.push(Event::UnitConsumed {
                    unit_id,
                    reason: format!("performed action '{action_id}'"),
                });
            }
        }

        // Process pending city IDs: reassign tiles and fire hooks
        let pending_cities: Vec<crate::id::CityId> = {
            let mut world = self.world.borrow_mut();
            std::mem::take(&mut world.pending_city_ids)
        };
        for city_id in &pending_cities {
            let city_pos = {
                let world = self.world.borrow();
                match world.cities.get(*city_id) {
                    Some(idx) => world.cities.position[idx],
                    None => continue,
                }
            };
            self.fire_hook_simple(
                "on_city_founded",
                &[
                    ("city_id", city_id_to_lua(*city_id)),
                    ("player_id", player.0 as i64),
                    ("x", city_pos.x as i64),
                    ("y", city_pos.y as i64),
                ],
            );
            self.reassign_city_tiles(*city_id);
            // Auto-set cheapest production (after hooks, which may add Palace)
            self.auto_set_cheapest_production(*city_id);
        }

        // Update visibility
        self.update_visibility(player);

        // Clear consumed units list (already handled)
        {
            let mut world = self.world.borrow_mut();
            world.pending_consumed_units.clear();
        }

        // Emit ActionCompleted
        events.push(Event::ActionCompleted {
            unit_id,
            action_id: action_id.to_string(),
            at: pos,
        });

        CommandResult::with_events(events)
    }

    /// Processes multi-turn actions at turn start for a player's units.
    /// Called during handle_end_turn when processing the new active player.
    /// Returns events for any completed actions.
    pub(super) fn process_unit_actions(&mut self, player: PlayerId) -> Vec<Event> {
        let mut events = Vec::new();

        // Collect units with active actions
        let units_with_actions: Vec<(UnitId, usize)> = {
            let world = self.world.borrow();
            world
                .units
                .iter_alive()
                .filter(|&(_, idx)| {
                    world.units.owner[idx] == player && world.units.current_action[idx].is_some()
                })
                .collect()
        };

        for (uid, _) in units_with_actions {
            // Decrement turns left
            let (action_id, turns_left, pos, consumes_unit) = {
                let mut world = self.world.borrow_mut();
                let idx = match world.units.get(uid) {
                    Some(i) => i,
                    None => continue,
                };
                world.units.action_turns_left[idx] -= 1;
                let turns_left = world.units.action_turns_left[idx];
                let action_id = world.units.current_action[idx].clone().unwrap_or_default();
                let pos = world.units.position[idx];

                let consumes = world
                    .action_registry
                    .get(&action_id)
                    .map(|d| d.consumes_unit)
                    .unwrap_or(false);

                // Clear action state
                if turns_left <= 0 {
                    world.units.current_action[idx] = None;
                    world.units.action_turns_left[idx] = 0;
                }

                (action_id, turns_left, pos, consumes)
            };

            if turns_left <= 0 {
                let _ = self.action_on_complete(uid, player, &action_id, pos);

                let result = self.post_process_action(player, uid, &action_id, pos, consumes_unit);
                events.extend(result.events);
            }
        }

        events
    }

    /// Builds the context that action callbacks receive.
    fn action_context(
        &self,
        unit_id: UnitId,
        player: PlayerId,
        action_id: &str,
        pos: TileCoord,
    ) -> mlua::Result<Table> {
        let (terrain, vegetation, map_width, wrap_x) = {
            let world = self.world.borrow();
            let tile_idx = world.tiles.idx(pos.x, pos.y);
            (
                world.tiles.terrain[tile_idx],
                world.tiles.vegetation[tile_idx],
                world.tiles.width,
                world.tiles.wrap_x,
            )
        };

        let ctx = self.scripts.lua.create_table()?;
        ctx.set("unit_id", unit_id_to_lua(unit_id))?;
        ctx.set("player_id", player.0)?;
        ctx.set("x", pos.x)?;
        ctx.set("y", pos.y)?;
        ctx.set("terrain", super::terrain_to_str(terrain))?;
        ctx.set("vegetation", super::vegetation_to_str(vegetation))?;
        ctx.set("action_id", action_id)?;
        ctx.set("map_width", map_width)?;
        ctx.set("wrap_x", wrap_x)?;
        Ok(ctx)
    }

    /// Calls an action's `on_complete` callback, if it has one. Callers ignore
    /// errors in it, as for hooks.
    fn action_on_complete(
        &self,
        unit_id: UnitId,
        player: PlayerId,
        action_id: &str,
        pos: TileCoord,
    ) -> mlua::Result<()> {
        let on_complete = self
            .scripts
            .callback("__action_handlers", action_id, "on_complete")?;
        match on_complete {
            Some(on_complete) => {
                on_complete.call(self.action_context(unit_id, player, action_id, pos)?)
            }
            None => Ok(()),
        }
    }

    /// Checks action valid_conditions for a specific unit and action.
    /// Returns None if the action is valid, Some(reason) if blocked.
    pub(super) fn check_action_valid(&self, unit_id: UnitId, action_id: &str) -> Option<String> {
        let (pos, player) = {
            let world = self.world.borrow();
            let idx = match world.units.get(unit_id) {
                Some(i) => i,
                None => return Some("invalid unit".to_string()),
            };
            (world.units.position[idx], world.units.owner[idx])
        };

        let valid_conditions = self
            .scripts
            .callback("__action_handlers", action_id, "valid_conditions")
            .ok()??;
        let check = || -> mlua::Result<Table> {
            let ctx = self.action_context(unit_id, player, action_id, pos)?;
            ctx.set("blocked", false)?;
            ctx.set("reason", "")?;
            valid_conditions.call(ctx)
        };
        blocked_reason(check(), "action blocked")
    }
}
