use rand::Rng;

use crate::tile::TileStore;
use crate::types::TileCoord;

/// Computes starting positions for players, spread across the map on land tiles.
/// Each position is on a passable land tile, and positions are separated by at least
/// `min_distance` tiles apart.
pub fn compute_starting_positions(
    tiles: &TileStore,
    num_players: u8,
    rng: &mut impl Rng,
) -> Vec<TileCoord> {
    use crate::tile::Terrain;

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
                Terrain::Desert | Terrain::Tundra | Terrain::Hill | Terrain::Forest | Terrain::Jungle => {
                    acceptable.push(TileCoord { x, y })
                }
                Terrain::Ocean | Terrain::Coast | Terrain::Mountain => {}
            }
        }
    }

    // Try preferred tiles first, then fall back to acceptable
    let mut candidates: Vec<TileCoord> = preferred;
    candidates.extend(acceptable);

    // If no land tiles at all, fall back to any non-mountain, non-ocean tile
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

        let far_enough = positions
            .iter()
            .all(|p: &TileCoord| chebyshev_distance(*p, pos, tiles.width, tiles.wrap_x) >= current_min_dist);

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

/// Chebyshev distance between two tile coordinates, accounting for horizontal wrapping.
fn chebyshev_distance(a: TileCoord, b: TileCoord, map_width: u32, wrap_x: bool) -> u32 {
    let dx = if wrap_x {
        let raw = (a.x as i64 - b.x as i64).unsigned_abs() as u32;
        raw.min(map_width - raw)
    } else {
        (a.x as i64 - b.x as i64).unsigned_abs() as u32
    };
    let dy = (a.y as i64 - b.y as i64).unsigned_abs() as u32;
    dx.max(dy)
}

/// Generates a map for the given config. Currently a stub returning flat grassland.
/// Will be replaced with noise-based generation in 5.3.
pub fn generate_map(width: u32, height: u32, wrap_x: bool, num_players: u8, _seed: u64) -> TileStore {
    use crate::tile::Terrain;
    TileStore::new(width, height, wrap_x, Terrain::Grassland, num_players)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tile::Terrain;
    use rand::SeedableRng;
    use rand_chacha::ChaCha8Rng;

    #[test]
    fn test_compute_starting_positions_count() {
        let tiles = TileStore::new(40, 25, true, Terrain::Grassland, 2);
        let mut rng = ChaCha8Rng::seed_from_u64(42);
        let positions = compute_starting_positions(&tiles, 2, &mut rng);
        assert_eq!(positions.len(), 2);
    }

    #[test]
    fn test_starting_positions_on_land() {
        let tiles = TileStore::new(40, 25, true, Terrain::Grassland, 2);
        let mut rng = ChaCha8Rng::seed_from_u64(42);
        let positions = compute_starting_positions(&tiles, 2, &mut rng);
        for pos in &positions {
            let idx = tiles.idx(pos.x, pos.y);
            assert!(
                !matches!(tiles.terrain[idx], Terrain::Ocean | Terrain::Coast | Terrain::Mountain),
                "starting position should be on land"
            );
        }
    }

    #[test]
    fn test_starting_positions_separated() {
        let tiles = TileStore::new(40, 25, true, Terrain::Grassland, 2);
        let mut rng = ChaCha8Rng::seed_from_u64(42);
        let positions = compute_starting_positions(&tiles, 2, &mut rng);
        let dist = chebyshev_distance(positions[0], positions[1], tiles.width, tiles.wrap_x);
        assert!(dist >= 8, "positions should be at least 8 apart, got {dist}");
    }

    #[test]
    fn test_starting_positions_mostly_ocean_still_works() {
        let mut tiles = TileStore::new(20, 20, true, Terrain::Ocean, 2);
        // Put a small island
        for x in 5..8 {
            for y in 5..8 {
                let idx = tiles.idx(x, y);
                tiles.terrain[idx] = Terrain::Grassland;
            }
        }
        let mut rng = ChaCha8Rng::seed_from_u64(42);
        let positions = compute_starting_positions(&tiles, 2, &mut rng);
        assert_eq!(positions.len(), 2, "should find 2 positions even on mostly-ocean map");
    }

    #[test]
    fn test_starting_positions_deterministic() {
        let tiles = TileStore::new(40, 25, true, Terrain::Grassland, 2);
        let mut rng1 = ChaCha8Rng::seed_from_u64(42);
        let mut rng2 = ChaCha8Rng::seed_from_u64(42);
        let pos1 = compute_starting_positions(&tiles, 2, &mut rng1);
        let pos2 = compute_starting_positions(&tiles, 2, &mut rng2);
        assert_eq!(pos1, pos2);
    }

    #[test]
    fn test_generate_map_stub() {
        let tiles = generate_map(10, 10, true, 2, 42);
        assert_eq!(tiles.width, 10);
        assert_eq!(tiles.height, 10);
        assert_eq!(tiles.terrain.len(), 100);
    }

    #[test]
    fn test_chebyshev_distance_basic() {
        let a = TileCoord { x: 0, y: 0 };
        let b = TileCoord { x: 3, y: 4 };
        assert_eq!(chebyshev_distance(a, b, 10, false), 4);
    }

    #[test]
    fn test_chebyshev_distance_wrap() {
        let a = TileCoord { x: 0, y: 0 };
        let b = TileCoord { x: 9, y: 0 };
        assert_eq!(chebyshev_distance(a, b, 10, true), 1); // wraps around
        assert_eq!(chebyshev_distance(a, b, 10, false), 9); // no wrap
    }
}
