//! Terrain features: hills, mountains, rivers, forests, jungle and ice.
//!
//! Unlike the base terrain these sit on the game grid, one sprite per tile. The
//! sprites are taller than a tile's 64 pixels: each stands on the bottom corner of its
//! tile's diamond and rises over the tiles behind it. They are therefore drawn back
//! to front, so that a tile nearer the viewer covers the feet of the ones behind.
//!
//! Rivers are junction sprites like the base terrain, centered on the corner where
//! four tiles meet. They are drawn here all the same, because a hill covers its whole
//! tile and would bury a river drawn before it: a river lies over the hills of the
//! four tiles around its corner, and under the trees of the one in front.

use fc3_core::protocol::PlayerView;
use fc3_core::tile::{Terrain, Vegetation};
use fc3_core::types::TileCoord;

use crate::instances::SpriteInstance;
use crate::junctions::{Junction, KnownTiles, MapShape};
use crate::terrain_atlas::{ForestKind, IcePart, Relief, Sprite, TerrainAtlas};

/// Sprite pixels per iso unit: a tile is 2×1 iso units and 128×64 pixels.
const PIXELS_PER_ISO_UNIT: f32 = 64.0;

/// Offsets to the four tiles sharing an edge with a tile, in the order the sprite
/// sheets number them: NW, NE, SW, SE.
pub const EDGE_NEIGHBORS: [(i32, i32); 4] = [(-1, 0), (0, -1), (0, 1), (1, 0)];

/// What is drawn on a tile over its base terrain.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Feature {
    /// A hill or mountain. `mask` has a bit per raised edge neighbor, in
    /// `EDGE_NEIGHBORS` order.
    Relief {
        relief: Relief,
        cover: Vegetation,
        mask: u32,
    },
    /// Forest or jungle on flat land.
    Forest {
        base: Terrain,
        kind: ForestKind,
        variant: u32,
    },
    /// Ice covering the tile.
    Ice { variant: u32 },
}

pub fn relief_of(terrain: Terrain) -> Option<Relief> {
    match terrain {
        Terrain::Hill => Some(Relief::Hill),
        Terrain::Mountain => Some(Relief::Mountain),
        _ => None,
    }
}

/// Whether a tile is in the cold: one of the eight tiles around it is tundra or ice.
/// Mountains there are snow-capped.
fn in_the_cold(shape: MapShape, known: &KnownTiles, coord: TileCoord) -> bool {
    (-1..=1)
        .flat_map(|dy| (-1..=1).map(move |dx| (dx, dy)))
        .filter_map(|(dx, dy)| shape.neighbor(coord.x, coord.y, dx, dy))
        .any(|key| matches!(known.get(key), Some((Terrain::Tundra | Terrain::Ice, _))))
}

/// A fixed, evenly spread number for a tile, for choosing among interchangeable
/// sprites so that neighbors differ but a tile never changes.
fn tile_hash(x: u32, y: u32) -> u32 {
    let mut h = x.wrapping_mul(0x9E37_79B1) ^ y.wrapping_mul(0x85EB_CA77);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^ (h >> 12)
}

/// Whether two adjacent raised tiles are drawn joined into one ridge. Most are;
/// leaving a share of them apart breaks up a large range, which would otherwise
/// repeat the fully joined sprite on every tile. Both tiles get the same answer.
fn ridge_joins(a: (u32, u32), b: (u32, u32)) -> bool {
    let (first, second) = if a <= b { (a, b) } else { (b, a) };
    let edge = tile_hash(tile_hash(first.0, first.1), tile_hash(second.0, second.1));
    !edge.is_multiple_of(4)
}

/// Terrain of the four edge neighbors of a tile, in `EDGE_NEIGHBORS` order, with
/// their coordinates. None where the map ends or the player knows nothing.
fn edge_neighbors(
    shape: MapShape,
    known: &KnownTiles,
    coord: TileCoord,
) -> [Option<((u32, u32), Terrain)>; 4] {
    EDGE_NEIGHBORS.map(|(dx, dy)| {
        let key = shape.neighbor(coord.x, coord.y, dx, dy)?;
        let (terrain, _) = known.get(key)?;
        Some((key, terrain))
    })
}

/// The sprite-sheet mask for a raised tile: one bit per edge neighbor that is also
/// raised and that `joins` says it runs into.
fn relief_mask(
    coord: TileCoord,
    neighbors: &[Option<((u32, u32), Terrain)>; 4],
    joins: impl Fn((u32, u32), (u32, u32)) -> bool,
) -> u32 {
    let mut mask = 0;
    for (bit, neighbor) in neighbors.iter().enumerate() {
        let raised = neighbor.filter(|(_, terrain)| relief_of(*terrain).is_some());
        if raised.is_some_and(|(key, _)| joins((coord.x, coord.y), key)) {
            mask |= 1 << bit;
        }
    }
    mask
}

/// Which edges of a tile are ridges: where its hill or mountain is drawn running
/// into the neighbor's. In `EDGE_NEIGHBORS` order; all false for flat tiles.
pub fn raised_edges(
    shape: MapShape,
    known: &KnownTiles,
    coord: TileCoord,
    terrain: Terrain,
) -> [bool; 4] {
    if relief_of(terrain).is_none() {
        return [false; 4];
    }
    let mask = relief_mask(coord, &edge_neighbors(shape, known, coord), ridge_joins);
    [0, 1, 2, 3].map(|bit| mask & (1 << bit) != 0)
}

/// Decide the feature for a tile from its own state and its edge neighbors. Tiles
/// the player knows nothing about count as flat land.
pub fn tile_feature(
    shape: MapShape,
    known: &KnownTiles,
    coord: TileCoord,
    terrain: Terrain,
    vegetation: Vegetation,
) -> Option<Feature> {
    if terrain == Terrain::Ice {
        return Some(Feature::Ice {
            variant: tile_hash(coord.x, coord.y),
        });
    }

    if let Some(relief) = relief_of(terrain) {
        let relief = if relief == Relief::Mountain && in_the_cold(shape, known, coord) {
            Relief::SnowMountain
        } else {
            relief
        };
        return Some(Feature::Relief {
            relief,
            cover: vegetation,
            mask: relief_mask(coord, &edge_neighbors(shape, known, coord), ridge_joins),
        });
    }

    // The large sprites spill past the tile's edges, which looks wrong over water
    let by_water = || {
        edge_neighbors(shape, known, coord)
            .iter()
            .any(|t| matches!(t, Some((_, Terrain::Coast | Terrain::Sea | Terrain::Ocean))))
    };
    let kind = match vegetation {
        Vegetation::None => return None,
        Vegetation::Forest if terrain == Terrain::Tundra => ForestKind::Pine,
        Vegetation::Forest if by_water() => ForestKind::SmallForest,
        Vegetation::Forest => ForestKind::LargeForest,
        Vegetation::Jungle if by_water() => ForestKind::SmallJungle,
        Vegetation::Jungle => ForestKind::LargeJungle,
    };
    Some(Feature::Forest {
        base: terrain,
        kind,
        variant: tile_hash(coord.x, coord.y),
    })
}

/// The ragged edge of the ice, drawn on a tile that is not ice itself but has ice on
/// both tiles behind it (NW and NE) or both tiles in front of it (SW and SE).
/// Without it a row of ice tiles would end in a sawtooth of bare diamonds.
pub fn ice_edge(
    shape: MapShape,
    known: &KnownTiles,
    coord: TileCoord,
    terrain: Terrain,
) -> Option<IcePart> {
    if terrain == Terrain::Ice {
        return None;
    }
    let [nw, ne, sw, se] = edge_neighbors(shape, known, coord)
        .map(|neighbor| matches!(neighbor, Some((_, Terrain::Ice))));
    if nw && ne {
        Some(IcePart::BehindEdge)
    } else if sw && se {
        Some(IcePart::FrontEdge)
    } else {
        None
    }
}

/// Place a sprite on a tile: centered, with its bottom edge on the bottom corner of
/// the tile's diamond.
///
/// With `clip_to_tile` the part that rises above the diamond is cut off. Fog of war
/// lies on the ground, and the fog that hides an undiscovered tile reaches no higher
/// than the tile itself.
pub fn sprite_on_tile(
    coord: TileCoord,
    sprite: Sprite,
    tint: [f32; 4],
    clip_to_tile: bool,
) -> SpriteInstance {
    let width = sprite.width as f32 / PIXELS_PER_ISO_UNIT;
    let full_height = sprite.height as f32 / PIXELS_PER_ISO_UNIT;
    let height = if clip_to_tile {
        full_height.min(1.0)
    } else {
        full_height
    };
    // Keep the bottom `height` of the sprite
    let [u, v, u_size, v_size] = sprite.atlas_rect;
    let cut = v_size * (full_height - height) / full_height;
    SpriteInstance {
        position: [coord.x as f32, coord.y as f32],
        quad: [-width / 2.0, 0.5 - height, width, height],
        atlas_rect: [u, v + cut, u_size, v_size - cut],
        tint,
    }
}

/// The sprite for the rivers that meet at a junction, placed on the tile in front of
/// it: the junction is the top corner of that tile's diamond.
fn river_at_junction(
    shape: MapShape,
    junction: &Junction,
    terrain_atlas: &TerrainAtlas,
) -> Option<SpriteInstance> {
    // A river that ends at the water's edge fans out into a delta
    let mouth = junction
        .terrains
        .iter()
        .any(|t| matches!(t, Terrain::Coast | Terrain::Sea | Terrain::Ocean));
    let sprite = terrain_atlas.river_sprite(junction.rivers, mouth)?;
    let front = |v: i32, size: u32, wrap: bool| match wrap {
        true => (v + 1).rem_euclid(size as i32),
        false => v + 1,
    };
    let (width, height) = (
        sprite.width as f32 / PIXELS_PER_ISO_UNIT,
        sprite.height as f32 / PIXELS_PER_ISO_UNIT,
    );
    Some(SpriteInstance {
        position: [
            front(junction.origin.0, shape.width, shape.wrap_x) as f32,
            front(junction.origin.1, shape.height, shape.wrap_y) as f32,
        ],
        quad: [-width / 2.0, -0.5 - height / 2.0, width, height],
        atlas_rect: sprite.atlas_rect,
        tint: [1.0; 4],
    })
}

/// Build the feature sprites for every tile of a view. The unseen fringe is
/// included: its features show faintly where the fog fades out.
///
/// The order matters where sprites share a screen row, which the back-to-front sort
/// keeps: what lies on the ground first, then the rivers, then what grows there.
pub fn build_feature_instances(
    view: &PlayerView,
    shape: MapShape,
    known: &KnownTiles,
    junctions: &[Junction],
    terrain_atlas: &TerrainAtlas,
) -> Vec<SpriteInstance> {
    let discovered = view
        .visible_tiles
        .iter()
        .map(|t| (t.coord, t.terrain, t.vegetation, false));
    let fringe = view
        .fringe_tiles
        .iter()
        .map(|t| (t.coord, t.terrain, t.vegetation, true));

    let mut instances = Vec::new();
    let mut forests = Vec::new();
    for (coord, terrain, vegetation, undiscovered) in discovered.chain(fringe) {
        let place = |sprite| sprite_on_tile(coord, sprite, [1.0; 4], undiscovered);
        // Ice creeping in from a neighbor lies on the ground, under the tile's own
        // feature
        let edge = ice_edge(shape, known, coord, terrain)
            .and_then(|part| terrain_atlas.ice_sprite(part, tile_hash(coord.x, coord.y)));
        instances.extend(edge.map(place));
        match tile_feature(shape, known, coord, terrain, vegetation) {
            Some(Feature::Relief {
                relief,
                cover,
                mask,
            }) => instances.extend(terrain_atlas.relief_sprite(relief, cover, mask).map(place)),
            Some(Feature::Ice { variant }) => {
                instances.extend(terrain_atlas.ice_sprite(IcePart::Solid, variant).map(place))
            }
            Some(Feature::Forest {
                base,
                kind,
                variant,
            }) => forests.extend(terrain_atlas.forest_sprite(base, kind, variant).map(place)),
            None => {}
        }
    }
    instances.extend(
        junctions
            .iter()
            .filter_map(|junction| river_at_junction(shape, junction, terrain_atlas)),
    );
    instances.extend(forests);
    instances
}

/// How far down the screen a position on the map is drawn. What is further down is nearer
/// the viewer, so drawing in order of this row is drawing back to front.
///
/// Tiles on one diagonal (equal x + y) share a row. On a y-wrapped map the diagonals wrap
/// around the band the same way the shader unrolls them (`map_band` in camera.wgsl), also
/// for units on their way between two tiles.
pub fn screen_row([x, y]: [f32; 2], map_height: u32, wrap_y: bool) -> f32 {
    let diagonal = x + y;
    if wrap_y {
        let height = map_height as f32;
        diagonal - height * ((diagonal + 0.5) / height).floor()
    } else {
        diagonal
    }
}

/// Copy sprites to each x-wrap offset and order them back to front.
pub fn wrap_back_to_front(
    instances: &[SpriteInstance],
    offsets: &[f32],
    map_height: u32,
    wrap_y: bool,
) -> Vec<SpriteInstance> {
    let mut out = Vec::with_capacity(instances.len() * offsets.len());
    for offset in offsets {
        for inst in instances {
            let mut copy = *inst;
            copy.position[0] += offset;
            out.push(copy);
        }
    }
    let row = |inst: &SpriteInstance| screen_row(inst.position, map_height, wrap_y);
    out.sort_by(|a, b| row(a).total_cmp(&row(b)));
    out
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

    fn map(tiles: &[((u32, u32), Terrain)]) -> KnownTiles {
        let mut known = KnownTiles::new(TORUS);
        for &(key, terrain) in tiles {
            known.insert(key, (terrain, 2));
        }
        known
    }

    fn at(x: u32, y: u32) -> TileCoord {
        TileCoord { x, y }
    }

    #[test]
    fn test_ice_tile_is_covered_in_ice() {
        let known = map(&[((5, 5), Terrain::Ice)]);
        assert!(matches!(
            tile_feature(TORUS, &known, at(5, 5), Terrain::Ice, Vegetation::None),
            Some(Feature::Ice { .. })
        ));
        assert_eq!(ice_edge(TORUS, &known, at(5, 5), Terrain::Ice), None);
    }

    #[test]
    fn test_ice_edge_needs_ice_on_both_tiles_behind_or_both_in_front() {
        // (4, 5) is NW of (5, 5), (5, 4) is NE, (5, 6) is SW, (6, 5) is SE
        let behind = map(&[((4, 5), Terrain::Ice), ((5, 4), Terrain::Ice)]);
        let in_front = map(&[((5, 6), Terrain::Ice), ((6, 5), Terrain::Ice)]);
        let one_side = map(&[((4, 5), Terrain::Ice), ((5, 6), Terrain::Ice)]);
        let edge = |known: &KnownTiles| ice_edge(TORUS, known, at(5, 5), Terrain::Ocean);
        assert_eq!(edge(&behind), Some(IcePart::BehindEdge));
        assert_eq!(edge(&in_front), Some(IcePart::FrontEdge));
        assert_eq!(edge(&one_side), None);
    }

    #[test]
    fn test_raised_edges_match_the_relief_sprite() {
        let mut known = map(&[((5, 5), Terrain::Hill)]);
        for (dx, dy) in EDGE_NEIGHBORS {
            known.insert(((5 + dx) as u32, (5 + dy) as u32), (Terrain::Mountain, 2));
        }
        let edges = raised_edges(TORUS, &known, at(5, 5), Terrain::Hill);
        let Some(Feature::Relief { mask, .. }) =
            tile_feature(TORUS, &known, at(5, 5), Terrain::Hill, Vegetation::None)
        else {
            panic!("expected relief");
        };
        for (bit, raised) in edges.iter().enumerate() {
            assert_eq!(*raised, mask & (1 << bit) != 0);
        }
        // A flat tile among mountains has no ridges of its own
        assert_eq!(
            raised_edges(TORUS, &known, at(5, 5), Terrain::Grassland),
            [false; 4]
        );
    }

    /// The mask with every pair of raised neighbors joined.
    fn joined_mask(shape: MapShape, known: &KnownTiles, x: u32, y: u32) -> u32 {
        let neighbors = edge_neighbors(shape, known, at(x, y));
        relief_mask(at(x, y), &neighbors, |_, _| true)
    }

    #[test]
    fn test_lone_hill_has_no_connections() {
        let known = map(&[((5, 5), Terrain::Hill), ((4, 5), Terrain::Grassland)]);
        assert_eq!(
            tile_feature(TORUS, &known, at(5, 5), Terrain::Hill, Vegetation::None),
            Some(Feature::Relief {
                relief: Relief::Hill,
                cover: Vegetation::None,
                mask: 0
            })
        );
    }

    #[test]
    fn test_relief_mask_has_one_bit_per_raised_edge_neighbor() {
        // x - 1 is up-left on screen (NW), y - 1 up-right (NE), y + 1 down-left (SW),
        // x + 1 down-right (SE)
        for (neighbor, bit) in [((4, 5), 1), ((5, 4), 2), ((5, 6), 4), ((6, 5), 8)] {
            let known = map(&[((5, 5), Terrain::Hill), (neighbor, Terrain::Mountain)]);
            assert_eq!(joined_mask(TORUS, &known, 5, 5), bit, "{neighbor:?}");
        }
    }

    #[test]
    fn test_hills_and_mountains_connect_to_each_other_but_not_diagonally() {
        let known = map(&[
            ((5, 5), Terrain::Mountain),
            ((4, 5), Terrain::Hill),
            ((6, 5), Terrain::Mountain),
            ((4, 4), Terrain::Hill), // shares only a corner
            ((6, 6), Terrain::Hill), // shares only a corner
        ]);
        assert_eq!(joined_mask(TORUS, &known, 5, 5), 1 | 8);
    }

    #[test]
    fn test_relief_connects_across_a_wrapping_edge_only() {
        let known = map(&[((0, 3), Terrain::Hill), ((19, 3), Terrain::Hill)]);
        assert_eq!(joined_mask(TORUS, &known, 0, 3), 1);
        assert_eq!(joined_mask(FLAT, &known, 0, 3), 0);
    }

    #[test]
    fn test_ridge_join_is_the_same_from_both_sides_and_usually_holds() {
        let mut joined = 0;
        for y in 0..20 {
            for x in 0..20 {
                let (a, b) = ((x, y), (x + 1, y));
                assert_eq!(ridge_joins(a, b), ridge_joins(b, a));
                joined += ridge_joins(a, b) as u32;
            }
        }
        // About three in four
        assert!((250..=350).contains(&joined), "{joined} of 400 joined");
    }

    #[test]
    fn test_unjoined_neighbors_are_left_out_of_the_mask() {
        let known = map(&[
            ((5, 5), Terrain::Hill),
            ((4, 5), Terrain::Hill),
            ((6, 5), Terrain::Hill),
        ]);
        let neighbors = edge_neighbors(TORUS, &known, at(5, 5));
        let mask = relief_mask(at(5, 5), &neighbors, |_, other| other == (6, 5));
        assert_eq!(mask, 8);
    }

    #[test]
    fn test_mountain_beside_tundra_or_ice_is_snow_capped() {
        let relief = |terrain: Terrain, around: &[((u32, u32), Terrain)]| {
            let mut known = map(around);
            known.insert((5, 5), (terrain, 2));
            match tile_feature(TORUS, &known, at(5, 5), terrain, Vegetation::None) {
                Some(Feature::Relief { relief, .. }) => relief,
                other => panic!("expected relief, got {other:?}"),
            }
        };
        // Diagonal neighbors count as well as edge neighbors
        assert_eq!(
            relief(Terrain::Mountain, &[((4, 4), Terrain::Tundra)]),
            Relief::SnowMountain
        );
        assert_eq!(
            relief(Terrain::Mountain, &[((6, 5), Terrain::Ice)]),
            Relief::SnowMountain
        );
        // Tundra two tiles away is too far, and so is warm ground next door
        assert_eq!(
            relief(
                Terrain::Mountain,
                &[((7, 5), Terrain::Tundra), ((4, 5), Terrain::Grassland)]
            ),
            Relief::Mountain
        );
        // Hills have no snow-capped art
        assert_eq!(
            relief(Terrain::Hill, &[((4, 5), Terrain::Tundra)]),
            Relief::Hill
        );
    }

    #[test]
    fn test_wooded_hill_is_one_relief_sprite_not_a_forest() {
        let known = map(&[((5, 5), Terrain::Hill)]);
        assert_eq!(
            tile_feature(TORUS, &known, at(5, 5), Terrain::Hill, Vegetation::Forest),
            Some(Feature::Relief {
                relief: Relief::Hill,
                cover: Vegetation::Forest,
                mask: 0
            })
        );
    }

    #[test]
    fn test_flat_land_without_vegetation_has_no_feature() {
        let known = map(&[((5, 5), Terrain::Plains)]);
        assert_eq!(
            tile_feature(TORUS, &known, at(5, 5), Terrain::Plains, Vegetation::None),
            None
        );
    }

    fn forest_kind(known: &KnownTiles, terrain: Terrain, vegetation: Vegetation) -> ForestKind {
        match tile_feature(TORUS, known, at(5, 5), terrain, vegetation) {
            Some(Feature::Forest { base, kind, .. }) => {
                assert_eq!(base, terrain);
                kind
            }
            other => panic!("expected forest, got {other:?}"),
        }
    }

    #[test]
    fn test_forest_is_large_inland_and_small_by_water() {
        let inland = map(&[((5, 5), Terrain::Plains), ((4, 5), Terrain::Grassland)]);
        let coastal = map(&[((5, 5), Terrain::Plains), ((5, 6), Terrain::Coast)]);
        assert_eq!(
            forest_kind(&inland, Terrain::Plains, Vegetation::Forest),
            ForestKind::LargeForest
        );
        assert_eq!(
            forest_kind(&coastal, Terrain::Plains, Vegetation::Forest),
            ForestKind::SmallForest
        );
        assert_eq!(
            forest_kind(&inland, Terrain::Grassland, Vegetation::Jungle),
            ForestKind::LargeJungle
        );
        assert_eq!(
            forest_kind(&coastal, Terrain::Grassland, Vegetation::Jungle),
            ForestKind::SmallJungle
        );
    }

    #[test]
    fn test_tundra_forest_is_pine() {
        let known = map(&[((5, 5), Terrain::Tundra)]);
        assert_eq!(
            forest_kind(&known, Terrain::Tundra, Vegetation::Forest),
            ForestKind::Pine
        );
    }

    #[test]
    fn test_forest_variant_is_stable_and_varies_between_tiles() {
        let variant = |x: u32, y: u32| tile_hash(x, y) % 8;
        assert_eq!(variant(7, 9), variant(7, 9));
        let mut seen = [false; 8];
        for y in 0..8 {
            for x in 0..8 {
                seen[variant(x, y) as usize] = true;
            }
        }
        assert_eq!(seen, [true; 8]);
    }

    #[test]
    fn test_sprite_stands_on_the_bottom_corner_of_its_tile() {
        let sprite = Sprite {
            atlas_rect: [0.1, 0.2, 0.3, 0.4],
            width: 128,
            height: 88,
        };
        let inst = sprite_on_tile(at(3, 4), sprite, [1.0; 4], false);
        assert_eq!(inst.position, [3.0, 4.0]);
        // 128×88 px = 2×1.375 iso units; the diamond's bottom corner is 0.5 below center
        assert_eq!(inst.quad, [-1.0, -0.875, 2.0, 1.375]);
        assert_eq!(inst.quad[1] + inst.quad[3], 0.5);
        assert_eq!(inst.atlas_rect, sprite.atlas_rect);
    }

    #[test]
    fn test_clipped_sprite_keeps_only_the_part_within_its_tile() {
        let sprite = Sprite {
            atlas_rect: [0.25, 0.0, 0.5, 0.6875],
            width: 128,
            height: 88,
        };
        let inst = sprite_on_tile(at(3, 4), sprite, [1.0; 4], true);
        // The bottom 64 of 88 rows, exactly over the diamond's bounding box
        assert_eq!(inst.quad, [-1.0, -0.5, 2.0, 1.0]);
        assert_eq!(inst.atlas_rect, [0.25, 0.1875, 0.5, 0.5]);
    }

    fn sprite_at(x: f32, y: f32) -> SpriteInstance {
        SpriteInstance {
            position: [x, y],
            quad: [0.0; 4],
            atlas_rect: [0.0; 4],
            tint: [1.0; 4],
        }
    }

    #[test]
    fn test_sprites_are_ordered_back_to_front() {
        let instances = [
            sprite_at(5.0, 5.0),
            sprite_at(2.0, 3.0),
            sprite_at(4.0, 4.0),
        ];
        let out = wrap_back_to_front(&instances, &[0.0], 20, false);
        let rows: Vec<f32> = out.iter().map(|i| i.position[0] + i.position[1]).collect();
        assert_eq!(rows, [5.0, 8.0, 10.0]);
    }

    #[test]
    fn test_back_to_front_order_follows_the_unrolled_band_on_a_wrapped_map() {
        // Map height 20: diagonal 21 is drawn on screen row 1, behind diagonal 19
        let instances = [sprite_at(10.0, 9.0), sprite_at(11.0, 10.0)];
        let out = wrap_back_to_front(&instances, &[0.0], 20, true);
        assert_eq!(out[0].position, [11.0, 10.0]);
        assert_eq!(out[1].position, [10.0, 9.0]);

        // An x-wrap copy lands on a different screen row when width is not a
        // multiple of height
        let out = wrap_back_to_front(&[sprite_at(10.0, 9.0)], &[0.0, 12.0], 20, true);
        assert_eq!(out[0].position, [22.0, 9.0]); // diagonal 31 -> row 11
        assert_eq!(out[1].position, [10.0, 9.0]); // row 19
    }
}
