//! The minimap: which part of the map it shows, its tiles and the outline of the
//! main view.
//!
//! The minimap looks at the map the way the main view does, from further away. Its
//! window is a rectangle the shape of its box, around the tiles the player has
//! discovered, and grows with them until it holds the whole world. A map that wraps
//! along both axes is drawn unrolled into a band of rows (see `adjust_y_for_wrap`)
//! that comes round again sideways, so the window is cut from that band wherever the
//! discovered tiles lie, and they are drawn in the copy of the map that falls in it.

use std::collections::HashMap;

use fc3_core::protocol::PlayerView;
use fc3_core::tile::Visibility;
use fc3_core::types::{PlayerId, TileCoord};

use crate::camera::{adjust_y_for_wrap, logical_to_iso, Camera, CameraUniform};
use crate::colors::{ownership_tint, player_color, terrain_color, vegetation_tint, Srgb};
use crate::instances::{TileInstance, UIRectInstance};

/// Room left around the discovered tiles, in iso units.
const PADDING: [f32; 2] = [1.5, 0.75];

/// The least the window shows, in iso units, so that a first few tiles are not blown
/// up to fill the box.
const MIN_EXTENT: [f32; 2] = [16.0, 8.0];

/// How a map that wraps along x comes round again.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Wrap {
    /// Whether the map wraps along y too, and is drawn as a band of rows.
    band: bool,
    width: i32,
    height: i32,
    /// The place (see `place`) in the middle of the copy of the map that is drawn.
    middle: f32,
}

impl Wrap {
    /// How far round the map a tile is. In a band that is how far along its row it
    /// is drawn, in iso units; otherwise it is the tile's x.
    fn place(&self, coord: TileCoord) -> i32 {
        let (x, y) = (coord.x as i32, coord.y as i32);
        if self.band {
            x - (y - self.height * (x + y).div_euclid(self.height))
        } else {
            x
        }
    }

    /// How far it is all the way round, in the units of `place`.
    fn period(&self) -> i32 {
        if self.band {
            2 * self.width
        } else {
            self.width
        }
    }

    /// How many map widths to move a tile along x to draw it in the copy of the map
    /// around `middle`.
    fn turns(&self, coord: TileCoord) -> i32 {
        let period = self.period() as f32;
        ((self.middle - period / 2.0 - self.place(coord) as f32) / period).ceil() as i32
    }

    /// The step in iso space from one copy of the map to the next.
    fn step(&self) -> [f32; 2] {
        let width = self.width as f32;
        if self.band {
            [2.0 * width, 0.0]
        } else {
            [width, width / 2.0]
        }
    }
}

/// The middle of the shortest stretch of a ring of `period` places that holds all of
/// `places`, or None when there are none. A full ring starts at place 0.
fn middle_of_arc(places: impl Iterator<Item = i32>, period: i32) -> Option<f32> {
    let mut taken = vec![false; period.max(1) as usize];
    let mut any = None;
    for place in places {
        let place = place.rem_euclid(period) as usize;
        taken[place] = true;
        any = Some(place);
    }
    // The longest run of free places, going round once from a taken one
    let first = any?;
    let (mut gap_end, mut gap) = (0, 0);
    let mut run = 0;
    for step in 1..=taken.len() {
        let place = (first + step) % taken.len();
        if taken[place] {
            if run > gap {
                (gap_end, gap) = (place, run);
            }
            run = 0;
        } else {
            run += 1;
        }
    }
    let length = taken.len() - gap;
    Some(gap_end as f32 + (length as f32 - 1.0) / 2.0)
}

/// Where the middle of a tile is drawn, in iso space.
fn tile_center(x: f32, y: f32, map_height: f32, wrap_y: bool) -> [f32; 2] {
    let (ix, iy) = logical_to_iso(x, adjust_y_for_wrap(x, y, map_height, wrap_y));
    [ix, iy + 0.5]
}

/// The part of the map the minimap shows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MinimapWindow {
    /// The middle of the window, in iso space.
    pub center: [f32; 2],
    /// Pixels per iso unit.
    pub zoom: f32,
    map_width: f32,
    map_height: f32,
    wrap_y: bool,
    wrap: Option<Wrap>,
}

impl MinimapWindow {
    /// Choose the window for a view, for a box of the given size in pixels.
    pub fn new(view: &PlayerView, box_size: [f32; 2]) -> Self {
        let (width, height) = (view.map_width as f32, view.map_height as f32);
        let discovered = || {
            view.visible_tiles
                .iter()
                .filter(|tile| tile.visibility != Visibility::Unseen)
                .map(|tile| tile.coord)
        };

        let wrap = view.wrap_x.then(|| {
            let mut wrap = Wrap {
                band: view.wrap_y,
                width: view.map_width as i32,
                height: view.map_height as i32,
                middle: 0.0,
            };
            let places = discovered().map(|coord| wrap.place(coord));
            wrap.middle =
                middle_of_arc(places, wrap.period()).unwrap_or((wrap.period() as f32 - 1.0) / 2.0);
            wrap
        });

        // One copy of the whole map: [left, top, right, bottom]
        let world = if view.wrap_y {
            [-height, 0.0, 2.0 * width, (height + 1.0) / 2.0]
        } else {
            [-height, 0.0, width, (width + height) / 2.0]
        };

        // The discovered tiles, each in the copy of the map that is drawn
        let mut bounds: Option<[f32; 4]> = None;
        for coord in discovered() {
            let turns = wrap.map_or(0, |wrap| wrap.turns(coord)) as f32;
            let [x, y] = tile_center(
                coord.x as f32 + turns * width,
                coord.y as f32,
                height,
                view.wrap_y,
            );
            let [left, top, right, bottom] = bounds.unwrap_or([x, y, x, y]);
            bounds = Some([left.min(x), top.min(y), right.max(x), bottom.max(y)]);
        }
        // A tile reaches one unit to either side of its middle and half a unit up
        // and down
        let [left, top, right, bottom] = bounds.map_or(world, |[left, top, right, bottom]| {
            [
                left - 1.0 - PADDING[0],
                top - 0.5 - PADDING[1],
                right + 1.0 + PADDING[0],
                bottom + 0.5 + PADDING[1],
            ]
        });

        // No more than the world: all the way round it, where it wraps
        let world_size = [world[2] - world[0], world[3] - world[1]];
        let most = match wrap {
            Some(wrap) if wrap.band => [wrap.step()[0], world_size[1]],
            _ => world_size,
        };
        let extent = [
            (right - left).max(MIN_EXTENT[0]).min(most[0]),
            (bottom - top).max(MIN_EXTENT[1]).min(most[1]),
        ];
        let zoom = (box_size[0] / extent[0]).min(box_size[1] / extent[1]);

        // Keep the window on the map where the map has an edge
        let within = |center: f32, shown: f32, low: f32, high: f32| {
            if shown >= high - low {
                (low + high) / 2.0
            } else {
                center.clamp(low + shown / 2.0, high - shown / 2.0)
            }
        };
        let shown = [box_size[0] / zoom, box_size[1] / zoom];
        let mut center = [(left + right) / 2.0, (top + bottom) / 2.0];
        if wrap.is_none() {
            center[0] = within(center[0], shown[0], world[0], world[2]);
        }
        if wrap.is_none_or(|wrap| wrap.band) {
            center[1] = within(center[1], shown[1], world[1], world[3]);
        }

        MinimapWindow {
            center,
            zoom,
            map_width: width,
            map_height: height,
            wrap_y: view.wrap_y,
            wrap,
        }
    }

    /// The camera that draws the window into a box of the given size.
    pub fn camera(&self, box_size: [f32; 2]) -> CameraUniform {
        CameraUniform {
            center: self.center,
            zoom: self.zoom,
            aspect: box_size[0] / box_size[1],
            viewport_w: box_size[0],
            viewport_h: box_size[1],
            map_height: self.map_height,
            wrap_y: if self.wrap_y { 1.0 } else { 0.0 },
        }
    }

    /// The x at which to draw a tile, in the copy of the map the window looks at. A
    /// tile at the very end of that copy is drawn at the other end as well, where
    /// half of it belongs.
    fn drawn_at(&self, coord: TileCoord) -> impl Iterator<Item = f32> {
        let x = coord.x as f32;
        let map_width = self.map_width;
        let copies = match self.wrap {
            None => [Some(0), None],
            Some(wrap) => {
                let turns = wrap.turns(coord);
                let period = wrap.period() as f32;
                let from_start =
                    wrap.place(coord) as f32 + turns as f32 * period - (wrap.middle - period / 2.0);
                let other_end = if from_start < 1.0 {
                    Some(turns + 1)
                } else if from_start > period - 1.0 {
                    Some(turns - 1)
                } else {
                    None
                };
                [Some(turns), other_end]
            }
        };
        copies
            .into_iter()
            .flatten()
            .map(move |turns| x + turns as f32 * map_width)
    }
}

/// Build simplified tile instances for the minimap: flat colors, with a dot for each
/// city and each unit in sight.
pub fn build_minimap_tiles(view: &PlayerView, window: &MinimapWindow) -> Vec<TileInstance> {
    let mut instances = Vec::with_capacity(view.visible_tiles.len());

    // Build a set of unit positions and city positions for dots
    let mut unit_positions: HashMap<(u32, u32), PlayerId> = HashMap::new();
    for unit in &view.known_units {
        unit_positions
            .entry((unit.position.x, unit.position.y))
            .or_insert(unit.owner);
    }

    let mut city_positions: HashMap<(u32, u32), PlayerId> = HashMap::new();
    for city in view.own_cities.iter().chain(view.known_cities.iter()) {
        city_positions
            .entry((city.position.x, city.position.y))
            .or_insert(city.owner);
    }

    for tile in &view.visible_tiles {
        let mut color = terrain_color(tile.terrain);
        color = vegetation_tint(color, tile.vegetation);

        // Ownership tint
        if let Some(owner) = tile.owner {
            color = ownership_tint(color, owner);
        }

        // City dot: override with bright player color
        if let Some(&owner) = city_positions.get(&(tile.coord.x, tile.coord.y)) {
            color = player_color(owner).mix(Srgb::WHITE, 0.1);
        }
        // Unit dot: override with player color (cities take priority above)
        else if let Some(&owner) = unit_positions.get(&(tile.coord.x, tile.coord.y)) {
            if tile.visibility == Visibility::Visible {
                color = player_color(owner);
            }
        }

        for x in window.drawn_at(tile.coord) {
            instances.push(TileInstance {
                position: [x, tile.coord.y as f32],
                color: color.to_linear(),
                border_color: [0.0; 3],
                border_mask: 0.0,
                base_alpha: 1.0,
            });
        }
    }

    instances
}

/// The black ground of the minimap, which shows wherever the window holds no
/// discovered tile.
pub fn minimap_backdrop(box_size: [f32; 2]) -> UIRectInstance {
    UIRectInstance {
        rect: [0.0, 0.0, box_size[0], box_size[1]],
        color: [0.0, 0.0, 0.0, 1.0],
        viewport: box_size,
    }
}

/// The outline of a rectangle ([left, top, right, bottom] in pixels), a pixel wide,
/// as far as it lies inside a box of the given size.
fn outline_in_box(rect: [f32; 4], box_size: [f32; 2]) -> Vec<UIRectInstance> {
    let [left, top, right, bottom] = rect;
    let [width, height] = box_size;
    let (clipped_left, clipped_right) = (left.max(0.0), right.min(width));
    let (clipped_top, clipped_bottom) = (top.max(0.0), bottom.min(height));
    if clipped_left >= clipped_right || clipped_top >= clipped_bottom {
        return Vec::new();
    }

    let line = |rect: [f32; 4]| UIRectInstance {
        rect,
        color: [1.0, 1.0, 1.0, 0.8],
        viewport: box_size,
    };
    let mut lines = Vec::with_capacity(4);
    for y in [top, bottom - 1.0] {
        if (0.0..=height - 1.0).contains(&y) {
            lines.push(line([clipped_left, y, clipped_right - clipped_left, 1.0]));
        }
    }
    for x in [left, right - 1.0] {
        if (0.0..=width - 1.0).contains(&x) {
            lines.push(line([x, clipped_top, 1.0, clipped_bottom - clipped_top]));
        }
    }
    lines
}

/// Build the outline of what the main camera shows, as line segments over the
/// minimap. Where the map wraps the outline comes round again with it, so a view
/// across the edge of the window shows at both ends.
pub fn build_minimap_viewport_indicator(
    camera: &Camera,
    window: &MinimapWindow,
    box_size: [f32; 2],
) -> Vec<UIRectInstance> {
    let half = [
        camera.viewport_width / (2.0 * camera.zoom),
        camera.viewport_height / (2.0 * camera.zoom),
    ];
    let to_pixels =
        |iso: f32, axis: usize| (iso - window.center[axis]) * window.zoom + box_size[axis] / 2.0;
    let outline_around = |center: [f32; 2]| {
        outline_in_box(
            [
                to_pixels(center[0] - half[0], 0),
                to_pixels(center[1] - half[1], 1),
                to_pixels(center[0] + half[0], 0),
                to_pixels(center[1] + half[1], 1),
            ],
            box_size,
        )
    };

    let center = [camera.center_x, camera.center_y];
    let Some(step) = window.wrap.map(|wrap| wrap.step()) else {
        return outline_around(center);
    };
    // The copy of the main view nearest the middle of the window, and the ones
    // either side of it
    let apart = [window.center[0] - center[0], window.center[1] - center[1]];
    let nearest = ((apart[0] * step[0] + apart[1] * step[1])
        / (step[0] * step[0] + step[1] * step[1]))
        .round();
    [-1.0, 0.0, 1.0]
        .into_iter()
        .flat_map(|turn| {
            let turns = nearest + turn;
            outline_around([center[0] + turns * step[0], center[1] + turns * step[1]])
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use fc3_core::protocol::TileSnapshot;
    use fc3_core::tile::{Terrain, Vegetation};

    const BOX: [f32; 2] = [200.0, 100.0];

    fn view(size: (u32, u32), wrap: (bool, bool), discovered: &[(u32, u32)]) -> PlayerView {
        PlayerView {
            player: PlayerId(0),
            turn: 1,
            year: 1,
            date: String::new(),
            gold: 0,
            science: 0,
            culture: 0,
            researching: None,
            researching_name: None,
            researched_techs: Vec::new(),
            science_per_turn: 0,
            gold_per_turn: 0,
            unit_support: Default::default(),
            research_turns_left: None,
            government: None,
            government_name: None,
            civilization: None,
            civ_adjective: None,
            civ_name: None,
            civ_noun: None,
            map_width: size.0,
            map_height: size.1,
            wrap_x: wrap.0,
            wrap_y: wrap.1,
            visible_tiles: discovered
                .iter()
                .map(|&(x, y)| TileSnapshot {
                    coord: TileCoord { x, y },
                    terrain: Terrain::Grassland,
                    vegetation: Vegetation::None,
                    improvement: None,
                    road_level: 0,
                    river_edges: 0,
                    owner: None,
                    visibility: Visibility::Visible,
                })
                .collect(),
            fringe_tiles: Vec::new(),
            known_units: Vec::new(),
            own_cities: Vec::new(),
            known_cities: Vec::new(),
        }
    }

    fn whole_map(size: (u32, u32)) -> Vec<(u32, u32)> {
        (0..size.1)
            .flat_map(|y| (0..size.0).map(move |x| (x, y)))
            .collect()
    }

    /// Where the minimap draws each tile of a view, in pixels of its box.
    fn drawn(view: &PlayerView, window: &MinimapWindow) -> Vec<[f32; 2]> {
        build_minimap_tiles(view, window)
            .iter()
            .map(|tile| {
                let [x, y] = tile_center(
                    tile.position[0],
                    tile.position[1],
                    view.map_height as f32,
                    view.wrap_y,
                );
                [
                    (x - window.center[0]) * window.zoom + BOX[0] / 2.0,
                    (y - window.center[1]) * window.zoom + BOX[1] / 2.0,
                ]
            })
            .collect()
    }

    #[test]
    fn test_middle_of_arc_goes_round_the_shorter_way() {
        assert_eq!(middle_of_arc([3, 4, 5].into_iter(), 20), Some(4.0));
        // Across the end of the ring: 18, 19, 0, 1
        assert_eq!(middle_of_arc([0, 1, 18, 19].into_iter(), 20), Some(19.5));
        assert_eq!(middle_of_arc([7].into_iter(), 20), Some(7.0));
        assert_eq!(middle_of_arc(0..20, 20), Some(9.5));
        assert_eq!(middle_of_arc(std::iter::empty(), 20), None);
    }

    #[test]
    fn test_window_holds_the_discovered_tiles_with_room_to_spare() {
        let view = view(
            (40, 40),
            (true, true),
            &[(10, 10), (11, 10), (10, 11), (14, 12)],
        );
        let window = MinimapWindow::new(&view, BOX);
        for [x, y] in drawn(&view, &window) {
            assert!((10.0..=190.0).contains(&x), "x {x}");
            assert!((5.0..=95.0).contains(&y), "y {y}");
        }
    }

    #[test]
    fn test_tiles_either_side_of_the_seam_are_drawn_side_by_side() {
        // Along one row of the band: (39, 1), (0, 0) and (1, 39) are neighbors across
        // both seams of a 40 by 40 map
        let across = view((40, 40), (true, true), &[(39, 1), (0, 0), (1, 39)]);
        let window = MinimapWindow::new(&across, BOX);
        let drawn = drawn(&across, &window);
        let tile = 2.0 * window.zoom;
        assert_eq!(drawn.len(), 3);
        assert!((drawn[1][0] - drawn[0][0] - tile).abs() < 0.01, "{drawn:?}");
        assert!((drawn[2][0] - drawn[1][0] - tile).abs() < 0.01, "{drawn:?}");
        assert!(drawn.iter().all(|at| at[1] == drawn[0][1]));

        // And the window is as close as around three tiles in the middle of the map
        let inland = view((40, 40), (true, true), &[(19, 21), (20, 20), (21, 19)]);
        assert_eq!(MinimapWindow::new(&inland, BOX).zoom, window.zoom);
    }

    #[test]
    fn test_seam_of_a_map_that_wraps_along_x_only() {
        let across = view((40, 30), (true, false), &[(39, 5), (0, 5)]);
        let window = MinimapWindow::new(&across, BOX);
        let drawn = drawn(&across, &window);
        // Neighbors along x are one iso unit apart sideways and half a unit down
        assert!((drawn[1][0] - drawn[0][0] - window.zoom).abs() < 0.01);
        assert!((drawn[1][1] - drawn[0][1] - window.zoom / 2.0).abs() < 0.01);
    }

    #[test]
    fn test_whole_wrapped_world_fills_the_box_from_side_to_side() {
        let size = (40, 40);
        let view = view(size, (true, true), &whole_map(size));
        let window = MinimapWindow::new(&view, BOX);
        // The band is 80 iso units round and 20 high: the box's width decides
        assert_eq!(window.zoom, 200.0 / 80.0);

        // Every row reaches both sides of the box, and nothing is drawn far outside
        let drawn = drawn(&view, &window);
        let tile = 2.0 * window.zoom;
        let mut rows: Vec<i32> = drawn.iter().map(|at| at[1].round() as i32).collect();
        rows.sort();
        rows.dedup();
        assert_eq!(rows.len(), 40);
        for row in rows {
            let xs = || {
                drawn
                    .iter()
                    .filter(|at| at[1].round() as i32 == row)
                    .map(|at| at[0])
            };
            let (first, last) = (xs().fold(f32::MAX, f32::min), xs().fold(f32::MIN, f32::max));
            assert!(
                first <= tile / 2.0 && first > -tile,
                "row {row} starts at {first}"
            );
            assert!(
                last >= BOX[0] - tile / 2.0 && last < BOX[0] + tile,
                "row {row} ends at {last}"
            );
        }
        // In the middle of the box, top to bottom
        let top = drawn.iter().map(|at| at[1]).fold(f32::MAX, f32::min);
        let bottom = drawn.iter().map(|at| at[1]).fold(f32::MIN, f32::max);
        assert!((top + bottom - BOX[1]).abs() < 0.01);
        assert!(top > 0.0 && bottom < BOX[1]);
    }

    #[test]
    fn test_window_grows_with_what_is_discovered_and_never_past_the_world() {
        let size = (40, 40);
        let few = MinimapWindow::new(&view(size, (true, true), &[(5, 5), (6, 5)]), BOX);
        let more = MinimapWindow::new(&view(size, (true, true), &[(5, 5), (25, 5)]), BOX);
        let all = MinimapWindow::new(&view(size, (true, true), &whole_map(size)), BOX);
        assert!(few.zoom > more.zoom && more.zoom > all.zoom);
        // Nothing discovered: the whole world
        let none = MinimapWindow::new(&view(size, (true, true), &[]), BOX);
        assert_eq!(none.zoom, all.zoom);
    }

    #[test]
    fn test_window_stays_on_a_map_with_edges() {
        // A tile in the north corner of a map that does not wrap
        let view = view((40, 40), (false, false), &[(0, 0)]);
        let window = MinimapWindow::new(&view, BOX);
        let top = window.center[1] - BOX[1] / 2.0 / window.zoom;
        assert_eq!(top, 0.0);
        assert_eq!(drawn(&view, &window).len(), 1);
    }

    fn camera_at(x: f32, y: f32) -> Camera {
        let mut camera = Camera::new(40.0, 40.0, 640.0, 320.0, true, true);
        camera.center_x = x;
        camera.center_y = y;
        camera
    }

    #[test]
    fn test_main_view_is_outlined_where_it_lies_in_the_window() {
        let size = (40, 40);
        let view = view(size, (true, true), &whole_map(size));
        let window = MinimapWindow::new(&view, BOX);
        // The main view is 10 by 5 iso units: 25 by 12.5 pixels of the minimap
        let lines = build_minimap_viewport_indicator(
            &camera_at(window.center[0], window.center[1]),
            &window,
            BOX,
        );
        assert_eq!(lines.len(), 4);
        assert_eq!(lines[0].rect, [87.5, 43.75, 25.0, 1.0]);
        assert_eq!(lines[2].rect, [87.5, 43.75, 1.0, 12.5]);
    }

    #[test]
    fn test_main_view_across_the_seam_is_outlined_at_both_ends() {
        let size = (40, 40);
        let view = view(size, (true, true), &whole_map(size));
        let window = MinimapWindow::new(&view, BOX);
        // Centered on the left end of the window, a whole number of turns away
        let camera = camera_at(window.center[0] - 40.0 + 3.0 * 80.0, window.center[1]);
        let lines = build_minimap_viewport_indicator(&camera, &window, BOX);
        let lefts: Vec<f32> = lines.iter().map(|line| line.rect[0]).collect();
        // The right half of the outline at the left end, the left half at the right
        assert!(lefts.contains(&0.0) && lefts.contains(&187.5), "{lefts:?}");
        assert!(lines
            .iter()
            .all(|line| line.rect[0] >= 0.0 && line.rect[0] + line.rect[2] <= BOX[0]));
    }

    #[test]
    fn test_outline_outside_the_box_is_left_out() {
        assert!(outline_in_box([250.0, 10.0, 300.0, 40.0], BOX).is_empty());
        // Larger than the box all round: no edge shows
        assert!(outline_in_box([-10.0, -10.0, 300.0, 200.0], BOX).is_empty());
        // Hanging off the right: top, bottom and left edges, cut at the box
        let lines = outline_in_box([150.0, 10.0, 250.0, 40.0], BOX);
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0].rect, [150.0, 10.0, 50.0, 1.0]);
    }
}
