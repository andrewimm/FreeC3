//! The city screen as an install's art lays it out: a sheet of parchment with a hole
//! through which the map around the city shows, and on the parchment the citizens,
//! what the city has in store and what it makes each turn.
//!
//! Everything here is placement. The sheet is measured in its own pixels and
//! stretched over the window; what stands on it keeps its shape.

use fc3_core::protocol::CitySnapshot;
use fc3_core::types::TileCoord;

use crate::camera::Camera;
use crate::city_view::{CityMapLayout, CityViewData};

/// The sheets the screen is drawn from, each a file under `Art/`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sheet {
    Background,
    Icons,
    Buttons,
    Heads,
}

impl Sheet {
    pub const ALL: [Sheet; 4] = [
        Sheet::Background,
        Sheet::Icons,
        Sheet::Buttons,
        Sheet::Heads,
    ];

    pub fn path(self) -> &'static str {
        match self {
            Sheet::Background => "city screen/background.pcx",
            Sheet::Icons => "city screen/CityIcons.pcx",
            Sheet::Buttons => "city screen/XandView.pcx",
            Sheet::Heads => "SmallHeads/popHeads.pcx",
        }
    }
}

/// The icons of `CityIcons.pcx` that are drawn, by their place in its one row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Icon {
    Commerce = 2,
    Shield = 4,
    Food = 6,
    /// A shield or a loaf still to come
    NoShield = 8,
    NoFood = 9,
    /// The small ones that stand on a worked tile
    TileShield = 13,
    TileCommerce = 14,
    TileFood = 15,
}

/// The icons are 30 pixels square, a pixel apart and a pixel from the sheet's edge.
const ICON: f32 = 30.0;

impl Icon {
    fn source(self) -> [f32; 4] {
        [1.0 + (self as u32 as f32) * (ICON + 1.0), 1.0, ICON, ICON]
    }
}

/// The heads are 49 pixels square, in cells of 50 with a line on their left and top.
/// Five peoples' men and then their women make the ten columns; the first row is
/// the content citizens of the earliest age.
const HEAD: f32 = 49.0;
/// Which people's heads the citizens wear. The rules say nothing of peoples yet.
const PEOPLE: usize = 2;
/// The row of entertainers, one a column for each age, men and then women.
const ENTERTAINERS: usize = 16;

fn head_source(column: usize, row: usize) -> [f32; 4] {
    [
        1.0 + column as f32 * (HEAD + 1.0),
        1.0 + row as f32 * (HEAD + 1.0),
        HEAD,
        HEAD,
    ]
}

/// The background is 1024 by 768, and the map shows through rows 92 to 507 of it.
const SHEET: [f32; 2] = [1024.0, 768.0];
const MAP: [f32; 4] = [0.0, 92.0, 1024.0, 416.0];
/// The close button of `XandView.pcx`, and where that sheet says it goes.
const CLOSE_SOURCE: [f32; 4] = [1.0, 45.0, 36.0, 44.0];
const CLOSE: [f32; 2] = [956.0, 22.0];
/// The panes and arrows drawn on the background.
const HINT: [f32; 4] = [10.0, 10.0, 286.0, 76.0];
const CITIZENS: [f32; 4] = [309.0, 0.0, 394.0, 90.0];
const SIZE: [f32; 4] = [718.0, 37.0, 110.0, 18.0];
const FOOD_BOX: [f32; 4] = [0.0, 508.0, 155.0, 260.0];
const PRODUCTION_BOX: [f32; 4] = [155.0, 508.0, 127.0, 207.0];
const SHIELD_ARROW: [f32; 4] = [292.0, 522.0, 566.0, 26.0];
const FOOD_ARROW: [f32; 4] = [292.0, 570.0, 474.0, 24.0];
const COMMERCE_ARROW: [f32; 4] = [292.0, 626.0, 380.0, 20.0];
const NOTE: [f32; 4] = [162.0, 722.0, 600.0, 40.0];
const BUILDINGS: [f32; 4] = [906.0, 562.0, 114.0, 200.0];

const INK: [u8; 3] = [66, 44, 22];
const FAINT_INK: [u8; 3] = [120, 96, 62];
const RED_INK: [u8; 3] = [168, 32, 20];

/// A piece of a sheet at a place in the window, both as x, y, width and height.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sprite {
    pub sheet: Sheet,
    pub source: [f32; 4],
    pub rect: [f32; 4],
}

/// A line of text in a box of the window.
#[derive(Debug, Clone, PartialEq)]
pub struct Text {
    pub text: String,
    pub size: f32,
    pub rect: [f32; 4],
    pub color: [u8; 3],
    pub centered: bool,
}

/// How the sheet lies over a window.
#[derive(Debug, Clone, Copy)]
pub struct CityScreen {
    /// Window pixels to a pixel of the sheet, across and down
    stretch: [f32; 2],
    /// How many times their own size the icons, heads and buttons are drawn: a
    /// whole number, so that they stay sharp
    detail: f32,
    /// What the sizes of text are multiplied by
    text: f32,
}

impl CityScreen {
    pub fn new([width, height]: [f32; 2]) -> Self {
        let stretch = [width / SHEET[0], height / SHEET[1]];
        let least = stretch[0].min(stretch[1]);
        CityScreen {
            stretch,
            detail: least.floor().max(1.0),
            text: least.clamp(0.75, 2.0),
        }
    }

    /// A rectangle of the sheet, in the window.
    fn place(&self, [x, y, w, h]: [f32; 4]) -> [f32; 4] {
        let [sx, sy] = self.stretch;
        [
            (x * sx).round(),
            (y * sy).round(),
            (w * sx).round(),
            (h * sy).round(),
        ]
    }

    /// The part of the window the map shows through.
    pub fn map_rect(&self) -> [f32; 4] {
        self.place(MAP)
    }

    /// Where the tiles around the city are: the city in the middle of the hole, at
    /// the size the terrain is drawn at if the hole has room for the city's reach.
    pub fn map_layout(&self, city: TileCoord, camera: &Camera) -> CityMapLayout {
        let [x, y, w, h] = self.map_rect();
        // A city reaches two tiles each way, which is four and a half iso units
        // of height with a margin
        let scale = (64.0 * self.detail).min(h / 4.5);
        CityMapLayout::new(city, [x + w / 2.0, y + h / 2.0], scale, camera)
    }

    pub fn close_button(&self) -> [f32; 4] {
        let [x, y, _, _] = self.place([CLOSE[0], CLOSE[1], 0.0, 0.0]);
        [
            x,
            y,
            CLOSE_SOURCE[2] * self.detail,
            CLOSE_SOURCE[3] * self.detail,
        ]
    }

    /// The pane that shows what the city is making; a click on it changes that.
    pub fn production_box(&self) -> [f32; 4] {
        self.place(PRODUCTION_BOX)
    }

    fn text(&self, text: impl Into<String>, size: f32, area: [f32; 4], color: [u8; 3]) -> Text {
        Text {
            text: text.into(),
            size: (size * self.text).round(),
            rect: self.place(area),
            color,
            centered: true,
        }
    }
}

/// Whether a point of the window is in a rectangle of it.
pub fn contains([x, y, w, h]: [f32; 4], [px, py]: [f32; 2]) -> bool {
    (x..x + w).contains(&px) && (y..y + h).contains(&py)
}

/// How far apart `count` things of `size` stand in `room`: `apart` if that fits, and
/// otherwise as close as it takes, each over the one before.
fn step(count: usize, size: f32, room: f32, apart: f32) -> f32 {
    if count < 2 {
        return 0.0;
    }
    apart.min((room - size) / (count - 1) as f32).max(0.0)
}

/// Icons side by side around the middle of `area`.
fn row_of(icons: &[Icon], area: [f32; 4], apart: f32, detail: f32, centered: bool) -> Vec<Sprite> {
    let size = ICON * detail;
    let [x, y, w, h] = area;
    let step = step(icons.len(), size, w, apart * detail);
    let width = step * icons.len().saturating_sub(1) as f32 + size;
    let left = if centered { x + (w - width) / 2.0 } else { x };
    let top = y + (h - size) / 2.0;
    icons
        .iter()
        .enumerate()
        .map(|(index, icon)| Sprite {
            sheet: Sheet::Icons,
            source: icon.source(),
            rect: [
                (left + index as f32 * step).round(),
                top.round(),
                size,
                size,
            ],
        })
        .collect()
}

/// A store: `slots` places in rows of ten or more, in at most ten rows, of which the
/// first `filled` hold something.
fn store_of(
    filled: i32,
    slots: i32,
    (full, empty): (Icon, Icon),
    area: [f32; 4],
    detail: f32,
) -> Vec<Sprite> {
    let filled = filled.max(0) as usize;
    let slots = (slots.max(0) as usize).max(filled);
    let columns = slots.div_ceil(10).max(10);
    let rows = slots.div_ceil(columns);
    let size = ICON * detail;
    let [x, y, w, h] = area;
    let across = step(columns, size, w, 13.0 * detail);
    let down = step(rows, size, h, 17.0 * detail);
    let left = x + (w - (across * (columns - 1) as f32 + size)) / 2.0;
    (0..slots)
        .map(|slot| Sprite {
            sheet: Sheet::Icons,
            source: if slot < filled { full } else { empty }.source(),
            rect: [
                (left + (slot % columns) as f32 * across).round(),
                (y + (slot / columns) as f32 * down).round(),
                size,
                size,
            ],
        })
        .collect()
}

/// The heads of the citizens, those at work first and then those with nothing to do.
fn citizens_of(city: &CitySnapshot, area: [f32; 4], detail: f32) -> Vec<Sprite> {
    let citizens = city.population.max(0) as usize;
    let idle = (city.idle_citizens.unwrap_or(0).max(0) as usize).min(citizens);
    let size = HEAD * detail;
    let [x, y, w, h] = area;
    let step = step(citizens, size, w, size);
    let left = x + (w - (step * citizens.saturating_sub(1) as f32 + size)) / 2.0;
    (0..citizens)
        .map(|citizen| {
            // Men and women by turns
            let woman = 5 * (citizen % 2);
            let source = match citizen < citizens - idle {
                true => head_source(PEOPLE + woman, 0),
                false => head_source(woman, ENTERTAINERS),
            };
            Sprite {
                sheet: Sheet::Heads,
                source,
                rect: [
                    (left + citizen as f32 * step).round(),
                    (y + h - size).round(),
                    size,
                    size,
                ],
            }
        })
        .collect()
}

fn icons_of(count: i32, icon: Icon) -> Vec<Icon> {
    vec![icon; count.max(0) as usize]
}

/// How many turns until `stock` reaches `goal` at `rate` a turn, if it ever does.
fn turns_until(stock: i32, goal: i32, rate: i32) -> Option<i32> {
    (rate > 0 && goal > 0).then(|| ((goal - stock).max(0) + rate - 1) / rate)
}

fn in_turns(turns: i32) -> String {
    match turns {
        1 => "1 turn".to_string(),
        turns => format!("{turns} turns"),
    }
}

/// Everything on the screen but the map behind it, from the back to the front.
pub fn draw(
    screen: &CityScreen,
    data: &CityViewData,
    map: &CityMapLayout,
) -> (Vec<Sprite>, Vec<Text>) {
    let city = &data.city;
    let detail = screen.detail;
    let mut sprites = vec![
        Sprite {
            sheet: Sheet::Background,
            source: [0.0, 0.0, SHEET[0], SHEET[1]],
            rect: screen.place([0.0, 0.0, SHEET[0], SHEET[1]]),
        },
        Sprite {
            sheet: Sheet::Buttons,
            source: CLOSE_SOURCE,
            rect: screen.close_button(),
        },
    ];
    let mut texts = Vec::new();

    // What each worked tile yields, on the tile
    let hole = screen.map_rect();
    for &(tile, food, shields, commerce) in &data.tile_yields {
        let [x, y] = map.screen_of(tile);
        if !contains(hole, [x, y]) {
            continue;
        }
        let icons = [
            icons_of(food, Icon::TileFood),
            icons_of(shields, Icon::TileShield),
            icons_of(commerce, Icon::TileCommerce),
        ]
        .concat();
        // Most of the width of the tile, which is two iso units
        let room = 1.5 * map.scale;
        let area = [x - room / 2.0, y, room, 0.0];
        sprites.extend(row_of(&icons, area, 14.0, detail, true));
    }

    // The citizens under the city's name
    let [x, y, w, h] = CITIZENS;
    texts.push(screen.text(city.name.clone(), 19.0, [x, 5.0, w, 26.0], INK));
    sprites.extend(citizens_of(city, screen.place([x, y, w, h - 3.0]), detail));
    texts.push(screen.text(format!("Size {}", city.population), 12.0, SIZE, INK));

    let hint = match city.idle_citizens.unwrap_or(0) {
        0 => String::new(),
        1 => "One citizen has nothing to do.\n".to_string(),
        idle => format!("{idle} citizens have nothing to do.\n"),
    } + "Click a tile to take its citizen off it, or to put one to work there. \
         Click the city to let the citizens find their own work.";
    texts.push(Text {
        centered: false,
        ..screen.text(hint, 12.0, HINT, FAINT_INK)
    });

    // What is in store
    let food_rate = city.food_per_turn.unwrap_or(0);
    let food = city.food_stockpile.unwrap_or(0);
    let food_goal = city.food_growth_threshold.unwrap_or(0);
    let [x, y, w, _] = FOOD_BOX;
    texts.push(screen.text("Food", 15.0, [x, y + 8.0, w, 20.0], INK));
    sprites.extend(store_of(
        food,
        food_goal,
        (Icon::Food, Icon::NoFood),
        screen.place([x + 10.0, y + 34.0, w - 20.0, 170.0]),
        detail,
    ));
    let growth = match turns_until(food, food_goal, food_rate) {
        Some(turns) => format!("Grows in {}", in_turns(turns)),
        None if food_rate < 0 => "Starving".to_string(),
        None => "Not growing".to_string(),
    };
    texts.push(screen.text(growth, 13.0, [x, y + 228.0, w, 18.0], INK));

    let shield_rate = city.shields_per_turn.unwrap_or(0);
    let shields = city.shield_stockpile.unwrap_or(0);
    let cost = city.production_cost.unwrap_or(0);
    let [x, y, w, h] = PRODUCTION_BOX;
    let making = city.producing.as_deref().unwrap_or("Nothing");
    texts.push(screen.text(making, 15.0, [x, y + 8.0, w, 20.0], INK));
    sprites.extend(store_of(
        shields,
        cost,
        (Icon::Shield, Icon::NoShield),
        screen.place([x + 8.0, y + 34.0, w - 16.0, 118.0]),
        detail,
    ));
    let done = match (
        city.producing.is_some(),
        turns_until(shields, cost, shield_rate),
    ) {
        (true, Some(turns)) => format!("Done in {}", in_turns(turns)),
        _ => String::new(),
    };
    texts.push(screen.text(done, 13.0, [x, y + h - 44.0, w, 18.0], INK));
    texts.push(screen.text(
        "Click to change",
        11.0,
        [x, y + h - 24.0, w, 16.0],
        FAINT_INK,
    ));

    // What a turn brings
    for (rate, icon, arrow) in [
        (shield_rate, Icon::Shield, SHIELD_ARROW),
        (food_rate, Icon::Food, FOOD_ARROW),
        (
            city.commerce_per_turn.unwrap_or(0),
            Icon::Commerce,
            COMMERCE_ARROW,
        ),
    ] {
        let [x, y, w, h] = arrow;
        // The number stands at the head of the arrow
        let count = [x, y, 34.0, h];
        texts.push(screen.text(format!("{rate:+}"), 14.0, count, INK));
        let icons = icons_of(rate, icon);
        let area = screen.place([x + 36.0, y, w - 36.0, h]);
        sprites.extend(row_of(&icons, area, 20.0, detail, false));
    }

    // What has been built
    let [x, y, w, _] = BUILDINGS;
    texts.push(screen.text(culture_line(city), 12.0, [x, y, w, 16.0], INK));
    let y = y + 24.0;
    texts.push(screen.text("Improvements", 12.0, [x, y, w, 16.0], INK));
    let buildings = city.buildings.as_deref().unwrap_or_default();
    for (line, name) in buildings.iter().enumerate() {
        let area = [x, y + 20.0 + line as f32 * 16.0, w, 16.0];
        texts.push(screen.text(name.clone(), 12.0, area, INK));
    }
    if buildings.is_empty() {
        texts.push(screen.text("none yet", 12.0, [x, y + 20.0, w, 16.0], FAINT_INK));
    }

    // Why the last order was not carried out
    if let Some(message) = &data.message {
        texts.push(screen.text(message.clone(), 14.0, NOTE, RED_INK));
    }

    (sprites, texts)
}

/// The culture a city has gathered and what a turn adds to it, as "Culture 12 (+2)".
fn culture_line(city: &CitySnapshot) -> String {
    let culture = city.culture.unwrap_or(0);
    let rate = city.culture_per_turn.unwrap_or(0);
    format!("Culture {culture} ({rate:+})")
}

#[cfg(test)]
mod tests {
    use super::*;
    use fc3_core::id::CityId;
    use fc3_core::types::PlayerId;

    fn tile(x: u32, y: u32) -> TileCoord {
        TileCoord { x, y }
    }

    fn camera() -> Camera {
        Camera::new(40.0, 40.0, 1024.0, 768.0, false, false)
    }

    fn city() -> CitySnapshot {
        CitySnapshot {
            id: CityId {
                index: 0,
                generation: 0,
            },
            name: "Ur".to_string(),
            owner: PlayerId(0),
            position: tile(10, 10),
            population: 3,
            food_stockpile: Some(5),
            food_per_turn: Some(3),
            shield_stockpile: Some(4),
            shields_per_turn: Some(2),
            commerce_per_turn: Some(1),
            producing: Some("warrior".to_string()),
            worked_tiles: Some(vec![tile(10, 10), tile(11, 10), tile(9, 9)]),
            idle_citizens: Some(1),
            production_cost: Some(10),
            food_growth_threshold: Some(20),
            buildings: Some(vec!["palace".to_string()]),
            culture: Some(12),
            culture_per_turn: Some(2),
        }
    }

    fn data() -> CityViewData {
        CityViewData {
            city: city(),
            tile_yields: vec![(tile(10, 10), 2, 1, 1), (tile(11, 10), 2, 0, 0)],
            tile_snapshots: Vec::new(),
            message: None,
        }
    }

    fn drawn(window: [f32; 2], data: &CityViewData) -> (Vec<Sprite>, Vec<Text>) {
        let screen = CityScreen::new(window);
        let map = screen.map_layout(data.city.position, &camera());
        draw(&screen, data, &map)
    }

    fn count(sprites: &[Sprite], icon: Icon) -> usize {
        sprites
            .iter()
            .filter(|sprite| sprite.sheet == Sheet::Icons && sprite.source == icon.source())
            .count()
    }

    #[test]
    fn test_sheet_covers_the_window_and_the_city_is_in_the_middle_of_its_hole() {
        let screen = CityScreen::new([1024.0, 768.0]);
        assert_eq!(screen.map_rect(), [0.0, 92.0, 1024.0, 416.0]);
        let map = screen.map_layout(tile(10, 10), &camera());
        assert_eq!(map.center, [512.0, 300.0]);
        // The terrain's own size: a tile 128 pixels wide
        assert_eq!(map.scale, 64.0);

        let (sprites, _) = drawn([1280.0, 720.0], &data());
        assert_eq!(sprites[0].sheet, Sheet::Background);
        assert_eq!(sprites[0].rect, [0.0, 0.0, 1280.0, 720.0]);
    }

    #[test]
    fn test_map_shrinks_when_the_hole_is_too_low_for_the_citys_reach() {
        let screen = CityScreen::new([640.0, 384.0]);
        let map = screen.map_layout(tile(10, 10), &camera());
        assert!(map.scale < 64.0);
        let [_, _, _, hole] = screen.map_rect();
        assert!(4.0 * map.scale <= hole);
    }

    #[test]
    fn test_icons_and_buttons_keep_their_shape_in_a_stretched_window() {
        let (sprites, _) = drawn([1280.0, 720.0], &data());
        for sprite in sprites.iter().filter(|s| s.sheet != Sheet::Background) {
            assert_eq!(sprite.rect[2], sprite.source[2], "{sprite:?}");
            assert_eq!(sprite.rect[3], sprite.source[3], "{sprite:?}");
        }
        // And in a window twice the size of the sheet they are twice their size
        let (sprites, _) = drawn([2048.0, 1536.0], &data());
        let close = sprites.iter().find(|s| s.sheet == Sheet::Buttons).unwrap();
        assert_eq!(close.rect, [1912.0, 44.0, 72.0, 88.0]);
    }

    #[test]
    fn test_stores_show_what_is_in_them_and_what_is_still_to_come() {
        let (sprites, _) = drawn([1024.0, 768.0], &data());
        // 5 of 20 food and 3 a turn; 4 of 10 shields and 2 a turn
        assert_eq!(count(&sprites, Icon::Food), 5 + 3);
        assert_eq!(count(&sprites, Icon::NoFood), 15);
        assert_eq!(count(&sprites, Icon::Shield), 4 + 2);
        assert_eq!(count(&sprites, Icon::NoShield), 6);
        assert_eq!(count(&sprites, Icon::Commerce), 1);
    }

    #[test]
    fn test_worked_tiles_carry_what_they_yield() {
        let (sprites, _) = drawn([1024.0, 768.0], &data());
        assert_eq!(count(&sprites, Icon::TileFood), 4);
        assert_eq!(count(&sprites, Icon::TileShield), 1);
        assert_eq!(count(&sprites, Icon::TileCommerce), 1);

        // Those of the city's own tile are around the middle of the hole
        let center: Vec<&Sprite> = sprites
            .iter()
            .filter(|s| s.sheet == Sheet::Icons && s.rect[1] == 300.0 - ICON / 2.0)
            .collect();
        assert_eq!(center.len(), 4);
        let left = center.first().unwrap().rect[0];
        let right = center.last().unwrap().rect[0] + ICON;
        assert_eq!((left + right) / 2.0, 512.0);
    }

    #[test]
    fn test_every_citizen_has_a_head_and_the_idle_ones_are_told_apart() {
        let (sprites, _) = drawn([1024.0, 768.0], &data());
        let heads: Vec<&Sprite> = sprites.iter().filter(|s| s.sheet == Sheet::Heads).collect();
        assert_eq!(heads.len(), 3);
        let rows: Vec<f32> = heads.iter().map(|head| head.source[1]).collect();
        assert_eq!(rows, [1.0, 1.0, 1.0 + 16.0 * 50.0]);
        // Side by side, inside their pane
        assert!(heads[0].rect[0] < heads[1].rect[0] && heads[1].rect[0] < heads[2].rect[0]);
        assert!(heads[2].rect[1] + heads[2].rect[3] <= 90.0);
    }

    #[test]
    fn test_crowd_of_citizens_stays_inside_its_pane() {
        let mut data = data();
        data.city.population = 30;
        let (sprites, _) = drawn([1024.0, 768.0], &data);
        let heads: Vec<&Sprite> = sprites.iter().filter(|s| s.sheet == Sheet::Heads).collect();
        assert_eq!(heads.len(), 30);
        assert!(heads[0].rect[0] >= CITIZENS[0]);
        let last = heads[29].rect;
        assert!(last[0] + last[2] <= CITIZENS[0] + CITIZENS[2] + 1.0);
    }

    #[test]
    fn test_large_store_stays_inside_its_pane() {
        let area = [100.0, 100.0, 111.0, 118.0];
        let wonder = store_of(120, 400, (Icon::Shield, Icon::NoShield), area, 1.0);
        assert_eq!(wonder.len(), 400);
        for sprite in &wonder {
            let [x, y, w, h] = sprite.rect;
            assert!(x >= 100.0 && x + w <= 211.0, "{sprite:?}");
            assert!(y >= 100.0 && y + h <= 218.0, "{sprite:?}");
        }
        // More in store than was asked for is still all shown
        let over = store_of(12, 10, (Icon::Shield, Icon::NoShield), area, 1.0);
        assert_eq!(count(&over, Icon::Shield), 12);
    }

    #[test]
    fn test_texts_say_when_the_city_grows_and_finishes() {
        let (_, texts) = drawn([1024.0, 768.0], &data());
        let says = |wanted: &str| texts.iter().any(|text| text.text == wanted);
        assert!(says("Ur"));
        assert!(says("Size 3"));
        assert!(says("Grows in 5 turns"));
        assert!(says("warrior"));
        assert!(says("Done in 3 turns"));
        assert!(says("palace"));
        assert!(says("Culture 12 (+2)"));
        assert!(texts
            .iter()
            .any(|text| text.text.starts_with("One citizen has nothing to do")));

        let mut data = data();
        data.city.food_per_turn = Some(-1);
        data.message = Some("no citizen is free".to_string());
        let (_, texts) = drawn([1024.0, 768.0], &data);
        assert!(texts.iter().any(|text| text.text == "Starving"));
        assert!(texts.iter().any(|text| text.text == "no citizen is free"));
    }

    #[test]
    fn test_point_is_in_a_rectangle_up_to_its_far_edges() {
        let rect = [10.0, 20.0, 30.0, 40.0];
        assert!(contains(rect, [10.0, 20.0]));
        assert!(contains(rect, [39.0, 59.0]));
        assert!(!contains(rect, [40.0, 30.0]));
        assert!(!contains(rect, [20.0, 60.0]));
    }
}
