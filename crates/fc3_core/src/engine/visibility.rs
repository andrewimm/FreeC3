use crate::tile::{Terrain, Visibility};
use crate::types::PlayerId;

use super::Engine;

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

impl Engine {
    /// Updates fog of war visibility for a player based on their units and cities.
    pub fn update_visibility(&self, player: PlayerId) {
        let mut world = self.world.borrow_mut();
        let world = &mut *world;
        let tiles = &mut world.tiles;

        for vis in tiles.player_visibility_mut(player) {
            if *vis == Visibility::Visible {
                *vis = Visibility::Revealed;
            }
        }

        // Tiles that something looks out from, with its sight range
        let mut sources = Vec::new();

        // Units: default sight range 1, hills give +1
        for (_, idx) in world.units.iter_alive() {
            if world.units.owner[idx] == player {
                let pos = world.units.position[idx];
                let on_hill = tiles.terrain[tiles.idx(pos.x, pos.y)] == Terrain::Hill;
                sources.push((pos, if on_hill { 2 } else { 1 }));
            }
        }

        // Cities: sight range 2 from border tiles
        for (_, idx) in world.cities.iter_alive() {
            if world.cities.owner[idx] == player {
                let pos = world.cities.position[idx];
                for (dx, dy) in CITY_BORDER {
                    sources.extend(tiles.offset(pos.x, pos.y, dx, dy).map(|tile| (tile, 2)));
                }
            }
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
}
