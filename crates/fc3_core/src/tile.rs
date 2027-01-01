use serde::{Deserialize, Serialize};

use crate::id::CityId;
use crate::types::{ImprovementId, PlayerId, ResourceId, TileCoord};

/// Terrain types for map tiles.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Terrain {
    Grassland,
    Plains,
    Desert,
    Tundra,
    /// Deep water, far from any land
    Ocean,
    /// Water that touches land
    Coast,
    /// The water between the coast and the ocean
    Sea,
    Mountain,
    Hill,
    Ice,
}

/// Vegetation overlay on a tile. Forest and jungle are separate from terrain —
/// clearing vegetation reveals the base terrain underneath.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Vegetation {
    None,
    Forest,
    Jungle,
}

/// One of the four edges of a tile. On screen a tile is a diamond, and across each
/// edge lies the neighbor one step along x or y; the four other neighbors touch the
/// tile only at a corner.
///
/// Rivers run along edges. For each tile `TileStore::river_edges` holds the bits of
/// the edges with a river, and an edge between two tiles is marked on both of them.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Edge {
    NorthEast,
    SouthEast,
    SouthWest,
    NorthWest,
}

impl Edge {
    pub const ALL: [Edge; 4] = [
        Edge::NorthEast,
        Edge::SouthEast,
        Edge::SouthWest,
        Edge::NorthWest,
    ];

    /// The edge's bit in `TileStore::river_edges`.
    pub fn bit(self) -> u8 {
        1 << self as u8
    }

    /// The step in x and y to the tile across the edge.
    pub fn step(self) -> (i32, i32) {
        match self {
            Edge::NorthEast => (0, -1),
            Edge::SouthEast => (1, 0),
            Edge::SouthWest => (0, 1),
            Edge::NorthWest => (-1, 0),
        }
    }

    /// The same edge as the tile across it has it.
    pub fn opposite(self) -> Edge {
        match self {
            Edge::NorthEast => Edge::SouthWest,
            Edge::SouthEast => Edge::NorthWest,
            Edge::SouthWest => Edge::NorthEast,
            Edge::NorthWest => Edge::SouthEast,
        }
    }

    /// The edge's name in the scripting API.
    pub fn name(self) -> &'static str {
        match self {
            Edge::NorthEast => "north_east",
            Edge::SouthEast => "south_east",
            Edge::SouthWest => "south_west",
            Edge::NorthWest => "north_west",
        }
    }

    pub fn from_name(name: &str) -> Option<Edge> {
        Edge::ALL.into_iter().find(|edge| edge.name() == name)
    }
}

/// Per-player tile visibility level.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Visibility {
    /// Never seen by this player.
    Unseen,
    /// Previously visible but no longer in sight range.
    Revealed,
    /// Currently within sight range of one of the player's units.
    Visible,
}

/// Structure-of-Arrays storage for all map tiles.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TileStore {
    pub width: u32,
    pub height: u32,
    pub wrap_x: bool,
    pub wrap_y: bool,
    pub terrain: Vec<Terrain>,
    pub vegetation: Vec<Vegetation>,
    /// The edges of each tile that a river runs along, as the bits of `Edge::bit`.
    /// Written through `set_river`, which keeps both sides of an edge in step.
    pub river_edges: Vec<u8>,
    pub resource: Vec<Option<ResourceId>>,
    pub improvement: Vec<Option<ImprovementId>>,
    pub road_level: Vec<u8>,
    pub owner: Vec<Option<PlayerId>>,
    /// Which city (if any) is working each tile.
    pub worked_by: Vec<Option<CityId>>,
    pub visibility: Vec<Visibility>,
    pub(crate) num_players: u8,
}

impl TileStore {
    /// Creates a new tile store with the given dimensions, filling all tiles
    /// with `default_terrain`.
    pub fn new(
        width: u32,
        height: u32,
        wrap_x: bool,
        wrap_y: bool,
        default_terrain: Terrain,
        num_players: u8,
    ) -> Self {
        let len = (width * height) as usize;
        let vis_len = len * num_players as usize;
        TileStore {
            width,
            height,
            wrap_x,
            wrap_y,
            terrain: vec![default_terrain; len],
            vegetation: vec![Vegetation::None; len],
            river_edges: vec![0; len],
            resource: vec![None; len],
            improvement: vec![None; len],
            road_level: vec![0; len],
            owner: vec![None; len],
            worked_by: vec![None; len],
            visibility: vec![Visibility::Unseen; vis_len],
            num_players,
        }
    }

    /// Converts (x, y) coordinates to a flat array index, wrapping x if
    /// `wrap_x` is enabled.
    #[inline]
    pub fn idx(&self, x: u32, y: u32) -> usize {
        // Coordinates are nearly always on the map already: divide only when not
        let x = if self.wrap_x && x >= self.width {
            x % self.width
        } else {
            x
        };
        let y = if self.wrap_y && y >= self.height {
            y % self.height
        } else {
            y
        };
        (y * self.width + x) as usize
    }

    /// Converts a flat index back to (x, y) coordinates.
    #[inline]
    pub fn coords(&self, idx: usize) -> TileCoord {
        let idx = idx as u32;
        TileCoord {
            x: idx % self.width,
            y: idx / self.width,
        }
    }

    /// Returns true if the given coordinates are within the map bounds.
    /// When `wrap_x` is true, any x value is in bounds (it wraps).
    pub fn in_bounds(&self, x: u32, y: u32) -> bool {
        let x_ok = self.wrap_x || x < self.width;
        let y_ok = self.wrap_y || y < self.height;
        x_ok && y_ok
    }

    /// Returns the tile at (x + dx, y + dy), wrapped around the map where it
    /// wraps, or None if that is off the map.
    pub fn offset(&self, x: u32, y: u32, dx: i32, dy: i32) -> Option<TileCoord> {
        Some(TileCoord {
            x: shifted(x, dx, self.width, self.wrap_x)?,
            y: shifted(y, dy, self.height, self.wrap_y)?,
        })
    }

    /// Whether a river runs along an edge of a tile.
    pub fn has_river(&self, x: u32, y: u32, edge: Edge) -> bool {
        self.river_edges[self.idx(x, y)] & edge.bit() != 0
    }

    /// Put a river along an edge of a tile, or take it away, for the tile across the
    /// edge as well. Returns that tile, if the map has one there.
    pub fn set_river(&mut self, x: u32, y: u32, edge: Edge, river: bool) -> Option<TileCoord> {
        let mark = |edges: &mut u8, edge: Edge| match river {
            true => *edges |= edge.bit(),
            false => *edges &= !edge.bit(),
        };
        let here = self.idx(x, y);
        mark(&mut self.river_edges[here], edge);
        let (dx, dy) = edge.step();
        let across = self.offset(x, y, dx, dy)?;
        let there = self.idx(across.x, across.y);
        mark(&mut self.river_edges[there], edge.opposite());
        Some(across)
    }

    /// Returns the valid neighboring tile coordinates (8-directional adjacency).
    pub fn neighbors(&self, x: u32, y: u32) -> Vec<TileCoord> {
        let mut result = Vec::with_capacity(8);
        result.extend(self.iter_neighbors(x, y));
        result
    }

    /// Iterates over the same tiles as `neighbors`, in the same order.
    pub fn iter_neighbors(&self, x: u32, y: u32) -> impl Iterator<Item = TileCoord> + '_ {
        const OFFSETS: [(i32, i32); 8] = [
            (-1, -1),
            (0, -1),
            (1, -1),
            (-1, 0),
            (1, 0),
            (-1, 1),
            (0, 1),
            (1, 1),
        ];
        OFFSETS
            .iter()
            .filter_map(move |&(dx, dy)| self.offset(x, y, dx, dy))
    }

    /// The indices of the tiles that `neighbors` returns, in the same order.
    pub fn neighbor_indices(&self, x: u32, y: u32) -> impl Iterator<Item = usize> {
        let mut indices = [0; 8];
        let mut count = 0;
        if x >= 1 && x + 1 < self.width && y >= 1 && y + 1 < self.height {
            // Away from the rim of the map nothing wraps and nothing is missing
            let (center, width) = ((y * self.width + x) as usize, self.width as usize);
            indices = [
                center - width - 1,
                center - width,
                center - width + 1,
                center - 1,
                center + 1,
                center + width - 1,
                center + width,
                center + width + 1,
            ];
            count = 8;
        } else {
            for tile in self.iter_neighbors(x, y) {
                indices[count] = self.idx(tile.x, tile.y);
                count += 1;
            }
        }
        indices.into_iter().take(count)
    }

    /// Returns the flat index into the per-player visibility array.
    #[inline]
    fn vis_idx(&self, player: PlayerId, x: u32, y: u32) -> usize {
        let tile_idx = self.idx(x, y);
        player.0 as usize * (self.width * self.height) as usize + tile_idx
    }

    /// Returns the visibility of every tile for a given player, by tile index.
    pub fn player_visibility(&self, player: PlayerId) -> &[Visibility] {
        let len = (self.width * self.height) as usize;
        let start = player.0 as usize * len;
        &self.visibility[start..start + len]
    }

    /// Mutable counterpart of `player_visibility`.
    pub fn player_visibility_mut(&mut self, player: PlayerId) -> &mut [Visibility] {
        let len = (self.width * self.height) as usize;
        let start = player.0 as usize * len;
        &mut self.visibility[start..start + len]
    }

    /// Gets the visibility of a tile for a given player.
    pub fn get_visibility(&self, player: PlayerId, x: u32, y: u32) -> Visibility {
        self.visibility[self.vis_idx(player, x, y)]
    }

    /// Sets the visibility of a tile for a given player.
    pub fn set_visibility(&mut self, player: PlayerId, x: u32, y: u32, vis: Visibility) {
        let idx = self.vis_idx(player, x, y);
        self.visibility[idx] = vis;
    }

    /// Sets the visibility, for a player, of every tile that `offset` reaches
    /// within `range` steps of (x, y): the square around it, less what is off
    /// the map.
    pub fn set_visibility_around(
        &mut self,
        player: PlayerId,
        (x, y): (u32, u32),
        range: i32,
        vis: Visibility,
    ) {
        let (width, height) = (self.width, self.height);
        let (wrap_x, wrap_y) = (self.wrap_x, self.wrap_y);
        let visibility = self.player_visibility_mut(player);

        // A square that lies on the map whole is so many stretches of its rows
        let (left, top) = (x as i64 - range as i64, y as i64 - range as i64);
        let (right, bottom) = (x as i64 + range as i64, y as i64 + range as i64);
        if range >= 0 && left >= 0 && top >= 0 && right < width as i64 && bottom < height as i64 {
            for row in top as usize..=bottom as usize {
                let start = row * width as usize;
                visibility[start + left as usize..=start + right as usize].fill(vis);
            }
            return;
        }

        for dy in -range..=range {
            let Some(row) = shifted(y, dy, height, wrap_y) else {
                continue;
            };
            let row = (row * width) as usize;
            for dx in -range..=range {
                if let Some(column) = shifted(x, dx, width, wrap_x) {
                    visibility[row + column as usize] = vis;
                }
            }
        }
    }
}

/// A position along one axis of the map moved by `delta`: wrapped around where
/// the map wraps along that axis, and None off its end where it does not.
#[inline]
fn shifted(pos: u32, delta: i32, size: u32, wraps: bool) -> Option<u32> {
    let (shifted, size) = (pos as i64 + delta as i64, size as i64);
    if (0..size).contains(&shifted) {
        Some(shifted as u32)
    } else {
        wraps.then(|| shifted.rem_euclid(size) as u32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_neighbor_indices_are_those_of_the_neighbors_in_order() {
        for (wrap_x, wrap_y) in [(false, false), (true, false), (false, true), (true, true)] {
            let store = TileStore::new(6, 4, wrap_x, wrap_y, Terrain::Grassland, 1);
            for y in 0..4 {
                for x in 0..6 {
                    let expected: Vec<usize> = store
                        .neighbors(x, y)
                        .iter()
                        .map(|tile| store.idx(tile.x, tile.y))
                        .collect();
                    let indices: Vec<usize> = store.neighbor_indices(x, y).collect();
                    assert_eq!(indices, expected, "wrap {wrap_x} {wrap_y}, tile ({x}, {y})");
                }
            }
        }
    }

    /// What `set_visibility_around` must mark: each tile that `offset` reaches.
    fn seen_by_offsets(store: &TileStore, (x, y): (u32, u32), range: i32) -> Vec<bool> {
        let mut seen = vec![false; store.terrain.len()];
        for dy in -range..=range {
            for dx in -range..=range {
                if let Some(tile) = store.offset(x, y, dx, dy) {
                    seen[store.idx(tile.x, tile.y)] = true;
                }
            }
        }
        seen
    }

    #[test]
    fn test_visibility_around_a_tile_matches_the_tiles_within_reach() {
        let wraps = [(false, false), (true, false), (false, true), (true, true)];
        let centers = [(0, 0), (6, 4), (3, 2), (6, 0), (0, 4)];
        for (wrap_x, wrap_y) in wraps {
            for center in centers {
                for range in [0, 1, 2, 9] {
                    let mut store = TileStore::new(7, 5, wrap_x, wrap_y, Terrain::Grassland, 2);
                    let player = PlayerId(1);
                    store.set_visibility_around(player, center, range, Visibility::Visible);
                    let seen: Vec<bool> = store
                        .player_visibility(player)
                        .iter()
                        .map(|vis| *vis == Visibility::Visible)
                        .collect();
                    assert_eq!(
                        seen,
                        seen_by_offsets(&store, center, range),
                        "wrap {wrap_x} {wrap_y}, center {center:?}, range {range}"
                    );
                    // The other player's map is not touched
                    assert!(store
                        .player_visibility(PlayerId(0))
                        .iter()
                        .all(|vis| *vis == Visibility::Unseen));
                }
            }
        }
    }

    #[test]
    fn test_river_is_marked_on_both_sides_of_its_edge() {
        let mut store = TileStore::new(10, 10, false, false, Terrain::Grassland, 2);
        let across = store.set_river(4, 4, Edge::SouthEast, true);
        assert_eq!(across, Some(TileCoord { x: 5, y: 4 }));
        assert!(store.has_river(4, 4, Edge::SouthEast));
        assert!(store.has_river(5, 4, Edge::NorthWest));
        // And on no other edge of either
        assert_eq!(store.river_edges[store.idx(4, 4)], Edge::SouthEast.bit());
        assert_eq!(store.river_edges[store.idx(5, 4)], Edge::NorthWest.bit());

        // A second river leaves the first alone, and so does taking it away
        store.set_river(5, 4, Edge::NorthEast, true);
        assert!(store.has_river(5, 3, Edge::SouthWest));
        store.set_river(5, 3, Edge::SouthWest, false);
        assert!(!store.has_river(5, 4, Edge::NorthEast));
        assert!(store.has_river(5, 4, Edge::NorthWest));
        assert!(store.has_river(4, 4, Edge::SouthEast));
    }

    #[test]
    fn test_river_at_the_rim_of_the_map_has_one_side_unless_the_map_wraps() {
        let mut flat = TileStore::new(10, 10, false, false, Terrain::Grassland, 2);
        assert_eq!(flat.set_river(0, 3, Edge::NorthWest, true), None);
        assert!(flat.has_river(0, 3, Edge::NorthWest));
        assert!(flat.river_edges.iter().filter(|&&edges| edges != 0).count() == 1);

        let mut round = TileStore::new(10, 10, true, false, Terrain::Grassland, 2);
        let across = round.set_river(0, 3, Edge::NorthWest, true);
        assert_eq!(across, Some(TileCoord { x: 9, y: 3 }));
        assert!(round.has_river(9, 3, Edge::SouthEast));
    }

    #[test]
    fn test_each_edge_leads_to_the_tile_that_has_it_as_the_opposite_edge() {
        for edge in Edge::ALL {
            let (dx, dy) = edge.step();
            let (back_x, back_y) = edge.opposite().step();
            assert_eq!((dx + back_x, dy + back_y), (0, 0));
            assert_eq!(edge.opposite().opposite(), edge);
            assert_eq!(Edge::from_name(edge.name()), Some(edge));
        }
        let bits: u8 = Edge::ALL.iter().map(|edge| edge.bit()).sum();
        assert_eq!(bits, 0b1111);
        assert_eq!(Edge::from_name("north"), None);
    }

    #[test]
    fn test_idx_and_coords_are_inverses() {
        let store = TileStore::new(10, 10, false, false, Terrain::Grassland, 2);
        for y in 0..10 {
            for x in 0..10 {
                let idx = store.idx(x, y);
                let coord = store.coords(idx);
                assert_eq!(coord, TileCoord { x, y });
            }
        }
    }

    #[test]
    fn test_idx_wraps_x() {
        let store = TileStore::new(10, 10, true, false, Terrain::Grassland, 1);
        assert_eq!(store.idx(10, 0), store.idx(0, 0));
        assert_eq!(store.idx(15, 3), store.idx(5, 3));
    }

    #[test]
    fn test_in_bounds() {
        let store = TileStore::new(10, 10, false, false, Terrain::Grassland, 1);
        assert!(store.in_bounds(0, 0));
        assert!(store.in_bounds(9, 9));
        assert!(!store.in_bounds(10, 0));
        assert!(!store.in_bounds(0, 10));
    }

    #[test]
    fn test_in_bounds_wrap_x() {
        let store = TileStore::new(10, 10, true, false, Terrain::Grassland, 1);
        assert!(store.in_bounds(100, 0)); // x wraps, so always in bounds
        assert!(!store.in_bounds(0, 10)); // y never wraps
    }

    #[test]
    fn test_neighbors_corner_no_wrap() {
        let store = TileStore::new(10, 10, false, false, Terrain::Grassland, 1);
        let n = store.neighbors(0, 0);
        assert_eq!(n.len(), 3);
        assert!(n.contains(&TileCoord { x: 1, y: 0 }));
        assert!(n.contains(&TileCoord { x: 0, y: 1 }));
        assert!(n.contains(&TileCoord { x: 1, y: 1 }));
    }

    #[test]
    fn test_neighbors_edge_no_wrap() {
        let store = TileStore::new(10, 10, false, false, Terrain::Grassland, 1);
        let n = store.neighbors(5, 0);
        assert_eq!(n.len(), 5); // top edge, not corner
    }

    #[test]
    fn test_neighbors_center() {
        let store = TileStore::new(10, 10, false, false, Terrain::Grassland, 1);
        let n = store.neighbors(5, 5);
        assert_eq!(n.len(), 8);
    }

    #[test]
    fn test_neighbors_wrap_x() {
        let store = TileStore::new(10, 10, true, false, Terrain::Grassland, 1);
        let n = store.neighbors(0, 5);
        assert_eq!(n.len(), 8);
        // Left neighbors should wrap to x=9
        assert!(n.contains(&TileCoord { x: 9, y: 4 }));
        assert!(n.contains(&TileCoord { x: 9, y: 5 }));
        assert!(n.contains(&TileCoord { x: 9, y: 6 }));
    }

    #[test]
    fn test_new_creates_correct_sizes() {
        let store = TileStore::new(5, 8, false, false, Terrain::Ocean, 3);
        assert_eq!(store.terrain.len(), 40);
        assert_eq!(store.visibility.len(), 120); // 40 tiles * 3 players
        assert!(store.terrain.iter().all(|t| *t == Terrain::Ocean));
    }

    // --- Visibility tests ---

    #[test]
    fn test_default_visibility_is_unseen() {
        let store = TileStore::new(10, 10, false, false, Terrain::Grassland, 2);
        for p in 0..2 {
            for y in 0..10 {
                for x in 0..10 {
                    assert_eq!(store.get_visibility(PlayerId(p), x, y), Visibility::Unseen);
                }
            }
        }
    }

    #[test]
    fn test_visibility_per_player_isolation() {
        let mut store = TileStore::new(10, 10, false, false, Terrain::Grassland, 2);
        store.set_visibility(PlayerId(0), 3, 3, Visibility::Visible);
        assert_eq!(store.get_visibility(PlayerId(0), 3, 3), Visibility::Visible);
        assert_eq!(store.get_visibility(PlayerId(1), 3, 3), Visibility::Unseen);
    }

    #[test]
    fn test_visibility_roundtrip_serialization() {
        let mut store = TileStore::new(4, 4, false, false, Terrain::Grassland, 2);
        store.set_visibility(PlayerId(0), 1, 1, Visibility::Visible);
        store.set_visibility(PlayerId(1), 2, 2, Visibility::Revealed);

        let json = serde_json::to_string(&store).unwrap();
        let back: TileStore = serde_json::from_str(&json).unwrap();

        assert_eq!(back.get_visibility(PlayerId(0), 1, 1), Visibility::Visible);
        assert_eq!(back.get_visibility(PlayerId(1), 2, 2), Visibility::Revealed);
        assert_eq!(back.get_visibility(PlayerId(0), 0, 0), Visibility::Unseen);
    }

    // --- wrap_y tests ---

    #[test]
    fn test_idx_wraps_y() {
        let store = TileStore::new(10, 10, false, true, Terrain::Grassland, 1);
        assert_eq!(store.idx(5, 10), store.idx(5, 0));
        assert_eq!(store.idx(3, 15), store.idx(3, 5));
    }

    #[test]
    fn test_neighbors_wrap_y() {
        let store = TileStore::new(10, 10, false, true, Terrain::Grassland, 1);
        let n = store.neighbors(5, 0);
        assert_eq!(n.len(), 8);
        // Top neighbors should wrap to y=9
        assert!(n.contains(&TileCoord { x: 4, y: 9 }));
        assert!(n.contains(&TileCoord { x: 5, y: 9 }));
        assert!(n.contains(&TileCoord { x: 6, y: 9 }));
    }
}
