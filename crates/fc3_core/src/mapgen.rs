use std::cmp::Reverse;
use std::collections::BinaryHeap;

use noise::{NoiseFn, Perlin};
use rand::seq::SliceRandom;
use rand::{Rng, SeedableRng};
use rand_chacha::ChaCha8Rng;

use crate::pathfinding::chebyshev_heuristic as chebyshev_distance;
use crate::tile::{Edge, Terrain, TileStore, Vegetation};
use crate::types::TileCoord;

/// One river rises for every this many land tiles, as far as the land has room.
const LAND_PER_RIVER: usize = 70;

/// The fewest tile edges a river runs along before it reaches the sea or another
/// river. Shorter ones are left out.
const MIN_RIVER_LENGTH: usize = 3;

/// Generates a map with noise-based terrain.
///
/// Uses multiple noise layers:
/// - Elevation (continent shapes + local variation)
/// - Moisture (for biome variation)
/// - Vegetation (forest/jungle placement)
///
/// Rivers then run down from the high ground to the sea (see `add_rivers`).
pub fn generate_map(
    width: u32,
    height: u32,
    wrap_x: bool,
    wrap_y: bool,
    num_players: u8,
    seed: u64,
) -> TileStore {
    let mut tiles = TileStore::new(
        width,
        height,
        wrap_x,
        wrap_y,
        Terrain::Grassland,
        num_players,
    );

    // Each noise layer gets its own seed, drawn from a generator seeded with the
    // map seed. Slicing the bits of the map seed instead would give every small
    // seed the same continents and moisture.
    let mut layer_seeds = ChaCha8Rng::seed_from_u64(seed);
    let mut layer = || Perlin::new(layer_seeds.gen());
    let elevation_noise = layer();
    let continent_noise = layer();
    let moisture_noise = layer();
    let vegetation_noise = layer();

    let w = width as f64;
    let h = height as f64;
    let mut elevations = vec![0.0; tiles.terrain.len()];

    for y in 0..height {
        for x in 0..width {
            let idx = tiles.idx(x, y);

            let nx = x as f64 / w;
            let ny = y as f64 / h;

            // Elevation: local noise * continent shapes
            let local_elev = elevation_noise.get([nx * 6.0, ny * 6.0]);
            let continent = continent_noise.get([nx * 2.5, ny * 2.5]);
            let elevation = (local_elev * 0.4 + continent * 0.6).clamp(-1.0, 1.0);

            // Moisture for biome variation
            let moisture = moisture_noise.get([nx * 4.0, ny * 4.0]);

            // Vegetation density
            let vegetation = vegetation_noise.get([nx * 5.0, ny * 5.0]);

            // Latitude: 0.0 at poles, 1.0 at equator
            let latitude = if wrap_y {
                // With Y wrapping, poles are on diagonals: (x+y) % H == 0 (north)
                // and (x+y) % H == H-1 (south). Distance from nearest pole diagonal
                // determines latitude.
                let s = (x + y) % height;
                let dist_from_pole = s.min(height - 1 - s) as f64;
                dist_from_pole / (height as f64 / 2.0)
            } else {
                1.0 - (2.0 * ny - 1.0).abs()
            };

            let (terrain, veg) = assign_terrain(elevation, moisture, vegetation, latitude);
            tiles.terrain[idx] = terrain;
            tiles.vegetation[idx] = veg;
            elevations[idx] = elevation;
        }
    }

    // Place Ice on pole diagonals when wrap_y is enabled
    if wrap_y {
        for y in 0..height {
            for x in 0..width {
                let sum = (x + y) % height;
                if sum == 0 || sum == height - 1 {
                    let idx = tiles.idx(x, y);
                    tiles.terrain[idx] = Terrain::Ice;
                    tiles.vegetation[idx] = Vegetation::None;
                }
            }
        }
    }

    settle_terrain_borders(&mut tiles);
    grade_water(&mut tiles);
    add_rivers(&mut tiles, &elevations, &mut layer_seeds);

    tiles
}

/// Whether a river can run along the edge of a tile of this terrain.
fn takes_rivers(terrain: Terrain) -> bool {
    !matches!(
        terrain,
        Terrain::Coast | Terrain::Sea | Terrain::Ocean | Terrain::Ice
    )
}

/// The four tiles that meet at a corner of the map, as indices into the tile store.
///
/// Rivers run from corner to corner. Corners are numbered like tiles: corner (x, y)
/// is the north corner of tile (x, y), where it meets the tiles at (x-1, y),
/// (x, y-1) and (x-1, y-1). A corner on the rim of the map, with fewer than four
/// tiles, gives None.
fn corner_tiles(tiles: &TileStore, corner: usize) -> Option<[usize; 4]> {
    let TileCoord { x, y } = tiles.coords(corner);
    let at = |dx, dy| tiles.offset(x, y, dx, dy).map(|c| tiles.idx(c.x, c.y));
    Some([corner, at(-1, 0)?, at(0, -1)?, at(-1, -1)?])
}

/// One step of a river: the corner it leads to, and the tile and edge it runs along.
type Reach = (usize, TileCoord, Edge);

/// The tile edges that lead away from a corner, each with the corner at its far end.
///
/// The north-east edge of tile (x, y) runs from corner (x, y) to corner (x+1, y),
/// and its north-west edge to corner (x, y+1), so a corner has those two edges of
/// its own tile and one each of the tiles they come from.
fn corner_edges(tiles: &TileStore, corner: usize) -> impl Iterator<Item = Reach> + '_ {
    let here = tiles.coords(corner);
    let step = move |dx, dy| tiles.offset(here.x, here.y, dx, dy);
    let own = [(Edge::NorthEast, step(1, 0)), (Edge::NorthWest, step(0, 1))]
        .into_iter()
        .filter_map(move |(edge, to)| Some((tiles.idx(to?.x, to?.y), here, edge)));
    let others = [
        (Edge::NorthEast, step(-1, 0)),
        (Edge::NorthWest, step(0, -1)),
    ]
    .into_iter()
    .filter_map(move |(edge, from)| Some((tiles.idx(from?.x, from?.y), from?, edge)));
    own.chain(others)
}

/// Runs rivers down from the high ground to the sea, along the edges between tiles.
///
/// Water finds its way by flooding the land from the coast upwards: the lowest
/// corner reached so far is taken next, and every corner next to it that is still
/// dry drains into it. That gives every corner a way down that never has to climb
/// out of a hollow. Rivers then rise at corners picked at random, in the hills and
/// mountains before anywhere else, and follow that way down until they reach the
/// sea or a river already there.
///
/// `elevation` has the height of each tile. A river keeps land on both of its banks
/// and stays clear of the ice.
fn add_rivers(tiles: &mut TileStore, elevation: &[f64], rng: &mut impl Rng) {
    let count = tiles.terrain.len();
    let around: Vec<Option<[usize; 4]>> = (0..count).map(|c| corner_tiles(tiles, c)).collect();
    // A corner is as high as the tiles around it, in whole steps so that heights
    // have an order
    let height = |around: &[usize; 4]| -> i64 {
        (around.iter().map(|&tile| elevation[tile]).sum::<f64>() * 1_000_000.0) as i64
    };
    let banks_take_rivers = |tiles: &TileStore, tile: TileCoord, edge: Edge| {
        let (dx, dy) = edge.step();
        tiles.offset(tile.x, tile.y, dx, dy).is_some_and(|across| {
            takes_rivers(tiles.terrain[tiles.idx(tile.x, tile.y)])
                && takes_rivers(tiles.terrain[tiles.idx(across.x, across.y)])
        })
    };

    // The way down from each corner, and how many edges it is to the sea
    let mut downstream: Vec<Option<Reach>> = vec![None; count];
    let mut to_sea = vec![0usize; count];
    let mut reached = vec![false; count];
    let mut shore = BinaryHeap::new();
    for (corner, around) in around.iter().enumerate() {
        let Some(around) = around else { continue };
        let by_water = around.iter().any(|&tile| is_water(tiles.terrain[tile]));
        if by_water {
            reached[corner] = true;
            shore.push(Reverse((height(around), corner)));
        }
    }
    while let Some(Reverse((level, corner))) = shore.pop() {
        for (uphill, tile, edge) in corner_edges(tiles, corner) {
            let Some(around) = &around[uphill] else {
                continue;
            };
            if reached[uphill] || !banks_take_rivers(tiles, tile, edge) {
                continue;
            }
            reached[uphill] = true;
            downstream[uphill] = Some((corner, tile, edge));
            to_sea[uphill] = to_sea[corner] + 1;
            shore.push(Reverse((level.max(height(around)), uphill)));
        }
    }

    // Where rivers may rise: the high ground first
    let (mut springs, mut lowland_springs): (Vec<usize>, Vec<usize>) = (0..count)
        .filter(|&corner| to_sea[corner] >= MIN_RIVER_LENGTH)
        .partition(|&corner| {
            around[corner].is_some_and(|around| {
                around
                    .iter()
                    .any(|&tile| matches!(tiles.terrain[tile], Terrain::Hill | Terrain::Mountain))
            })
        });
    springs.shuffle(rng);
    lowland_springs.shuffle(rng);
    springs.extend(lowland_springs);

    let land = tiles.terrain.iter().filter(|t| takes_rivers(**t)).count();
    let mut wanted = land / LAND_PER_RIVER;
    // The corners a river runs through
    let mut wet = vec![false; count];
    for spring in springs {
        if wanted == 0 {
            break;
        }
        if wet[spring] {
            continue;
        }
        let mut course = Vec::new();
        let mut corner = spring;
        while let Some(reach) = downstream[corner] {
            course.push(reach);
            corner = reach.0;
            if wet[corner] {
                break;
            }
        }
        if course.len() < MIN_RIVER_LENGTH {
            continue;
        }
        // Rivers keep apart until they meet: no corner on the way is next to another
        // river, but for the one that this river runs into
        let end = corner;
        let crowded = |corner: usize| {
            corner_edges(tiles, corner).any(|(beside, _, _)| wet[beside] && beside != end)
        };
        let on_the_way = course.iter().map(|reach| reach.0).filter(|&c| c != end);
        if std::iter::once(spring).chain(on_the_way).any(crowded) {
            continue;
        }
        wet[spring] = true;
        for (corner, tile, edge) in course {
            wet[corner] = true;
            tiles.set_river(tile.x, tile.y, edge, true);
        }
        wanted -= 1;
    }
}

/// How a tile's ground takes part in the blend at its corners. Hills and mountains
/// stand on grassland, and ice lies on the same ground as tundra.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ground {
    Grassland,
    Plains,
    Desert,
    Cold,
    Coast,
    Ocean,
}

fn ground_of(terrain: Terrain) -> Ground {
    match terrain {
        Terrain::Grassland | Terrain::Hill | Terrain::Mountain => Ground::Grassland,
        Terrain::Plains => Ground::Plains,
        Terrain::Desert => Ground::Desert,
        Terrain::Tundra | Terrain::Ice => Ground::Cold,
        Terrain::Coast => Ground::Coast,
        // Sea is as shy of land as the ocean is
        Terrain::Sea | Terrain::Ocean => Ground::Ocean,
    }
}

/// The tiles around every corner of the map, as indices into the tile store: each
/// tile with its neighbors at +x, +y and +x+y. Corners on the edge of an axis that
/// does not wrap have fewer than four tiles and are left out.
fn corners(tiles: &TileStore) -> Vec<[usize; 4]> {
    let next = |v: u32, size: u32, wrap: bool| -> Option<u32> {
        if v + 1 < size {
            Some(v + 1)
        } else if wrap {
            Some(0)
        } else {
            None
        }
    };
    let mut corners = Vec::with_capacity(tiles.terrain.len());
    for y in 0..tiles.height {
        for x in 0..tiles.width {
            let (Some(x1), Some(y1)) = (
                next(x, tiles.width, tiles.wrap_x),
                next(y, tiles.height, tiles.wrap_y),
            ) else {
                continue;
            };
            corners.push([
                tiles.idx(x, y),
                tiles.idx(x1, y),
                tiles.idx(x, y1),
                tiles.idx(x1, y1),
            ]);
        }
    }
    corners
}

/// Whether the four tiles around a corner are a combination that Civ3's terrain
/// allows. The four blend into each other there, and the terrain set has a blend
/// only for these:
/// - sea and ocean meet only water, so coast always lies between them and land;
/// - tundra and ice meet only grassland and coast;
/// - grassland, plains, desert and coast can meet three at a time, not all four.
fn corner_is_valid(grounds: [Ground; 4]) -> bool {
    let has = |ground: Ground| grounds.contains(&ground);
    let all_water = grounds
        .iter()
        .all(|g| matches!(g, Ground::Coast | Ground::Ocean));
    if has(Ground::Ocean) && !all_water {
        return false;
    }
    if has(Ground::Cold) && (has(Ground::Plains) || has(Ground::Desert)) {
        return false;
    }
    !(has(Ground::Grassland) && has(Ground::Plains) && has(Ground::Desert) && has(Ground::Coast))
}

/// Changes tiles until every corner of the map is a valid combination (see
/// `corner_is_valid`): ocean beside land becomes coast, and plains and desert give
/// way to grassland where they would meet terrain they cannot blend with.
fn settle_terrain_borders(tiles: &mut TileStore) {
    let corners = corners(tiles);
    let grounds =
        |tiles: &TileStore, corner: &[usize; 4]| corner.map(|i| ground_of(tiles.terrain[i]));

    // No change below turns land into water or back, so one pass settles the coast
    for corner in &corners {
        let grounds = grounds(tiles, corner);
        if grounds
            .iter()
            .all(|g| matches!(g, Ground::Coast | Ground::Ocean))
        {
            continue;
        }
        for &i in corner {
            if matches!(tiles.terrain[i], Terrain::Sea | Terrain::Ocean) {
                tiles.terrain[i] = Terrain::Coast;
            }
        }
    }

    // Grassland blends with tundra and ice, so one pass settles those too
    for corner in &corners {
        if !grounds(tiles, corner).contains(&Ground::Cold) {
            continue;
        }
        for &i in corner {
            if matches!(tiles.terrain[i], Terrain::Plains | Terrain::Desert) {
                tiles.terrain[i] = Terrain::Grassland;
            }
        }
    }

    // Turning plains into grassland can leave a neighboring corner with four
    // terrains in turn, so repeat until nothing changes. Every change removes a
    // plains tile, so this ends.
    loop {
        let mut changed = false;
        for corner in &corners {
            if corner_is_valid(grounds(tiles, corner)) {
                continue;
            }
            for &i in corner {
                if tiles.terrain[i] == Terrain::Plains {
                    tiles.terrain[i] = Terrain::Grassland;
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
}

fn is_water(terrain: Terrain) -> bool {
    matches!(terrain, Terrain::Coast | Terrain::Sea | Terrain::Ocean)
}

/// Sorts the water by how far it lies from land, once the coast is settled. Coast
/// is the water that touches land, so shallow water that touches none becomes
/// sea, and so does the ocean where it touches coast: the ocean begins at least
/// two tiles from any land.
fn grade_water(tiles: &mut TileStore) {
    let around = |tiles: &TileStore, idx: usize| -> Vec<Terrain> {
        let at = tiles.coords(idx);
        let steps = (-1..=1).flat_map(|dy| (-1..=1).map(move |dx| (dx, dy)));
        steps
            .filter(|&step| step != (0, 0))
            .filter_map(|(dx, dy)| tiles.offset(at.x, at.y, dx, dy))
            .map(|tile| tiles.terrain[tiles.idx(tile.x, tile.y)])
            .collect()
    };
    let turn_to_sea = |tiles: &mut TileStore, from: Terrain, when: &dyn Fn(&[Terrain]) -> bool| {
        let found: Vec<usize> = (0..tiles.terrain.len())
            .filter(|&idx| tiles.terrain[idx] == from && when(&around(tiles, idx)))
            .collect();
        for idx in found {
            tiles.terrain[idx] = Terrain::Sea;
        }
    };
    turn_to_sea(tiles, Terrain::Coast, &|around| {
        around.iter().all(|&terrain| is_water(terrain))
    });
    turn_to_sea(tiles, Terrain::Ocean, &|around| {
        around.contains(&Terrain::Coast)
    });
}

/// Assigns terrain and vegetation based on elevation, moisture, vegetation noise, and latitude.
fn assign_terrain(
    elevation: f64,
    moisture: f64,
    vegetation: f64,
    latitude: f64,
) -> (Terrain, Vegetation) {
    // Deep water
    if elevation < -0.3 {
        return (Terrain::Ocean, Vegetation::None);
    }
    // Shallow water
    if elevation < -0.1 {
        return (Terrain::Coast, Vegetation::None);
    }
    // Mountains
    if elevation > 0.6 {
        return (Terrain::Mountain, Vegetation::None);
    }
    // Hills
    if elevation > 0.3 {
        // Check for forest overlay on hills
        if vegetation > 0.3 && latitude > 0.25 && latitude < 0.85 {
            return (Terrain::Hill, Vegetation::Forest);
        }
        return (Terrain::Hill, Vegetation::None);
    }

    // Lowlands: assign by latitude
    let base = assign_lowland_biome(latitude, moisture);

    // Vegetation overlay (only on grassland/plains)
    if matches!(base, Terrain::Grassland | Terrain::Plains) && vegetation > 0.3 {
        if latitude > 0.6 {
            // Tropical zone -> jungle
            return (base, Vegetation::Jungle);
        }
        if latitude > 0.25 {
            // Temperate zone -> forest
            return (base, Vegetation::Forest);
        }
    }

    (base, Vegetation::None)
}

/// Assigns lowland biome based on latitude and moisture.
fn assign_lowland_biome(latitude: f64, moisture: f64) -> Terrain {
    // latitude: 0.0 = poles, 1.0 = equator
    if latitude < 0.15 {
        // Polar regions
        Terrain::Tundra
    } else if latitude < 0.25 {
        // Sub-polar
        Terrain::Plains
    } else if latitude > 0.7 && moisture < -0.1 {
        // Near equator, dry -> desert
        Terrain::Desert
    } else if latitude < 0.4 {
        // Temperate-cool -> plains with some grassland
        if moisture > 0.1 {
            Terrain::Grassland
        } else {
            Terrain::Plains
        }
    } else {
        // Middle latitudes -> grassland
        Terrain::Grassland
    }
}

/// Computes starting positions for players, spread across the map on land tiles.
pub fn compute_starting_positions(
    tiles: &TileStore,
    num_players: u8,
    rng: &mut impl Rng,
) -> Vec<TileCoord> {
    if num_players == 0 {
        return Vec::new();
    }
    let min_distance = (std::cmp::max(tiles.width, tiles.height) / num_players as u32).max(8);
    let mut positions = Vec::new();

    // Collect candidate land tiles (prefer grassland/plains)
    let mut preferred = Vec::new();
    let mut acceptable = Vec::new();
    for y in 0..tiles.height {
        for x in 0..tiles.width {
            let idx = tiles.idx(x, y);
            match tiles.terrain[idx] {
                Terrain::Grassland | Terrain::Plains => preferred.push(TileCoord { x, y }),
                Terrain::Desert | Terrain::Tundra | Terrain::Hill => {
                    acceptable.push(TileCoord { x, y })
                }
                Terrain::Ocean
                | Terrain::Sea
                | Terrain::Coast
                | Terrain::Mountain
                | Terrain::Ice => {}
            }
        }
    }

    // Try preferred tiles first, then fall back to acceptable
    let mut candidates: Vec<TileCoord> = preferred;
    candidates.extend(acceptable);

    // If no land tiles at all, fall back to any tile
    if candidates.is_empty() {
        for y in 0..tiles.height {
            for x in 0..tiles.width {
                candidates.push(TileCoord { x, y });
            }
        }
    }

    let mut current_min_dist = min_distance;
    let mut attempts = 0;
    let max_attempts = 1000;

    while positions.len() < num_players as usize && attempts < max_attempts {
        let idx = rng.gen_range(0..candidates.len());
        let pos = candidates[idx];

        let far_enough = positions.iter().all(|p: &TileCoord| {
            chebyshev_distance(
                *p,
                pos,
                tiles.width,
                tiles.wrap_x,
                tiles.height,
                tiles.wrap_y,
            ) >= current_min_dist as i32
        });

        if far_enough {
            positions.push(pos);
        }

        attempts += 1;

        // Relax distance constraint if we're struggling
        if attempts % 200 == 0 && current_min_dist > 3 {
            current_min_dist = current_min_dist * 2 / 3;
        }
    }

    // If we still don't have enough positions, just pick any remaining candidates
    while positions.len() < num_players as usize {
        let idx = rng.gen_range(0..candidates.len());
        positions.push(candidates[idx]);
    }

    positions
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::SeedableRng;
    use rand_chacha::ChaCha8Rng;

    #[test]
    fn test_generate_map_correct_dimensions() {
        let tiles = generate_map(40, 25, true, false, 2, 42);
        assert_eq!(tiles.width, 40);
        assert_eq!(tiles.height, 25);
        assert_eq!(tiles.terrain.len(), 40 * 25);
    }

    #[test]
    fn test_generate_map_deterministic() {
        let tiles1 = generate_map(40, 25, true, false, 2, 42);
        let tiles2 = generate_map(40, 25, true, false, 2, 42);
        assert_eq!(tiles1.terrain, tiles2.terrain);
        assert_eq!(tiles1.vegetation, tiles2.vegetation);
        assert_eq!(tiles1.river_edges, tiles2.river_edges);
    }

    /// The river edges at every corner of a map, as (corner, corner at the far end).
    fn river_reaches(tiles: &TileStore) -> Vec<(usize, usize)> {
        (0..tiles.terrain.len())
            .flat_map(|corner| {
                corner_edges(tiles, corner)
                    .filter(|(_, tile, edge)| tiles.has_river(tile.x, tile.y, *edge))
                    .map(move |(to, _, _)| (corner, to))
            })
            .collect()
    }

    #[test]
    fn test_generated_maps_have_rivers() {
        for seed in [1, 42, 56, 544] {
            let tiles = generate_map(60, 60, true, true, 2, seed);
            let edges = river_reaches(&tiles).len() / 2;
            assert!(edges >= 20, "seed {seed} has {edges} river edges");
        }
    }

    #[test]
    fn test_rivers_have_land_on_both_banks_and_are_marked_on_both() {
        for seed in [1, 42, 56] {
            let tiles = generate_map(60, 60, true, false, 2, seed);
            for idx in 0..tiles.terrain.len() {
                let TileCoord { x, y } = tiles.coords(idx);
                for edge in Edge::ALL {
                    if !tiles.has_river(x, y, edge) {
                        continue;
                    }
                    let (dx, dy) = edge.step();
                    let across = tiles.offset(x, y, dx, dy).expect("a river on the rim");
                    assert!(tiles.has_river(across.x, across.y, edge.opposite()));
                    assert!(takes_rivers(tiles.terrain[idx]), "river beside {x},{y}");
                    assert!(takes_rivers(tiles.terrain[tiles.idx(across.x, across.y)]));
                }
            }
        }
    }

    #[test]
    fn test_every_river_reaches_the_sea() {
        for seed in [1, 42, 56] {
            let tiles = generate_map(60, 60, true, true, 2, seed);
            let reaches = river_reaches(&tiles);
            // Walk up every river from the corners where one meets the water
            let mut drained = vec![false; tiles.terrain.len()];
            let mut open: Vec<usize> = reaches
                .iter()
                .map(|&(corner, _)| corner)
                .filter(|&corner| {
                    corner_tiles(&tiles, corner)
                        .is_some_and(|around| around.iter().any(|&t| is_water(tiles.terrain[t])))
                })
                .collect();
            while let Some(corner) = open.pop() {
                if std::mem::replace(&mut drained[corner], true) {
                    continue;
                }
                open.extend(reaches.iter().filter(|r| r.0 == corner).map(|r| r.1));
            }
            for (corner, _) in reaches {
                assert!(
                    drained[corner],
                    "seed {seed}: a river is cut off from the sea"
                );
            }
        }
    }

    #[test]
    fn test_river_rises_in_the_hills_and_runs_to_the_coast() {
        // An island of 9 by 9 tiles with one hill in the middle
        let mut tiles = TileStore::new(13, 13, false, false, Terrain::Ocean, 2);
        for y in 2..11 {
            for x in 2..11 {
                let idx = tiles.idx(x, y);
                tiles.terrain[idx] = Terrain::Grassland;
            }
        }
        let hill = tiles.idx(6, 6);
        tiles.terrain[hill] = Terrain::Hill;
        let flat = vec![0.0; tiles.terrain.len()];
        add_rivers(&mut tiles, &flat, &mut ChaCha8Rng::seed_from_u64(7));

        let reaches = river_reaches(&tiles);
        let ends = |wanted: &dyn Fn(Terrain) -> bool| {
            reaches
                .iter()
                .filter(|(corner, _)| reaches.iter().filter(|r| r.0 == *corner).count() == 1)
                .filter(|(corner, _)| {
                    let around = corner_tiles(&tiles, *corner).expect("a river on the rim");
                    around.iter().any(|&tile| wanted(tiles.terrain[tile]))
                })
                .count()
        };
        // One river for an island this small: it has two ends
        assert_eq!(ends(&|terrain| terrain == Terrain::Hill), 1);
        assert_eq!(ends(&is_water), 1);
        assert!(reaches.len() / 2 >= MIN_RIVER_LENGTH);
    }

    #[test]
    fn test_no_river_without_high_enough_ground_to_run_from() {
        // Every corner of a strip of land two tiles wide is at the water's edge
        let mut tiles = TileStore::new(12, 12, false, false, Terrain::Ocean, 2);
        for y in 0..12 {
            for x in 5..7 {
                let idx = tiles.idx(x, y);
                tiles.terrain[idx] = Terrain::Hill;
            }
        }
        let flat = vec![0.0; tiles.terrain.len()];
        add_rivers(&mut tiles, &flat, &mut ChaCha8Rng::seed_from_u64(7));
        assert!(river_reaches(&tiles).is_empty());
    }

    #[test]
    fn test_generate_map_has_ocean_and_land() {
        let tiles = generate_map(40, 25, true, false, 2, 42);
        let total = tiles.terrain.len();
        let ocean_count = tiles
            .terrain
            .iter()
            .filter(|t| matches!(t, Terrain::Ocean | Terrain::Sea | Terrain::Coast))
            .count();
        let land_count = total - ocean_count;

        let ocean_pct = ocean_count as f64 / total as f64;
        let land_pct = land_count as f64 / total as f64;
        assert!(
            ocean_pct > 0.1,
            "map should have at least 10% water, got {:.1}%",
            ocean_pct * 100.0
        );
        assert!(
            land_pct > 0.3,
            "map should have at least 30% land, got {:.1}%",
            land_pct * 100.0
        );
    }

    #[test]
    fn test_generate_map_has_terrain_variety() {
        let tiles = generate_map(40, 25, true, false, 2, 42);
        let mut terrain_types = std::collections::HashSet::new();
        for t in &tiles.terrain {
            terrain_types.insert(std::mem::discriminant(t));
        }
        assert!(
            terrain_types.len() >= 3,
            "map should have at least 3 terrain types, got {}",
            terrain_types.len()
        );
    }

    #[test]
    fn test_generate_map_mountains_reasonable() {
        let tiles = generate_map(40, 25, true, false, 2, 42);
        let total = tiles.terrain.len();
        let mountain_count = tiles
            .terrain
            .iter()
            .filter(|t| matches!(t, Terrain::Mountain))
            .count();
        let mountain_pct = mountain_count as f64 / total as f64;
        assert!(
            mountain_pct < 0.15,
            "mountains should be < 15% of tiles, got {:.1}%",
            mountain_pct * 100.0
        );
    }

    #[test]
    fn test_generate_map_different_seeds_different_maps() {
        let tiles1 = generate_map(40, 25, true, false, 2, 42);
        let tiles2 = generate_map(40, 25, true, false, 2, 99);
        assert_ne!(
            tiles1.terrain, tiles2.terrain,
            "different seeds should make different maps"
        );
    }

    #[test]
    fn test_neighbouring_small_seeds_do_not_share_continents() {
        let water = |seed| -> Vec<bool> {
            let tiles = generate_map(60, 60, true, false, 2, seed);
            let is_water =
                |t: &Terrain| matches!(t, Terrain::Ocean | Terrain::Sea | Terrain::Coast);
            tiles.terrain.iter().map(is_water).collect()
        };
        // Unrelated maps that are about half water differ on about half their tiles
        let mut differing = 0;
        let mut total = 0;
        for seed in 0..20 {
            let (a, b) = (water(seed), water(seed + 1));
            differing += a.iter().zip(&b).filter(|(a, b)| a != b).count();
            total += a.len();
        }
        assert!(
            differing * 100 > total * 35,
            "land and water differ on only {}% of tiles",
            differing * 100 / total
        );
    }

    #[test]
    fn test_starting_positions_for_no_players_is_empty() {
        let tiles = generate_map(20, 20, true, false, 2, 42);
        let mut rng = ChaCha8Rng::seed_from_u64(42);
        assert!(compute_starting_positions(&tiles, 0, &mut rng).is_empty());
    }

    // ── Terrain border tests ────────────────────────────────────────

    /// A flat 4×4 map of `fill` with the given tiles changed.
    fn small_map(fill: Terrain, changes: &[((u32, u32), Terrain)]) -> TileStore {
        let mut tiles = TileStore::new(4, 4, false, false, fill, 2);
        for &((x, y), terrain) in changes {
            let idx = tiles.idx(x, y);
            tiles.terrain[idx] = terrain;
        }
        tiles
    }

    fn terrain_at(tiles: &TileStore, x: u32, y: u32) -> Terrain {
        tiles.terrain[tiles.idx(x, y)]
    }

    fn invalid_corners(tiles: &TileStore) -> usize {
        corners(tiles)
            .iter()
            .filter(|corner| !corner_is_valid(corner.map(|i| ground_of(tiles.terrain[i]))))
            .count()
    }

    #[test]
    fn test_water_is_coast_beside_land_then_sea_and_ocean_beyond() {
        let mut tiles = small_map(Terrain::Ocean, &[((0, 0), Terrain::Grassland)]);
        settle_terrain_borders(&mut tiles);
        grade_water(&mut tiles);
        assert_eq!(terrain_at(&tiles, 1, 0), Terrain::Coast);
        assert_eq!(terrain_at(&tiles, 1, 1), Terrain::Coast);
        // The tiles that touch the coast, over an edge or a corner
        assert_eq!(terrain_at(&tiles, 2, 0), Terrain::Sea);
        assert_eq!(terrain_at(&tiles, 2, 2), Terrain::Sea);
        assert_eq!(terrain_at(&tiles, 0, 2), Terrain::Sea);
        assert_eq!(terrain_at(&tiles, 3, 0), Terrain::Ocean);
        assert_eq!(terrain_at(&tiles, 3, 3), Terrain::Ocean);
    }

    #[test]
    fn test_shallow_water_that_touches_no_land_is_sea() {
        let mut tiles = small_map(Terrain::Ocean, &[((2, 2), Terrain::Coast)]);
        settle_terrain_borders(&mut tiles);
        grade_water(&mut tiles);
        assert_eq!(terrain_at(&tiles, 2, 2), Terrain::Sea);
        // It was not coast when the ocean around it was looked at
        assert_eq!(terrain_at(&tiles, 1, 2), Terrain::Ocean);
        assert_eq!(terrain_at(&tiles, 3, 3), Terrain::Ocean);
    }

    #[test]
    fn test_generated_maps_have_coast_only_beside_land_and_ocean_only_far_from_it() {
        for seed in [1, 42, 56, 544] {
            let tiles = generate_map(60, 40, true, false, 2, seed);
            let around = |idx: usize| -> Vec<Terrain> {
                let at = tiles.coords(idx);
                let steps = (-1..=1).flat_map(|dy| (-1..=1).map(move |dx| (dx, dy)));
                steps
                    .filter_map(|(dx, dy)| tiles.offset(at.x, at.y, dx, dy))
                    .map(|tile| terrain_at(&tiles, tile.x, tile.y))
                    .collect()
            };
            for idx in 0..tiles.terrain.len() {
                let by_land = around(idx).iter().any(|&terrain| !is_water(terrain));
                let at = tiles.coords(idx);
                match tiles.terrain[idx] {
                    Terrain::Coast => assert!(by_land, "seed {seed}: coast at {at:?}"),
                    Terrain::Sea => assert!(!by_land, "seed {seed}: sea at {at:?}"),
                    Terrain::Ocean => assert!(
                        around(idx)
                            .iter()
                            .all(|t| matches!(t, Terrain::Sea | Terrain::Ocean)),
                        "seed {seed}: ocean at {at:?}"
                    ),
                    _ => {}
                }
            }
            for depth in [Terrain::Coast, Terrain::Sea, Terrain::Ocean] {
                assert!(
                    tiles.terrain.contains(&depth),
                    "seed {seed} has no {depth:?}"
                );
            }
        }
    }

    #[test]
    fn test_ocean_touching_land_becomes_coast() {
        let mut tiles = small_map(Terrain::Ocean, &[((0, 0), Terrain::Grassland)]);
        settle_terrain_borders(&mut tiles);
        // Edge and diagonal neighbors of the land tile
        assert_eq!(terrain_at(&tiles, 1, 0), Terrain::Coast);
        assert_eq!(terrain_at(&tiles, 0, 1), Terrain::Coast);
        assert_eq!(terrain_at(&tiles, 1, 1), Terrain::Coast);
        // Further out the ocean stays
        assert_eq!(terrain_at(&tiles, 2, 0), Terrain::Ocean);
        assert_eq!(terrain_at(&tiles, 2, 2), Terrain::Ocean);
        assert_eq!(terrain_at(&tiles, 0, 0), Terrain::Grassland);
    }

    #[test]
    fn test_plains_and_desert_touching_tundra_or_ice_become_grassland() {
        let mut tiles = small_map(
            Terrain::Plains,
            &[
                ((0, 0), Terrain::Tundra),
                ((3, 3), Terrain::Ice),
                ((2, 2), Terrain::Desert),
                ((1, 3), Terrain::Desert),
            ],
        );
        settle_terrain_borders(&mut tiles);
        assert_eq!(terrain_at(&tiles, 1, 0), Terrain::Grassland);
        assert_eq!(terrain_at(&tiles, 1, 1), Terrain::Grassland);
        assert_eq!(terrain_at(&tiles, 2, 2), Terrain::Grassland);
        assert_eq!(terrain_at(&tiles, 3, 2), Terrain::Grassland);
        // Out of reach of both
        assert_eq!(terrain_at(&tiles, 3, 0), Terrain::Plains);
        assert_eq!(terrain_at(&tiles, 1, 3), Terrain::Desert);
        assert_eq!(terrain_at(&tiles, 0, 0), Terrain::Tundra);
        assert_eq!(terrain_at(&tiles, 3, 3), Terrain::Ice);
    }

    #[test]
    fn test_corner_of_four_terrains_loses_its_plains() {
        // A hill counts as grassland
        let mut tiles = small_map(
            Terrain::Desert,
            &[
                ((0, 0), Terrain::Hill),
                ((1, 0), Terrain::Plains),
                ((1, 1), Terrain::Coast),
            ],
        );
        assert_eq!(invalid_corners(&tiles), 1);
        settle_terrain_borders(&mut tiles);
        assert_eq!(terrain_at(&tiles, 1, 0), Terrain::Grassland);
        assert_eq!(terrain_at(&tiles, 0, 0), Terrain::Hill);
        assert_eq!(terrain_at(&tiles, 0, 1), Terrain::Desert);
        assert_eq!(invalid_corners(&tiles), 0);
    }

    #[test]
    fn test_valid_terrain_is_left_alone() {
        let mut tiles = small_map(
            Terrain::Grassland,
            &[
                ((0, 0), Terrain::Tundra),
                ((3, 0), Terrain::Desert),
                ((3, 1), Terrain::Plains),
                ((0, 3), Terrain::Coast),
                ((3, 3), Terrain::Mountain),
            ],
        );
        let before = tiles.terrain.clone();
        settle_terrain_borders(&mut tiles);
        assert_eq!(tiles.terrain, before);
    }

    #[test]
    fn test_generated_maps_have_only_valid_corners() {
        for seed in 0..25 {
            for (wrap_x, wrap_y) in [(true, true), (true, false), (false, false)] {
                let tiles = generate_map(60, 60, wrap_x, wrap_y, 2, seed);
                assert_eq!(
                    invalid_corners(&tiles),
                    0,
                    "seed {seed}, wrap_x {wrap_x}, wrap_y {wrap_y}"
                );
            }
        }
    }

    #[test]
    fn test_corners_wrap_only_on_wrapping_axes() {
        let flat = TileStore::new(4, 3, false, false, Terrain::Grassland, 2);
        let tube = TileStore::new(4, 3, true, false, Terrain::Grassland, 2);
        let torus = TileStore::new(4, 3, true, true, Terrain::Grassland, 2);
        assert_eq!(corners(&flat).len(), 3 * 2);
        assert_eq!(corners(&tube).len(), 4 * 2);
        assert_eq!(corners(&torus).len(), 4 * 3);
        assert!(corners(&tube).contains(&[3, 0, 7, 4]));
    }

    // ── Starting position tests ─────────────────────────────────────

    #[test]
    fn test_compute_starting_positions_count() {
        let tiles = TileStore::new(40, 25, true, false, Terrain::Grassland, 2);
        let mut rng = ChaCha8Rng::seed_from_u64(42);
        let positions = compute_starting_positions(&tiles, 2, &mut rng);
        assert_eq!(positions.len(), 2);
    }

    #[test]
    fn test_starting_positions_on_land() {
        let tiles = generate_map(40, 25, true, false, 2, 42);
        let mut rng = ChaCha8Rng::seed_from_u64(42);
        let positions = compute_starting_positions(&tiles, 2, &mut rng);
        for pos in &positions {
            let idx = tiles.idx(pos.x, pos.y);
            assert!(
                !matches!(
                    tiles.terrain[idx],
                    Terrain::Ocean | Terrain::Sea | Terrain::Coast | Terrain::Mountain
                ),
                "starting position ({},{}) should be on land, got {:?}",
                pos.x,
                pos.y,
                tiles.terrain[idx]
            );
        }
    }

    #[test]
    fn test_starting_positions_separated() {
        let tiles = TileStore::new(40, 25, true, false, Terrain::Grassland, 2);
        let mut rng = ChaCha8Rng::seed_from_u64(42);
        let positions = compute_starting_positions(&tiles, 2, &mut rng);
        let dist = chebyshev_distance(
            positions[0],
            positions[1],
            tiles.width,
            tiles.wrap_x,
            tiles.height,
            tiles.wrap_y,
        );
        assert!(
            dist >= 8,
            "positions should be at least 8 apart, got {dist}"
        );
    }

    #[test]
    fn test_starting_positions_mostly_ocean_still_works() {
        let mut tiles = TileStore::new(20, 20, true, false, Terrain::Ocean, 2);
        // Put a small island
        for x in 5..8 {
            for y in 5..8 {
                let idx = tiles.idx(x, y);
                tiles.terrain[idx] = Terrain::Grassland;
            }
        }
        let mut rng = ChaCha8Rng::seed_from_u64(42);
        let positions = compute_starting_positions(&tiles, 2, &mut rng);
        assert_eq!(
            positions.len(),
            2,
            "should find 2 positions even on mostly-ocean map"
        );
    }

    #[test]
    fn test_starting_positions_deterministic() {
        let tiles = TileStore::new(40, 25, true, false, Terrain::Grassland, 2);
        let mut rng1 = ChaCha8Rng::seed_from_u64(42);
        let mut rng2 = ChaCha8Rng::seed_from_u64(42);
        let pos1 = compute_starting_positions(&tiles, 2, &mut rng1);
        let pos2 = compute_starting_positions(&tiles, 2, &mut rng2);
        assert_eq!(pos1, pos2);
    }

    #[test]
    fn test_starting_positions_on_generated_map() {
        // Test on a real generated map with varied terrain
        let tiles = generate_map(40, 25, true, false, 2, 123);
        let mut rng = ChaCha8Rng::seed_from_u64(123);
        let positions = compute_starting_positions(&tiles, 2, &mut rng);
        assert_eq!(positions.len(), 2);
        for pos in &positions {
            let idx = tiles.idx(pos.x, pos.y);
            assert!(
                !matches!(
                    tiles.terrain[idx],
                    Terrain::Ocean | Terrain::Sea | Terrain::Coast | Terrain::Mountain
                ),
                "start at ({},{}) should be on land",
                pos.x,
                pos.y
            );
        }
    }

    #[test]
    fn test_chebyshev_distance_basic() {
        let a = TileCoord { x: 0, y: 0 };
        let b = TileCoord { x: 3, y: 4 };
        assert_eq!(chebyshev_distance(a, b, 10, false, 10, false), 4);
    }

    #[test]
    fn test_chebyshev_distance_wrap() {
        let a = TileCoord { x: 0, y: 0 };
        let b = TileCoord { x: 9, y: 0 };
        assert_eq!(chebyshev_distance(a, b, 10, true, 10, false), 1);
        assert_eq!(chebyshev_distance(a, b, 10, false, 10, false), 9);
    }

    // ── wrap_y tests ────────────────────────────────────────────────

    #[test]
    fn test_ice_poles_on_wrap_y_map() {
        let tiles = generate_map(40, 32, true, true, 2, 42);
        let h = tiles.height;
        for y in 0..tiles.height {
            for x in 0..tiles.width {
                let sum = (x + y) % h;
                let idx = tiles.idx(x, y);
                if sum == 0 || sum == h - 1 {
                    assert_eq!(
                        tiles.terrain[idx],
                        Terrain::Ice,
                        "tile ({x},{y}) with (x+y)%H={sum} should be Ice"
                    );
                } else {
                    assert_ne!(
                        tiles.terrain[idx],
                        Terrain::Ice,
                        "tile ({x},{y}) with (x+y)%H={sum} should NOT be Ice"
                    );
                }
            }
        }
    }

    #[test]
    fn test_starting_positions_avoid_ice() {
        let tiles = generate_map(40, 32, true, true, 2, 42);
        let mut rng = ChaCha8Rng::seed_from_u64(42);
        let positions = compute_starting_positions(&tiles, 2, &mut rng);
        for pos in &positions {
            let idx = tiles.idx(pos.x, pos.y);
            assert_ne!(
                tiles.terrain[idx],
                Terrain::Ice,
                "starting position ({},{}) should not be on Ice",
                pos.x,
                pos.y
            );
        }
    }
}
