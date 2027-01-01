//! The city screen as an install's art lays it out: a sheet of parchment with a hole
//! through which the map around the city shows, and on the parchment the citizens,
//! what the city has in store and what it makes each turn.
//!
//! Everything here is placement. The sheet is measured in its own pixels and
//! stretched over the window; what stands on it keeps its shape.

use fc3_core::city::ProductionItem;
use fc3_core::protocol::{CitySnapshot, ProductionOption};
use fc3_core::types::TileCoord;

use crate::camera::Camera;
use crate::city_view::{CityMapLayout, CityViewData};
use crate::ui_layer::PopupMenu;

/// The sheets the screen is drawn from, each a file under `Art/`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sheet {
    Background,
    Icons,
    Buttons,
    Heads,
    ProductionButton,
    QueueBox,
    QueueBar,
    UnitIcons,
    BuildingIcons,
    BuildingPictures,
}

impl Sheet {
    pub const ALL: [Sheet; 10] = [
        Sheet::Background,
        Sheet::Icons,
        Sheet::Buttons,
        Sheet::Heads,
        Sheet::ProductionButton,
        Sheet::QueueBox,
        Sheet::QueueBar,
        Sheet::UnitIcons,
        Sheet::BuildingIcons,
        Sheet::BuildingPictures,
    ];

    pub fn path(self) -> &'static str {
        match self {
            Sheet::Background => "city screen/background.pcx",
            Sheet::Icons => "city screen/CityIcons.pcx",
            Sheet::Buttons => "city screen/XandView.pcx",
            Sheet::Heads => "SmallHeads/popHeads.pcx",
            Sheet::ProductionButton => "city screen/ProdButton.pcx",
            Sheet::QueueBox => "city screen/ProductionQueueBox.pcx",
            Sheet::QueueBar => "city screen/ProductionQueueBar.pcx",
            Sheet::UnitIcons => "Units/units_32.pcx",
            Sheet::BuildingIcons => "city screen/buildings-small.pcx",
            Sheet::BuildingPictures => "city screen/buildings-large.pcx",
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
/// The close button of `XandView.pcx`, and where that sheet says it goes. Its
/// three states stand side by side, a line between them: as it is, with the
/// pointer over it, and pressed.
const CLOSE_SOURCE: [f32; 4] = [1.0, 45.0, 36.0, 44.0];
const CLOSE: [f32; 2] = [956.0, 22.0];
/// The button that says what the city makes, of `ProdButton.pcx`: its three
/// states side by side, a line between them, and where that sheet says it goes.
/// It stands in the middle of the column at the right of the sheet.
const PRODUCTION_BUTTON: [f32; 2] = [115.0, 95.0];
const PRODUCTION_BUTTON_TOP: f32 = 516.0;
const RIGHT_COLUMN: [f32; 2] = [902.0, 122.0];
/// The list of what the city could make, `ProductionQueueBox.pcx`: a sheet of
/// parchment in a frame three pixels wide. `ProductionQueueBar.pcx` is a line
/// across it from the middle of the frame to the middle of the frame.
const QUEUE_BOX: [f32; 2] = [203.0, 360.0];
const QUEUE_FRAME: f32 = 3.0;
const QUEUE_BAR: [f32; 2] = [199.0, 3.0];
/// A row of the list has the small picture of its thing, with a pixel to spare
/// above and below.
const QUEUE_ROW: f32 = 34.0;
/// Above and under the rows, with room for the mark that says there are more.
const QUEUE_MARGIN: f32 = 10.0;
/// The sheet of unit icons, `Units/units_32.pcx`: squares in a grid of lines
/// one pixel wide, so many to a row. A unit type says which is its own.
const UNIT_ICON: f32 = 32.0;
const UNIT_ICONS_ACROSS: u32 = 14;
/// The sheets of building pictures, `buildings-small.pcx` and
/// `buildings-large.pcx`: a row for each building, in a grid of lines one pixel
/// wide that starts this far in from the left and from the top, past the
/// sheet's notes. A building says which row is its own. The first picture of
/// the row is drawn; the others are the building of a later age or of another
/// people.
const BUILDING_GRID: f32 = 32.0;
const BUILDING_ICON: [f32; 2] = [32.0, 32.0];
const BUILDING_PICTURE: [f32; 2] = [50.0, 40.0];
/// The row of those sheets that is wealth, which is no building and has no
/// definition to say so.
const WEALTH_ROW: u32 = 29;
/// How far down the button the ground under a unit is, as a part of its height.
const UNIT_STANDS_AT: f32 = 0.6;
/// How far the heads of the citizens stand above the lower edge of the map.
const HEADS_ABOVE_EDGE: f32 = 25.0;
/// The panes and arrows drawn on the background.
const NAME: [f32; 4] = [309.0, 3.0, 394.0, 30.0];
const FOUNDED: [f32; 4] = [309.0, 32.0, 394.0, 14.0];
/// Two lines under the city's name, each of two halves that meet in the middle.
const FACTS_LEFT: [f32; 4] = [309.0, 47.0, 197.0, 14.0];
const FACTS_RIGHT: [f32; 4] = [520.0, 47.0, 183.0, 14.0];
const FACTS_LINE: f32 = 16.0;
const CULTURE: [f32; 4] = [713.0, 5.0, 124.0, 14.0];
const CULTURE_BAR: [f32; 4] = [718.0, 37.0, 110.0, 18.0];
const CULTURE_TOTAL: [f32; 4] = [709.0, 60.0, 129.0, 14.0];
const IMPROVEMENTS: [f32; 4] = [10.0, 513.0, 140.0, 255.0];
const SHIELD_ARROW: [f32; 4] = [292.0, 522.0, 566.0, 26.0];
const FOOD_ARROW: [f32; 4] = [292.0, 570.0, 474.0, 24.0];
const COMMERCE_ARROW: [f32; 4] = [292.0, 626.0, 380.0, 20.0];
/// How far above an arrow its heading starts. The arrows of food and shields
/// fade out toward their tails, where the heading lies over them; the bars of
/// commerce do not, and theirs stands clear.
const HEADING_ABOVE_ARROW: f32 = 11.0;
const HEADING_ABOVE_BAR: f32 = 16.0;
const FOOD_BOX: [f32; 4] = [770.0, 558.0, 131.0, 210.0];
const NOTE: [f32; 4] = [162.0, 722.0, 600.0, 40.0];

const INK: [u8; 3] = [66, 44, 22];
const FAINT_INK: [u8; 3] = [120, 96, 62];
const RED_INK: [u8; 3] = [168, 32, 20];
/// The line of a list that the pointer is on, or that the keys have chosen.
const CHOSEN_INK: [u8; 3] = [24, 72, 168];

/// A piece of a sheet at a place in the window, both as x, y, width and height.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sprite {
    pub sheet: Sheet,
    pub source: [f32; 4],
    pub rect: [f32; 4],
}

/// Where in its box a line of text stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
}

/// A line of text in a box of the window.
#[derive(Debug, Clone, PartialEq)]
pub struct Text {
    pub text: String,
    pub size: f32,
    pub rect: [f32; 4],
    pub color: [u8; 3],
    pub align: Align,
}

/// What the player is doing on the screen, as far as it changes how it looks.
#[derive(Debug, Clone, Copy, Default)]
pub struct Pointer {
    /// Where the pointer is, in the window
    pub at: [f32; 2],
    /// Whether the list of what the city could make is open
    pub choosing: bool,
}

/// How the sheet lies over a window.
#[derive(Debug, Clone, Copy)]
pub struct CityScreen {
    window: [f32; 2],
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
            window: [width, height],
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

    /// The column at the right of the lower part: its left edge and its width.
    fn right_column(&self) -> [f32; 2] {
        let [x, _, w, _] = self.place([RIGHT_COLUMN[0], 0.0, RIGHT_COLUMN[1], 0.0]);
        [x, w]
    }

    /// The button that shows what the city is making; a click on it opens the
    /// list of what it could make.
    pub fn production_button(&self) -> [f32; 4] {
        let [column, width] = self.right_column();
        let [_, y, _, _] = self.place([0.0, PRODUCTION_BUTTON_TOP, 0.0, 0.0]);
        let [w, h] = PRODUCTION_BUTTON.map(|side| side * self.detail);
        [(column + (width - w) / 2.0).floor(), y, w, h]
    }

    /// Where the list of what the city could make opens, for so many things:
    /// beside the button and as high as its lines need, up to the height of its
    /// sheet, and no lower than the window has room for.
    pub fn production_list(&self, lines: usize) -> [f32; 4] {
        let [button, top, _, _] = self.production_button();
        let room = ((QUEUE_BOX[1] - 2.0 * QUEUE_MARGIN) / QUEUE_ROW).floor();
        let lines = (lines as f32).min(room);
        let w = QUEUE_BOX[0] * self.detail;
        let h = (2.0 * QUEUE_MARGIN + lines * QUEUE_ROW) * self.detail;
        let gap = 2.0 * self.detail;
        let x = (button - w - gap).max(0.0);
        let y = top.min(self.window[1] - h - 2.0 * gap).max(0.0);
        [x, y, w, h]
    }

    /// Where on the button a unit that the city makes stands: the middle of the
    /// tile under it, as the map would draw it.
    pub fn production_unit_stand(&self) -> [f32; 2] {
        let [x, y, w, h] = self.production_button();
        [(x + w / 2.0).round(), (y + h * UNIT_STANDS_AT).round()]
    }

    /// How many times their own size the pictures on the screen are drawn.
    pub fn detail(&self) -> f32 {
        self.detail
    }

    /// How high a line of that list is, and how much room is left above the
    /// first and under the last.
    pub fn production_list_rows(&self) -> (f32, f32) {
        (QUEUE_ROW * self.detail, QUEUE_MARGIN * self.detail)
    }

    /// A line of text in a rectangle of the sheet.
    fn text(&self, text: impl Into<String>, size: f32, area: [f32; 4], color: [u8; 3]) -> Text {
        self.text_at(text, size, self.place(area), color)
    }

    /// A line of text in a rectangle of the window.
    fn text_at(&self, text: impl Into<String>, size: f32, rect: [f32; 4], color: [u8; 3]) -> Text {
        Text {
            text: text.into(),
            size: (size * self.text).round(),
            rect,
            color,
            align: Align::Center,
        }
    }
}

impl Text {
    fn aligned(self, align: Align) -> Text {
        Text { align, ..self }
    }
}

/// The first picture of a building's row, on a sheet whose pictures are so large.
fn building_picture(row: u32, [w, h]: [f32; 2]) -> [f32; 4] {
    let top = BUILDING_GRID + 1.0 + row as f32 * (h + 1.0);
    [BUILDING_GRID + 1.0, top, w, h]
}

/// The small picture of a thing a city could make, for a line of the list: the
/// sheet it is on and where. None for a thing that names no picture.
fn small_picture(option: &ProductionOption) -> Option<(Sheet, [f32; 4])> {
    match option.item {
        ProductionItem::Unit { .. } => {
            let icon = option.icon?;
            let (column, row) = (icon % UNIT_ICONS_ACROSS, icon / UNIT_ICONS_ACROSS);
            let place = |cell: u32| 1.0 + cell as f32 * (UNIT_ICON + 1.0);
            let source = [place(column), place(row), UNIT_ICON, UNIT_ICON];
            Some((Sheet::UnitIcons, source))
        }
        ProductionItem::Building { .. } => {
            let source = building_picture(option.icon?, BUILDING_ICON);
            Some((Sheet::BuildingIcons, source))
        }
        ProductionItem::Wealth => {
            let source = building_picture(WEALTH_ROW, BUILDING_ICON);
            Some((Sheet::BuildingIcons, source))
        }
    }
}

/// The large picture of a thing a city makes, for the button. A unit has none:
/// it stands on the button itself.
fn large_picture(option: &ProductionOption) -> Option<(Sheet, [f32; 4])> {
    let row = match option.item {
        ProductionItem::Unit { .. } => return None,
        ProductionItem::Building { .. } => option.icon?,
        ProductionItem::Wealth => WEALTH_ROW,
    };
    let source = building_picture(row, BUILDING_PICTURE);
    Some((Sheet::BuildingPictures, source))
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

/// Icons side by side in `area`: at its left, around its middle or at its right.
fn row_of(icons: &[Icon], area: [f32; 4], apart: f32, detail: f32, align: Align) -> Vec<Sprite> {
    let size = ICON * detail;
    let [x, y, w, h] = area;
    let step = step(icons.len(), size, w, apart * detail);
    let width = step * icons.len().saturating_sub(1) as f32 + size;
    let left = match align {
        Align::Left => x,
        Align::Center => x + (w - width) / 2.0,
        Align::Right => x + w - width,
    };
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

/// A store: `slots` places in rows, of which the first `filled` hold something. A
/// row has ten places if they fit side by side and fewer if not, but always
/// enough of them that there are no more than ten rows.
fn store_of(
    filled: i32,
    slots: i32,
    (full, empty): (Icon, Icon),
    area: [f32; 4],
    detail: f32,
) -> Vec<Sprite> {
    let filled = filled.max(0) as usize;
    let slots = (slots.max(0) as usize).max(filled);
    let size = ICON * detail;
    let [x, y, w, h] = area;
    let fit = ((w - size) / (13.0 * detail)).floor().max(0.0) as usize + 1;
    let columns = slots.div_ceil(10).max(fit.min(10));
    let rows = slots.div_ceil(columns);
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
pub fn turns_until(stock: i32, goal: i32, rate: i32) -> Option<i32> {
    (rate > 0 && goal > 0).then(|| ((goal - stock).max(0) + rate - 1) / rate)
}

pub fn in_turns(turns: i32) -> String {
    match turns {
        1 => "1 turn".to_string(),
        turns => format!("{turns} turns"),
    }
}

/// A name as the rules have it, written as a title: "bronze_working" is
/// "Bronze Working".
pub fn title(name: &str) -> String {
    let words = name.split(['_', ' ']).filter(|word| !word.is_empty());
    let titled = words.map(|word| {
        let mut letters = word.chars();
        let first = letters
            .next()
            .map(|letter| letter.to_uppercase().to_string());
        first.unwrap_or_default() + letters.as_str()
    });
    titled.collect::<Vec<_>>().join(" ")
}

/// A number with its thousands set apart: 1,250,000.
fn with_commas(number: i64) -> String {
    let digits = number.abs().to_string();
    let mut text = String::new();
    for (place, digit) in digits.chars().enumerate() {
        if place > 0 && (digits.len() - place).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    match number < 0 {
        true => format!("-{text}"),
        false => text,
    }
}

/// How many people a city of a size is said to hold: ten thousand for its first
/// citizen, twenty thousand more for its second and so on, and a share of the
/// next citizen's for the food it has gathered toward that one.
fn head_count(city: &CitySnapshot) -> i64 {
    let size = city.population.max(0) as i64;
    let food = city.food_stockpile.unwrap_or(0).max(0) as i64;
    let goal = city.food_growth_threshold.unwrap_or(0) as i64;
    let toward_next = if goal > 0 {
        food.min(goal) * 10 / goal
    } else {
        0
    };
    size * (size + 1) / 2 * 10_000 + toward_next * 1_000
}

/// Everything on the screen but the map behind it, from the back to the front.
/// A unit that the city makes stands on the button of what it makes, drawn by
/// the caller from the unit's own animation: `unit_stands` says whether it is.
pub fn draw(
    screen: &CityScreen,
    data: &CityViewData,
    map: &CityMapLayout,
    pointer: &Pointer,
    unit_stands: bool,
) -> (Vec<Sprite>, Vec<Text>) {
    let city = &data.city;
    let detail = screen.detail;
    // A button shows by its state that the pointer is on it
    let state_of = |button: [f32; 4], pressed: bool| match (pressed, contains(button, pointer.at)) {
        (true, _) => 2.0,
        (false, true) => 1.0,
        (false, false) => 0.0,
    };
    let close = screen.close_button();
    let [x, y, w, h] = CLOSE_SOURCE;
    let mut sprites = vec![
        Sprite {
            sheet: Sheet::Background,
            source: [0.0, 0.0, SHEET[0], SHEET[1]],
            rect: screen.place([0.0, 0.0, SHEET[0], SHEET[1]]),
        },
        Sprite {
            sheet: Sheet::Buttons,
            source: [x + state_of(close, false) * (w + 1.0), y, w, h],
            rect: close,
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
        sprites.extend(row_of(&icons, area, 14.0, detail, Align::Center));
    }

    // The citizens, in a row along the lower edge of the map
    let [x, y, w, h] = hole;
    let margin = 20.0 * detail;
    let above = (HEADS_ABOVE_EDGE * screen.stretch[1]).round();
    let row = [x + margin, y, w - 2.0 * margin, h - above];
    sprites.extend(citizens_of(city, row, detail));

    // The city, and the state it belongs to
    texts.push(screen.text(city.name.clone(), 22.0, NAME, INK));
    if let Some(founded) = &data.founded {
        texts.push(screen.text(format!("Founded: {founded}"), 11.0, FOUNDED, INK));
    }
    let people = format!("POP {}", with_commas(head_count(city)));
    let facts = [
        (
            format!("{} GOLD", data.gold),
            data.government.to_uppercase(),
        ),
        (people, data.date.clone()),
    ];
    for (line, (left, right)) in facts.into_iter().enumerate() {
        let down = line as f32 * FACTS_LINE;
        let [x, y, w, h] = FACTS_LEFT;
        let left = screen.text(left, 12.0, [x, y + down, w, h], INK);
        texts.push(left.aligned(Align::Right));
        let [x, y, w, h] = FACTS_RIGHT;
        let right = screen.text(right, 12.0, [x, y + down, w, h], INK);
        texts.push(right.aligned(Align::Left));
    }

    // Its culture, and when that next moves its border
    let culture = city.culture.unwrap_or(0);
    let culture_rate = city.culture_per_turn.unwrap_or(0);
    let heading = format!("CULTURE   {culture_rate} per turn");
    texts.push(
        screen
            .text(heading, 10.0, CULTURE, INK)
            .aligned(Align::Left),
    );
    let goal = data.border_goal.unwrap_or(0);
    let expands = match turns_until(culture, goal, culture_rate) {
        Some(turns) => format!("Expand in {}", in_turns(turns)),
        None => "No expansion".to_string(),
    };
    texts.push(screen.text(expands, 10.0, CULTURE_BAR, INK));
    let total = match data.border_goal {
        Some(goal) => format!("Total: {culture}/{goal}"),
        None => format!("Total: {culture}"),
    };
    texts.push(screen.text(total, 10.0, CULTURE_TOTAL, INK));

    // What has been built
    let [x, y, w, _] = IMPROVEMENTS;
    let heading = screen.text("IMPROVEMENTS", 11.0, [x, y, w, 14.0], INK);
    texts.push(heading.aligned(Align::Left));
    let buildings = city.buildings.as_deref().unwrap_or_default();
    for (line, name) in buildings.iter().enumerate() {
        let area = [x + 4.0, y + 22.0 + line as f32 * 16.0, w - 4.0, 16.0];
        texts.push(
            screen
                .text(title(name), 12.0, area, INK)
                .aligned(Align::Left),
        );
    }

    // What a turn brings, at the head of each arrow
    let food_rate = city.food_per_turn.unwrap_or(0);
    let shield_rate = city.shields_per_turn.unwrap_or(0);
    let commerce_rate = city.commerce_per_turn.unwrap_or(0);
    let (arrow, bar) = (HEADING_ABOVE_ARROW, HEADING_ABOVE_BAR);
    for (name, rate, icon, place, above) in [
        ("PRODUCTION", shield_rate, Icon::Shield, SHIELD_ARROW, arrow),
        ("FOOD", food_rate, Icon::Food, FOOD_ARROW, arrow),
        (
            "COMMERCE",
            commerce_rate,
            Icon::Commerce,
            COMMERCE_ARROW,
            bar,
        ),
    ] {
        let [x, y, w, h] = place;
        let heading = format!("{name}   {rate} per turn");
        let area = [x + 2.0, y - above, w, 14.0];
        texts.push(screen.text(heading, 11.0, area, INK).aligned(Align::Left));
        // Clear of the arrow's point
        let area = screen.place([x + 40.0, y, w - 40.0 - h, h]);
        sprites.extend(row_of(
            &icons_of(rate, icon),
            area,
            20.0,
            detail,
            Align::Right,
        ));
    }

    // The food in store, beside the arrow that fills it
    let food = city.food_stockpile.unwrap_or(0);
    let food_goal = city.food_growth_threshold.unwrap_or(0);
    let [x, y, w, h] = FOOD_BOX;
    let growth = match turns_until(food, food_goal, food_rate) {
        Some(turns) => format!("Growth in {}", in_turns(turns)),
        None if food_rate < 0 => "Starving".to_string(),
        None => "No growth".to_string(),
    };
    texts.push(screen.text(growth, 11.0, [x, y + 4.0, w, 14.0], INK));
    sprites.extend(store_of(
        food,
        food_goal,
        (Icon::Food, Icon::NoFood),
        screen.place([x + 8.0, y + 24.0, w - 16.0, h - 32.0]),
        detail,
    ));

    // What the city is making: a button that opens the list of what it could
    let button = screen.production_button();
    let [w, h] = PRODUCTION_BUTTON;
    sprites.push(Sprite {
        sheet: Sheet::ProductionButton,
        source: [state_of(button, pointer.choosing) * (w + 1.0), 0.0, w, h],
        rect: button,
    });
    // On it, the picture of the thing: a building's from the sheet of large
    // pictures. A unit stands there itself, which the caller draws from the
    // unit's animation; one that has none has its icon there.
    let [x, y, w, h] = button;
    let picture = data
        .production
        .as_ref()
        .and_then(|making| match making.item {
            ProductionItem::Unit { .. } if unit_stands => None,
            ProductionItem::Unit { .. } => small_picture(making),
            _ => large_picture(making),
        });
    if let Some((sheet, source)) = picture {
        let [pw, ph] = [source[2] * detail, source[3] * detail];
        let rect = [x + (w - pw) / 2.0, y + (h - ph) / 2.0, pw, ph];
        sprites.push(Sprite {
            sheet,
            source,
            rect: rect.map(f32::round),
        });
    }

    // Under it, its name, when it is done and the shields gathered for it
    let making = city
        .producing
        .as_deref()
        .map_or("Nothing".to_string(), title);
    let line = (18.0 * screen.text).round();
    let shields = city.shield_stockpile.unwrap_or(0);
    let cost = city.production_cost.unwrap_or(0);
    let [column, width] = screen.right_column();
    let name_top = y + h + 2.0 * detail;
    texts.push(screen.text_at(making, 13.0, [column, name_top, width, line], INK));
    let under = name_top + line - 2.0 * detail;
    let done = match (
        city.producing.is_some(),
        turns_until(shields, cost, shield_rate),
    ) {
        (true, Some(turns)) => format!("Complete in {}", in_turns(turns)),
        _ => String::new(),
    };
    texts.push(screen.text_at(done, 11.0, [column, under, width, line], INK));
    let top = under + line + 4.0 * detail;
    let room = [
        column + 6.0,
        top,
        width - 12.0,
        screen.window[1] - top - 6.0,
    ];
    if room[3] >= ICON * detail {
        let icons = (Icon::Shield, Icon::NoShield);
        sprites.extend(store_of(shields, cost, icons, room, detail));
    }

    // Why the last order was not carried out
    if let Some(message) = &data.message {
        texts.push(screen.text(message.clone(), 14.0, NOTE, RED_INK));
    }

    (sprites, texts)
}

/// The list of what the city could make, over everything else: a line for each
/// thing, as many as the sheet has room for, with a bar wherever another kind of
/// thing begins and a mark where the list goes on out of sight.
pub fn draw_production_list(
    screen: &CityScreen,
    menu: &PopupMenu,
    options: &[ProductionOption],
) -> (Vec<Sprite>, Vec<Text>) {
    let detail = screen.detail;
    let (x, y, w, h) = (menu.bounds.x, menu.bounds.y, menu.bounds.w, menu.bounds.h);
    // As much of the sheet as the list is high, and the sheet's lower edge
    // under it to close the frame
    let frame = QUEUE_FRAME * detail;
    let body = (h - frame).max(0.0);
    let mut sprites = vec![
        Sprite {
            sheet: Sheet::QueueBox,
            source: [0.0, 0.0, QUEUE_BOX[0], body / detail],
            rect: [x, y, w, body],
        },
        Sprite {
            sheet: Sheet::QueueBox,
            source: [0.0, QUEUE_BOX[1] - QUEUE_FRAME, QUEUE_BOX[0], QUEUE_FRAME],
            rect: [x, y + body, w, frame],
        },
    ];
    let mut texts = Vec::new();
    let inset = 8.0 * detail;
    let size = 12.0;
    // The text stands in the middle of its line
    let drop = ((menu.item_height - (size * screen.text * 1.25).round()) / 2.0).round();

    let kind = |index: usize| {
        options
            .get(index)
            .map(|option| std::mem::discriminant(&option.item))
    };
    let visible = menu.max_visible.min(menu.items.len());
    let shown = menu.items.iter().enumerate().skip(menu.scroll_offset);
    for (row, (index, item)) in shown.take(visible).enumerate() {
        let top = y + menu.padding + row as f32 * menu.item_height;
        if row > 0 && kind(index) != kind(index - 1) {
            let [bar_w, bar_h] = QUEUE_BAR.map(|side| side * detail);
            sprites.push(Sprite {
                sheet: Sheet::QueueBar,
                source: [0.0, 0.0, QUEUE_BAR[0], QUEUE_BAR[1]],
                rect: [
                    x + (w - bar_w) / 2.0,
                    (top - bar_h / 2.0).round(),
                    bar_w,
                    bar_h,
                ],
            });
        }
        let chosen = menu.hovered_index == Some(index) || menu.selected_index == index;
        let color = match (item.enabled, chosen) {
            (false, _) => FAINT_INK,
            (true, true) => CHOSEN_INK,
            (true, false) => INK,
        };
        // Its picture, and beside it its name
        let picture = [UNIT_ICON * detail, UNIT_ICON * detail];
        if let Some((sheet, source)) = options.get(index).and_then(small_picture) {
            let down = ((menu.item_height - picture[1]) / 2.0).round();
            sprites.push(Sprite {
                sheet,
                source,
                rect: [x + inset, top + down, picture[0], picture[1]],
            });
        }
        let indent = inset + picture[0] + 6.0 * detail;
        let line = [x + indent, top + drop, w - indent - inset, menu.item_height];
        let name = screen.text_at(item.label.clone(), size, line, color);
        texts.push(name.aligned(Align::Left));
        if let Some(detail) = &item.detail {
            let detail = screen.text_at(detail.clone(), size, line, color);
            texts.push(detail.aligned(Align::Right));
        }
    }

    // More above, more below
    let mark = |top: f32| screen.text_at("...", 10.0, [x, top, w, menu.padding], FAINT_INK);
    if menu.scroll_offset > 0 {
        texts.push(mark(y));
    }
    if menu.scroll_offset + visible < menu.items.len() {
        texts.push(mark(
            y + menu.padding + visible as f32 * menu.item_height - 4.0 * detail,
        ));
    }

    (sprites, texts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui_layer::{PopupMenuItem, Rect};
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
            founded: Some("3900 BC".to_string()),
            border_goal: Some(100),
            gold: 42,
            government: "Despotism".to_string(),
            date: "3000 BC".to_string(),
            production: Some(ProductionOption {
                icon: Some(6),
                ..option("warrior", unit())
            }),
        }
    }

    fn unit() -> ProductionItem {
        ProductionItem::Unit {
            unit_type_id: fc3_core::types::UnitTypeId(0),
        }
    }

    fn building(id: &str) -> ProductionItem {
        ProductionItem::Building {
            building_id: id.to_string(),
        }
    }

    fn drawn(window: [f32; 2], data: &CityViewData) -> (Vec<Sprite>, Vec<Text>) {
        drawn_with(window, data, &Pointer::default())
    }

    fn drawn_with(
        window: [f32; 2],
        data: &CityViewData,
        pointer: &Pointer,
    ) -> (Vec<Sprite>, Vec<Text>) {
        let screen = CityScreen::new(window);
        let map = screen.map_layout(data.city.position, &camera());
        draw(&screen, data, &map, pointer, true)
    }

    fn says(texts: &[Text], wanted: &str) -> bool {
        texts.iter().any(|text| text.text == wanted)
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
        // Side by side around the middle, along the lower edge of the map
        assert!(heads[0].rect[0] < heads[1].rect[0] && heads[1].rect[0] < heads[2].rect[0]);
        assert!((heads[1].rect[0] + HEAD / 2.0 - 512.0).abs() <= 0.5);
        for head in heads {
            assert_eq!(head.rect[1] + head.rect[3], 508.0 - HEADS_ABOVE_EDGE);
        }
    }

    #[test]
    fn test_crowd_of_citizens_stays_inside_the_window() {
        let mut data = data();
        data.city.population = 60;
        let (sprites, _) = drawn([1024.0, 768.0], &data);
        let heads: Vec<&Sprite> = sprites.iter().filter(|s| s.sheet == Sheet::Heads).collect();
        assert_eq!(heads.len(), 60);
        assert!(heads[0].rect[0] >= 0.0);
        let last = heads[59].rect;
        assert!(last[0] + last[2] <= 1024.0);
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
    fn test_texts_say_what_the_city_is_and_when_it_grows_and_finishes() {
        let (_, texts) = drawn([1024.0, 768.0], &data());
        for wanted in [
            "Ur",
            "Founded: 3900 BC",
            "42 GOLD",
            "DESPOTISM",
            // Three citizens, and a quarter of the food for a fourth
            "POP 62,000",
            "3000 BC",
            "CULTURE   2 per turn",
            "Expand in 44 turns",
            "Total: 12/100",
            "IMPROVEMENTS",
            "Palace",
            "PRODUCTION   2 per turn",
            "FOOD   3 per turn",
            "COMMERCE   1 per turn",
            "Growth in 5 turns",
            "Warrior",
            "Complete in 3 turns",
        ] {
            assert!(says(&texts, wanted), "{wanted}: {texts:?}");
        }

        let mut data = data();
        data.city.food_per_turn = Some(-1);
        data.message = Some("no citizen is free".to_string());
        data.founded = None;
        data.border_goal = None;
        let (_, texts) = drawn([1024.0, 768.0], &data);
        assert!(says(&texts, "Starving"));
        assert!(says(&texts, "no citizen is free"));
        // A city from before the game has no date, and a border may be done growing
        assert!(!texts.iter().any(|text| text.text.starts_with("Founded")));
        assert!(says(&texts, "No expansion"));
        assert!(says(&texts, "Total: 12"));
    }

    #[test]
    fn test_names_are_written_as_titles_and_numbers_with_commas() {
        assert_eq!(title("warrior"), "Warrior");
        assert_eq!(title("bronze_working"), "Bronze Working");
        assert_eq!(title("great library"), "Great Library");
        assert_eq!(with_commas(0), "0");
        assert_eq!(with_commas(10_000), "10,000");
        assert_eq!(with_commas(1_250_000), "1,250,000");
        assert_eq!(with_commas(-4_000), "-4,000");
    }

    fn production_button(sprites: &[Sprite]) -> Sprite {
        let button = sprites.iter().find(|s| s.sheet == Sheet::ProductionButton);
        *button.expect("the button is drawn")
    }

    #[test]
    fn test_production_button_stands_where_its_sheet_says_and_names_what_is_made() {
        let (sprites, texts) = drawn([1024.0, 768.0], &data());
        let button = production_button(&sprites);
        assert_eq!(button.rect, [905.0, 516.0, 115.0, 95.0]);
        assert_eq!(button.source, [0.0, 0.0, 115.0, 95.0]);
        // What is under it starts under it, in a window that squeezes the sheet
        // too: the name of the thing, and under that when it is done
        for window in [[1024.0, 768.0], [1280.0, 720.0]] {
            let (sprites, texts) = drawn(window, &data());
            let button = production_button(&sprites);
            let top = |starts: &str| {
                let text = texts.iter().find(|text| text.text.starts_with(starts));
                text.unwrap_or_else(|| panic!("{starts}: {texts:?}")).rect[1]
            };
            assert!(top("Warrior") >= button.rect[1] + button.rect[3]);
            assert!(top("Complete") > top("Warrior"));
        }
    }

    /// What is drawn on the button besides itself, when the city makes a thing.
    fn pictures_on_button(making: ProductionOption, unit_stands: bool) -> Vec<Sprite> {
        let mut data = data();
        data.production = Some(making);
        let screen = CityScreen::new([1024.0, 768.0]);
        let map = screen.map_layout(data.city.position, &camera());
        let (sprites, _) = draw(&screen, &data, &map, &Pointer::default(), unit_stands);
        let button = screen.production_button();
        let sheets = [
            Sheet::UnitIcons,
            Sheet::BuildingIcons,
            Sheet::BuildingPictures,
        ];
        let pictures = sprites.into_iter().filter(|s| sheets.contains(&s.sheet));
        let pictures: Vec<Sprite> = pictures.collect();
        for picture in &pictures {
            let [x, y, w, h] = picture.rect;
            assert!(contains(button, [x, y]) && contains(button, [x + w - 1.0, y + h - 1.0]));
        }
        pictures
    }

    #[test]
    fn test_button_shows_the_large_picture_of_a_building_and_of_wealth() {
        let barracks = ProductionOption {
            icon: Some(1),
            ..option("Barracks", building("barracks"))
        };
        let pictures = pictures_on_button(barracks, true);
        assert_eq!(pictures.len(), 1);
        assert_eq!(pictures[0].sheet, Sheet::BuildingPictures);
        // The second row of pictures 50 by 40, past the notes and the lines
        assert_eq!(pictures[0].source, [33.0, 74.0, 50.0, 40.0]);
        // In the middle of the button
        let [x, y, w, h] = pictures[0].rect;
        assert_eq!([w, h], [50.0, 40.0]);
        assert!((x + w / 2.0 - 962.5).abs() <= 0.5 && (y + h / 2.0 - 563.5).abs() <= 0.5);

        // Wealth has a row of the sheets without a definition to say which
        let wealth = pictures_on_button(option("wealth", ProductionItem::Wealth), true);
        assert_eq!(wealth[0].source, [33.0, 33.0 + 29.0 * 41.0, 50.0, 40.0]);
        // And a building that names no picture has none
        assert!(pictures_on_button(option("Stage", building("stage")), true).is_empty());
    }

    #[test]
    fn test_button_is_left_to_the_unit_that_stands_on_it_or_shows_its_icon() {
        let warrior = ProductionOption {
            icon: Some(6),
            ..option("warrior", unit())
        };
        assert!(pictures_on_button(warrior.clone(), true).is_empty());
        let pictures = pictures_on_button(warrior, false);
        assert_eq!(pictures.len(), 1);
        assert_eq!(pictures[0].sheet, Sheet::UnitIcons);
        assert_eq!(pictures[0].source, [199.0, 1.0, 32.0, 32.0]);

        // The unit stands in the button, below its middle
        let screen = CityScreen::new([1024.0, 768.0]);
        let [x, y, w, h] = screen.production_button();
        let [stand_x, stand_y] = screen.production_unit_stand();
        assert!((stand_x - (x + w / 2.0)).abs() <= 0.5);
        assert!(stand_y > y + h / 2.0 && stand_y < y + h);
    }

    #[test]
    fn test_unit_icons_are_counted_along_the_rows_of_their_sheet() {
        let icon = |icon: u32| {
            let galley = ProductionOption {
                icon: Some(icon),
                ..option("galley", unit())
            };
            small_picture(&galley).unwrap().1
        };
        assert_eq!(icon(0), [1.0, 1.0, 32.0, 32.0]);
        assert_eq!(icon(13), [430.0, 1.0, 32.0, 32.0]);
        assert_eq!(icon(14), [1.0, 34.0, 32.0, 32.0]);
        assert_eq!(icon(29), [34.0, 67.0, 32.0, 32.0]);
        assert_eq!(small_picture(&option("galley", unit())), None);
    }

    #[test]
    fn test_buttons_show_the_pointer_on_them_and_the_list_that_is_open() {
        let data = data();
        let over = |at: [f32; 2], choosing: bool| {
            let (sprites, _) = drawn_with([1024.0, 768.0], &data, &Pointer { at, choosing });
            let close = sprites.iter().find(|s| s.sheet == Sheet::Buttons).unwrap();
            (production_button(&sprites).source[0], close.source[0])
        };
        // Each state is a button's width and a line further along its sheet
        assert_eq!(over([500.0, 300.0], false), (0.0, 1.0));
        assert_eq!(over([950.0, 560.0], false), (116.0, 1.0));
        assert_eq!(over([500.0, 300.0], true), (232.0, 1.0));
        assert_eq!(over([970.0, 40.0], false), (0.0, 38.0));
    }

    fn option(name: &str, item: ProductionItem) -> ProductionOption {
        ProductionOption {
            name: name.to_string(),
            item,
            cost: 10,
            culture: 0,
            icon: None,
        }
    }

    /// A list of so many buildings and then wealth, in the box of a window.
    fn list(screen: &CityScreen, buildings: usize) -> (PopupMenu, Vec<ProductionOption>) {
        let mut options: Vec<ProductionOption> = (0..buildings)
            .map(|index| {
                let building_id = format!("building {index}");
                ProductionOption {
                    icon: Some(index as u32),
                    ..option(&building_id.clone(), building(&building_id))
                }
            })
            .collect();
        options.push(option("wealth", ProductionItem::Wealth));
        let items = options
            .iter()
            .map(|option| PopupMenuItem {
                label: title(&option.name),
                detail: Some("5 turns".to_string()),
                enabled: true,
            })
            .collect();
        let [x, y, w, h] = screen.production_list(options.len());
        let (row, margin) = screen.production_list_rows();
        let menu = PopupMenu::in_box(items, Rect { x, y, w, h }, row, margin);
        (menu, options)
    }

    #[test]
    fn test_production_list_opens_beside_the_button_inside_the_window() {
        for window in [[1024.0, 768.0], [1280.0, 720.0], [2048.0, 1536.0]] {
            let screen = CityScreen::new(window);
            let button = screen.production_button();
            // A short list starts level with the button, a long one higher up
            for (lines, level) in [(4, true), (100, false)] {
                let [x, y, w, h] = screen.production_list(lines);
                assert!(x >= 0.0 && y >= 0.0, "{window:?}");
                assert!(x + w <= button[0], "{window:?}");
                assert!(y + h <= window[1], "{window:?}");
                assert_eq!(y == button[1], level, "{window:?} {lines}");
            }
            // And is no higher than its sheet
            let [_, _, _, h] = screen.production_list(100);
            assert!(h <= 360.0 * screen.detail);
        }
    }

    #[test]
    fn test_production_list_has_a_line_for_each_thing_and_a_bar_between_kinds() {
        let screen = CityScreen::new([1024.0, 768.0]);
        let (mut menu, options) = list(&screen, 3);
        menu.hovered_index = Some(2);
        let (sprites, texts) = draw_production_list(&screen, &menu, &options);

        // The sheet as far down as the four lines need, and its lower edge
        let [x, y, w, h] = screen.production_list(4);
        assert_eq!(h, 2.0 * QUEUE_MARGIN + 4.0 * QUEUE_ROW);
        assert_eq!(sprites[0].sheet, Sheet::QueueBox);
        assert_eq!(sprites[0].rect, [x, y, w, h - 3.0]);
        assert_eq!(sprites[0].source, [0.0, 0.0, 203.0, h - 3.0]);
        assert_eq!(sprites[1].rect, [x, y + h - 3.0, w, 3.0]);
        assert_eq!(sprites[1].source, [0.0, 357.0, 203.0, 3.0]);
        // One bar, over the line of wealth: the only thing that is no building
        let bars: Vec<&Sprite> = sprites
            .iter()
            .filter(|s| s.sheet == Sheet::QueueBar)
            .collect();
        assert_eq!(bars.len(), 1);
        let wealth = texts.iter().find(|text| text.text == "Wealth").unwrap();
        let above = texts.iter().find(|text| text.text == "Building 2").unwrap();
        assert!(above.rect[1] < bars[0].rect[1] && bars[0].rect[1] < wealth.rect[1]);

        // Each line starts with the small picture of its thing, in its line and
        // left of its name
        let pictures: Vec<&Sprite> = sprites
            .iter()
            .filter(|s| s.sheet == Sheet::BuildingIcons)
            .collect();
        assert_eq!(pictures.len(), 4);
        for (line, picture) in pictures.iter().enumerate() {
            let row = if line < 3 { line as f32 } else { 29.0 };
            assert_eq!(picture.source, [33.0, 33.0 + row * 33.0, 32.0, 32.0]);
            let top = y + QUEUE_MARGIN + line as f32 * QUEUE_ROW;
            assert_eq!(picture.rect, [x + 8.0, top + 1.0, 32.0, 32.0]);
        }
        assert!(pictures[3].rect[0] + 32.0 <= wealth.rect[0]);

        // The line the keys are on and the one under the pointer stand out
        let ink = |name: &str| texts.iter().find(|text| text.text == name).unwrap().color;
        assert_eq!(ink("Building 0"), CHOSEN_INK);
        assert_eq!(ink("Building 1"), INK);
        assert_eq!(ink("Building 2"), CHOSEN_INK);
        assert!(!says(&texts, "..."));
    }

    #[test]
    fn test_long_production_list_shows_what_fits_and_marks_where_it_goes_on() {
        let screen = CityScreen::new([1024.0, 768.0]);
        let (mut menu, options) = list(&screen, 40);
        let lines = |menu: &PopupMenu| {
            let (_, texts) = draw_production_list(&screen, menu, &options);
            let box_bottom = menu.bounds.y + menu.bounds.h;
            for text in &texts {
                assert!(text.rect[1] >= menu.bounds.y && text.rect[1] < box_bottom);
            }
            let marks = texts.iter().filter(|text| text.text == "...").count();
            let names = texts
                .iter()
                .filter(|text| text.text.starts_with("Building"));
            (names.count(), marks)
        };
        // 360 pixels less the margins, in lines of 34
        assert_eq!(lines(&menu), (10, 1));
        menu.scroll(1.0);
        assert_eq!(lines(&menu), (10, 2));
        assert_eq!(
            menu.hit_test(menu.bounds.x + 20.0, menu.bounds.y + QUEUE_MARGIN + 1.0),
            Some(1)
        );
        for _ in 0..40 {
            menu.scroll(1.0);
        }
        // The last lines: nine buildings and wealth
        assert_eq!(lines(&menu), (9, 1));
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
