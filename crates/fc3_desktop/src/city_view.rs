use fc3_core::id::CityId;
use fc3_core::protocol::{CitySnapshot, Command, ProductionOption, TileSnapshot};
use fc3_core::types::TileCoord;

use crate::camera::{iso_to_logical, logical_to_iso, Camera};

/// Data needed to render the city view screen.
pub struct CityViewData {
    pub city: CitySnapshot,
    pub tile_yields: Vec<(TileCoord, i32, i32, i32)>,
    pub tile_snapshots: Vec<TileSnapshot>,
    /// Why the last order to a citizen was refused, if it was
    pub message: Option<String>,
    /// The date the city was founded on, unless it is older than the game
    pub founded: Option<String>,
    /// The culture at which its border next grows, if it does
    pub border_goal: Option<i32>,
    /// What its owner has in the treasury, is governed by and calls the year
    pub gold: i32,
    pub government: String,
    pub date: String,
    /// What the city is making, with the picture its definition names
    pub production: Option<ProductionOption>,
}

/// Where the tiles around a city are on the city screen. They are laid out by how
/// far each lies from the city, so a city at the edge of a wrapping map has its
/// surroundings around it all the same.
#[derive(Debug, Clone, Copy)]
pub struct CityMapLayout {
    /// The middle of the city's own tile, in screen pixels
    pub center: [f32; 2],
    /// Pixels to an iso unit: a tile is two units wide and one high
    pub scale: f32,
    city: TileCoord,
    map_size: (i32, i32),
    wraps: (bool, bool),
}

impl CityMapLayout {
    pub fn new(city: TileCoord, center: [f32; 2], scale: f32, camera: &Camera) -> Self {
        CityMapLayout {
            center,
            scale,
            city,
            map_size: (camera.map_width as i32, camera.map_height as i32),
            wraps: (camera.wrap_x, camera.wrap_y),
        }
    }

    /// The layout of the screen that stands in for the one with art: the map in the
    /// top half of the window, seven iso units high.
    pub fn top_half(city: TileCoord, [width, height]: [f32; 2], camera: &Camera) -> Self {
        let half = height / 2.0;
        Self::new(city, [width / 2.0, half / 2.0], half / 7.0, camera)
    }

    /// How many tiles east and south of the city a tile lies, the short way around
    /// where the map wraps.
    pub fn offset_of(&self, tile: TileCoord) -> (i32, i32) {
        let along = |tile: u32, city: u32, size: i32, wraps: bool| {
            let offset = tile as i32 - city as i32;
            match wraps && size > 0 {
                true => (offset + size / 2).rem_euclid(size) - size / 2,
                false => offset,
            }
        };
        (
            along(tile.x, self.city.x, self.map_size.0, self.wraps.0),
            along(tile.y, self.city.y, self.map_size.1, self.wraps.1),
        )
    }

    /// The middle of a tile, in screen pixels.
    pub fn screen_of(&self, tile: TileCoord) -> [f32; 2] {
        let (dx, dy) = self.offset_of(tile);
        let (iso_x, iso_y) = logical_to_iso(dx as f32, dy as f32);
        [
            self.center[0] + iso_x * self.scale,
            self.center[1] + iso_y * self.scale,
        ]
    }

    /// Which of the tiles a point of the screen is on, if any.
    pub fn tile_at(
        &self,
        [x, y]: [f32; 2],
        tiles: impl IntoIterator<Item = TileCoord>,
    ) -> Option<TileCoord> {
        let iso_x = (x - self.center[0]) / self.scale;
        let iso_y = (y - self.center[1]) / self.scale;
        // Measured from the middle of the city's tile, a tile reaches half a tile
        // to each side of its offset
        let (east, south) = iso_to_logical(iso_x, iso_y);
        let offset = ((east + 0.5).floor() as i32, (south + 0.5).floor() as i32);
        tiles
            .into_iter()
            .find(|&tile| self.offset_of(tile) == offset)
    }
}

/// What a click on a tile of the city screen asks for: on the city itself, that the
/// rules put all citizens to work; on a worked tile, that its citizen leave it; on
/// any other, that an idle citizen work it.
pub fn citizen_command(city: &CitySnapshot, tile: TileCoord) -> Command {
    let city_id: CityId = city.id;
    let worked = city.worked_tiles.as_deref().unwrap_or_default();
    if tile == city.position {
        Command::ArrangeCitizens { city_id }
    } else if worked.contains(&tile) {
        Command::LeaveTile { city_id, tile }
    } else {
        Command::WorkTile { city_id, tile }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout(city: (u32, u32), wraps: (bool, bool)) -> CityMapLayout {
        CityMapLayout {
            center: [400.0, 150.0],
            scale: 40.0,
            city: TileCoord {
                x: city.0,
                y: city.1,
            },
            map_size: (20, 10),
            wraps,
        }
    }

    fn tile(x: u32, y: u32) -> TileCoord {
        TileCoord { x, y }
    }

    #[test]
    fn test_tiles_lie_around_the_city_as_on_the_map() {
        let layout = layout((5, 5), (false, false));
        assert_eq!(layout.screen_of(tile(5, 5)), [400.0, 150.0]);
        // East is down and to the right, south down and to the left
        assert_eq!(layout.screen_of(tile(6, 5)), [440.0, 170.0]);
        assert_eq!(layout.screen_of(tile(5, 6)), [360.0, 170.0]);
        assert_eq!(layout.screen_of(tile(4, 4)), [400.0, 110.0]);
    }

    #[test]
    fn test_city_at_the_edge_of_a_wrapping_map_has_its_tiles_around_it() {
        let wrapping = layout((0, 9), (true, true));
        assert_eq!(wrapping.offset_of(tile(19, 9)), (-1, 0));
        assert_eq!(wrapping.offset_of(tile(1, 0)), (1, 1));
        assert_eq!(wrapping.offset_of(tile(18, 1)), (-2, 2));
        // Without wrapping, the far edge is far away
        let flat = layout((0, 9), (false, false));
        assert_eq!(flat.offset_of(tile(19, 9)), (19, 0));
    }

    #[test]
    fn test_click_finds_the_tile_under_it() {
        let layout = layout((0, 9), (true, true));
        let tiles = [tile(0, 9), tile(1, 9), tile(19, 9), tile(0, 0), tile(0, 8)];
        for &expected in &tiles {
            let [x, y] = layout.screen_of(expected);
            assert_eq!(layout.tile_at([x, y], tiles), Some(expected));
            // Anywhere well inside the diamond
            assert_eq!(layout.tile_at([x + 30.0, y], tiles), Some(expected));
            assert_eq!(layout.tile_at([x, y - 15.0], tiles), Some(expected));
        }
        // Just past the right corner of the city's tile is its eastern neighbor's
        // upper edge, which belongs to the tile north-east: none of ours
        assert_eq!(layout.tile_at([445.0, 148.0], tiles), None);
        assert_eq!(layout.tile_at([10.0, 10.0], tiles), None);
    }

    #[test]
    fn test_click_asks_for_what_the_tile_under_it_allows() {
        let city = CitySnapshot {
            id: CityId {
                index: 3,
                generation: 1,
            },
            name: String::new(),
            owner: fc3_core::types::PlayerId(0),
            position: tile(5, 5),
            population: 2,
            food_stockpile: None,
            food_per_turn: None,
            shield_stockpile: None,
            shields_per_turn: None,
            commerce_per_turn: None,
            producing: None,
            worked_tiles: Some(vec![tile(5, 5), tile(4, 3)]),
            idle_citizens: Some(1),
            production_cost: None,
            food_growth_threshold: None,
            buildings: None,
            culture: None,
            culture_per_turn: None,
        };
        let city_id = city.id;
        assert!(matches!(
            citizen_command(&city, tile(5, 5)),
            Command::ArrangeCitizens { city_id: id } if id == city_id
        ));
        assert!(matches!(
            citizen_command(&city, tile(4, 3)),
            Command::LeaveTile { tile: left, .. } if left == tile(4, 3)
        ));
        assert!(matches!(
            citizen_command(&city, tile(6, 6)),
            Command::WorkTile { tile: worked, .. } if worked == tile(6, 6)
        ));
    }
}
