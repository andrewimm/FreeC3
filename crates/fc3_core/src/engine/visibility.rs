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

        // The rules are asked while the world is not borrowed, and asked every time:
        // what they answer may change with anything that happens in the game. Units
        // of one type on one kind of terrain are asked about once in an update.
        let mut asked: Vec<(UnitTypeId, Terrain, i32)> = Vec::new();
        let units: Vec<(TileCoord, i32)> = units
            .into_iter()
            .map(|(pos, unit_type, terrain)| {
                let known = asked
                    .iter()
                    .find(|ask| (ask.0, ask.1) == (unit_type, terrain));
                let range = known.map(|ask| ask.2).unwrap_or_else(|| {
                    let range = self.unit_sight(unit_type, terrain);
                    asked.push((unit_type, terrain, range));
                    range
                });
                (pos, range)
            })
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
        ask().unwrap_or(DEFAULT_SIGHT).max(0)
    }

    /// How many tiles past its border a city sees, from the
    /// `on_calculate_city_sight` hook.
    fn city_sight(&self, city_id: CityId) -> i32 {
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
        ask().unwrap_or(DEFAULT_SIGHT).max(0)
    }
}
