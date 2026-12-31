//! Junction sprites: the base terrain and fog of war layers of the map.
//!
//! Civ3's terrain sheets (`xtgc.pcx` etc.) and `FogOfWar.pcx` do not hold one sprite
//! per tile. Each 128×64 diamond is a *junction*: its four corners are the centers of
//! four neighboring tiles, and which sprite to use is decided by the state (terrain,
//! or visibility) of those four tiles. Junction sprites are therefore drawn half a
//! tile away from the game grid, with their corners on tile centers:
//!
//! ```text
//!            N = (i, j)
//!   W = (i, j+1)      E = (i+1, j)
//!            S = (i+1, j+1)
//! ```
//!
//! Everything else on the map (hills, vegetation, grid, borders, units, cities) sits
//! on the game grid itself.

use std::collections::HashMap;

use fc3_core::protocol::PlayerView;
use fc3_core::tile::{Edge, Terrain, Visibility};

use crate::colors::terrain_color;
use crate::instances::JunctionInstance;
use crate::terrain_atlas::TerrainAtlas;

/// Visibility level as encoded in FogOfWar.pcx: 0 = unseen, 1 = revealed, 2 = visible.
pub fn fog_level(vis: Visibility) -> u32 {
    match vis {
        Visibility::Unseen => 0,
        Visibility::Revealed => 1,
        Visibility::Visible => 2,
    }
}

/// Terrain and fog level of every tile the renderer knows about.
pub struct KnownTiles {
    width: u32,
    /// Row by row; None where the player knows nothing.
    tiles: Vec<Option<(Terrain, u32)>>,
    /// The edges of each tile known to have a river, a bit for each (`Edge::bit`).
    rivers: Vec<u8>,
}

impl KnownTiles {
    pub fn new(shape: MapShape) -> Self {
        KnownTiles {
            width: shape.width,
            tiles: vec![None; (shape.width * shape.height) as usize],
            rivers: vec![0; (shape.width * shape.height) as usize],
        }
    }

    pub fn set_rivers(&mut self, (x, y): (u32, u32), edges: u8) {
        self.rivers[(y * self.width + x) as usize] = edges;
    }

    pub fn rivers(&self, (x, y): (u32, u32)) -> u8 {
        self.rivers[(y * self.width + x) as usize]
    }

    pub fn insert(&mut self, (x, y): (u32, u32), tile: (Terrain, u32)) {
        self.tiles[(y * self.width + x) as usize] = Some(tile);
    }

    pub fn get(&self, (x, y): (u32, u32)) -> Option<(Terrain, u32)> {
        self.tiles[(y * self.width + x) as usize]
    }

    /// The coordinates of every known tile.
    fn coords(&self) -> impl Iterator<Item = (u32, u32)> + '_ {
        (0..)
            .zip(&self.tiles)
            .filter(|(_, tile)| tile.is_some())
            .map(|(index, _)| (index % self.width, index / self.width))
    }
}

/// Collect the discovered tiles of a view plus the unseen fringe around them (fog
/// level 0), whose terrain shows faintly where the fog fades out.
pub fn known_tiles(view: &PlayerView) -> KnownTiles {
    let mut known = KnownTiles::new(MapShape::of(view));
    // Discovered tiles go in last: they win over a fringe entry for the same tile
    for t in &view.fringe_tiles {
        known.insert((t.coord.x, t.coord.y), (t.terrain, 0));
    }
    for t in &view.visible_tiles {
        known.insert((t.coord.x, t.coord.y), (t.terrain, fog_level(t.visibility)));
        known.set_rivers((t.coord.x, t.coord.y), t.river_edges);
    }
    known
}

/// Map dimensions and wrapping, for neighbor lookups.
#[derive(Debug, Clone, Copy)]
pub struct MapShape {
    pub width: u32,
    pub height: u32,
    pub wrap_x: bool,
    pub wrap_y: bool,
}

impl MapShape {
    pub fn of(view: &PlayerView) -> Self {
        MapShape {
            width: view.map_width,
            height: view.map_height,
            wrap_x: view.wrap_x,
            wrap_y: view.wrap_y,
        }
    }

    /// Map a possibly out-of-range tile coordinate onto the map: wrapping axes wrap,
    /// non-wrapping axes clamp to the edge tile.
    pub fn resolve(&self, x: i32, y: i32) -> (u32, u32) {
        let resolve = |v: i32, size: u32, wrap: bool| -> u32 {
            if wrap {
                v.rem_euclid(size as i32) as u32
            } else {
                v.clamp(0, size as i32 - 1) as u32
            }
        };
        (
            resolve(x, self.width, self.wrap_x),
            resolve(y, self.height, self.wrap_y),
        )
    }

    /// The tile at an offset from (x, y), or None where that is past the edge of a
    /// non-wrapping axis.
    pub fn neighbor(&self, x: u32, y: u32, dx: i32, dy: i32) -> Option<(u32, u32)> {
        let step = |v: u32, d: i32, size: u32, wrap: bool| -> Option<u32> {
            let moved = v as i32 + d;
            if wrap {
                Some(moved.rem_euclid(size as i32) as u32)
            } else if moved < 0 || moved >= size as i32 {
                None
            } else {
                Some(moved as u32)
            }
        };
        Some((
            step(x, dx, self.width, self.wrap_x)?,
            step(y, dy, self.height, self.wrap_y)?,
        ))
    }
}

/// One junction between four tiles. Corner arrays are ordered [N, W, E, S], matching
/// the sprite sheets.
#[derive(Debug, Clone, PartialEq)]
pub struct Junction {
    /// Coordinate of the N-corner tile. On a non-wrapping axis this starts at -1, for
    /// the junctions that cover the outer half of the edge tiles.
    pub origin: (i32, i32),
    pub terrains: [Terrain; 4],
    pub fog_levels: [u32; 4],
    /// The tile edges leading away from the junction that have a river on them, as
    /// the river sheets count them: NW = 1, NE = 2, SW = 4, SE = 8. The river sprites
    /// are junction sprites too, but lie over the hills: see `features.rs`.
    pub rivers: u32,
}

/// The rivers that meet at the junction whose N corner is tile (i, j).
///
/// Each of the four edges there lies between two of the junction's tiles, and either
/// of them may be the one the player knows it from.
fn river_reaches(shape: MapShape, known: &KnownTiles, (i, j): (i32, i32)) -> u32 {
    let has = |(x, y): (i32, i32), edge: Edge| {
        // Past the edge of the map there is no tile to have a river
        let on_map = (shape.wrap_x || (0..shape.width as i32).contains(&x))
            && (shape.wrap_y || (0..shape.height as i32).contains(&y));
        on_map && known.rivers(shape.resolve(x, y)) & edge.bit() != 0
    };
    let (n, w, e, s) = ((i, j), (i, j + 1), (i + 1, j), (i + 1, j + 1));
    let reach = |a: ((i32, i32), Edge), b: ((i32, i32), Edge)| has(a.0, a.1) || has(b.0, b.1);
    (reach((n, Edge::SouthWest), (w, Edge::NorthEast)) as u32)
        | (reach((n, Edge::SouthEast), (e, Edge::NorthWest)) as u32) << 1
        | (reach((w, Edge::SouthEast), (s, Edge::NorthWest)) as u32) << 2
        | (reach((e, Edge::SouthWest), (s, Edge::NorthEast)) as u32) << 3
}

/// The terrain sheets have no hills, mountains or ice: those are sprites (see
/// `features.rs`), standing on grassland or lying over tundra.
fn base_terrain(t: Terrain) -> Terrain {
    match t {
        Terrain::Hill | Terrain::Mountain => Terrain::Grassland,
        Terrain::Ice => Terrain::Tundra,
        other => other,
    }
}

/// Work out every junction that needs drawing, sorted by origin.
///
/// Each known tile gets the four junctions that cover it. That includes junctions
/// whose corners are all unseen: they draw solid black fog over the fringe tiles.
pub fn junctions(shape: MapShape, known: &KnownTiles) -> Vec<Junction> {
    // Keep wrapped coordinates canonical so each junction is emitted once
    let canonical = |v: i32, size: u32, wrap: bool| -> i32 {
        if wrap {
            v.rem_euclid(size as i32)
        } else {
            v
        }
    };
    // Indexed by origin + 1: past the edge of a non-wrapping axis an origin is -1
    let rows = shape.height as usize + 1;
    let mut needed = vec![false; (shape.width as usize + 1) * rows];
    for (x, y) in known.coords() {
        let (x, y) = (x as i32, y as i32);
        for (dx, dy) in [(0, 0), (-1, 0), (0, -1), (-1, -1)] {
            let i = canonical(x + dx, shape.width, shape.wrap_x) + 1;
            let j = canonical(y + dy, shape.height, shape.wrap_y) + 1;
            needed[i as usize * rows + j as usize] = true;
        }
    }

    let mut result = Vec::new();
    for (index, _) in needed.iter().enumerate().filter(|(_, needed)| **needed) {
        let (i, j) = ((index / rows) as i32 - 1, (index % rows) as i32 - 1);
        let corners = [(i, j), (i, j + 1), (i + 1, j), (i + 1, j + 1)]
            .map(|(x, y)| known.get(shape.resolve(x, y)));
        // A corner nobody has told us about is unseen; give it a neighbor's terrain
        let Some((fallback, _)) = corners.iter().flatten().next().copied() else {
            continue;
        };
        result.push(Junction {
            origin: (i, j),
            terrains: corners.map(|c| base_terrain(c.map_or(fallback, |(t, _)| t))),
            fog_levels: corners.map(|c| c.map_or(0, |(_, level)| level)),
            rivers: river_reaches(shape, known, (i, j)),
        });
    }
    result
}

/// Build the GPU instances for the base terrain and fog of war layers.
pub fn build_junction_instances(
    junctions: &[Junction],
    terrain_atlas: &TerrainAtlas,
) -> Vec<JunctionInstance> {
    // Few combinations of terrains occur on a map, and choosing the sprite for one takes
    // a search through the sheets
    let mut terrain_rects: HashMap<[Terrain; 4], [f32; 4]> = HashMap::new();
    junctions
        .iter()
        .map(|junction| {
            // All four corners in sight: no fog sprite needed
            let fog_rect = if junction.fog_levels == [2; 4] {
                [0.0; 4]
            } else {
                terrain_atlas.get_fog_rect(junction.fog_levels)
            };
            JunctionInstance {
                position: [
                    junction.origin.0 as f32 + 0.5,
                    junction.origin.1 as f32 + 0.5,
                ],
                wrap_band: 0.0,
                color: terrain_color(junction.terrains[0]).to_linear(),
                terrain_rect: *terrain_rects
                    .entry(junction.terrains)
                    .or_insert_with(|| terrain_atlas.get_junction_rect(junction.terrains)),
                fog_rect,
            }
        })
        .collect()
}

/// Duplicate junction instances at each wrap offset for seamless x-axis wrapping.
///
/// With y-wrapping the map is unrolled into a band of diagonals (see
/// `adjust_y_for_wrap`). A junction centered on the band's first or last diagonal
/// straddles the seam: one quarter of it lies on a tile at the opposite edge of the
/// band, so a copy is drawn there too (the shader keeps just that quarter).
pub fn apply_wrap_junction(
    instances: &[JunctionInstance],
    offsets: &[f32],
    map_height: u32,
    wrap_y: bool,
) -> Vec<JunctionInstance> {
    let last_diagonal = map_height as i64 - 1;
    let mut out = Vec::with_capacity(instances.len() * offsets.len());
    for offset in offsets {
        for inst in instances {
            let mut copy = *inst;
            copy.position[0] += offset;
            out.push(copy);
            if wrap_y {
                // Junction centers sit on whole diagonals: (i + 0.5) + (j + 0.5)
                let diagonal = ((copy.position[0] + copy.position[1]).round() as i64)
                    .rem_euclid(map_height as i64);
                if diagonal == 0 {
                    copy.wrap_band = -1.0;
                    out.push(copy);
                } else if diagonal == last_diagonal {
                    copy.wrap_band = 1.0;
                    out.push(copy);
                }
            }
        }
    }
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

    /// One visible tile at `center` surrounded by its eight unseen fringe tiles.
    fn lone_visible_tile(shape: MapShape, center: (i32, i32), terrain: Terrain) -> KnownTiles {
        let mut known = KnownTiles::new(shape);
        for dy in -1..=1 {
            for dx in -1..=1 {
                let (x, y) = (center.0 + dx, center.1 + dy);
                if !shape.wrap_x && (x < 0 || x >= shape.width as i32) {
                    continue;
                }
                if !shape.wrap_y && (y < 0 || y >= shape.height as i32) {
                    continue;
                }
                known.insert(shape.resolve(x, y), (Terrain::Ocean, 0));
            }
        }
        known.insert(shape.resolve(center.0, center.1), (terrain, 2));
        known
    }

    fn find(junctions: &[Junction], origin: (i32, i32)) -> &Junction {
        junctions
            .iter()
            .find(|j| j.origin == origin)
            .unwrap_or_else(|| panic!("no junction at {origin:?}"))
    }

    #[test]
    fn test_visible_tile_is_a_different_corner_of_each_surrounding_junction() {
        let known = lone_visible_tile(TORUS, (5, 5), Terrain::Plains);
        let junctions = junctions(TORUS, &known);

        // Corner order is [N, W, E, S]
        assert_eq!(find(&junctions, (5, 5)).fog_levels, [2, 0, 0, 0]);
        assert_eq!(find(&junctions, (5, 4)).fog_levels, [0, 2, 0, 0]);
        assert_eq!(find(&junctions, (4, 5)).fog_levels, [0, 0, 2, 0]);
        assert_eq!(find(&junctions, (4, 4)).fog_levels, [0, 0, 0, 2]);

        let south_of_tile = find(&junctions, (5, 5));
        assert_eq!(south_of_tile.terrains[0], Terrain::Plains);
        assert_eq!(south_of_tile.terrains[1..], [Terrain::Ocean; 3]);
    }

    #[test]
    fn test_fringe_tiles_are_fully_covered_by_junctions() {
        let known = lone_visible_tile(TORUS, (5, 5), Terrain::Plains);
        let junctions = junctions(TORUS, &known);

        // Four junctions per tile over a 3×3 block of known tiles: a 4×4 block
        assert_eq!(junctions.len(), 16);
        // The outermost ones touch no discovered tile and are solid black fog
        assert_eq!(find(&junctions, (3, 3)).fog_levels, [0; 4]);
        assert_eq!(find(&junctions, (6, 6)).fog_levels, [0; 4]);
    }

    #[test]
    fn test_junctions_wrap_across_the_map_seam() {
        let known = lone_visible_tile(TORUS, (0, 0), Terrain::Plains);
        let junctions = junctions(TORUS, &known);

        // The junction north of tile (0, 0) has its N corner at the far side of the map
        assert_eq!(find(&junctions, (19, 19)).fog_levels, [0, 0, 0, 2]);
        assert!(junctions.iter().all(|j| j.origin.0 >= 0 && j.origin.1 >= 0));
    }

    #[test]
    fn test_junctions_extend_past_a_non_wrapping_map_edge() {
        let known = lone_visible_tile(FLAT, (0, 0), Terrain::Plains);
        let junctions = junctions(FLAT, &known);

        // Off-map corners take the state of the nearest edge tile, so the corner tile
        // is lit all the way to the edge of the map
        assert_eq!(find(&junctions, (-1, -1)).fog_levels, [2; 4]);
        assert_eq!(find(&junctions, (-1, -1)).terrains, [Terrain::Plains; 4]);
        assert_eq!(find(&junctions, (0, 0)).fog_levels, [2, 0, 0, 0]);
    }

    #[test]
    fn test_hills_and_mountains_use_grassland_base_terrain() {
        for relief in [Terrain::Hill, Terrain::Mountain] {
            let known = lone_visible_tile(TORUS, (5, 5), relief);
            let junctions = junctions(TORUS, &known);
            assert_eq!(find(&junctions, (5, 5)).terrains[0], Terrain::Grassland);
        }
    }

    #[test]
    fn test_ice_uses_tundra_base_terrain() {
        let known = lone_visible_tile(TORUS, (5, 5), Terrain::Ice);
        let junctions = junctions(TORUS, &known);
        assert_eq!(find(&junctions, (5, 5)).terrains[0], Terrain::Tundra);
    }

    #[test]
    fn test_river_shows_at_the_junctions_at_both_ends_of_its_edge() {
        // A river along the north-east edge of tile (5, 5), known from that tile only
        let mut known = lone_visible_tile(TORUS, (5, 5), Terrain::Plains);
        known.set_rivers((5, 5), Edge::NorthEast.bit());
        let junctions = junctions(TORUS, &known);

        // The edge runs from the tile's north corner to its east corner
        assert_eq!(find(&junctions, (4, 4)).rivers, 8); // leaves to the south-east
        assert_eq!(find(&junctions, (5, 4)).rivers, 1); // leaves to the north-west
        assert_eq!(find(&junctions, (5, 5)).rivers, 0);
        assert_eq!(find(&junctions, (4, 5)).rivers, 0);
    }

    #[test]
    fn test_river_is_the_same_whichever_bank_it_is_known_from() {
        let mut from_south = lone_visible_tile(TORUS, (5, 5), Terrain::Plains);
        from_south.set_rivers((5, 5), Edge::NorthWest.bit());
        let mut from_north = lone_visible_tile(TORUS, (5, 5), Terrain::Plains);
        from_north.set_rivers((4, 5), Edge::SouthEast.bit());

        let rivers = |known: &KnownTiles| -> Vec<((i32, i32), u32)> {
            junctions(TORUS, known)
                .iter()
                .filter(|j| j.rivers != 0)
                .map(|j| (j.origin, j.rivers))
                .collect()
        };
        assert_eq!(rivers(&from_south), [((4, 4), 4), ((4, 5), 2)]);
        assert_eq!(rivers(&from_north), rivers(&from_south));
    }

    #[test]
    fn test_junctions_past_the_map_edge_have_no_rivers_of_their_own() {
        // Off-map corners borrow the edge tile's terrain, but not its rivers
        let mut known = lone_visible_tile(FLAT, (0, 0), Terrain::Plains);
        known.set_rivers((0, 0), Edge::SouthEast.bit() | Edge::SouthWest.bit());
        let junctions = junctions(FLAT, &known);

        assert_eq!(find(&junctions, (-1, -1)).rivers, 0);
        assert_eq!(find(&junctions, (0, 0)).rivers, 3);
    }

    #[test]
    fn test_neighbor_wraps_or_stops_at_the_map_edge() {
        assert_eq!(TORUS.neighbor(0, 0, -1, 0), Some((19, 0)));
        assert_eq!(TORUS.neighbor(19, 19, 0, 1), Some((19, 0)));
        assert_eq!(FLAT.neighbor(0, 0, -1, 0), None);
        assert_eq!(FLAT.neighbor(19, 19, 0, 1), None);
        assert_eq!(FLAT.neighbor(3, 4, 1, -1), Some((4, 3)));
    }

    fn instance_at(i: i32, j: i32) -> JunctionInstance {
        JunctionInstance {
            position: [i as f32 + 0.5, j as f32 + 0.5],
            wrap_band: 0.0,
            color: [0.0; 3],
            terrain_rect: [0.0; 4],
            fog_rect: [0.0; 4],
        }
    }

    #[test]
    fn test_seam_junctions_are_drawn_at_both_band_edges() {
        // Map height 20: junction (i, j) is centered on diagonal (i + j + 1) % 20
        let instances = [instance_at(3, 4), instance_at(9, 10), instance_at(9, 9)];
        let out = apply_wrap_junction(&instances, &[0.0], 20, true);

        let bands = |i: i32| -> Vec<f32> {
            out.iter()
                .filter(|inst| inst.position[0] == i as f32 + 0.5)
                .map(|inst| inst.wrap_band)
                .collect()
        };
        assert_eq!(out.len(), 5);
        assert_eq!(bands(3), [0.0]); // diagonal 8: interior
        let first_diagonal: Vec<f32> = out
            .iter()
            .filter(|inst| inst.position == [9.5, 10.5])
            .map(|inst| inst.wrap_band)
            .collect();
        assert_eq!(first_diagonal, [0.0, -1.0]); // diagonal 0: also at the bottom edge
        let last_diagonal: Vec<f32> = out
            .iter()
            .filter(|inst| inst.position == [9.5, 9.5])
            .map(|inst| inst.wrap_band)
            .collect();
        assert_eq!(last_diagonal, [0.0, 1.0]); // diagonal 19: also at the top edge
    }

    #[test]
    fn test_seam_copies_follow_the_x_wrap_offset() {
        // Offsetting x by the map width changes which diagonal a junction sits on
        // whenever width is not a multiple of height
        let instances = [instance_at(3, 4)];
        let out = apply_wrap_junction(&instances, &[0.0, 12.0], 20, true);
        let shifted: Vec<f32> = out
            .iter()
            .filter(|inst| inst.position[0] == 15.5)
            .map(|inst| inst.wrap_band)
            .collect();
        assert_eq!(shifted, [0.0, -1.0]); // diagonal (15 + 4 + 1) % 20 = 0
    }

    #[test]
    fn test_no_seam_copies_without_y_wrap() {
        let instances = [instance_at(9, 10), instance_at(9, 9)];
        let out = apply_wrap_junction(&instances, &[0.0, 20.0], 20, false);
        assert_eq!(out.len(), 4);
        assert!(out.iter().all(|inst| inst.wrap_band == 0.0));
    }
}
