use crate::tile::{Terrain, Visibility};
use crate::types::{PlayerId, TileCoord, UnitTypeId};

use super::{terrain_to_str, Engine};

/// How far a unit sees when no rule says otherwise.
const DEFAULT_SIGHT: i32 = 1;

/// How far past their land a player sees when no rule says otherwise: the land
/// itself and no further.
const DEFAULT_TERRITORY_SIGHT: i32 = 0;

impl Engine {
    /// Works out what a player sees: what their units see from where they stand,
    /// and their land with what the rules let them see past its border.
    pub fn update_visibility(&self, player: PlayerId) {
        // What looks out, from where
        let units = {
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
            units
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
        let territory_sight = self.territory_sight(player);

        let mut world = self.world.borrow_mut();
        let tiles = &mut world.tiles;
        for vis in tiles.player_visibility_mut(player) {
            if *vis == Visibility::Visible {
                *vis = Visibility::Revealed;
            }
        }

        for (pos, range) in units {
            tiles.set_visibility_around(player, (pos.x, pos.y), range, Visibility::Visible);
        }
        // The player's land looks out from each of its tiles
        if let Some(range) = territory_sight {
            let width = tiles.width as usize;
            for idx in 0..tiles.owner.len() {
                if tiles.owner[idx] == Some(player) {
                    let at = ((idx % width) as u32, (idx / width) as u32);
                    tiles.set_visibility_around(player, at, range, Visibility::Visible);
                }
            }
        }
    }

    /// How many tiles a unit of this type sees from this terrain, from the
    /// `on_calculate_unit_sight` hook.
    fn unit_sight(&self, unit_type: UnitTypeId, terrain: Terrain) -> i32 {
        let (name, class) = {
            let world = self.world.borrow();
            let unit_type = world.unit_types.get(unit_type);
            unit_type.map_or_else(Default::default, |t| (t.name.clone(), t.class.clone()))
        };
        let ask = || -> mlua::Result<i32> {
            let ctx = self.scripts.lua.create_table()?;
            ctx.set("unit_type", name)?;
            ctx.set("unit_class", class)?;
            ctx.set("terrain", terrain_to_str(terrain))?;
            ctx.set("range", DEFAULT_SIGHT)?;
            self.scripts
                .fire_hook("on_calculate_unit_sight", ctx)?
                .get("range")
        };
        ask().unwrap_or(DEFAULT_SIGHT).max(0)
    }

    /// How many tiles past the border of their land a player sees, from the
    /// `on_calculate_territory_sight` hook: 0 for the land alone, and `None` if the
    /// rules leave a negative range, for land that shows its owner nothing.
    fn territory_sight(&self, player: PlayerId) -> Option<i32> {
        let ask = || -> mlua::Result<i32> {
            let ctx = self.scripts.lua.create_table()?;
            ctx.set("player_id", player.0)?;
            ctx.set("range", DEFAULT_TERRITORY_SIGHT)?;
            self.scripts
                .fire_hook("on_calculate_territory_sight", ctx)?
                .get("range")
        };
        let range = ask().unwrap_or(DEFAULT_TERRITORY_SIGHT);
        (range >= 0).then_some(range)
    }
}
