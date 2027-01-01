use std::cell::{Cell, RefCell};

use crate::id::UnitId;
use crate::pathfinding::{self, PathResult, IMPASSABLE};
use crate::protocol::{CommandResult, Event, GameError, MoveInterruptReason};
use crate::scripting::api_unit::unit_id_to_lua;
use crate::tile::{TileStore, Visibility};
use crate::types::{Direction, PlayerId, TileCoord, UnitTypeId};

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

/// The direction of the step from a tile to one beside it, around the map's edges
/// where it wraps. None for two tiles that are not neighbors.
fn step_direction(from: TileCoord, to: TileCoord, tiles: &TileStore) -> Option<Direction> {
    let (dx, dy) = wrapped_delta(from, to, tiles);
    if dx.abs().max(dy.abs()) != 1 {
        return None;
    }
    Direction::from_delta(dx, dy)
}

/// The zones of control that enemy units exert against one moving unit, as they
/// are while one order is carried out. The rules decide which units exert one and whether the moving unit is subject to
/// them. They are asked only when a tile beside enemy units comes up, and once
/// for each tile that holds enemies.
pub(super) struct ZoneOfControl<'a> {
    engine: &'a Engine,
    player: PlayerId,
    mover: UnitId,
    /// Enemy units with the index of the tile they stand on, in the order of the
    /// unit store
    enemies: Vec<(usize, UnitId)>,
    /// By tile index: whether the tile holds enemy units
    has_enemies: Vec<bool>,
    /// Whether the moving unit is subject to zones of control, once asked
    affected: Cell<Option<bool>>,
    /// Tiles holding enemies whose units were asked, with the answer
    exerts: RefCell<Vec<(usize, bool)>>,
}

impl ZoneOfControl<'_> {
    /// Whether `tile` lies in an enemy zone of control.
    pub(super) fn contains(&self, tile: TileCoord) -> bool {
        // The tiles beside it that hold enemies
        let mut beside = [None; 8];
        {
            let world = self.engine.world.borrow();
            let held = world
                .tiles
                .neighbor_indices(tile.x, tile.y)
                .filter(|&idx| self.has_enemies[idx]);
            for (slot, idx) in beside.iter_mut().zip(held) {
                *slot = Some(idx);
            }
        }
        beside[0].is_some()
            && self.affected()
            && beside.into_iter().flatten().any(|idx| self.exerts(idx))
    }

    fn affected(&self) -> bool {
        if let Some(known) = self.affected.get() {
            return known;
        }
        let affected = self
            .engine
            .unit_rule("on_affected_by_zoc", "affected_by_zoc", self.mover);
        self.affected.set(Some(affected));
        affected
    }

    /// Whether an enemy unit on a tile exerts a zone of control.
    fn exerts(&self, tile_idx: usize) -> bool {
        let known = self
            .exerts
            .borrow()
            .iter()
            .find(|&&(idx, _)| idx == tile_idx)
            .map(|&(_, exerts)| exerts);
        if let Some(known) = known {
            return known;
        }
        let mut units = self.enemies.iter().filter(|&&(idx, _)| idx == tile_idx);
        let exerts = units.any(|&(_, unit)| {
            self.engine
                .unit_rule("on_projects_zoc", "projects_zoc", unit)
        });
        self.exerts.borrow_mut().push((tile_idx, exerts));
        exerts
    }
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
            // An order to stay put is no order: it must not leave a destination behind
            if world.units.position[idx] == destination {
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
        let zoc = self.zone_of_control(player, unit_id);
        let path = match self.find_unit_path(&zoc, unit_type_id, from, destination) {
            Some(p) => p,
            None => {
                self.clear_destination(unit_id);
                return CommandResult::ok(Event::MoveBlocked {
                    unit_id,
                    reason: "no path".to_string(),
                });
            }
        };

        let mut events = Vec::new();
        if self.walk_path(&zoc, unit_type_id, &path.tiles, &mut events) {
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
        zoc: &ZoneOfControl,
        unit_type_id: UnitTypeId,
        path: &[TileCoord],
        events: &mut Vec<Event>,
    ) -> bool {
        let (player, unit_id) = (zoc.player, zoc.mover);
        let unit_id_lua = unit_id_to_lua(unit_id);

        for step in 1..path.len() {
            let (from, to) = (path[step - 1], path[step]);

            let step_cost = self.tile_cost(unit_id, unit_type_id, from, to);
            if step_cost == IMPASSABLE {
                return true;
            }

            // A tile that enemy units hold is not walked onto: it is attacked
            if self.holds_enemies(player, to) {
                self.clear_destination(unit_id);
                events.push(Event::DestinationCleared { unit_id });
                events.push(Event::MoveBlocked {
                    unit_id,
                    reason: "enemy units hold the tile".to_string(),
                });
                return false;
            }

            // A unit cannot move from one tile in an enemy ZoC to another: it is pinned
            if zoc.contains(from) && zoc.contains(to) {
                {
                    let mut world = self.world.borrow_mut();
                    let Some(idx) = world.units.get(unit_id) else {
                        return false;
                    };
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
                // A hook fired on an earlier step may have removed the unit
                let Some(idx) = world.units.get(unit_id) else {
                    return false;
                };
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

    /// Whether units of another player stand on a tile.
    fn holds_enemies(&self, player: PlayerId, tile: TileCoord) -> bool {
        let world = self.world.borrow();
        let mut units = world.units.iter_alive();
        units.any(|(_, idx)| world.units.owner[idx] != player && world.units.position[idx] == tile)
    }

    fn clear_destination(&self, unit_id: UnitId) {
        let mut world = self.world.borrow_mut();
        if let Some(idx) = world.units.get(unit_id) {
            world.units.destination[idx] = None;
        }
    }

    /// Asks the Lua hook what it costs a unit to enter `to`.
    /// Returns IMPASSABLE if the hook blocks the move.
    pub(super) fn calculate_tile_cost(
        &self,
        unit_id: UnitId,
        unit_type_id: UnitTypeId,
        from: TileCoord,
        to: TileCoord,
    ) -> i32 {
        let (terrain, vegetation, road_level, from_road_level, class) = {
            let world = self.world.borrow();
            let tile_idx = world.tiles.idx(to.x, to.y);
            (
                world.tiles.terrain[tile_idx],
                world.tiles.vegetation[tile_idx],
                world.tiles.road_level[tile_idx],
                world.tiles.road_level[world.tiles.idx(from.x, from.y)],
                world
                    .unit_types
                    .get(unit_type_id)
                    .map(|ut| ut.class.clone())
                    .unwrap_or_default(),
            )
        };

        // Without a rule every tile costs one movement point (3 thirds)
        let default_cost = 3;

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
            // The road the unit is on before the step
            ctx.set("from_road_level", from_road_level)?;
            ctx.set("unit_class", class)?;
            ctx.set("cost", default_cost)?;
            ctx.set("blocked", false)?;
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

    /// Returns the movement cost for a unit type of the step from a tile to one
    /// beside it, from the cache or the Lua hook. Returns IMPASSABLE for blocked
    /// tiles.
    pub(super) fn tile_cost(
        &self,
        unit_id: UnitId,
        unit_type_id: UnitTypeId,
        from: TileCoord,
        to: TileCoord,
    ) -> i32 {
        let (tile_idx, direction, unsettled) = {
            let world = self.world.borrow();
            (
                world.tiles.idx(to.x, to.y),
                step_direction(from, to, &world.tiles),
                !world.changed_tiles.is_empty(),
            )
        };
        // A tile that the rules changed a moment ago may be the one asked about, and
        // the cache does not know of the change before it is settled. Nor does it
        // hold anything but steps
        let Some(direction) = direction.filter(|_| !unsettled) else {
            return self.calculate_tile_cost(unit_id, unit_type_id, from, to);
        };
        // The cache stays borrowed during the hook, which is safe: Lua cannot reach it
        self.movement_cache
            .borrow_mut()
            .get_or_compute(unit_type_id, tile_idx, direction, || {
                self.calculate_tile_cost(unit_id, unit_type_id, from, to)
            })
    }

    /// Drops from `tiles` those that a unit may not enter, as `tile_cost` answers
    /// for each of them. This is asked about every tile around every unit each time
    /// a player's commands are listed, so the costs that the cache holds are read
    /// with one look at the world and at the cache.
    pub(super) fn retain_passable(
        &self,
        unit_id: UnitId,
        unit_type_id: UnitTypeId,
        from: TileCoord,
        tiles: &mut Vec<TileCoord>,
    ) {
        // The cache is not to be read while a changed tile waits to be settled
        let mut cached = [None; 8];
        {
            let world = self.world.borrow();
            if world.changed_tiles.is_empty() {
                let cache = self.movement_cache.borrow();
                for (cost, to) in cached.iter_mut().zip(tiles.iter()) {
                    *cost = step_direction(from, *to, &world.tiles).and_then(|direction| {
                        cache.cached(unit_type_id, world.tiles.idx(to.x, to.y), direction)
                    });
                }
            }
        }

        // The rules are asked for a cost the cache does not hold, and they may
        // change the map as they answer: what was read is of no use after that
        let mut read = cached.into_iter();
        let mut asked = false;
        tiles.retain(|&to| {
            let cost = match read.next().flatten() {
                Some(cost) if !asked => cost,
                _ => {
                    asked = true;
                    self.tile_cost(unit_id, unit_type_id, from, to)
                }
            };
            cost != IMPASSABLE
        });
    }

    /// Finds a path for a unit from `from` to `goal` using A*.
    /// Uses the movement cost cache and Lua hook for costs.
    /// Unseen tiles are assumed to cost 1 movement point, so that a path does not
    /// reveal their terrain.
    pub(super) fn find_unit_path(
        &self,
        zoc: &ZoneOfControl,
        unit_type_id: UnitTypeId,
        from: TileCoord,
        goal: TileCoord,
    ) -> Option<PathResult> {
        let (player, unit_id) = (zoc.player, zoc.mover);
        let (map_width, wrap_x, map_height, wrap_y) = {
            let world = self.world.borrow();
            (
                world.tiles.width,
                world.tiles.wrap_x,
                world.tiles.height,
                world.tiles.wrap_y,
            )
        };

        let cost_fn = |edge_from: TileCoord, edge_to: TileCoord| -> i32 {
            {
                let tiles = &self.world.borrow().tiles;
                // Unseen tiles assume default movement cost (1 move = 3 thirds)
                let seen = tiles.get_visibility(player, edge_to.x, edge_to.y);
                if seen == Visibility::Unseen {
                    return 3;
                }
                // No way leads over a tile that enemy units are seen to hold.
                // Those the player cannot see stop the unit when it gets there.
                if seen == Visibility::Visible && zoc.has_enemies[tiles.idx(edge_to.x, edge_to.y)] {
                    return IMPASSABLE;
                }
            }

            let base_cost = self.tile_cost(unit_id, unit_type_id, edge_from, edge_to);
            if base_cost == IMPASSABLE {
                return IMPASSABLE;
            }

            // Moving between two tiles in enemy ZoC stops a unit, so such steps get a
            // large penalty: the pathfinder avoids them when possible
            if zoc.contains(edge_from) && zoc.contains(edge_to) {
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
            let zoc = self.zone_of_control(player, unit_id);
            let path = self.find_unit_path(&zoc, unit_type_id, from, destination);
            if let Some(path) = path {
                self.walk_path(&zoc, unit_type_id, &path.tiles, events);
                return;
            }
        }

        // Already there, or no path
        self.clear_destination(unit_id);
        events.push(Event::DestinationCleared { unit_id });
    }

    /// Collects where the enemies of `player` stand, for the zones of control
    /// they may exert against `unit_id`. The `on_affected_by_zoc` hook decides
    /// whether the unit is subject to them at all, and `on_projects_zoc` which
    /// enemy units exert one.
    pub(super) fn zone_of_control(&self, player: PlayerId, unit_id: UnitId) -> ZoneOfControl<'_> {
        let world = self.world.borrow();
        let tiles = &world.tiles;
        let mut enemies = Vec::with_capacity(world.units.alive.len());
        let mut has_enemies = vec![false; tiles.terrain.len()];
        for (enemy, idx) in world.units.iter_alive() {
            if world.units.owner[idx] != player {
                let pos = world.units.position[idx];
                let tile_idx = tiles.idx(pos.x, pos.y);
                enemies.push((tile_idx, enemy));
                has_enemies[tile_idx] = true;
            }
        }
        ZoneOfControl {
            engine: self,
            player,
            mover: unit_id,
            enemies,
            has_enemies,
            affected: Cell::new(None),
            exerts: RefCell::default(),
        }
    }

    /// Asks the rules a yes-or-no question about a unit: fires `hook` with the
    /// unit, the class of its type and the type's strengths, and reads `answer`
    /// from the context afterwards. The answer is yes unless a rule says
    /// otherwise.
    pub(super) fn unit_rule(&self, hook: &str, answer: &str, unit_id: UnitId) -> bool {
        let (class, attack, defense) = {
            let world = self.world.borrow();
            world
                .units
                .get(unit_id)
                .and_then(|idx| world.unit_types.get(world.units.unit_type[idx]))
                .map(|unit_type| (unit_type.class.clone(), unit_type.attack, unit_type.defense))
                .unwrap_or_default()
        };
        let ask = || -> mlua::Result<bool> {
            let ctx = self.scripts.lua.create_table()?;
            ctx.set("unit_id", unit_id_to_lua(unit_id))?;
            ctx.set("unit_class", class)?;
            ctx.set("unit_attack", attack)?;
            ctx.set("unit_defense", defense)?;
            ctx.set(answer, true)?;
            self.scripts.fire_hook(hook, ctx)?.get(answer)
        };
        ask().unwrap_or(true)
    }
}
