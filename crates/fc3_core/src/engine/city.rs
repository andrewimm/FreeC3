use mlua::Table;

use crate::city::ProductionItem;
use crate::id::CityId;
use crate::protocol::{CommandResult, Event, GameError, ProductionOption};
use crate::scripting::api_city::city_id_to_lua;
use crate::scripting::api_unit::unit_id_to_lua;
use crate::tile::TileStore;
use crate::types::{PlayerId, TileCoord, UnitTypeId};

use super::{blocked_reason, Engine};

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
        let (terrain, vegetation, road_level, improvement, city) = {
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

    /// Reassigns tiles for a city based on its population.
    /// City of population N works the city center + N best tiles.
    pub fn reassign_city_tiles(&self, city_id: CityId) {
        let (city_pos, city_pop) = {
            let world = self.world.borrow();
            let idx = match world.cities.get(city_id) {
                Some(i) => i,
                None => return,
            };
            (world.cities.position[idx], world.cities.population[idx])
        };

        // Get the city radius tiles
        let radius_tiles = {
            let world = self.world.borrow();
            Self::city_radius_static(&world.tiles, city_pos)
        };

        // Calculate yield for each tile, excluding tiles worked by other cities
        let mut tile_yields: Vec<(TileCoord, i32, i32, i32)> = Vec::new();
        for tile_pos in &radius_tiles {
            if *tile_pos == city_pos {
                continue; // City center handled separately
            }
            let is_available = {
                let world = self.world.borrow();
                let tile_idx = world.tiles.idx(tile_pos.x, tile_pos.y);
                match world.tiles.worked_by[tile_idx] {
                    None => true,
                    Some(other_city) => other_city == city_id,
                }
            };
            if !is_available {
                continue;
            }
            let (food, shields, commerce) = self.calculate_tile_yield(tile_pos.x, tile_pos.y);
            tile_yields.push((*tile_pos, food, shields, commerce));
        }

        // Sort by food (desc), then shields (desc), then commerce (desc)
        tile_yields.sort_by(|a, b| b.1.cmp(&a.1).then(b.2.cmp(&a.2)).then(b.3.cmp(&a.3)));

        // Pick the top N tiles (population count)
        let num_tiles = city_pop.max(0) as usize;
        let selected: Vec<TileCoord> = tile_yields.iter().take(num_tiles).map(|t| t.0).collect();

        // Clear old worked_by for this city, set new ones
        {
            let mut world = self.world.borrow_mut();
            // The yield hooks ran in between and may have removed the city
            let Some(city_idx) = world.cities.get(city_id) else {
                return;
            };
            // Clear all tiles previously worked by this city
            for worked_by in &mut world.tiles.worked_by {
                if *worked_by == Some(city_id) {
                    *worked_by = None;
                }
            }

            // Mark center as worked by this city
            let center_idx = world.tiles.idx(city_pos.x, city_pos.y);
            world.tiles.worked_by[center_idx] = Some(city_id);

            // Mark selected tiles as worked
            for tile_pos in &selected {
                let tile_idx = world.tiles.idx(tile_pos.x, tile_pos.y);
                world.tiles.worked_by[tile_idx] = Some(city_id);
            }

            // Store worked tiles in city
            let mut all_worked = vec![city_pos];
            all_worked.extend_from_slice(&selected);
            world.cities.worked_tiles[city_idx] = all_worked;
        }

        // Calculate total yields from worked tiles
        let (center_food, center_shields, center_commerce) =
            self.calculate_tile_yield(city_pos.x, city_pos.y);

        let mut total_food = center_food;
        let mut total_shields = center_shields;
        let mut total_commerce = center_commerce;

        for &(_, food, shields, commerce) in tile_yields.iter().take(num_tiles) {
            total_food += food;
            total_shields += shields;
            total_commerce += commerce;
        }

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

        // Update cached yields
        {
            // The yield hooks ran in between and may have removed the city
            let mut world = self.world.borrow_mut();
            if let Some(city_idx) = world.cities.get(city_id) {
                world.cities.growth_threshold[city_idx] = growth_threshold;
                world.cities.food_per_turn[city_idx] = total_food;
                world.cities.shields_per_turn[city_idx] = total_shields;
                world.cities.commerce_per_turn[city_idx] = total_commerce;
            }
        }
    }

    /// Brings what the engine derives from tiles and cities up to date with what the
    /// rules changed since the last call: the cached movement costs, the worked
    /// tiles, yields and growth threshold of every city that was changed or has a
    /// changed tile in its radius, and what each player sees. Called after every
    /// command and before a player's cities are processed, so that a mine counts
    /// from the turn it is finished.
    pub(super) fn settle_changes(&self) {
        let (tiles, mut cities) = {
            let mut world = self.world.borrow_mut();
            let tiles = std::mem::take(&mut world.changed_tiles);
            let mut cities = std::mem::take(&mut world.changed_cities);
            for (city_id, idx) in world.cities.iter_alive() {
                let radius = Self::city_radius_static(&world.tiles, world.cities.position[idx]);
                if tiles.iter().any(|tile| radius.contains(tile)) {
                    cities.push(city_id);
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
            self.reassign_city_tiles(city_id);
        }
        // How far units and cities see may hang on the same things
        if changed {
            let players = self.world.borrow().players.len();
            for player in 0..players {
                self.update_visibility(PlayerId(player as u8));
            }
        }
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

    /// Returns the list of buildable production options for a city.
    /// Calls `check_can_produce` for each unit type and always appends wealth.
    pub(super) fn buildable_options(&self, city_id: CityId) -> Vec<ProductionOption> {
        // Copied because the checks call Lua, which may borrow the world
        let unit_types: Vec<(String, UnitTypeId, i32)> = {
            let world = self.world.borrow();
            world
                .unit_types
                .iter()
                .map(|ut| (ut.name.clone(), ut.id, ut.cost))
                .collect()
        };
        let buildings: Vec<(String, String, i32)> = {
            let world = self.world.borrow();
            world
                .building_registry
                .all()
                .iter()
                .map(|b| (b.id.clone(), b.name.clone(), b.cost))
                .collect()
        };

        let mut options = Vec::new();
        for (name, unit_type_id, cost) in unit_types {
            if self.check_can_produce(city_id, &name).is_none() {
                options.push(ProductionOption {
                    name,
                    item: ProductionItem::Unit { unit_type_id },
                    cost,
                });
            }
        }
        for (building_id, name, cost) in buildings {
            if self
                .check_can_produce_building(city_id, &building_id)
                .is_none()
            {
                options.push(ProductionOption {
                    name,
                    item: ProductionItem::Building { building_id },
                    cost,
                });
            }
        }
        options.push(ProductionOption {
            name: "wealth".to_string(),
            item: ProductionItem::Wealth,
            cost: 0,
        });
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

        // Resolve the item to get its name and cost
        let (item_name, cost) = match &item {
            ProductionItem::Unit { unit_type_id } => {
                let world = self.world.borrow();
                match world.unit_types.get(*unit_type_id) {
                    Some(ut) => (ut.name.clone(), ut.cost),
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
                    Some(b) => (b.name.clone(), b.cost),
                    None => {
                        return CommandResult::err(GameError::Custom(
                            "unknown building".to_string(),
                        ))
                    }
                }
            }
            ProductionItem::Wealth => ("wealth".to_string(), 0),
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
                    self.reassign_city_tiles(city_id);
                }

                if starved {
                    events.push(Event::CityStarved {
                        city_id,
                        new_population: new_pop,
                    });
                    self.reassign_city_tiles(city_id);
                }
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
                    let template = world.unit_types.get(unit_type_id);
                    template.map(|template| {
                        let unit_id = world.units.spawn(unit_type_id, player, at, template);
                        (unit_id, at)
                    })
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
                    let buildings = &mut world.cities.buildings[idx];
                    if !buildings.contains(&building_id) {
                        buildings.push(building_id.clone());
                    }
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

    /// Returns all tiles in a city's workable radius.
    /// Returns None if the city doesn't exist.
    pub fn query_city_radius(&self, city_id: CityId) -> Option<Vec<TileCoord>> {
        let world = self.world.borrow();
        let idx = world.cities.get(city_id)?;
        let center = world.cities.position[idx];
        Some(Self::city_radius_static(&world.tiles, center))
    }
}
