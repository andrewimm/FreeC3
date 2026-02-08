use crate::id::CityId;
use crate::protocol::{CommandResult, Event, GameError};
use crate::types::{PlayerId, TileCoord};

use super::Engine;

impl Engine {
    pub(super) fn handle_found_city(
        &mut self,
        player: PlayerId,
        settler_id: crate::id::UnitId,
        name: String,
    ) -> CommandResult {
        // Validate settler exists and player owns it
        let (settler_pos, has_found_city_trait) = {
            let world = self.world.borrow();
            let idx = match world.units.get(settler_id) {
                Some(i) => i,
                None => return CommandResult::err(GameError::InvalidUnit),
            };
            if world.units.owner[idx] != player {
                return CommandResult::err(GameError::InvalidUnit);
            }
            let type_id = world.units.unit_type[idx];
            let has_trait = world
                .unit_types
                .get(type_id)
                .map(|ut| ut.traits.contains(&"found_city".to_string()))
                .unwrap_or(false);
            (world.units.position[idx], has_trait)
        };

        // Validate unit has the found_city trait
        if !has_found_city_trait {
            return CommandResult::err(GameError::Custom(
                "unit does not have the found_city trait".to_string(),
            ));
        }

        // Validate no existing city on this tile
        {
            let world = self.world.borrow();
            for (_, idx) in world.cities.iter_alive() {
                if world.cities.position[idx] == settler_pos {
                    return CommandResult::err(GameError::Custom(
                        "a city already exists on this tile".to_string(),
                    ));
                }
            }
        }

        // Fire on_can_found_city hook to let mods validate terrain and spacing
        let can_found = self.check_can_found_city(settler_pos);
        if let Some(reason) = can_found {
            return CommandResult::err(GameError::Custom(reason));
        }

        // Found the city
        let mut events = Vec::new();

        let city_id = {
            let mut world = self.world.borrow_mut();
            let cid = world.cities.spawn(name.clone(), player, settler_pos);

            // Set tile ownership for tiles within city radius
            let radius_tiles = Self::city_radius_static(&world.tiles, settler_pos);
            for tile_pos in &radius_tiles {
                let tile_idx = world.tiles.idx(tile_pos.x, tile_pos.y);
                world.tiles.owner[tile_idx] = Some(player);
            }

            // Destroy the settler (consumed)
            world.units.destroy(settler_id);

            cid
        };

        events.push(Event::CityFounded {
            city_id,
            at: settler_pos,
            name,
            owner: player,
        });
        events.push(Event::UnitConsumed {
            unit_id: settler_id,
            reason: "founded city".to_string(),
        });

        // Fire on_city_founded hook
        let city_id_lua = (city_id.generation as i64) << 32 | city_id.index as i64;
        self.fire_hook_simple(
            "on_city_founded",
            &[
                ("city_id", city_id_lua),
                ("player_id", player.0 as i64),
                ("x", settler_pos.x as i64),
                ("y", settler_pos.y as i64),
            ],
        );

        // Assign worked tiles and calculate yields
        self.reassign_city_tiles(city_id);

        // Recalculate fog of war (city provides visibility)
        self.update_visibility(player);

        CommandResult::with_events(events)
    }

    /// Checks if a city can be founded at the given position by firing the on_can_found_city hook.
    /// Returns None if founding is allowed, or Some(reason) if blocked.
    pub(super) fn check_can_found_city(&self, pos: crate::types::TileCoord) -> Option<String> {
        let terrain_str = {
            let world = self.world.borrow();
            let tile_idx = world.tiles.idx(pos.x, pos.y);
            match world.tiles.terrain[tile_idx] {
                crate::tile::Terrain::Grassland => "grassland",
                crate::tile::Terrain::Plains => "plains",
                crate::tile::Terrain::Desert => "desert",
                crate::tile::Terrain::Tundra => "tundra",
                crate::tile::Terrain::Ocean => "ocean",
                crate::tile::Terrain::Coast => "coast",
                crate::tile::Terrain::Mountain => "mountain",
                crate::tile::Terrain::Hill => "hill",
                crate::tile::Terrain::Forest => "forest",
                crate::tile::Terrain::Jungle => "jungle",
            }
            .to_string()
        };

        // Build a list of existing city positions for the hook to check spacing
        let city_positions: Vec<(i64, i64)> = {
            let world = self.world.borrow();
            world
                .cities
                .iter_alive()
                .map(|(_, idx)| {
                    let p = world.cities.position[idx];
                    (p.x as i64, p.y as i64)
                })
                .collect()
        };

        let (map_width, wrap_x) = {
            let world = self.world.borrow();
            (world.tiles.width, world.tiles.wrap_x)
        };

        let city_pos_lua = city_positions
            .iter()
            .map(|(x, y)| format!("{{x={x}, y={y}}}"))
            .collect::<Vec<_>>()
            .join(", ");

        let code = format!(
            r#"
            local ctx = {{
                x = {x},
                y = {y},
                terrain = "{terrain}",
                blocked = false,
                reason = "",
                existing_cities = {{ {city_pos_lua} }},
                map_width = {map_width},
                wrap_x = {wrap_x}
            }}
            ctx = fire_hook("on_can_found_city", ctx)
            return ctx
            "#,
            x = pos.x,
            y = pos.y,
            terrain = terrain_str,
            wrap_x = if wrap_x { "true" } else { "false" },
        );

        match self.scripts.lua.load(&code).eval::<mlua::Table>() {
            Ok(table) => {
                if table.get::<bool>("blocked").unwrap_or(false) {
                    Some(
                        table
                            .get::<String>("reason")
                            .unwrap_or_else(|_| "cannot found city here".to_string()),
                    )
                } else {
                    None
                }
            }
            Err(_) => None, // No hook = allowed
        }
    }

    /// Returns the tiles within a city's workable radius (Chebyshev distance 2, 21-tile "fat cross").
    /// Static method that takes a TileStore reference.
    // TODO: Refine to match actual Civ3 fat cross shape (exclude the 4 outermost corners)
    pub(super) fn city_radius_static(
        tiles: &crate::tile::TileStore,
        center: crate::types::TileCoord,
    ) -> Vec<crate::types::TileCoord> {
        let mut result = Vec::new();
        let width = tiles.width as i64;
        let height = tiles.height as i64;
        let wrap_x = tiles.wrap_x;

        for dy in -2i64..=2 {
            for dx in -2i64..=2 {
                // Skip the 4 outermost corners to get the 21-tile fat cross
                if dx.abs() == 2 && dy.abs() == 2 {
                    continue;
                }
                let ny = center.y as i64 + dy;
                if ny < 0 || ny >= height {
                    continue;
                }
                let nx = center.x as i64 + dx;
                let actual_x = if wrap_x {
                    nx.rem_euclid(width) as u32
                } else {
                    if nx < 0 || nx >= width {
                        continue;
                    }
                    nx as u32
                };
                result.push(crate::types::TileCoord {
                    x: actual_x,
                    y: ny as u32,
                });
            }
        }
        result
    }

    /// Returns only the outermost (border) tiles of the fat cross city radius.
    /// These are the 12 tiles at Chebyshev distance 2 from center, excluding the
    /// 4 corner tiles (where both |dx|==2 and |dy|==2).
    pub(super) fn city_border_tiles_static(
        tiles: &crate::tile::TileStore,
        center: crate::types::TileCoord,
    ) -> Vec<crate::types::TileCoord> {
        let mut result = Vec::new();
        let width = tiles.width as i64;
        let height = tiles.height as i64;
        let wrap_x = tiles.wrap_x;

        // Border tiles are those at max(|dx|,|dy|) == 2 within the fat cross
        let offsets: [(i64, i64); 12] = [
            (-1, -2),
            (0, -2),
            (1, -2),
            (-2, -1),
            (2, -1),
            (-2, 0),
            (2, 0),
            (-2, 1),
            (2, 1),
            (-1, 2),
            (0, 2),
            (1, 2),
        ];

        for (dx, dy) in offsets {
            let ny = center.y as i64 + dy;
            if ny < 0 || ny >= height {
                continue;
            }
            let nx = center.x as i64 + dx;
            let actual_x = if wrap_x {
                nx.rem_euclid(width) as u32
            } else {
                if nx < 0 || nx >= width {
                    continue;
                }
                nx as u32
            };
            result.push(crate::types::TileCoord {
                x: actual_x,
                y: ny as u32,
            });
        }
        result
    }

    /// Calculates the yield (food, shields, commerce) for a tile by firing the Lua hook.
    pub fn calculate_tile_yield(&self, x: u32, y: u32) -> (i32, i32, i32) {
        let (terrain_str, road_level) = {
            let world = self.world.borrow();
            let tile_idx = world.tiles.idx(x, y);
            let terrain = match world.tiles.terrain[tile_idx] {
                crate::tile::Terrain::Grassland => "grassland",
                crate::tile::Terrain::Plains => "plains",
                crate::tile::Terrain::Desert => "desert",
                crate::tile::Terrain::Tundra => "tundra",
                crate::tile::Terrain::Ocean => "ocean",
                crate::tile::Terrain::Coast => "coast",
                crate::tile::Terrain::Mountain => "mountain",
                crate::tile::Terrain::Hill => "hill",
                crate::tile::Terrain::Forest => "forest",
                crate::tile::Terrain::Jungle => "jungle",
            };
            (terrain.to_string(), world.tiles.road_level[tile_idx])
        };

        let code = format!(
            r#"
            local ctx = {{
                x = {x},
                y = {y},
                terrain = "{terrain}",
                road_level = {road_level},
                food = 0,
                shields = 0,
                commerce = 0
            }}
            ctx = fire_hook("on_calculate_tile_yield", ctx)
            return ctx
            "#,
            terrain = terrain_str,
            road_level = road_level,
        );

        match self.scripts.lua.load(&code).eval::<mlua::Table>() {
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
    /// The city center always produces at minimum {2, 1, 0} or the terrain yield, whichever is better.
    pub fn reassign_city_tiles(&self, city_id: crate::id::CityId) {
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
        let mut tile_yields: Vec<(crate::types::TileCoord, i32, i32, i32)> = Vec::new();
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
        let selected: Vec<crate::types::TileCoord> =
            tile_yields.iter().take(num_tiles).map(|t| t.0).collect();

        // Clear old worked_by for this city, set new ones
        {
            let mut world = self.world.borrow_mut();
            // Clear all tiles previously worked by this city
            let total_tiles = (world.tiles.width * world.tiles.height) as usize;
            for i in 0..total_tiles {
                if world.tiles.worked_by[i] == Some(city_id) {
                    world.tiles.worked_by[i] = None;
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
            let city_idx = world.cities.get(city_id).unwrap();
            let mut all_worked = vec![city_pos];
            all_worked.extend_from_slice(&selected);
            world.cities.worked_tiles[city_idx] = all_worked;
        }

        // Calculate total yields from worked tiles
        let (center_food, center_shields, center_commerce) =
            self.calculate_tile_yield(city_pos.x, city_pos.y);
        // City center minimum: {2, 1, 0} or terrain yield, whichever is better
        let center_food = center_food.max(2);
        let center_shields = center_shields.max(1);
        let center_commerce = center_commerce.max(0);

        let mut total_food = center_food;
        let mut total_shields = center_shields;
        let mut total_commerce = center_commerce;

        for &(_, food, shields, commerce) in tile_yields.iter().take(num_tiles) {
            total_food += food;
            total_shields += shields;
            total_commerce += commerce;
        }

        // Fire on_calculate_city_yields hook for mod bonuses
        let code = format!(
            r#"
            local ctx = {{
                city_id = {city_id},
                food = {food},
                shields = {shields},
                commerce = {commerce}
            }}
            ctx = fire_hook("on_calculate_city_yields", ctx)
            return ctx
            "#,
            city_id = (city_id.generation as i64) << 32 | city_id.index as i64,
            food = total_food,
            shields = total_shields,
            commerce = total_commerce,
        );

        if let Ok(table) = self.scripts.lua.load(&code).eval::<mlua::Table>() {
            total_food = table.get::<i64>("food").unwrap_or(total_food as i64) as i32;
            total_shields = table.get::<i64>("shields").unwrap_or(total_shields as i64) as i32;
            total_commerce = table
                .get::<i64>("commerce")
                .unwrap_or(total_commerce as i64) as i32;
        }

        // Update cached yields
        {
            let mut world = self.world.borrow_mut();
            let city_idx = world.cities.get(city_id).unwrap();
            world.cities.food_per_turn[city_idx] = total_food;
            world.cities.shields_per_turn[city_idx] = total_shields;
            world.cities.commerce_per_turn[city_idx] = total_commerce;
        }
    }

    /// Sets the production item for a city owned by the player.
    pub(super) fn handle_set_production(
        &mut self,
        player: PlayerId,
        city_id: crate::id::CityId,
        item: crate::city::ProductionItem,
    ) -> CommandResult {
        // Validate city exists and player owns it
        let (city_name, current_producing) = {
            let world = self.world.borrow();
            let idx = match world.cities.get(city_id) {
                Some(i) => i,
                None => return CommandResult::err(GameError::InvalidUnit),
            };
            if world.cities.owner[idx] != player {
                return CommandResult::err(GameError::InvalidUnit);
            }
            (
                world.cities.name[idx].clone(),
                world.cities.producing[idx].clone(),
            )
        };

        // Resolve the item to get its name and cost
        let (item_name, cost) = match &item {
            crate::city::ProductionItem::Unit { unit_type_id } => {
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
            crate::city::ProductionItem::Wealth => ("wealth".to_string(), 0),
        };

        // Defense-in-depth: reject settler production if city pop < 3
        if let crate::city::ProductionItem::Unit { unit_type_id } = &item {
            let world = self.world.borrow();
            let is_settler = world
                .unit_types
                .get(*unit_type_id)
                .is_some_and(|ut| ut.traits.contains(&"found_city".to_string()));
            if is_settler {
                let city_idx = world.cities.get(city_id).unwrap();
                if world.cities.population[city_idx] < 3 {
                    return CommandResult::err(GameError::Custom(
                        "city needs population 3 or more to build a settler".to_string(),
                    ));
                }
            }
        }

        // Fire on_can_produce hook for validation (skip for wealth — always valid)
        if !matches!(item, crate::city::ProductionItem::Wealth) {
            let code = format!(
                r#"
                local ctx = {{
                    city_name = "{city_name}",
                    item_name = "{item_name}",
                    cost = {cost},
                    blocked = false,
                    reason = ""
                }}
                ctx = fire_hook("on_can_produce", ctx)
                return ctx
                "#,
            );

            if let Ok(table) = self.scripts.lua.load(&code).eval::<mlua::Table>() {
                if table.get::<bool>("blocked").unwrap_or(false) {
                    let reason = table
                        .get::<String>("reason")
                        .unwrap_or_else(|_| "cannot produce this item".to_string());
                    return CommandResult::err(GameError::Custom(reason));
                }
            }
        }

        // If changing production item, reset shield stockpile
        let reset_shields = current_producing.as_ref() != Some(&item);

        {
            let mut world = self.world.borrow_mut();
            let idx = world.cities.get(city_id).unwrap();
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

    /// Processes city food and growth for all cities belonging to the given player.
    /// Called at the start of a player's turn. Returns events for growth/starvation.
    pub(super) fn process_city_food(&self, player: PlayerId) -> Vec<Event> {
        let mut events = Vec::new();

        // Collect city data for cities owned by this player
        let cities: Vec<(crate::id::CityId, usize)> = {
            let world = self.world.borrow();
            world
                .cities
                .iter_alive()
                .filter(|&(_, idx)| world.cities.owner[idx] == player)
                .collect()
        };

        for (city_id, _) in cities {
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
            let code = format!(
                r#"
                local ctx = {{
                    city_id = {city_id_lua},
                    food_per_turn = {food_per_turn},
                    food_stockpile = {food_stockpile},
                    population = {population},
                    net_food = 0,
                    grew = false,
                    starved = false
                }}
                ctx = fire_hook("on_city_process_food", ctx)
                return ctx
                "#,
                city_id_lua = (city_id.generation as i64) << 32 | city_id.index as i64,
            );

            if let Ok(table) = self.scripts.lua.load(&code).eval::<mlua::Table>() {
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

                if grew {
                    events.push(Event::CityGrew {
                        city_id,
                        new_population: new_pop,
                    });
                    // Reassign tiles when population changes
                    self.reassign_city_tiles(city_id);
                }

                if starved {
                    events.push(Event::CityStarved {
                        city_id,
                        new_population: new_pop,
                    });
                    // Reassign tiles when population changes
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

        let cities: Vec<(crate::id::CityId, usize)> = {
            let world = self.world.borrow();
            world
                .cities
                .iter_alive()
                .filter(|&(_, idx)| world.cities.owner[idx] == player)
                .collect()
        };

        for (city_id, _) in cities {
            let (shields_per_turn, shield_stockpile, production_cost, producing, city_pos) = {
                let world = self.world.borrow();
                let idx = match world.cities.get(city_id) {
                    Some(i) => i,
                    None => continue,
                };
                (
                    world.cities.shields_per_turn[idx],
                    world.cities.shield_stockpile[idx],
                    world.cities.production_cost[idx],
                    world.cities.producing[idx].clone(),
                    world.cities.position[idx],
                )
            };

            if producing.is_none() {
                continue;
            }

            // Wealth: convert shields to gold, skip normal production pipeline
            if matches!(producing, Some(crate::city::ProductionItem::Wealth)) {
                let mut world = self.world.borrow_mut();
                if let Some(p) = world.players.get_mut(player.0 as usize) {
                    p.gold += shields_per_turn;
                }
                continue;
            }

            // Fire on_city_process_production hook
            let producing_name = match &producing {
                Some(crate::city::ProductionItem::Unit { unit_type_id }) => {
                    let world = self.world.borrow();
                    world
                        .unit_types
                        .get(*unit_type_id)
                        .map(|ut| ut.name.clone())
                        .unwrap_or_default()
                }
                _ => continue,
            };

            let code = format!(
                r#"
                local ctx = {{
                    city_id = {city_id_lua},
                    producing = "{producing_name}",
                    shields_per_turn = {shields_per_turn},
                    shield_stockpile = {shield_stockpile},
                    production_cost = {production_cost},
                    production_complete = false,
                    overflow = 0
                }}
                ctx = fire_hook("on_city_process_production", ctx)
                return ctx
                "#,
                city_id_lua = (city_id.generation as i64) << 32 | city_id.index as i64,
            );

            if let Ok(table) = self.scripts.lua.load(&code).eval::<mlua::Table>() {
                let new_shield_stockpile = table
                    .get::<i64>("shield_stockpile")
                    .unwrap_or(shield_stockpile as i64)
                    as i32;
                let complete = table.get::<bool>("production_complete").unwrap_or(false);
                let overflow = table.get::<i64>("overflow").unwrap_or(0) as i32;

                if complete {
                    events.push(Event::ProductionComplete {
                        city_id,
                        item_name: producing_name.clone(),
                    });

                    // Spawn the produced unit
                    let mut is_settler_type = false;
                    if let Some(crate::city::ProductionItem::Unit { unit_type_id }) = &producing {
                        let (unit_id, settler) = {
                            let mut world = self.world.borrow_mut();
                            if let Some(template) = world.unit_types.get(*unit_type_id).cloned() {
                                let is_settler =
                                    template.traits.contains(&"found_city".to_string());
                                let uid =
                                    world
                                        .units
                                        .spawn(*unit_type_id, player, city_pos, &template);
                                (Some(uid), is_settler)
                            } else {
                                (None, false)
                            }
                        };
                        is_settler_type = settler;
                        if let Some(uid) = unit_id {
                            events.push(Event::UnitProduced {
                                city_id,
                                unit_id: uid,
                                unit_type: producing_name.clone(),
                                at: city_pos,
                            });
                        }
                    }

                    // Reset production: clear producing and set overflow
                    // Also reduce population by 2 (min 1) if a settler was produced
                    {
                        let mut world = self.world.borrow_mut();
                        let idx = match world.cities.get(city_id) {
                            Some(i) => i,
                            None => continue,
                        };
                        world.cities.producing[idx] = None;
                        world.cities.production_cost[idx] = 0;
                        world.cities.shield_stockpile[idx] = overflow;

                        if is_settler_type {
                            world.cities.population[idx] =
                                (world.cities.population[idx] - 2).max(1);
                        }
                    }

                    // Reassign worked tiles if settler cost reduced population
                    if is_settler_type {
                        self.reassign_city_tiles(city_id);
                    }

                    // Update visibility for new unit
                    self.update_visibility(player);
                } else {
                    // Just update shield stockpile
                    let mut world = self.world.borrow_mut();
                    let idx = match world.cities.get(city_id) {
                        Some(i) => i,
                        None => continue,
                    };
                    world.cities.shield_stockpile[idx] = new_shield_stockpile;
                }
            }
        }

        events
    }

    /// Returns per-tile yields for a city's worked tiles.
    /// Returns (coord, food, shields, commerce) for each worked tile,
    /// with city center minimum applied.
    /// Returns None if the city doesn't exist or isn't owned by the player.
    pub fn query_city_tile_yields(
        &self,
        player: PlayerId,
        city_id: CityId,
    ) -> Option<Vec<(TileCoord, i32, i32, i32)>> {
        let (city_pos, worked_tiles) = {
            let world = self.world.borrow();
            let idx = world.cities.get(city_id)?;
            if world.cities.owner[idx] != player {
                return None;
            }
            (
                world.cities.position[idx],
                world.cities.worked_tiles[idx].clone(),
            )
        };

        let mut result = Vec::with_capacity(worked_tiles.len());
        for tile_pos in &worked_tiles {
            let (food, shields, commerce) = self.calculate_tile_yield(tile_pos.x, tile_pos.y);
            if *tile_pos == city_pos {
                // City center minimum: {2, 1, 0}
                result.push((*tile_pos, food.max(2), shields.max(1), commerce.max(0)));
            } else {
                result.push((*tile_pos, food, shields, commerce));
            }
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
