//! The saved form of a game: everything that `Engine::save_game` writes and
//! `Engine::load_game` reads.
//!
//! A saved game names things as mods do, a unit type or a building by its name,
//! and leaves out what the rules work out again: yields, what a unit type can do.
//! Nearly every field has a default, so that a small state written by hand loads
//! as well as a game saved in full:
//!
//! ```json
//! {
//!   "map": {"width": 8, "height": 8},
//!   "players": [{"civilization": "rome"}, {"civilization": "greece"}],
//!   "units": [
//!     {"type": "warrior", "owner": 0, "at": [3, 3]},
//!     {"type": "spearman", "owner": 1, "at": [4, 3], "fortified": true}
//!   ],
//!   "cities": [{"name": "Athens", "owner": 1, "at": [4, 3], "population": 3}]
//! }
//! ```

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::id::{CityId, UnitId};
use crate::tile::{Terrain, Vegetation, Visibility};
use crate::types::{Direction, PlayerId, TileCoord};

/// The version of the format that this engine writes. A game saved by a later
/// version is not loaded.
pub const SAVE_VERSION: u32 = 1;

/// Why a saved game could not be loaded.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum LoadError {
    #[error("not a saved game: {0}")]
    Format(String),
    #[error("saved by a later version of the game (format {0})")]
    Version(u32),
    #[error("the mods of the saved game did not load: {0}")]
    Mods(String),
    #[error("unknown {kind} '{name}'")]
    Unknown { kind: &'static str, name: String },
    #[error("{0}")]
    Invalid(String),
}

/// A whole game. See the module's documentation for the format.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedGame {
    #[serde(default = "current_version")]
    pub version: u32,
    /// The mods of the game, as the game was given them: names or paths
    #[serde(default = "base_mod")]
    pub mods: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_turns: Option<u32>,
    /// The id of the level of difficulty. Default: what the mods make of a game
    /// that has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub difficulty: Option<String>,
    #[serde(default = "one")]
    pub turn: u32,
    /// The player whose turn it is
    #[serde(default)]
    pub current_player: u8,
    /// The seed of the game's random numbers, and how many of them are used up
    #[serde(default)]
    pub seed: u64,
    #[serde(default)]
    pub rng_position: u64,
    pub map: SavedMap,
    pub players: Vec<SavedPlayer>,
    #[serde(default)]
    pub units: Vec<SavedUnit>,
    #[serde(default)]
    pub cities: Vec<SavedCity>,
    /// The handles that units and cities have left behind, in the order
    /// `UnitStore::free_slots` gives them. With these and the `id` of every unit
    /// and city, the next ones get the handles they would have got.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub free_unit_slots: Vec<UnitId>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub free_city_slots: Vec<CityId>,
    /// What the mods keep outside the world: the `state` table of the
    /// `on_game_save` hook, handed back to `on_game_load`
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub mod_state: Value,
}

fn current_version() -> u32 {
    SAVE_VERSION
}

fn base_mod() -> Vec<String> {
    vec!["base".to_string()]
}

fn one<T: From<u8>>() -> T {
    T::from(1)
}

fn yes() -> bool {
    true
}

fn is_false(flag: &bool) -> bool {
    !flag
}

fn is_true(flag: &bool) -> bool {
    *flag
}

fn is_zero<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

/// A tile's coordinates, written `[x, y]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct At(pub u32, pub u32);

impl From<TileCoord> for At {
    fn from(tile: TileCoord) -> Self {
        At(tile.x, tile.y)
    }
}

impl From<At> for TileCoord {
    fn from(at: At) -> Self {
        TileCoord { x: at.0, y: at.1 }
    }
}

/// The map. The grids are written as one string for each row with one character
/// for each tile, top row first; a grid that is left out is all of its default.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedMap {
    pub width: u32,
    pub height: u32,
    #[serde(default, skip_serializing_if = "is_false")]
    pub wrap_x: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub wrap_y: bool,
    /// `g` grassland, `p` plains, `d` desert, `t` tundra, `h` hill,
    /// `m` mountain, `c` coast, `o` ocean, `i` ice. Default: grassland.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub terrain: Vec<String>,
    /// `.` none, `f` forest, `j` jungle. Default: none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub vegetation: Vec<String>,
    /// Whose land a tile is: `.` nobody's, or the player's number in base 36.
    /// Without this and without an owner on any of `tiles`, the tiles around
    /// each city are its owner's.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub owners: Vec<String>,
    /// The tiles that have anything else to them
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tiles: Vec<SavedTile>,
}

/// What a tile has besides its terrain.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedTile {
    pub at: At,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub improvement: Option<u16>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub road: u8,
    /// The edges of the tile that a river runs along, by the names of the
    /// scripting API: `north_east`, `south_east`, `south_west`, `north_west`.
    /// An edge between two tiles need only be named on one of them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rivers: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource: Option<u16>,
    /// For a map with more players than `owners` has characters for
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<u8>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedPlayer {
    /// Default: the name of the civilization's ruler
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub alive: bool,
    /// Whether a person plays this player. Default: the computer does.
    #[serde(default, skip_serializing_if = "is_false")]
    pub human: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub civilization: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub government: Option<String>,
    #[serde(default)]
    pub gold: i32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub science: i32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub culture: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub researching: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub techs: Vec<String>,
    /// What the player has seen of the map: `.` nothing, `-` seen before,
    /// `#` in sight. Whatever the player's units and cities see now is in
    /// sight after loading, so this may be left out.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub seen: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedUnit {
    /// The name of the unit type
    #[serde(rename = "type")]
    pub unit_type: String,
    pub owner: u8,
    pub at: At,
    /// The unit's handle. Default: the next free one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<UnitId>,
    /// Default: the hit points of the unit's level of experience and the
    /// movement of its type, the movement in thirds of a point
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hp: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_hp: Option<i32>,
    /// The id of the unit's level of experience. Default: the level of a new
    /// unit. With the level come its hit points, unless `hp` and `max_hp` say
    /// otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub experience: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub movement: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_movement: Option<i32>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub fortified: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub has_moved: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub skipped: bool,
    /// The action the unit is in the middle of
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<SavedAction>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub destination: Option<At>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub facing: Direction,
    /// The attributes that mods have given units, where they are not the default
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub attrs: BTreeMap<String, SavedAttr>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedAction {
    pub id: String,
    pub turns_left: i32,
}

/// The value of a mod-defined attribute.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum SavedAttr {
    Bool(bool),
    Int(i32),
    Float(f32),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedCity {
    pub name: String,
    pub owner: u8,
    pub at: At,
    /// The city's handle. Default: the next free one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<CityId>,
    #[serde(default = "one")]
    pub population: i32,
    /// The food and the shields in store
    #[serde(default, skip_serializing_if = "is_zero")]
    pub food: i32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub shields: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub producing: Option<SavedProduction>,
    /// Default: what the unit type or the building costs
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub production_cost: Option<i32>,
    /// The tiles that citizens work, without the city's own. Default: the rules
    /// put every citizen to work.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worked_tiles: Option<Vec<At>>,
    /// Citizens that work no tile. Default: none, when `worked_tiles` is left
    /// out, and otherwise the citizens it leaves over.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idle_citizens: Option<i32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub buildings: Vec<String>,
    /// The turn in which each of the buildings was built, under its name:
    /// `{"temple": 12}`. Default for a building: the turn the game is at, as if
    /// it had just been built.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub built: BTreeMap<String, u32>,
    /// The culture the city has gathered
    #[serde(default, skip_serializing_if = "is_zero")]
    pub culture: i32,
    /// The turn it was founded in. Default: before the game began.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub founded: u32,
}

/// What a city builds: `{"unit": "warrior"}`, `{"building": "granary"}` or
/// `"wealth"`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SavedProduction {
    Unit(String),
    Building(String),
    Wealth,
}

impl SavedGame {
    /// Reads a saved game from JSON.
    pub fn from_json(json: &str) -> Result<Self, LoadError> {
        serde_json::from_str(json).map_err(|error| LoadError::Format(error.to_string()))
    }

    /// Writes the saved game as JSON that can be read and edited: an entry of a
    /// list and a row of the map are a line each.
    pub fn to_json(&self) -> String {
        let value = serde_json::to_value(self).unwrap_or(Value::Null);
        let mut out = String::new();
        write_json(&value, 0, LINE_WIDTH, &mut out);
        out.push('\n');
        out
    }
}

/// The widest that `to_json` writes a list or an object on one line, and the
/// widest it writes an entry of a list: a unit or a city is easier to find, and
/// to compare with another, on a line of its own.
const LINE_WIDTH: usize = 100;
const ENTRY_WIDTH: usize = 240;

/// Writes a value on one line if that takes no more than `width` columns, and
/// otherwise its elements or fields on lines of their own.
fn write_json(value: &Value, indent: usize, width: usize, out: &mut String) {
    let compact = value.to_string();
    let entries: Vec<(Option<&String>, &Value)> = match value {
        Value::Array(items) => items.iter().map(|item| (None, item)).collect(),
        Value::Object(fields) => fields
            .iter()
            .map(|(key, field)| (Some(key), field))
            .collect(),
        _ => Vec::new(),
    };
    if entries.is_empty() || indent + compact.len() <= width {
        out.push_str(&compact);
        return;
    }

    let (open, close, entry_width) = match value {
        Value::Array(_) => ('[', ']', ENTRY_WIDTH),
        _ => ('{', '}', LINE_WIDTH),
    };
    out.push(open);
    for (i, (key, entry)) in entries.into_iter().enumerate() {
        out.push_str(if i == 0 { "\n" } else { ",\n" });
        out.push_str(&" ".repeat(indent + 2));
        if let Some(key) = key {
            out.push_str(&Value::String(key.clone()).to_string());
            out.push_str(": ");
        }
        write_json(entry, indent + 2, entry_width, out);
    }
    out.push('\n');
    out.push_str(&" ".repeat(indent));
    out.push(close);
}

/// The grids of a map, one character a tile.
pub(crate) mod grid {
    use super::*;

    const TERRAIN: [(Terrain, char); 10] = [
        (Terrain::Grassland, 'g'),
        (Terrain::Plains, 'p'),
        (Terrain::Desert, 'd'),
        (Terrain::Tundra, 't'),
        (Terrain::Hill, 'h'),
        (Terrain::Mountain, 'm'),
        (Terrain::Coast, 'c'),
        (Terrain::Sea, 's'),
        (Terrain::Ocean, 'o'),
        (Terrain::Ice, 'i'),
    ];
    const VEGETATION: [(Vegetation, char); 3] = [
        (Vegetation::None, '.'),
        (Vegetation::Forest, 'f'),
        (Vegetation::Jungle, 'j'),
    ];
    const VISIBILITY: [(Visibility, char); 3] = [
        (Visibility::Unseen, '.'),
        (Visibility::Revealed, '-'),
        (Visibility::Visible, '#'),
    ];

    /// The most players that `owners` has characters for.
    pub const MAX_OWNERS: usize = 36;

    fn letter<T: PartialEq + Copy>(table: &[(T, char)], value: T) -> char {
        let entry = table.iter().find(|entry| entry.0 == value);
        entry.map_or('?', |entry| entry.1)
    }

    fn value<T: Copy>(table: &[(T, char)], letter: char) -> Option<T> {
        let entry = table.iter().find(|entry| entry.1 == letter);
        entry.map(|entry| entry.0)
    }

    pub fn terrain_letter(terrain: Terrain) -> char {
        letter(&TERRAIN, terrain)
    }

    pub fn terrain(letter: char) -> Option<Terrain> {
        value(&TERRAIN, letter)
    }

    pub fn vegetation_letter(vegetation: Vegetation) -> char {
        letter(&VEGETATION, vegetation)
    }

    pub fn vegetation(letter: char) -> Option<Vegetation> {
        value(&VEGETATION, letter)
    }

    pub fn visibility_letter(visibility: Visibility) -> char {
        letter(&VISIBILITY, visibility)
    }

    pub fn visibility(letter: char) -> Option<Visibility> {
        value(&VISIBILITY, letter)
    }

    pub fn owner_letter(owner: Option<PlayerId>) -> char {
        let digit = |player: PlayerId| char::from_digit(player.0.into(), MAX_OWNERS as u32);
        owner.map_or(Some('.'), digit).unwrap_or('?')
    }

    pub fn owner(letter: char) -> Option<Option<PlayerId>> {
        match letter {
            '.' => Some(None),
            // Lower case only, as `owner_letter` writes it
            'A'..='Z' => None,
            _ => {
                let digit = letter.to_digit(MAX_OWNERS as u32)?;
                Some(Some(PlayerId(digit as u8)))
            }
        }
    }

    /// Writes a grid of `width` columns as rows.
    pub fn rows<T: Copy>(cells: &[T], width: u32, letter: impl Fn(T) -> char) -> Vec<String> {
        let rows = cells.chunks(width.max(1) as usize);
        rows.map(|row| row.iter().map(|&cell| letter(cell)).collect())
            .collect()
    }

    /// Reads a grid from its rows: None if there are no rows, and an error if
    /// the rows are not the size of the map or hold a character that means
    /// nothing.
    pub fn cells<T>(
        name: &str,
        rows: &[String],
        (width, height): (u32, u32),
        value: impl Fn(char) -> Option<T>,
    ) -> Result<Option<Vec<T>>, LoadError> {
        if rows.is_empty() {
            return Ok(None);
        }
        if rows.len() != height as usize {
            return Err(LoadError::Invalid(format!(
                "{name} has {} rows, and the map {height}",
                rows.len()
            )));
        }
        let mut cells = Vec::with_capacity((width * height) as usize);
        for (y, row) in rows.iter().enumerate() {
            if row.chars().count() != width as usize {
                return Err(LoadError::Invalid(format!(
                    "row {y} of {name} has {} tiles, and the map is {width} wide",
                    row.chars().count()
                )));
            }
            for letter in row.chars() {
                let cell = value(letter).ok_or_else(|| {
                    LoadError::Invalid(format!("'{letter}' in row {y} of {name} means nothing"))
                })?;
                cells.push(cell);
            }
        }
        Ok(Some(cells))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn small_game() -> SavedGame {
        SavedGame::from_json(
            r#"{
                "map": {"width": 3, "height": 2, "terrain": ["ggh", "cco"]},
                "players": [{"civilization": "rome"}, {}],
                "units": [{"type": "warrior", "owner": 0, "at": [1, 0]}],
                "cities": [{"name": "Rome", "owner": 0, "at": [0, 0], "producing": "wealth"}]
            }"#,
        )
        .unwrap()
    }

    #[test]
    fn test_what_a_saved_game_leaves_out_has_its_default() {
        let game = small_game();
        assert_eq!(game.version, SAVE_VERSION);
        assert_eq!(game.mods, ["base"]);
        assert_eq!((game.turn, game.current_player), (1, 0));
        assert_eq!(game.max_turns, None);
        assert!(game.players[1].alive);
        assert_eq!(game.players[1].civilization, None);
        assert_eq!(game.units[0].at, At(1, 0));
        assert_eq!(game.units[0].hp, None);
        assert!(!game.units[0].fortified);
        assert_eq!(game.cities[0].population, 1);
        assert_eq!(game.cities[0].producing, Some(SavedProduction::Wealth));
        assert_eq!(game.cities[0].worked_tiles, None);
        assert!(game.mod_state.is_null());
    }

    #[test]
    fn test_a_saved_game_reads_back_from_the_json_it_writes() {
        let mut game = small_game();
        game.cities[0].producing = Some(SavedProduction::Unit("warrior".to_string()));
        game.units[0]
            .attrs
            .insert("xp".to_string(), SavedAttr::Int(3));
        game.units[0]
            .attrs
            .insert("veteran".to_string(), SavedAttr::Bool(true));
        game.mod_state = serde_json::json!({"quests": {"done": 2}});

        let json = game.to_json();
        assert_eq!(SavedGame::from_json(&json).unwrap(), game);
    }

    #[test]
    fn test_json_puts_what_is_long_on_lines_of_its_own() {
        let mut game = small_game();
        game.map = SavedMap {
            width: 40,
            height: 3,
            terrain: vec!["g".repeat(40); 3],
            ..game.map
        };
        game.units = vec![game.units[0].clone(); 4];

        let json = game.to_json();
        let lines: Vec<&str> = json
            .lines()
            .map(|line| line.trim_end_matches(','))
            .collect();
        // Each row of the map is a line, and so is each unit
        let row = format!("      \"{}\"", "g".repeat(40));
        assert_eq!(lines.iter().filter(|line| **line == row).count(), 3);
        let unit = r#"    {"at":[1,0],"owner":0,"type":"warrior"}"#;
        assert_eq!(lines.iter().filter(|line| **line == unit).count(), 4);
        // What is short stays together
        assert!(lines.contains(&r#"  "mods": ["base"]"#));
        assert!(lines.iter().all(|line| line.len() <= ENTRY_WIDTH));
        assert_eq!(SavedGame::from_json(&json).unwrap(), game);
    }

    #[test]
    fn test_a_field_that_means_nothing_is_an_error() {
        let error =
            SavedGame::from_json(r#"{"map": {"width": 1, "height": 1}, "players": [{"golf": 3}]}"#)
                .unwrap_err();
        assert!(matches!(&error, LoadError::Format(text) if text.contains("golf")));
    }

    #[test]
    fn test_grid_rows_read_back_as_they_were_written() {
        let terrain = [
            Terrain::Grassland,
            Terrain::Hill,
            Terrain::Ocean,
            Terrain::Ice,
            Terrain::Coast,
            Terrain::Sea,
        ];
        let rows = grid::rows(&terrain, 3, grid::terrain_letter);
        assert_eq!(rows, ["gho", "ics"]);
        let back = grid::cells("terrain", &rows, (3, 2), grid::terrain).unwrap();
        assert_eq!(back.as_deref(), Some(&terrain[..]));

        let owners = [None, Some(PlayerId(0)), Some(PlayerId(35))];
        let rows = grid::rows(&owners, 3, grid::owner_letter);
        assert_eq!(rows, [".0z"]);
        let back = grid::cells("owners", &rows, (3, 1), grid::owner).unwrap();
        assert_eq!(back.as_deref(), Some(&owners[..]));
    }

    #[test]
    fn test_grid_rows_of_the_wrong_size_or_letters_are_errors() {
        let rows =
            |rows: &[&str]| -> Vec<String> { rows.iter().map(|row| row.to_string()).collect() };
        let read = |rows: &[String]| grid::cells("terrain", rows, (3, 2), grid::terrain);

        assert_eq!(read(&[]), Ok(None));
        assert!(matches!(read(&rows(&["ggg"])), Err(LoadError::Invalid(_))));
        assert!(matches!(
            read(&rows(&["ggg", "gg"])),
            Err(LoadError::Invalid(_))
        ));
        assert!(matches!(
            read(&rows(&["ggg", "ggx"])),
            Err(LoadError::Invalid(_))
        ));
    }
}
