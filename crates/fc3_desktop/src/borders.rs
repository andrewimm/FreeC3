//! Territory borders: a dashed line in the owner's color along every edge where a
//! player's territory ends.
//!
//! The border art has one sprite per tile edge, in a flat and a raised version. Each
//! is drawn on the tile inside the border, so where two players' territories meet
//! both draw their side of the line.

use std::collections::HashMap;

use fc3_core::protocol::PlayerView;
use fc3_core::types::{PlayerId, TileCoord};

use crate::colors::player_color;
use crate::features::{raised_edges, sprite_on_tile, EDGE_NEIGHBORS};
use crate::instances::SpriteInstance;
use crate::junctions::{KnownTiles, MapShape};
use crate::terrain_atlas::TerrainAtlas;

/// Owner of every tile the player knows to be owned.
pub type Owners = HashMap<(u32, u32), PlayerId>;

pub fn owners(view: &PlayerView) -> Owners {
    view.visible_tiles
        .iter()
        .filter_map(|t| Some(((t.coord.x, t.coord.y), t.owner?)))
        .collect()
}

/// Which edges of a tile owned by `owner` are borders, in `EDGE_NEIGHBORS` order
/// (NW, NE, SW, SE): those whose neighbor has another owner, no known owner, or is
/// off the map.
pub fn border_edges(
    shape: MapShape,
    owners: &Owners,
    coord: TileCoord,
    owner: PlayerId,
) -> [bool; 4] {
    EDGE_NEIGHBORS.map(|(dx, dy)| {
        let neighbor_owner = shape
            .neighbor(coord.x, coord.y, dx, dy)
            .and_then(|key| owners.get(&key));
        neighbor_owner != Some(&owner)
    })
}

/// Build the border sprites for a view, tinted with each owner's color.
pub fn build_border_instances(
    view: &PlayerView,
    shape: MapShape,
    known: &KnownTiles,
    terrain_atlas: &TerrainAtlas,
) -> Vec<SpriteInstance> {
    let owners = owners(view);
    let mut instances = Vec::new();
    for tile in &view.visible_tiles {
        let Some(owner) = tile.owner else {
            continue;
        };
        let [r, g, b] = player_color(owner).to_linear();
        let borders = border_edges(shape, &owners, tile.coord, owner);
        // Where the tile's hill or mountain runs into the neighbor's, the border
        // climbs over the ridge between them
        let raised = raised_edges(shape, known, tile.coord, tile.terrain);
        for edge in 0..4 {
            if !borders[edge] {
                continue;
            }
            if let Some(sprite) = terrain_atlas.border_sprite(edge, raised[edge]) {
                instances.push(sprite_on_tile(tile.coord, sprite, [r, g, b, 1.0], false));
            }
        }
    }
    instances
}

#[cfg(test)]
mod tests {
    use super::*;

    const TORUS: MapShape = MapShape {
        width: 20,
        height: 20,
        wrap_x: true,
        wrap_y: true,
    };
    const FLAT: MapShape = MapShape {
        width: 20,
        height: 20,
        wrap_x: false,
        wrap_y: false,
    };
    const RED: PlayerId = PlayerId(0);
    const BLUE: PlayerId = PlayerId(1);

    fn at(x: u32, y: u32) -> TileCoord {
        TileCoord { x, y }
    }

    fn owned(tiles: &[((u32, u32), PlayerId)]) -> Owners {
        tiles.iter().copied().collect()
    }

    #[test]
    fn test_lone_owned_tile_has_a_border_on_every_edge() {
        let owners = owned(&[((5, 5), RED)]);
        assert_eq!(border_edges(TORUS, &owners, at(5, 5), RED), [true; 4]);
    }

    #[test]
    fn test_no_border_between_tiles_of_one_owner() {
        // x - 1 is NW, y - 1 is NE, y + 1 is SW, x + 1 is SE
        let owners = owned(&[((5, 5), RED), ((4, 5), RED), ((5, 6), RED)]);
        assert_eq!(
            border_edges(TORUS, &owners, at(5, 5), RED),
            [false, true, false, true]
        );
    }

    #[test]
    fn test_both_sides_draw_the_border_between_two_owners() {
        let owners = owned(&[((5, 5), RED), ((6, 5), BLUE)]);
        assert!(border_edges(TORUS, &owners, at(5, 5), RED)[3]); // SE edge
        assert!(border_edges(TORUS, &owners, at(6, 5), BLUE)[0]); // NW edge
    }

    #[test]
    fn test_territory_continues_across_a_wrapping_edge_only() {
        let owners = owned(&[((0, 3), RED), ((19, 3), RED)]);
        assert!(!border_edges(TORUS, &owners, at(0, 3), RED)[0]);
        assert!(border_edges(FLAT, &owners, at(0, 3), RED)[0]);
    }
}
