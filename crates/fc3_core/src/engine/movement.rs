use crate::id::UnitId;
use crate::pathfinding::{self, PathResult, IMPASSABLE};
use crate::protocol::{CommandResult, Event, GameError, MoveInterruptReason};
use crate::scripting::api_unit::unit_id_to_lua;
use crate::tile::{Terrain, TileStore, Vegetation, Visibility};
use crate::types::{Direction, PlayerId, TileCoord, UnitTypeId};
use crate::world::World;

use super::{terrain_to_str, vegetation_to_str, Engine};

/// Computes the shortest-path delta between two tiles, accounting for wrapping.
/// Returns (dx, dy) where each component is in [-w/2, w/2] (or [-h/2, h/2]).
fn wrapped_delta(from: TileCoord, to: TileCoord, tiles: &TileStore) -> (i32, i32) {
    let w = tiles.width as i32;
    let h = tiles.height as i32;

    let mut dx = to.x as i32 - from.x as i32;
    if tiles.wrap_x {
        if dx > w / 2 {
            dx -= w;
        }
        if dx < -w / 2 {
            dx += w;
        }
    }

    let mut dy = to.y as i32 - from.y as i32;
    if tiles.wrap_y {
        if dy > h / 2 {
            dy -= h;
        }
        if dy < -h / 2 {
            dy += h;
        }
    }

    (dx, dy)
}

/// Whether the living unit at `idx` exerts a zone of control against `player`:
/// it is an enemy and not a civilian.
fn projects_zoc(world: &World, player: PlayerId, idx: usize) -> bool {
    world.units.owner[idx] != player
        && world
            .unit_types
            .get(world.units.unit_type[idx])
            .is_some_and(|ut| ut.category != "civilian")
}

impl Engine {
    pub(super) fn handle_move_unit(
        &mut self,
        player: PlayerId,
        unit_id: UnitId,
        destination: TileCoord,
    ) -> CommandResult {
        let (from, movement, unit_type_id) = {
            let mut world = self.world.borrow_mut();
            let idx = match world.units.get(unit_id) {
                Some(i) => i,
                None => return CommandResult::err(GameError::InvalidUnit),
            };
            if world.units.owner[idx] != player {
                return CommandResult::err(GameError::InvalidUnit);
            }
            if !world.tiles.in_bounds(destination.x, destination.y) {
                return CommandResult::err(GameError::InvalidTarget);
            }
            world.units.destination[idx] = Some(destination);
            (
                world.units.position[idx],
                world.units.movement[idx],
                world.units.unit_type[idx],
            )
        };

        // If unit has no movement, just set destination for next turn
        if movement <= 0 {
            return CommandResult::ok(Event::DestinationSet {
                unit_id,
                destination,
            });
        }

        // Unseen tiles are assumed passable; the walk below uses the real terrain
        // and stops if blocked
        let path = match self.find_unit_path(player, unit_id, unit_type_id, from, destination) {
            Some(p) => p,
            None => {
                self.clear_destination(unit_id);
                return CommandResult::ok(Event::MoveBlocked {
                    unit_id,
                    reason: "no path".to_string(),
                });
            }
        };
        if path.tiles.len() == 1 {
            // Already there
            return CommandResult::err(GameError::NotEnoughMovement);
        }

        let mut events = Vec::new();
        if self.walk_path(player, unit_id, unit_type_id, &path.tiles, &mut events) {
            events.push(Event::MoveBlocked {
                unit_id,
                reason: "impassable terrain".to_string(),
            });
        }
        CommandResult::with_events(events)
    }

    /// Moves a unit along `path`, which starts at the unit's tile, until it
    /// arrives, runs out of movement or is stopped. Appends what happened to
    /// `events`. Returns true if impassable terrain stopped it.
    fn walk_path(
        &self,
        player: PlayerId,
        unit_id: UnitId,
        unit_type_id: UnitTypeId,
        path: &[TileCoord],
        events: &mut Vec<Event>,
    ) -> bool {
        let unit_id_lua = unit_id_to_lua(unit_id);

        for step in 1..path.len() {
            let (from, to) = (path[step - 1], path[step]);

            let step_cost = self.tile_cost(unit_id, unit_type_id, from, to);
            if step_cost == IMPASSABLE {
                return true;
            }

            // A unit cannot move from one tile in an enemy ZoC to another: it is pinned
            if self.is_zoc_tile(player, from) && self.is_zoc_tile(player, to) {
                {
                    let mut world = self.world.borrow_mut();
                    let idx = world.units.get(unit_id).unwrap();
                    world.units.movement[idx] = 0;
                    world.units.destination[idx] = None;
                }
                events.push(Event::DestinationCleared { unit_id });
                events.push(Event::MoveInterrupted {
                    unit_id,
                    at: from,
                    reason: MoveInterruptReason::ZoneOfControl,
                    remaining_path: path[step..].to_vec(),
                });
                return false;
            }

            // Execute the move
            let (movement_left, visible_before) = {
                let mut world = self.world.borrow_mut();
                let world = &mut *world;
                let idx = world.units.get(unit_id).unwrap();
                world.units.position[idx] = to;
                world.units.movement[idx] = (world.units.movement[idx] - step_cost).max(0);
                world.units.has_moved[idx] = true;
                world.units.fortified[idx] = false;
                let (dx, dy) = wrapped_delta(from, to, &world.tiles);
                if let Some(dir) = Direction::from_delta(dx, dy) {
                    world.units.direction[idx] = dir;
                }
                (
                    world.units.movement[idx],
                    world.tiles.player_visibility(player).to_vec(),
                )
            };

            self.fire_hook_simple(
                "on_unit_moved",
                &[
                    ("unit_id", unit_id_lua),
                    ("from_x", from.x as i64),
                    ("from_y", from.y as i64),
                    ("to_x", to.x as i64),
                    ("to_y", to.y as i64),
                ],
            );

            self.update_visibility(player);

            events.push(Event::UnitMoved {
                unit_id,
                from,
                to,
                movement_left,
            });

            let newly_revealed: Vec<TileCoord> = {
                let world = self.world.borrow();
                visible_before
                    .iter()
                    .zip(world.tiles.player_visibility(player))
                    .enumerate()
                    .filter(|(_, (before, now))| {
                        **before == Visibility::Unseen && **now != Visibility::Unseen
                    })
                    .map(|(i, _)| world.tiles.coords(i))
                    .collect()
            };

            // Revealing an enemy unit stops the walk, unless this was the last step
            let enemy_spotted = step < path.len() - 1 && {
                let world = self.world.borrow();
                newly_revealed.iter().any(|tile| {
                    world.units.iter_alive().any(|(_, idx)| {
                        world.units.owner[idx] != player && world.units.position[idx] == *tile
                    })
                })
            };
            if !newly_revealed.is_empty() {
                events.push(Event::TilesRevealed {
                    player,
                    tiles: newly_revealed,
                });
            }
            if enemy_spotted {
                self.clear_destination(unit_id);
                events.push(Event::DestinationCleared { unit_id });
                events.push(Event::MoveInterrupted {
                    unit_id,
                    at: to,
                    reason: MoveInterruptReason::EnemySpotted,
                    remaining_path: path[(step + 1)..].to_vec(),
                });
                return false;
            }

            if step == path.len() - 1 {
                self.clear_destination(unit_id);
                events.push(Event::DestinationCleared { unit_id });
            }

            // With any movement left a unit can always make one more step, whatever
            // it costs, so it never gets stuck on a fraction of a movement point
            if movement_left <= 0 {
                break;
            }
        }
        false
    }

    fn clear_destination(&self, unit_id: UnitId) {
        let mut world = self.world.borrow_mut();
        if let Some(idx) = world.units.get(unit_id) {
            world.units.destination[idx] = None;
        }
    }

    /// Asks the Lua hook what it costs a unit to enter `to`.
    /// Returns IMPASSABLE if the hook blocks the move.
    fn calculate_tile_cost(
        &self,
        unit_id: UnitId,
        unit_type_id: UnitTypeId,
        from: TileCoord,
        to: TileCoord,
    ) -> i32 {
        let (terrain, vegetation, road_level, category) = {
            let world = self.world.borrow();
            let tile_idx = world.tiles.idx(to.x, to.y);
            (
                world.tiles.terrain[tile_idx],
                world.tiles.vegetation[tile_idx],
                world.tiles.road_level[tile_idx],
                world
                    .unit_types
                    .get(unit_type_id)
                    .map(|ut| ut.category.clone())
                    .unwrap_or_default(),
            )
        };

        // Default costs if no hook modifies (integer-thirds: 3 = 1 movement point)
        let default_cost = match (terrain, vegetation) {
            (Terrain::Mountain | Terrain::Ocean, _) => -1,
            (Terrain::Hill, _) | (_, Vegetation::Forest | Vegetation::Jungle) => 6,
            _ => 3,
        };

        let fire = || -> mlua::Result<i64> {
            let ctx = self.scripts.lua.create_table()?;
            ctx.set("unit_id", unit_id_to_lua(unit_id))?;
            ctx.set("from_x", from.x)?;
            ctx.set("from_y", from.y)?;
            ctx.set("to_x", to.x)?;
            ctx.set("to_y", to.y)?;
            ctx.set("terrain", terrain_to_str(terrain))?;
            ctx.set("vegetation", vegetation_to_str(vegetation))?;
            ctx.set("road_level", road_level)?;
            ctx.set("unit_category", category)?;
            ctx.set("cost", default_cost)?;
            ctx.set("blocked", default_cost < 0)?;
            let ctx = self.scripts.fire_hook("on_calculate_movement_cost", ctx)?;
            if ctx.get::<bool>("blocked")? {
                return Ok(-1);
            }
            ctx.get("cost")
        };

        let cost = fire().map_or(default_cost, |cost| cost as i32);
        if cost < 0 {
            IMPASSABLE
        } else {
            cost
        }
    }

    /// Returns the movement cost for a unit type entering a tile, from the cache
    /// or the Lua hook. Returns IMPASSABLE for blocked tiles.
    fn tile_cost(
        &self,
        unit_id: UnitId,
        unit_type_id: UnitTypeId,
        from: TileCoord,
        to: TileCoord,
    ) -> i32 {
        // The cache stays borrowed during the hook, which is safe: Lua cannot reach it
        self.movement_cache
            .borrow_mut()
            .get_or_compute(unit_type_id, to, |unit_type_id, to| {
                self.calculate_tile_cost(unit_id, unit_type_id, from, to)
            })
    }

    /// Finds a path for a unit from `from` to `goal` using A*.
    /// Uses the movement cost cache and Lua hook for costs.
    /// Unseen tiles are assumed to cost 1 movement point, so that a path does not
    /// reveal their terrain.
    pub(super) fn find_unit_path(
        &self,
        player: PlayerId,
        unit_id: UnitId,
        unit_type_id: UnitTypeId,
        from: TileCoord,
        goal: TileCoord,
    ) -> Option<PathResult> {
        let (map_width, wrap_x, map_height, wrap_y) = {
            let world = self.world.borrow();
            (
                world.tiles.width,
                world.tiles.wrap_x,
                world.tiles.height,
                world.tiles.wrap_y,
            )
        };
        let zoc_sources = self.zoc_sources(player);

        let cost_fn = |edge_from: TileCoord, edge_to: TileCoord| -> i32 {
            {
                let tiles = &self.world.borrow().tiles;
                // Unseen tiles assume default movement cost (1 move = 3 thirds)
                if tiles.get_visibility(player, edge_to.x, edge_to.y) == Visibility::Unseen {
                    return 3;
                }
            }

            let base_cost = self.tile_cost(unit_id, unit_type_id, edge_from, edge_to);
            if base_cost == IMPASSABLE {
                return IMPASSABLE;
            }

            // Moving between two tiles in enemy ZoC stops a unit, so such steps get a
            // large penalty: the pathfinder avoids them when possible
            let tiles = &self.world.borrow().tiles;
            let in_zoc = |tile: TileCoord| {
                tiles
                    .iter_neighbors(tile.x, tile.y)
                    .any(|n| zoc_sources[tiles.idx(n.x, n.y)])
            };
            if in_zoc(edge_from) && in_zoc(edge_to) {
                base_cost.saturating_add(1000)
            } else {
                base_cost
            }
        };

        let neighbors_fn = |coord: TileCoord| self.world.borrow().tiles.neighbors(coord.x, coord.y);

        let heuristic_fn = |a: TileCoord, b: TileCoord| -> i32 {
            pathfinding::chebyshev_heuristic(a, b, map_width, wrap_x, map_height, wrap_y)
        };

        pathfinding::find_path(from, goal, cost_fn, neighbors_fn, heuristic_fn)
    }

    /// Auto-moves all units belonging to `player` that have a destination set.
    /// Called at turn start (during handle_end_turn) after movement is restored.
    /// Returns events from the auto-movement.
    pub(super) fn auto_move_units(&mut self, player: PlayerId) -> Vec<Event> {
        let units_to_move: Vec<(UnitId, TileCoord)> = {
            let world = self.world.borrow();
            world
                .units
                .iter_alive()
                .filter(|&(_, idx)| {
                    world.units.owner[idx] == player && world.units.movement[idx] > 0
                })
                .filter_map(|(uid, idx)| world.units.destination[idx].map(|dest| (uid, dest)))
                .collect()
        };

        let mut events = Vec::new();
        for (unit_id, destination) in units_to_move {
            self.auto_move_unit(player, unit_id, destination, &mut events);
        }
        events
    }

    /// Moves one unit toward a destination it was given earlier.
    fn auto_move_unit(
        &self,
        player: PlayerId,
        unit_id: UnitId,
        destination: TileCoord,
        events: &mut Vec<Event>,
    ) {
        let (from, movement, unit_type_id) = {
            let world = self.world.borrow();
            let idx = match world.units.get(unit_id) {
                Some(i) => i,
                None => return,
            };
            (
                world.units.position[idx],
                world.units.movement[idx],
                world.units.unit_type[idx],
            )
        };

        if from != destination {
            if movement <= 0 {
                return;
            }
            let path = self.find_unit_path(player, unit_id, unit_type_id, from, destination);
            if let Some(path) = path {
                self.walk_path(player, unit_id, unit_type_id, &path.tiles, events);
                return;
            }
        }

        // Already there, or no path
        self.clear_destination(unit_id);
        events.push(Event::DestinationCleared { unit_id });
    }

    /// Returns true if the tile at `coord` is in the zone of control of an enemy
    /// unit for the given `player`. A tile is ZoC if any adjacent tile contains a
    /// living enemy military unit (category != "civilian").
    pub(super) fn is_zoc_tile(&self, player: PlayerId, coord: TileCoord) -> bool {
        let world = self.world.borrow();
        let neighbors = world.tiles.neighbors(coord.x, coord.y);
        let mut units = world.units.iter_alive();
        units.any(|(_, idx)| {
            neighbors.contains(&world.units.position[idx]) && projects_zoc(&world, player, idx)
        })
    }

    /// Marks the tiles, by tile index, that hold a unit exerting a zone of control
    /// against `player`.
    fn zoc_sources(&self, player: PlayerId) -> Vec<bool> {
        let world = self.world.borrow();
        let mut sources = vec![false; world.tiles.terrain.len()];
        for (_, idx) in world.units.iter_alive() {
            if projects_zoc(&world, player, idx) {
                let pos = world.units.position[idx];
                sources[world.tiles.idx(pos.x, pos.y)] = true;
            }
        }
        sources
    }
}
