use mlua::Table;

use crate::city::ProductionItem;
use crate::id::CityId;
use crate::protocol::{CommandResult, Event, GameError, ProductionOption};
use crate::scripting::api_city::city_id_to_lua;
use crate::scripting::api_unit::unit_id_to_lua;
use crate::tile::TileStore;
use crate::types::{PlayerId, TileCoord, UnitTypeId};

use super::{blocked_reason, Engine};

/// A tile and the food, shields and commerce it yields.
type TileYield = (TileCoord, i32, i32, i32);

/// What the owner of a city wants of its citizens.
pub(super) enum CitizenOrder {
    /// An idle one is to work this tile
    Work(TileCoord),
    /// The one on this tile is to leave it
    Leave(TileCoord),
    /// The rules are to say where all of them work
    Arrange,
}

/// Which citizens of a city the rules are asked to put to work.
#[derive(Clone, Copy, PartialEq)]
enum Arrange {
    /// Those that have no place: the others stay where they are
    Unplaced,
    /// Those that have no place and those that are idle: the city has new land,
    /// which a citizen who found no tile before may work
    Idle,
    /// All of them
    Everyone,
}

impl Engine {
    /// Automatically sets the cheapest available production for a city.
    /// Prefers the cheapest non-Wealth option; falls back to Wealth if nothing else.
    /// Used after city founding (once hooks have run) and after production completion.
    pub(super) fn auto_set_cheapest_production(&self, city_id: CityId) {
        let options = self.buildable_options(city_id);
        let chosen = options
            .iter()
            .filter(|o| !matches!(o.item, ProductionItem::Wealth))
            .min_by_key(|o| o.cost)
            .or(options.first());
        if let Some(opt) = chosen {
            let cost = opt.cost;
            let item = opt.item.clone();
            let mut world = self.world.borrow_mut();
            if let Some(idx) = world.cities.get(city_id) {
                world.cities.producing[idx] = Some(item);
                world.cities.production_cost[idx] = cost;
            }
        }
    }

    /// Returns the tiles within a city's workable radius (Chebyshev distance 2, 21-tile "fat cross").
    pub fn city_radius_static(tiles: &TileStore, center: TileCoord) -> Vec<TileCoord> {
        let mut result = Vec::with_capacity(21);
        for dy in -2i32..=2 {
            for dx in -2i32..=2 {
                // Skip the 4 outermost corners to get the 21-tile fat cross
                if dx.abs() == 2 && dy.abs() == 2 {
                    continue;
                }
                result.extend(tiles.offset(center.x, center.y, dx, dy));
            }
        }
        result
    }

    /// Calculates the yield (food, shields, commerce) for a tile by firing the Lua hook.
    /// The hook is told when a city stands on the tile.
    pub fn calculate_tile_yield(&self, x: u32, y: u32) -> (i32, i32, i32) {
        let (terrain, vegetation, road_level, improvement, river, city) = {
            let world = self.world.borrow();
            let tile_idx = world.tiles.idx(x, y);
            let here = TileCoord { x, y };
            let mut cities = world.cities.iter_alive();
            let city = cities.find(|&(_, idx)| world.cities.position[idx] == here);
            (
                world.tiles.terrain[tile_idx],
                world.tiles.vegetation[tile_idx],
                world.tiles.road_level[tile_idx],
                world.tiles.improvement[tile_idx],
                world.tiles.river_edges[tile_idx] != 0,
                city.map(|(city_id, _)| city_id),
            )
        };

        let fire = || -> mlua::Result<Table> {
            let ctx = self.scripts.lua.create_table()?;
            ctx.set("x", x)?;
            ctx.set("y", y)?;
            ctx.set("terrain", super::terrain_to_str(terrain))?;
            ctx.set("vegetation", super::vegetation_to_str(vegetation))?;
            ctx.set("road_level", road_level)?;
            ctx.set("improvement", improvement.map(|id| id.0))?;
            // Whether a river runs along the tile
            ctx.set("river", river)?;
            // The city that stands on the tile, for what the rules give a city's center
            ctx.set("city_id", city.map(city_id_to_lua))?;
            ctx.set("food", 0)?;
            ctx.set("shields", 0)?;
            ctx.set("commerce", 0)?;
            self.scripts.fire_hook("on_calculate_tile_yield", ctx)
        };

        match fire() {
            Ok(table) => {
                let food = table.get::<i64>("food").unwrap_or(0) as i32;
                let shields = table.get::<i64>("shields").unwrap_or(0) as i32;
                let commerce = table.get::<i64>("commerce").unwrap_or(0) as i32;
                (food, shields, commerce)
            }
            Err(_) => (0, 0, 0),
        }
    }

    /// The tiles a city could put a citizen on, with what each yields: those of its
    /// radius, but for its center, the tiles another city works and those the rules
    /// keep it from.
    fn workable_tiles(
        &self,
        city_id: CityId,
        player: PlayerId,
        center: TileCoord,
    ) -> Vec<TileYield> {
        let mut free: Vec<TileCoord> = {
            let world = self.world.borrow();
            let radius = Self::city_radius_static(&world.tiles, center);
            let free = |tile: &TileCoord| {
                let by = world.tiles.worked_by[world.tiles.idx(tile.x, tile.y)];
                *tile != center && by.is_none_or(|city| city == city_id)
            };
            radius.into_iter().filter(free).collect()
        };
        free.retain(|&tile| self.check_can_work_tile(city_id, player, tile).is_none());
        let tile_yield = |tile: TileCoord| {
            let (food, shields, commerce) = self.calculate_tile_yield(tile.x, tile.y);
            (tile, food, shields, commerce)
        };
        free.into_iter().map(tile_yield).collect()
    }

    /// Asks the rules whether a city may work a tile of its radius, through the
    /// `on_can_work_tile` hook. Returns the reason when it may not.
    fn check_can_work_tile(
        &self,
        city_id: CityId,
        player: PlayerId,
        tile: TileCoord,
    ) -> Option<String> {
        let owner = {
            let world = self.world.borrow();
            world.tiles.owner[world.tiles.idx(tile.x, tile.y)]
        };
        let check = || -> mlua::Result<Table> {
            let ctx = self.scripts.lua.create_table()?;
            ctx.set("city_id", city_id_to_lua(city_id))?;
            ctx.set("player_id", player.0)?;
            ctx.set("x", tile.x)?;
            ctx.set("y", tile.y)?;
            ctx.set("owner", owner.map(|owner| owner.0))?;
            ctx.set("blocked", false)?;
            ctx.set("reason", "")?;
            self.scripts.fire_hook("on_can_work_tile", ctx)
        };
        blocked_reason(check(), "the city cannot work this tile")
    }

    /// Carries out what the owner of a city wants of its citizens.
    pub(super) fn handle_citizen_command(
        &mut self,
        player: PlayerId,
        city_id: CityId,
        order: CitizenOrder,
    ) -> CommandResult {
        let refuse = |reason: &str| CommandResult::err(GameError::Custom(reason.to_string()));
        let (worked, idle) = {
            let world = self.world.borrow();
            let Some(idx) = world.cities.get(city_id) else {
                return CommandResult::err(GameError::InvalidTarget);
            };
            if world.cities.owner[idx] != player {
                return CommandResult::err(GameError::InvalidTarget);
            }
            let center = world.cities.position[idx];
            let radius = Self::city_radius_static(&world.tiles, center);
            if let CitizenOrder::Work(tile) | CitizenOrder::Leave(tile) = order {
                if tile == center {
                    return refuse("the center of a city is worked without a citizen");
                }
                if !radius.contains(&tile) {
                    return refuse("the tile is out of the city's reach");
                }
            }
            let worked = world.cities.worked_tiles[idx].clone();
            if let CitizenOrder::Work(tile) = order {
                if worked.contains(&tile) {
                    return refuse("a citizen works this tile already");
                }
                if world.tiles.worked_by[world.tiles.idx(tile.x, tile.y)].is_some() {
                    return refuse("another city works this tile");
                }
                if world.cities.idle_citizens[idx] <= 0 {
                    return refuse("no citizen is free");
                }
            }
            (worked, world.cities.idle_citizens[idx])
        };

        let (worked, idle) = match order {
            CitizenOrder::Arrange => {
                self.arrange_citizens(city_id);
                return CommandResult::ok(Event::CitizensArranged { city_id });
            }
            CitizenOrder::Work(tile) => {
                if let Some(reason) = self.check_can_work_tile(city_id, player, tile) {
                    return CommandResult::err(GameError::Custom(reason));
                }
                let mut worked = worked;
                worked.push(tile);
                (worked, idle - 1)
            }
            CitizenOrder::Leave(tile) => {
                let mut worked = worked;
                let Some(at) = worked.iter().skip(1).position(|&worked| worked == tile) else {
                    return refuse("no citizen works this tile");
                };
                worked.remove(at + 1);
                (worked, idle + 1)
            }
        };
        {
            let mut world = self.world.borrow_mut();
            // The rule ran in between and may have removed the city
            let Some(idx) = world.cities.get(city_id) else {
                return CommandResult::err(GameError::InvalidTarget);
            };
            if let CitizenOrder::Work(tile) | CitizenOrder::Leave(tile) = order {
                let tile_idx = world.tiles.idx(tile.x, tile.y);
                let works = matches!(order, CitizenOrder::Work(_));
                world.tiles.worked_by[tile_idx] = works.then_some(city_id);
            }
            world.cities.worked_tiles[idx] = worked;
            world.cities.idle_citizens[idx] = idle;
        }
        self.update_city(city_id);
        CommandResult::ok(Event::CitizensArranged { city_id })
    }

    /// Asks the rules which of the tiles a city could work it does work, through the
    /// `on_assign_citizens` hook. `working` citizens are to have a tile, and those of
    /// `keep` have one now. The engine has no opinion of its own: with no rule, or
    /// one that fails, the citizens that have a tile keep it and no others get one.
    fn ask_who_works(
        &self,
        city_id: CityId,
        population: usize,
        working: usize,
        candidates: &[TileYield],
        keep: &[TileCoord],
    ) -> Vec<TileCoord> {
        let ask = || -> mlua::Result<Vec<TileCoord>> {
            let lua = &self.scripts.lua;
            let ctx = lua.create_table()?;
            ctx.set("city_id", city_id_to_lua(city_id))?;
            ctx.set("population", population)?;
            ctx.set("citizens", working)?;
            let tiles = lua.create_table()?;
            for &(tile, food, shields, commerce) in candidates {
                let entry = lua.create_table()?;
                entry.set("x", tile.x)?;
                entry.set("y", tile.y)?;
                entry.set("food", food)?;
                entry.set("shields", shields)?;
                entry.set("commerce", commerce)?;
                entry.set("worked", keep.contains(&tile))?;
                tiles.push(entry)?;
            }
            ctx.set("tiles", tiles)?;

            let ctx = self.scripts.fire_hook("on_assign_citizens", ctx)?;
            let mut chosen = Vec::new();
            for entry in ctx.get::<Table>("tiles")?.sequence_values::<Table>() {
                let entry = entry?;
                if !entry.get::<Option<bool>>("worked")?.unwrap_or(false) {
                    continue;
                }
                let tile = TileCoord {
                    x: entry.get("x")?,
                    y: entry.get("y")?,
                };
                // Only a tile that was offered, and each of them once
                let offered = candidates.iter().any(|candidate| candidate.0 == tile);
                if offered && !chosen.contains(&tile) {
                    chosen.push(tile);
                }
            }
            Ok(chosen)
        };
        let mut chosen = ask().unwrap_or_else(|_| keep.to_vec());
        chosen.truncate(working);
        chosen
    }

    /// Puts every citizen of a city to work anew, as if none had a place.
    pub fn arrange_citizens(&self, city_id: CityId) {
        self.update_city_with(city_id, Arrange::Everyone);
    }

    /// Brings a city up to date with its population and its land. Citizens stay on
    /// the tiles they work, unless the city lost the tile or shrank; citizens with no
    /// place, such as a newborn one, are put to work. The `on_assign_citizens` hook
    /// says where and who leaves; whoever it finds no tile for is idle. Then the
    /// city's yields and what it needs to grow are worked out again.
    pub fn update_city(&self, city_id: CityId) {
        self.update_city_with(city_id, Arrange::Unplaced);
    }

    fn update_city_with(&self, city_id: CityId, arrange: Arrange) {
        // Whose the land is decides what may be worked
        self.settle_borders();
        let state = {
            let world = self.world.borrow();
            world.cities.get(city_id).map(|idx| {
                let center = world.cities.position[idx];
                let radius = Self::city_radius_static(&world.tiles, center);
                // The tiles that are still the city's to work
                let held = |tile: &TileCoord| {
                    let by = world.tiles.worked_by[world.tiles.idx(tile.x, tile.y)];
                    *tile != center && radius.contains(tile) && by == Some(city_id)
                };
                let worked = world.cities.worked_tiles[idx].iter().copied();
                let worked: Vec<TileCoord> = worked.filter(held).collect();
                let player = world.cities.owner[idx];
                let population = world.cities.population[idx].max(0) as usize;
                let idle = world.cities.idle_citizens[idx].max(0) as usize;
                (center, population, worked, idle, player)
            })
        };
        let Some((city_pos, population, mut worked, mut idle, player)) = state else {
            return;
        };
        // And that the rules still let it work
        worked.retain(|&tile| self.check_can_work_tile(city_id, player, tile).is_none());
        if arrange != Arrange::Unplaced {
            idle = 0;
        }

        // When there are more citizens with a place than citizens, the idle ones are
        // the first to go
        let surplus = (worked.len() + idle).saturating_sub(population);
        idle -= idle.min(surplus);
        let working = population - idle;
        if worked.len() != working || arrange == Arrange::Everyone {
            let candidates = self.workable_tiles(city_id, player, city_pos);
            let keep: &[TileCoord] = match arrange {
                Arrange::Unplaced | Arrange::Idle => &worked,
                Arrange::Everyone => &[],
            };
            worked = self.ask_who_works(city_id, population, working, &candidates, keep);
        }

        {
            let mut world = self.world.borrow_mut();
            // The hooks ran in between and may have removed the city
            let Some(city_idx) = world.cities.get(city_id) else {
                return;
            };
            for worked_by in &mut world.tiles.worked_by {
                if *worked_by == Some(city_id) {
                    *worked_by = None;
                }
            }
            // The center is worked without a citizen
            let mut all_worked = vec![city_pos];
            all_worked.extend_from_slice(&worked);
            for tile in &all_worked {
                let tile_idx = world.tiles.idx(tile.x, tile.y);
                world.tiles.worked_by[tile_idx] = Some(city_id);
            }
            world.cities.worked_tiles[city_idx] = all_worked;
            world.cities.idle_citizens[city_idx] = (population - worked.len()) as i32;
        }

        let (mut total_food, mut total_shields, mut total_commerce) =
            self.calculate_tile_yield(city_pos.x, city_pos.y);
        for tile in &worked {
            let (food, shields, commerce) = self.calculate_tile_yield(tile.x, tile.y);
            total_food += food;
            total_shields += shields;
            total_commerce += commerce;
        }
        let city_pop = population as i32;

        // Fire on_calculate_city_yields hook for mod bonuses
        let fire = || -> mlua::Result<Table> {
            let ctx = self.scripts.lua.create_table()?;
            ctx.set("city_id", city_id_to_lua(city_id))?;
            ctx.set("food", total_food)?;
            ctx.set("shields", total_shields)?;
            ctx.set("commerce", total_commerce)?;
            self.scripts.fire_hook("on_calculate_city_yields", ctx)
        };

        if let Ok(table) = fire() {
            total_food = table.get::<i64>("food").unwrap_or(total_food as i64) as i32;
            total_shields = table.get::<i64>("shields").unwrap_or(total_shields as i64) as i32;
            total_commerce = table
                .get::<i64>("commerce")
                .unwrap_or(total_commerce as i64) as i32;
        }

        // What the city needs to grow is kept with its yields: both are for the
        // owner's view of the city, and both change with its population
        let ask = || -> mlua::Result<i32> {
            let ctx = self.scripts.lua.create_table()?;
            ctx.set("city_id", city_id_to_lua(city_id))?;
            ctx.set("population", city_pop)?;
            ctx.set("threshold", 0)?;
            self.scripts
                .fire_hook("on_calculate_growth_threshold", ctx)?
                .get("threshold")
        };
        let growth_threshold = ask().unwrap_or(0);

        // And what a turn adds to its culture, which changes with its buildings
        let culture_per_turn = self.city_culture_per_turn(city_id);

        // Update cached yields
        {
            // The yield hooks ran in between and may have removed the city
            let mut world = self.world.borrow_mut();
            // How many units a player's cities keep may hang on the city
            world.unit_support_stale = true;
            if let Some(city_idx) = world.cities.get(city_id) {
                world.cities.growth_threshold[city_idx] = growth_threshold;
                world.cities.food_per_turn[city_idx] = total_food;
                world.cities.shields_per_turn[city_idx] = total_shields;
                world.cities.commerce_per_turn[city_idx] = total_commerce;
                world.cities.culture_per_turn[city_idx] = culture_per_turn;
            }
        }
    }

    /// Brings what the engine derives from tiles and cities up to date with what the
    /// rules changed since the last call: the cached movement costs, the worked
    /// tiles, yields and growth threshold of every city that was changed or has a
    /// changed tile in its radius, what each player sees, and what each player's
    /// units cost to keep. Called after every
    /// command and before a player's cities are processed, so that a mine counts
    /// from the turn it is finished.
    pub(super) fn settle_changes(&self) {
        // The borders first: a tile that has changed hands is a changed tile
        self.settle_borders();
        let gained = std::mem::take(&mut *self.land_gained.borrow_mut());
        let sight_stale;
        // The cities with new land of their owner's in their radius
        let mut grown = Vec::new();
        let (tiles, mut cities) = {
            let mut world = self.world.borrow_mut();
            let tiles = std::mem::take(&mut world.changed_tiles);
            let mut cities = std::mem::take(&mut world.changed_cities);
            sight_stale = std::mem::take(&mut world.sight_stale);
            for (city_id, idx) in world.cities.iter_alive() {
                let radius = Self::city_radius_static(&world.tiles, world.cities.position[idx]);
                if tiles.iter().any(|tile| radius.contains(tile)) {
                    cities.push(city_id);
                }
                let owner = world.cities.owner[idx];
                let theirs = |(tile, player): &(TileCoord, PlayerId)| {
                    *player == owner && radius.contains(tile)
                };
                if gained.iter().any(theirs) {
                    grown.push(city_id);
                }
            }
            (tiles, cities)
        };
        if !tiles.is_empty() {
            self.movement_cache.borrow_mut().invalidate();
        }
        // Each city once, in an order that does not depend on how the changes came
        cities.sort_unstable_by_key(|city| (city.index, city.generation));
        cities.dedup();
        let changed = !tiles.is_empty() || !cities.is_empty();
        for city_id in cities {
            let arrange = match grown.contains(&city_id) {
                true => Arrange::Idle,
                false => Arrange::Unplaced,
            };
            self.update_city_with(city_id, arrange);
        }
        // How far units and cities see may hang on the same things, and a unit
        // that the rules have made sees from where it is
        if changed || sight_stale {
            let players = self.world.borrow().players.len();
            for player in 0..players {
                self.update_visibility(PlayerId(player as u8));
            }
        }
        self.settle_unit_support();
    }

    /// Asks the rules whose land each tile is, if something has changed that the
    /// borders may hang on. The `on_claim_territory` hook fills `ctx.owners`: the
    /// owner of a tile under the tile's place in the map (y * width + x). A tile
    /// that it leaves out is nobody's. The tiles that a player gains are kept for
    /// `settle_changes`, which lets the cities around them put them to use.
    fn settle_borders(&self) {
        if !std::mem::take(&mut self.world.borrow_mut().borders_stale) {
            return;
        }
        let ask = || -> mlua::Result<Table> {
            let ctx = self.scripts.lua.create_table()?;
            ctx.set("owners", self.scripts.lua.create_table()?)?;
            self.scripts
                .fire_hook("on_claim_territory", ctx)?
                .get("owners")
        };
        // Rules that fail leave the borders as they are
        let Ok(owners) = ask() else {
            return;
        };
        let mut gained = Vec::new();
        let mut world_guard = self.world.borrow_mut();
        let world = &mut *world_guard;
        let players = world.players.len() as i64;
        for idx in 0..world.tiles.owner.len() {
            let named: Option<i64> = owners.get(idx).unwrap_or(None);
            let owner = named
                .filter(|player| (0..players).contains(player))
                .map(|player| PlayerId(player as u8));
            if world.tiles.owner[idx] != owner {
                world.tiles.owner[idx] = owner;
                let tile = world.tiles.coords(idx);
                world.changed_tiles.push(tile);
                if let Some(owner) = owner {
                    gained.push((tile, owner));
                }
            }
        }
        drop(world_guard);
        self.land_gained.borrow_mut().extend(gained);
    }

    /// Builds the fields common to every `can_produce` context.
    fn production_context(&self, city_id: CityId, cost: i32) -> mlua::Result<Table> {
        let (name, pos, population, owner) = {
            let world = self.world.borrow();
            let idx = world
                .cities
                .get(city_id)
                .ok_or_else(|| mlua::Error::external("invalid city"))?;
            (
                world.cities.name[idx].clone(),
                world.cities.position[idx],
                world.cities.population[idx],
                world.cities.owner[idx],
            )
        };

        // Room for these fields and the one that names the item
        let ctx = self.scripts.lua.create_table_with_capacity(0, 10)?;
        ctx.set("city_id", city_id_to_lua(city_id))?;
        ctx.set("city_name", name)?;
        ctx.set("x", pos.x)?;
        ctx.set("y", pos.y)?;
        ctx.set("population", population)?;
        ctx.set("player_id", owner.0)?;
        ctx.set("cost", cost)?;
        ctx.set("blocked", false)?;
        ctx.set("reason", "")?;
        Ok(ctx)
    }

    /// Checks whether a city can produce a given unit type.
    /// Returns None if production is allowed, Some(reason) if blocked.
    /// Calls per-type `can_produce` callback (from UnitType.define), then
    /// fires the global `on_can_produce` hook.
    pub(super) fn check_can_produce(
        &self,
        city_id: CityId,
        unit_type_name: &str,
    ) -> Option<String> {
        let cost = {
            let world = self.world.borrow();
            if !world.cities.is_alive(city_id) {
                return Some("invalid city".to_string());
            }
            world
                .unit_types
                .get_by_name(unit_type_name)
                .map_or(0, |ut| ut.cost)
        };

        let check = || -> mlua::Result<Table> {
            let mut ctx = self.production_context(city_id, cost)?;
            ctx.set("unit_type_name", unit_type_name)?;
            let can_produce =
                self.scripts
                    .callback("__unit_type_handlers", unit_type_name, "can_produce")?;
            if let Some(can_produce) = can_produce {
                ctx = can_produce.call::<Table>(ctx)?;
                if ctx.get::<bool>("blocked")? {
                    return Ok(ctx);
                }
            }
            self.scripts.fire_hook("on_can_produce", ctx)
        };
        blocked_reason(check(), "cannot produce this item")
    }

    /// Checks whether a city can produce a given building.
    /// Returns None if production is allowed, Some(reason) if blocked.
    /// Checks: building exists, city doesn't already have it, tech requirements met,
    /// then calls optional `can_produce` callback from `__building_handlers`.
    pub(super) fn check_can_produce_building(
        &self,
        city_id: CityId,
        building_id: &str,
    ) -> Option<String> {
        let cost = {
            let world = self.world.borrow();
            let idx = match world.cities.get(city_id) {
                Some(i) => i,
                None => return Some("invalid city".to_string()),
            };
            let def = match world.building_registry.get(building_id) {
                Some(d) => d,
                None => return Some(format!("unknown building: {building_id}")),
            };

            // City already has this building
            if world.cities.buildings[idx].iter().any(|b| b == building_id) {
                return Some(format!("city already has {building_id}"));
            }

            // Tech prerequisites
            let owner = world.cities.owner[idx];
            let researched = world
                .players
                .get(owner.0 as usize)
                .map(|p| &p.researched_techs);
            for req in &def.requires {
                if !researched.is_some_and(|techs| techs.contains(req)) {
                    return Some(format!("requires tech: {req}"));
                }
            }
            def.cost
        };

        let check = || -> mlua::Result<Option<Table>> {
            let can_produce =
                self.scripts
                    .callback("__building_handlers", building_id, "can_produce")?;
            let Some(can_produce) = can_produce else {
                return Ok(None);
            };
            let ctx = self.production_context(city_id, cost)?;
            ctx.set("building_id", building_id)?;
            can_produce.call(ctx).map(Some)
        };
        blocked_reason(check().transpose()?, "cannot produce this building")
    }

    /// What a unit or a building costs a city in shields. The rules are asked,
    /// and start from the price in the definition: `on_calculate_production_cost`
    /// with `city_id`, `player_id`, `kind` ("unit" or "building"), `name` (the
    /// name of the unit type or the id of the building) and `cost`.
    pub(super) fn production_cost(&self, city_id: CityId, item: &ProductionItem) -> i32 {
        let (kind, name, base, owner) = {
            let world = self.world.borrow();
            let Some(idx) = world.cities.get(city_id) else {
                return 0;
            };
            let owner = world.cities.owner[idx];
            let priced = match item {
                ProductionItem::Unit { unit_type_id } => world
                    .unit_types
                    .get(*unit_type_id)
                    .map(|unit_type| ("unit", unit_type.name.clone(), unit_type.cost)),
                ProductionItem::Building { building_id } => world
                    .building_registry
                    .get(building_id)
                    .map(|building| ("building", building.id.clone(), building.cost)),
                ProductionItem::Wealth => None,
            };
            match priced {
                Some((kind, name, base)) => (kind, name, base, owner),
                None => return 0,
            }
        };
        let ask = || -> mlua::Result<i32> {
            let ctx = self.scripts.lua.create_table()?;
            ctx.set("city_id", city_id_to_lua(city_id))?;
            ctx.set("player_id", owner.0)?;
            ctx.set("kind", kind)?;
            ctx.set("name", name)?;
            ctx.set("cost", base)?;
            self.scripts
                .fire_hook("on_calculate_production_cost", ctx)?
                .get("cost")
        };
        ask().unwrap_or(base)
    }

    /// Sets what the thing a city builds costs it, as the rules have it now.
    pub(super) fn price_production(&self, city_id: CityId) {
        let item = {
            let world = self.world.borrow();
            world
                .cities
                .get(city_id)
                .and_then(|idx| world.cities.producing[idx].clone())
        };
        let Some(item) = item else {
            return;
        };
        let cost = self.production_cost(city_id, &item);
        let mut world = self.world.borrow_mut();
        if let Some(idx) = world.cities.get(city_id) {
            world.cities.production_cost[idx] = cost;
        }
    }

    /// A thing a city could make, as clients are told of it: its name, what it
    /// would cost this city, and what its definition says of it.
    fn production_option(&self, city_id: CityId, item: ProductionItem) -> ProductionOption {
        let (name, culture, icon) = {
            let world = self.world.borrow();
            let name = world.production_item_name(&item);
            match &item {
                ProductionItem::Unit { unit_type_id } => {
                    let icon = world.unit_types.get(*unit_type_id).and_then(|ut| ut.icon);
                    (name, 0, icon)
                }
                ProductionItem::Building { building_id } => {
                    let building = world.building_registry.get(building_id);
                    let culture = building.map_or(0, |b| b.culture);
                    (name, culture, building.and_then(|b| b.icon))
                }
                ProductionItem::Wealth => (name, 0, None),
            }
        };
        let cost = match item {
            ProductionItem::Wealth => 0,
            _ => self.production_cost(city_id, &item),
        };
        ProductionOption {
            name,
            item,
            cost,
            culture,
            icon,
        }
    }

    /// Returns the list of buildable production options for a city.
    /// Calls `check_can_produce` for each unit type and always appends wealth.
    pub(super) fn buildable_options(&self, city_id: CityId) -> Vec<ProductionOption> {
        // Copied because the checks call Lua, which may borrow the world
        let unit_types: Vec<(String, UnitTypeId)> = {
            let world = self.world.borrow();
            world
                .unit_types
                .iter()
                .map(|ut| (ut.name.clone(), ut.id))
                .collect()
        };
        let buildings: Vec<String> = {
            let world = self.world.borrow();
            let all = world.building_registry.all();
            all.iter().map(|b| b.id.clone()).collect()
        };

        let mut options = Vec::new();
        for (name, unit_type_id) in unit_types {
            if self.check_can_produce(city_id, &name).is_none() {
                let item = ProductionItem::Unit { unit_type_id };
                options.push(self.production_option(city_id, item));
            }
        }
        for building_id in buildings {
            if self
                .check_can_produce_building(city_id, &building_id)
                .is_none()
            {
                let item = ProductionItem::Building { building_id };
                options.push(self.production_option(city_id, item));
            }
        }
        options.push(self.production_option(city_id, ProductionItem::Wealth));
        options
    }

    /// Sets the production item for a city owned by the player.
    pub(super) fn handle_set_production(
        &mut self,
        player: PlayerId,
        city_id: CityId,
        item: ProductionItem,
    ) -> CommandResult {
        // Validate city exists and player owns it
        let current_producing = {
            let world = self.world.borrow();
            let idx = match world.cities.get(city_id) {
                Some(i) => i,
                None => return CommandResult::err(GameError::InvalidUnit),
            };
            if world.cities.owner[idx] != player {
                return CommandResult::err(GameError::InvalidUnit);
            }
            world.cities.producing[idx].clone()
        };

        // Resolve the item to get its name
        let item_name = match &item {
            ProductionItem::Unit { unit_type_id } => {
                let world = self.world.borrow();
                match world.unit_types.get(*unit_type_id) {
                    Some(ut) => ut.name.clone(),
                    None => {
                        return CommandResult::err(GameError::Custom(
                            "unknown unit type".to_string(),
                        ))
                    }
                }
            }
            ProductionItem::Building { building_id } => {
                let world = self.world.borrow();
                match world.building_registry.get(building_id) {
                    Some(b) => b.name.clone(),
                    None => {
                        return CommandResult::err(GameError::Custom(
                            "unknown building".to_string(),
                        ))
                    }
                }
            }
            ProductionItem::Wealth => "wealth".to_string(),
        };

        // Validate via can_produce callbacks and on_can_produce hook
        match &item {
            ProductionItem::Unit { .. } => {
                if let Some(reason) = self.check_can_produce(city_id, &item_name) {
                    return CommandResult::err(GameError::Custom(reason));
                }
            }
            ProductionItem::Building { building_id } => {
                if let Some(reason) = self.check_can_produce_building(city_id, building_id) {
                    return CommandResult::err(GameError::Custom(reason));
                }
            }
            ProductionItem::Wealth => {}
        }

        // If changing production item, reset shield stockpile
        let reset_shields = current_producing.as_ref() != Some(&item);
        let cost = self.production_cost(city_id, &item);

        {
            // The can_produce rules ran in between and may have removed the city
            let mut world = self.world.borrow_mut();
            let Some(idx) = world.cities.get(city_id) else {
                return CommandResult::err(GameError::InvalidUnit);
            };
            world.cities.producing[idx] = Some(item);
            world.cities.production_cost[idx] = cost;
            if reset_shields {
                world.cities.shield_stockpile[idx] = 0;
            }
        }

        CommandResult::ok(Event::ProductionSet {
            city_id,
            item_name,
            cost,
        })
    }

    /// Lists the living cities that belong to a player.
    pub(super) fn cities_of(&self, player: PlayerId) -> Vec<CityId> {
        let world = self.world.borrow();
        world
            .cities
            .iter_alive()
            .filter(|&(_, idx)| world.cities.owner[idx] == player)
            .map(|(city_id, _)| city_id)
            .collect()
    }

    /// Processes city food and growth for all cities belonging to the given player.
    /// Called at the start of a player's turn. Returns events for growth/starvation.
    pub(super) fn process_city_food(&self, player: PlayerId) -> Vec<Event> {
        let mut events = Vec::new();

        for city_id in self.cities_of(player) {
            let (food_per_turn, food_stockpile, population) = {
                let world = self.world.borrow();
                let idx = match world.cities.get(city_id) {
                    Some(i) => i,
                    None => continue,
                };
                (
                    world.cities.food_per_turn[idx],
                    world.cities.food_stockpile[idx],
                    world.cities.population[idx],
                )
            };

            // Fire on_city_process_food hook
            let fire = || -> mlua::Result<Table> {
                let ctx = self.scripts.lua.create_table()?;
                ctx.set("city_id", city_id_to_lua(city_id))?;
                ctx.set("food_per_turn", food_per_turn)?;
                ctx.set("food_stockpile", food_stockpile)?;
                ctx.set("population", population)?;
                ctx.set("net_food", 0)?;
                ctx.set("grew", false)?;
                ctx.set("starved", false)?;
                self.scripts.fire_hook("on_city_process_food", ctx)
            };

            if let Ok(table) = fire() {
                let new_pop = table.get::<i64>("population").unwrap_or(population as i64) as i32;
                let new_food_stockpile = table
                    .get::<i64>("food_stockpile")
                    .unwrap_or(food_stockpile as i64)
                    as i32;
                let grew = table.get::<bool>("grew").unwrap_or(false);
                let starved = table.get::<bool>("starved").unwrap_or(false);

                // Update city state
                {
                    let mut world = self.world.borrow_mut();
                    let idx = match world.cities.get(city_id) {
                        Some(i) => i,
                        None => continue,
                    };
                    world.cities.population[idx] = new_pop;
                    world.cities.food_stockpile[idx] = new_food_stockpile;
                }

                // Reassign tiles when population changes
                if grew {
                    events.push(Event::CityGrew {
                        city_id,
                        new_population: new_pop,
                    });
                    self.update_city(city_id);
                }

                if starved {
                    events.push(Event::CityStarved {
                        city_id,
                        new_population: new_pop,
                    });
                    self.update_city(city_id);
                }
            }
        }

        events
    }

    /// What a turn adds to a city's culture, from the `on_calculate_city_culture`
    /// hook.
    fn city_culture_per_turn(&self, city_id: CityId) -> i32 {
        let ask = || -> mlua::Result<i32> {
            let ctx = self.scripts.lua.create_table()?;
            ctx.set("city_id", city_id_to_lua(city_id))?;
            ctx.set("culture", 0)?;
            self.scripts
                .fire_hook("on_calculate_city_culture", ctx)?
                .get("culture")
        };
        ask().unwrap_or(0)
    }

    /// Adds a turn's culture to each of a player's cities, as the rules say in the
    /// `on_city_process_culture` hook, and what the cities gained to the culture of
    /// the player. The rules also say whether the city's border has grown with it.
    /// Called at the start of a player's turn.
    pub(super) fn process_city_culture(&self, player: PlayerId) -> Vec<Event> {
        let mut events = Vec::new();
        for city_id in self.cities_of(player) {
            // Asked again: what a building adds may have changed with its age,
            // though nothing in the city has
            let culture_per_turn = self.city_culture_per_turn(city_id);
            let state = {
                let mut world = self.world.borrow_mut();
                world.cities.get(city_id).map(|idx| {
                    world.cities.culture_per_turn[idx] = culture_per_turn;
                    world.cities.culture[idx]
                })
            };
            let Some(culture) = state else {
                continue;
            };
            let fire = || -> mlua::Result<(i32, bool)> {
                let ctx = self.scripts.lua.create_table()?;
                ctx.set("city_id", city_id_to_lua(city_id))?;
                ctx.set("player_id", player.0)?;
                ctx.set("culture_before", culture)?;
                ctx.set("culture", culture)?;
                ctx.set("culture_per_turn", culture_per_turn)?;
                ctx.set("border_expanded", false)?;
                let ctx = self.scripts.fire_hook("on_city_process_culture", ctx)?;
                Ok((ctx.get("culture")?, ctx.get("border_expanded")?))
            };
            let (new_culture, border_expanded) = fire().unwrap_or((culture, false));
            let mut world = self.world.borrow_mut();
            // The hook ran in between and may have removed the city
            let Some(idx) = world.cities.get(city_id) else {
                continue;
            };
            world.cities.culture[idx] = new_culture;
            // What a city gathers, its owner keeps whatever becomes of the city
            if let Some(owner) = world.players.get_mut(player.0 as usize) {
                owner.culture += (new_culture - culture).max(0);
            }
            if border_expanded {
                world.borders_stale = true;
                events.push(Event::BorderExpanded { city_id });
            }
        }
        events
    }

    /// Processes city production for all cities belonging to the given player.
    /// Called at the start of a player's turn, after food processing.
    /// Returns events for production completion and unit spawning.
    pub(super) fn process_city_production(&mut self, player: PlayerId) -> Vec<Event> {
        let mut events = Vec::new();

        for city_id in self.cities_of(player) {
            let (shields_per_turn, shield_stockpile, production_cost, item, item_name) = {
                let world = self.world.borrow();
                let Some(idx) = world.cities.get(city_id) else {
                    continue;
                };
                let Some(item) = world.cities.producing[idx].clone() else {
                    continue;
                };
                let item_name = world.production_item_name(&item);
                (
                    world.cities.shields_per_turn[idx],
                    world.cities.shield_stockpile[idx],
                    world.cities.production_cost[idx],
                    item,
                    item_name,
                )
            };

            // Wealth: convert shields to gold, skip normal production pipeline
            if item == ProductionItem::Wealth {
                let mut world = self.world.borrow_mut();
                if let Some(p) = world.players.get_mut(player.0 as usize) {
                    p.gold += shields_per_turn;
                }
                continue;
            }

            let fire = || -> mlua::Result<Table> {
                let ctx = self.scripts.lua.create_table()?;
                ctx.set("city_id", city_id_to_lua(city_id))?;
                ctx.set("producing", item_name.as_str())?;
                ctx.set("shields_per_turn", shields_per_turn)?;
                ctx.set("shield_stockpile", shield_stockpile)?;
                ctx.set("production_cost", production_cost)?;
                ctx.set("production_complete", false)?;
                ctx.set("overflow", 0)?;
                self.scripts.fire_hook("on_city_process_production", ctx)
            };
            let Ok(table) = fire() else {
                continue;
            };

            if table.get::<bool>("production_complete").unwrap_or(false) {
                let overflow = table.get::<i64>("overflow").unwrap_or(0) as i32;
                self.complete_production(player, city_id, item, item_name, overflow, &mut events);
            } else {
                let mut world = self.world.borrow_mut();
                if let Some(idx) = world.cities.get(city_id) {
                    world.cities.shield_stockpile[idx] = table
                        .get::<i64>("shield_stockpile")
                        .unwrap_or(shield_stockpile as i64)
                        as i32;
                }
            }
        }

        events
    }

    /// Adds the unit or building that a city just finished, charges the city for
    /// it and picks what the city builds next.
    fn complete_production(
        &self,
        player: PlayerId,
        city_id: CityId,
        item: ProductionItem,
        item_name: String,
        overflow: i32,
        events: &mut Vec<Event>,
    ) {
        events.push(Event::ProductionComplete {
            city_id,
            item_name: item_name.clone(),
        });

        let is_unit = matches!(item, ProductionItem::Unit { .. });
        match item {
            ProductionItem::Unit { unit_type_id } => {
                let produced = {
                    let mut world = self.world.borrow_mut();
                    let world = &mut *world;
                    let Some(city_idx) = world.cities.get(city_id) else {
                        return;
                    };
                    let at = world.cities.position[city_idx];
                    let unit_id = world.spawn_unit(unit_type_id, player, at);
                    unit_id.map(|unit_id| (unit_id, at))
                };
                if let Some((unit_id, at)) = produced {
                    // What the unit costs the city besides shields is the rules' to say
                    self.unit_on_produced(city_id, unit_id, &item_name, player, at);
                    events.push(Event::UnitProduced {
                        city_id,
                        unit_id,
                        unit_type: item_name,
                        at,
                    });
                }
            }
            ProductionItem::Building { building_id } => {
                {
                    let mut world = self.world.borrow_mut();
                    let Some(idx) = world.cities.get(city_id) else {
                        return;
                    };
                    let turn = world.turn;
                    world.cities.add_building(idx, &building_id, turn);
                    // What the city yields may depend on what stands in it
                    world.changed_cities.push(city_id);
                }
                // Errors in the callback are ignored, as for hooks
                let _ = self.building_on_complete(city_id, &building_id, player);
                events.push(Event::BuildingCompleted {
                    city_id,
                    building_id,
                });
            }
            ProductionItem::Wealth => {}
        }

        {
            let mut world = self.world.borrow_mut();
            let Some(idx) = world.cities.get(city_id) else {
                return;
            };
            world.cities.shield_stockpile[idx] = overflow;
        }
        // The rules may have changed the city: a settler takes citizens along
        self.settle_changes();
        if is_unit {
            self.update_visibility(player);
        }
        self.auto_set_cheapest_production(city_id);
    }

    /// Tells the rules that a city has produced a unit: first the `on_produced`
    /// callback of the unit's type, then the `on_unit_produced` hook. Errors in
    /// either are ignored, as for other hooks.
    fn unit_on_produced(
        &self,
        city_id: CityId,
        unit_id: crate::id::UnitId,
        unit_type: &str,
        player: PlayerId,
        at: TileCoord,
    ) {
        let context = || -> mlua::Result<Table> {
            let ctx = self.scripts.lua.create_table()?;
            ctx.set("city_id", city_id_to_lua(city_id))?;
            ctx.set("unit_id", unit_id_to_lua(unit_id))?;
            ctx.set("unit_type", unit_type)?;
            ctx.set("player_id", player.0)?;
            ctx.set("x", at.x)?;
            ctx.set("y", at.y)?;
            Ok(ctx)
        };
        let Ok(ctx) = context() else {
            return;
        };
        let scripts = &self.scripts;
        if let Ok(Some(on_produced)) =
            scripts.callback("__unit_type_handlers", unit_type, "on_produced")
        {
            let _ = on_produced.call::<()>(ctx.clone());
        }
        let _ = scripts.fire_hook("on_unit_produced", ctx);
    }

    /// Calls the `on_complete` callback of a building that a city just finished.
    fn building_on_complete(
        &self,
        city_id: CityId,
        building_id: &str,
        player: PlayerId,
    ) -> mlua::Result<()> {
        let on_complete =
            self.scripts
                .callback("__building_handlers", building_id, "on_complete")?;
        let Some(on_complete) = on_complete else {
            return Ok(());
        };
        let ctx = self.scripts.lua.create_table()?;
        ctx.set("city_id", city_id_to_lua(city_id))?;
        ctx.set("building_id", building_id)?;
        ctx.set("player_id", player.0)?;
        on_complete.call(ctx)
    }

    /// Returns per-tile yields for a city's worked tiles.
    /// Returns (coord, food, shields, commerce) for each worked tile.
    /// Returns None if the city doesn't exist or isn't owned by the player.
    pub fn query_city_tile_yields(
        &self,
        player: PlayerId,
        city_id: CityId,
    ) -> Option<Vec<(TileCoord, i32, i32, i32)>> {
        let worked_tiles = {
            let world = self.world.borrow();
            let idx = world.cities.get(city_id)?;
            if world.cities.owner[idx] != player {
                return None;
            }
            world.cities.worked_tiles[idx].clone()
        };

        let mut result = Vec::with_capacity(worked_tiles.len());
        for tile_pos in &worked_tiles {
            let (food, shields, commerce) = self.calculate_tile_yield(tile_pos.x, tile_pos.y);
            result.push((*tile_pos, food, shields, commerce));
        }
        Some(result)
    }

    /// The date of the turn a player's city was founded in, as the rules write
    /// it. None for a city that is not the player's, and for one that a
    /// scenario says has stood since before the game began.
    pub fn query_city_founded(&self, player: PlayerId, city_id: CityId) -> Option<String> {
        let founded = {
            let world = self.world.borrow();
            let idx = world.cities.get(city_id)?;
            (world.cities.owner[idx] == player).then_some(world.cities.founded[idx])?
        };
        (founded > 0).then(|| self.date_of_turn(founded).1)
    }

    /// What a player's city is making, as the list of what it could make would
    /// have it. None for a city that is not the player's, and for one that is
    /// making nothing.
    pub fn query_city_production(
        &self,
        player: PlayerId,
        city_id: CityId,
    ) -> Option<ProductionOption> {
        let item = {
            let world = self.world.borrow();
            let idx = world.cities.get(city_id)?;
            if world.cities.owner[idx] != player {
                return None;
            }
            world.cities.producing[idx].clone()?
        };
        Some(self.production_option(city_id, item))
    }

    /// The culture at which the border of a player's city next grows, which the
    /// rules name in the `on_calculate_border_growth` hook. None for a city
    /// that is not the player's, and for one whose border grows no more.
    pub fn query_city_border_goal(&self, player: PlayerId, city_id: CityId) -> Option<i32> {
        let culture = {
            let world = self.world.borrow();
            let idx = world.cities.get(city_id)?;
            (world.cities.owner[idx] == player).then_some(world.cities.culture[idx])?
        };
        let ask = || -> mlua::Result<Option<i32>> {
            let ctx = self.scripts.lua.create_table()?;
            ctx.set("city_id", city_id_to_lua(city_id))?;
            ctx.set("player_id", player.0)?;
            ctx.set("culture", culture)?;
            let ctx = self.scripts.fire_hook("on_calculate_border_growth", ctx)?;
            ctx.get("goal")
        };
        ask().ok().flatten()
    }

    /// Returns all tiles in a city's workable radius.
    /// Returns None if the city doesn't exist.
    pub fn query_city_radius(&self, city_id: CityId) -> Option<Vec<TileCoord>> {
        let world = self.world.borrow();
        let idx = world.cities.get(city_id)?;
        let center = world.cities.position[idx];
        Some(Self::city_radius_static(&world.tiles, center))
    }
}
