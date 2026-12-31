use crate::id::CityId;
use crate::scripting::api_city::city_id_to_lua;
use crate::tile::{Terrain, Visibility};
use crate::types::{PlayerId, TileCoord, UnitTypeId};

use super::{terrain_to_str, Engine};

/// The outermost tiles of a city's radius: those at Chebyshev distance 2, without
/// the four corners.
const CITY_BORDER: [(i32, i32); 12] = [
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

/// How far a unit or city sees when no rule says otherwise.
const DEFAULT_SIGHT: i32 = 1;

/// The sight ranges that the rules gave since the turn started. Visibility is
/// updated after every step of every unit, so the hooks are fired once a turn for
/// each kind of unit on each kind of terrain, and once for each city.
#[derive(Default)]
pub(super) struct SightCache {
    /// By unit type, then by the terrain the unit stands on
    units: Vec<[Option<i32>; TERRAINS]>,
    cities: Vec<(CityId, i32)>,
}

const TERRAINS: usize = Terrain::Ice as usize + 1;

impl SightCache {
    pub(super) fn invalidate(&mut self) {
        self.units.clear();
        self.cities.clear();
    }
}

impl Engine {
    /// Updates fog of war visibility for a player based on their units and cities.
    pub fn update_visibility(&self, player: PlayerId) {
        // What looks out, from where
        let (units, cities) = {
            let world = self.world.borrow();
            let tiles = &world.tiles;
            let units: Vec<(TileCoord, UnitTypeId, Terrain)> = world
                .units
                .iter_alive()
                .filter(|&(_, idx)| world.units.owner[idx] == player)
                .map(|(_, idx)| {
                    let pos = world.units.position[idx];
                    let terrain = tiles.terrain[tiles.idx(pos.x, pos.y)];
                    (pos, world.units.unit_type[idx], terrain)
                })
                .collect();
            let cities: Vec<(TileCoord, CityId)> = world
                .cities
                .iter_alive()
                .filter(|&(_, idx)| world.cities.owner[idx] == player)
                .map(|(city_id, idx)| (world.cities.position[idx], city_id))
                .collect();
            (units, cities)
        };

        // The rules are asked while the world is not borrowed
        let units: Vec<(TileCoord, i32)> = units
            .into_iter()
            .map(|(pos, unit_type, terrain)| (pos, self.unit_sight(unit_type, terrain)))
            .collect();
        let cities: Vec<(TileCoord, i32)> = cities
            .into_iter()
            .map(|(pos, city_id)| (pos, self.city_sight(city_id)))
            .collect();

        let mut world = self.world.borrow_mut();
        let tiles = &mut world.tiles;
        for vis in tiles.player_visibility_mut(player) {
            if *vis == Visibility::Visible {
                *vis = Visibility::Revealed;
            }
        }

        // Tiles that something looks out from: a city does from those on its border
        let mut sources = units;
        for (pos, range) in cities {
            let border = CITY_BORDER
                .iter()
                .filter_map(|&(dx, dy)| tiles.offset(pos.x, pos.y, dx, dy));
            sources.extend(border.map(|tile| (tile, range)));
        }

        for (pos, range) in sources {
            for dy in -range..=range {
                for dx in -range..=range {
                    if let Some(tile) = tiles.offset(pos.x, pos.y, dx, dy) {
                        tiles.set_visibility(player, tile.x, tile.y, Visibility::Visible);
                    }
                }
            }
        }
    }

    /// How many tiles a unit of this type sees from this terrain, from the
    /// `on_calculate_unit_sight` hook.
    fn unit_sight(&self, unit_type: UnitTypeId, terrain: Terrain) -> i32 {
        let type_idx = unit_type.0 as usize;
        let cached = { self.sight_cache.borrow().units.get(type_idx).copied() };
        if let Some(Some(range)) = cached.map(|ranges| ranges[terrain as usize]) {
            return range;
        }

        let (name, category) = {
            let world = self.world.borrow();
            let unit_type = world.unit_types.get(unit_type);
            unit_type.map_or_else(Default::default, |t| (t.name.clone(), t.category.clone()))
        };
        let ask = || -> mlua::Result<i32> {
            let ctx = self.scripts.lua.create_table()?;
            ctx.set("unit_type", name)?;
            ctx.set("unit_category", category)?;
            ctx.set("terrain", terrain_to_str(terrain))?;
            ctx.set("range", DEFAULT_SIGHT)?;
            self.scripts
                .fire_hook("on_calculate_unit_sight", ctx)?
                .get("range")
        };
        let range = ask().unwrap_or(DEFAULT_SIGHT).max(0);

        let mut cache = self.sight_cache.borrow_mut();
        if cache.units.len() <= type_idx {
            cache.units.resize(type_idx + 1, [None; TERRAINS]);
        }
        cache.units[type_idx][terrain as usize] = Some(range);
        range
    }

    /// How many tiles past its border a city sees, from the
    /// `on_calculate_city_sight` hook.
    fn city_sight(&self, city_id: CityId) -> i32 {
        let cached = {
            let cache = self.sight_cache.borrow();
            let entry = cache.cities.iter().find(|(id, _)| *id == city_id);
            entry.map(|&(_, range)| range)
        };
        if let Some(range) = cached {
            return range;
        }

        let population = {
            let world = self.world.borrow();
            world
                .cities
                .get(city_id)
                .map_or(0, |idx| world.cities.population[idx])
        };
        let ask = || -> mlua::Result<i32> {
            let ctx = self.scripts.lua.create_table()?;
            ctx.set("city_id", city_id_to_lua(city_id))?;
            ctx.set("population", population)?;
            ctx.set("range", DEFAULT_SIGHT)?;
            self.scripts
                .fire_hook("on_calculate_city_sight", ctx)?
                .get("range")
        };
        let range = ask().unwrap_or(DEFAULT_SIGHT).max(0);

        self.sight_cache.borrow_mut().cities.push((city_id, range));
        range
    }
}
