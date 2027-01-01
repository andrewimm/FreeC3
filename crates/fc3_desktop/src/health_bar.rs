//! The bar beside a unit that tells how it is.
//!
//! Civ3 has no picture of the bar. It is drawn block by block, one block for each hit
//! point the unit can have, so its length tells the unit's experience and its colored
//! blocks the unit's health. A unit that neither attacks nor defends has no bar.
//!
//! Only the light on top of it is art, and that one tells something else: how much of
//! its movement the unit has left. `Art/interface/MovementLED.pcx` holds five of them in
//! a row, from a unit that has not moved to one that can move no more. Without the art,
//! plain lights stand in. The light is for the player whose unit it is, and not on a
//! unit that is fortified.

use std::path::Path;

use fc3_core::protocol::UnitSnapshot;
use fc3_core::types::PlayerId;
use fc3_pcx::PcxImage;

use crate::colors::Srgb;
use crate::instances::SpriteInstance;
use crate::renderer::{create_atlas_bind_group, load_pcx};
use crate::unit_atlas::resolve_case_insensitive;

/// Where a Civ3 install keeps the lights.
const LIGHTS_FILE: &str = "Art/interface/MovementLED.pcx";

/// Sprite pixels per iso unit: a tile is 2×1 iso units and 128×64 pixels.
const PIXELS_PER_ISO_UNIT: f32 = 64.0;

/// A light is a square of so many pixels, and there are so many of them. On the sheet
/// each has a frame of one pixel around it, which neighbors share.
const LIGHT: u32 = 6;
const LIGHTS: u32 = 5;
const SHEET_PITCH: u32 = LIGHT + 1;

/// The texture: the lights side by side, and after them a white square for the parts
/// of the bar that are a plain color.
const CELLS: u32 = LIGHTS + 1;
const ATLAS_WIDTH: u32 = CELLS * LIGHT;

/// The bar, in sprite pixels: a block for a hit point, a line between two blocks and
/// around them all.
const BLOCK_WIDTH: f32 = 2.0;
const BLOCK_HEIGHT: f32 = 4.0;
const LINE: f32 = 1.0;
const BAR_WIDTH: f32 = BLOCK_WIDTH + 2.0 * LINE;
/// Where it stands: its left edge and its foot, from the center of the unit's tile.
/// It is beside the unit's head and shoulders.
const BAR_LEFT: f32 = -27.0;
const BAR_FOOT: f32 = -8.0;
/// A bar has no more blocks than this. A unit with more hit points has each block
/// stand for several.
const MOST_BLOCKS: i32 = 10;
/// The lines under the bar of a unit that is not alone on its tile count the units
/// there, up to so many
const MOST_STACK_LINES: usize = 5;

const GOOD: Srgb = Srgb([0.0, 0.82, 0.0]);
const FAIR: Srgb = Srgb([0.85, 0.82, 0.0]);
const POOR: Srgb = Srgb([0.85, 0.0, 0.0]);
const LOST: Srgb = Srgb([0.26, 0.26, 0.26]);
const GROUND: Srgb = Srgb([0.0, 0.0, 0.0]);
const FRAME: Srgb = Srgb([0.0, 0.0, 0.0]);
const FORTIFIED_FRAME: Srgb = Srgb::WHITE;

/// What the bar tells of a unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UnitCondition {
    pub hp: i32,
    pub max_hp: i32,
    pub movement: i32,
    pub max_movement: i32,
    pub fortified: bool,
    /// Whether it is a unit of the player who is looking
    pub own: bool,
    /// How many units are on its tile, itself among them
    pub stack: usize,
}

impl UnitCondition {
    /// What the bar of a unit tells the player `viewer`, or `None` for a unit that has
    /// no bar: one that neither attacks nor defends.
    pub fn of(unit: &UnitSnapshot, stack: usize, viewer: PlayerId) -> Option<Self> {
        if unit.unit_type.attack == 0 && unit.unit_type.defense == 0 {
            return None;
        }
        Some(UnitCondition {
            hp: unit.hp,
            max_hp: unit.max_hp,
            movement: unit.movement,
            max_movement: unit.max_movement,
            fortified: unit.fortified,
            own: unit.owner == viewer,
            stack,
        })
    }

    /// Whether the bar has its light: on a unit of the player's own that may be sent
    /// somewhere, which one that is fortified is not waiting for.
    fn has_light(&self) -> bool {
        self.own && !self.fortified
    }

    /// How many blocks the bar has, and how many of them the unit still has.
    fn blocks(&self) -> (i32, i32) {
        let max_hp = self.max_hp.max(1);
        let hp = self.hp.clamp(0, max_hp);
        if max_hp <= MOST_BLOCKS {
            (max_hp, hp)
        } else {
            // A block that is begun counts: only a dead unit has none
            (MOST_BLOCKS, (hp * MOST_BLOCKS + max_hp - 1) / max_hp)
        }
    }

    /// The color of the blocks the unit still has: by whether that is more than two
    /// thirds of them, more than one third, or less.
    fn health_color(&self) -> Srgb {
        let (max_hp, hp) = (self.max_hp.max(1), self.hp);
        if hp * 3 > max_hp * 2 {
            GOOD
        } else if hp * 3 > max_hp {
            FAIR
        } else {
            POOR
        }
    }

    /// Which of the lights is on: the first for a unit with all of its movement, the
    /// last for one with none, and those between by how much is gone.
    fn light(&self) -> u32 {
        let (left, all) = (self.movement.max(0), self.max_movement.max(1));
        if left >= all {
            0
        } else if left == 0 {
            LIGHTS - 1
        } else {
            let between = LIGHTS as i32 - 2;
            (1 + (all - left) * between / all).min(between) as u32
        }
    }

    /// The height of the bar without its light, in sprite pixels.
    fn bar_height(&self) -> f32 {
        let blocks = self.blocks().0 as f32;
        blocks * (BLOCK_HEIGHT + LINE) + LINE
    }

    /// Adds the bar of a unit drawn at `position`, in tile coordinates, to `out`: back
    /// to front, since the instances are drawn in that order.
    pub fn instances(&self, position: [f32; 2], out: &mut Vec<SpriteInstance>) {
        let mut plain = |left: f32, top: f32, width: f32, height: f32, color: Srgb| {
            out.push(sprite(position, [left, top, width, height], PLAIN, color));
        };
        let height = self.bar_height();
        let top = BAR_FOOT - height;

        let frame = if self.fortified {
            FORTIFIED_FRAME
        } else {
            FRAME
        };
        plain(BAR_LEFT, top, BAR_WIDTH, height, frame);
        let inside = [BAR_WIDTH - 2.0 * LINE, height - 2.0 * LINE];
        plain(BAR_LEFT + LINE, top + LINE, inside[0], inside[1], GROUND);

        // The blocks from the foot up: those the unit has, then those it has lost
        let (blocks, has) = self.blocks();
        for block in 0..blocks {
            let foot = BAR_FOOT - LINE - block as f32 * (BLOCK_HEIGHT + LINE);
            let color = if block < has {
                self.health_color()
            } else {
                LOST
            };
            let block_top = foot - BLOCK_HEIGHT;
            plain(BAR_LEFT + LINE, block_top, BLOCK_WIDTH, BLOCK_HEIGHT, color);
        }

        // A line under the bar for each unit on the tile, where there are several
        if self.stack > 1 {
            for line in 0..self.stack.min(MOST_STACK_LINES) {
                let line_top = BAR_FOOT + LINE + line as f32 * 2.0 * LINE;
                plain(BAR_LEFT, line_top, BAR_WIDTH, LINE, Srgb::WHITE);
            }
        }

        if !self.has_light() {
            return;
        }
        // The light is wider than the bar, and sits on the middle of it
        let light = LIGHT as f32;
        let light_left = BAR_LEFT - (light - BAR_WIDTH) / 2.0;
        let quad = [light_left, top - light, light, light];
        out.push(sprite(
            position,
            quad,
            light_rect(self.light()),
            Srgb::WHITE,
        ));
    }
}

/// Where a light is in the texture, as [u, v, w, h].
fn light_rect(light: u32) -> [f32; 4] {
    let step = 1.0 / CELLS as f32;
    [light as f32 * step, 0.0, step, 1.0]
}

/// The middle of the white square, and nothing around it: every pixel of a sprite
/// drawn with it has the color of its tint.
const PLAIN: [f32; 4] = [(LIGHTS as f32 + 0.5) / CELLS as f32, 0.5, 0.0, 0.0];

/// A sprite whose `quad` is given in sprite pixels from the center of the tile.
fn sprite(position: [f32; 2], quad: [f32; 4], atlas_rect: [f32; 4], tint: Srgb) -> SpriteInstance {
    let [red, green, blue] = tint.to_linear();
    SpriteInstance {
        position,
        quad: quad.map(|pixels| pixels / PIXELS_PER_ISO_UNIT),
        atlas_rect,
        tint: [red, green, blue, 1.0],
    }
}

/// The lights and the white square as a texture.
pub struct HealthBarAtlas {
    pub bind_group: wgpu::BindGroup,
}

impl HealthBarAtlas {
    /// Load the lights from a Civ3 install, or make plain ones where there is no
    /// install or it has no such sheet.
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layout: &wgpu::BindGroupLayout,
        resource_dir: Option<&Path>,
    ) -> Self {
        let sheet = resource_dir
            .and_then(|dir| resolve_case_insensitive(dir, LIGHTS_FILE))
            .and_then(|path| load_pcx(&path, |index| index >= 253));
        let pixels = sheet
            .as_ref()
            .and_then(lights_of_sheet)
            .unwrap_or_else(plain_lights);
        let bind_group = create_atlas_bind_group(
            device,
            queue,
            layout,
            "health_bar_atlas",
            ATLAS_WIDTH,
            LIGHT,
            &pixels,
        );
        HealthBarAtlas { bind_group }
    }
}

/// An empty texture but for its white square, as RGBA.
fn blank_atlas() -> Vec<u8> {
    let mut pixels = vec![0; (ATLAS_WIDTH * LIGHT * 4) as usize];
    for y in 0..LIGHT {
        for x in LIGHTS * LIGHT..ATLAS_WIDTH {
            let at = ((y * ATLAS_WIDTH + x) * 4) as usize;
            pixels[at..at + 4].copy_from_slice(&[255; 4]);
        }
    }
    pixels
}

/// The texture with the lights of the sheet, taken out of their frames. `None` for a
/// sheet that is too small to hold them.
fn lights_of_sheet(sheet: &PcxImage) -> Option<Vec<u8>> {
    let (width, height) = (sheet.width as u32, sheet.height as u32);
    if width < LIGHTS * SHEET_PITCH + 1 || height < LIGHT + 2 {
        log::warn!("{LIGHTS_FILE} is {width}×{height}: too small for its lights");
        return None;
    }
    let mut pixels = blank_atlas();
    for light in 0..LIGHTS {
        for y in 0..LIGHT {
            for x in 0..LIGHT {
                let from = (((1 + y) * width + 1 + light * SHEET_PITCH + x) * 4) as usize;
                let to = ((y * ATLAS_WIDTH + light * LIGHT + x) * 4) as usize;
                pixels[to..to + 4].copy_from_slice(&sheet.data[from..from + 4]);
            }
        }
    }
    Some(pixels)
}

/// The texture with lights of one color each, from green to red, with their corners
/// cut.
fn plain_lights() -> Vec<u8> {
    const COLORS: [[u8; 3]; LIGHTS as usize] = [
        [0, 200, 0],
        [140, 200, 0],
        [215, 200, 0],
        [230, 120, 0],
        [205, 0, 0],
    ];
    let mut pixels = blank_atlas();
    let edge = |v: u32| v == 0 || v == LIGHT - 1;
    for (light, [red, green, blue]) in COLORS.into_iter().enumerate() {
        for y in 0..LIGHT {
            for x in (0..LIGHT).filter(|&x| !(edge(x) && edge(y))) {
                let at = ((y * ATLAS_WIDTH + light as u32 * LIGHT + x) * 4) as usize;
                pixels[at..at + 4].copy_from_slice(&[red, green, blue, 255]);
            }
        }
    }
    pixels
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A unit of the player's own that has not moved, alone on its tile.
    fn unit(hp: i32, max_hp: i32) -> UnitCondition {
        UnitCondition {
            hp,
            max_hp,
            movement: 3,
            max_movement: 3,
            fortified: false,
            own: true,
            stack: 1,
        }
    }

    /// A unit as a player's view has it, with the strengths of its type.
    fn snapshot(attack: i32, defense: i32, owner: u8) -> UnitSnapshot {
        let unit_type = fc3_core::unit_type::UnitType {
            attack,
            defense,
            ..Default::default()
        };
        UnitSnapshot {
            id: fc3_core::id::GenId {
                index: 0,
                generation: 0,
            },
            unit_type: std::sync::Arc::new(unit_type),
            owner: PlayerId(owner),
            position: fc3_core::types::TileCoord { x: 1, y: 1 },
            hp: 2,
            max_hp: 3,
            experience: Default::default(),
            movement: 1,
            max_movement: 3,
            fortified: true,
            skipped: false,
            current_action: None,
            current_action_animation: None,
            destination: None,
            direction: Default::default(),
        }
    }

    fn lights(instances: &[SpriteInstance]) -> usize {
        instances.iter().filter(|i| i.atlas_rect != PLAIN).count()
    }

    #[test]
    fn test_a_unit_that_neither_attacks_nor_defends_has_no_bar() {
        let viewer = PlayerId(0);
        assert_eq!(UnitCondition::of(&snapshot(0, 0, 0), 1, viewer), None);
        // One that only defends, or only attacks, fights
        assert!(UnitCondition::of(&snapshot(0, 1, 0), 1, viewer).is_some());
        assert!(UnitCondition::of(&snapshot(2, 0, 0), 1, viewer).is_some());
    }

    #[test]
    fn test_the_bar_tells_what_the_view_has_of_the_unit() {
        let condition = UnitCondition::of(&snapshot(1, 1, 0), 3, PlayerId(0)).unwrap();
        let expected = UnitCondition {
            hp: 2,
            max_hp: 3,
            movement: 1,
            max_movement: 3,
            fortified: true,
            own: true,
            stack: 3,
        };
        assert_eq!(condition, expected);
        // To another player it is not a unit of their own
        let foreign = UnitCondition::of(&snapshot(1, 1, 0), 3, PlayerId(1)).unwrap();
        assert!(!foreign.own);
    }

    #[test]
    fn test_only_an_unfortified_unit_of_the_players_own_has_the_light() {
        let with = |own, fortified| {
            let condition = UnitCondition {
                own,
                fortified,
                ..unit(3, 3)
            };
            lights(&bar(condition))
        };
        assert_eq!(with(true, false), 1);
        assert_eq!(with(true, true), 0);
        assert_eq!(with(false, false), 0);
        assert_eq!(with(false, true), 0);
    }

    #[test]
    fn test_a_bar_without_its_light_is_otherwise_the_same() {
        let own = bar(unit(2, 4));
        let foreign = bar(UnitCondition {
            own: false,
            ..unit(2, 4)
        });
        assert_eq!(foreign[..], own[..own.len() - 1]);
    }

    fn bar(condition: UnitCondition) -> Vec<SpriteInstance> {
        let mut out = Vec::new();
        condition.instances([4.0, 7.0], &mut out);
        out
    }

    /// The quad of an instance in sprite pixels: left, top, width, height.
    fn pixels(instance: &SpriteInstance) -> [f32; 4] {
        instance.quad.map(|iso| iso * PIXELS_PER_ISO_UNIT)
    }

    fn colored(instances: &[SpriteInstance], color: Srgb) -> usize {
        let [red, green, blue] = color.to_linear();
        let tint = [red, green, blue, 1.0];
        let blocks = instances.iter().filter(|i| i.atlas_rect == PLAIN);
        blocks.filter(|i| i.tint == tint).count()
    }

    #[test]
    fn test_the_bar_is_as_long_as_the_unit_has_hit_points_to_lose() {
        // A conscript, a regular, a veteran and an elite unit
        let heights = [2, 3, 4, 5].map(|max_hp| pixels(&bar(unit(max_hp, max_hp))[0])[3]);
        assert_eq!(heights, [11.0, 16.0, 21.0, 26.0]);
    }

    #[test]
    fn test_the_bar_stands_on_the_same_foot_whatever_its_length() {
        for max_hp in [2, 5] {
            let [left, top, width, height] = pixels(&bar(unit(max_hp, max_hp))[0]);
            assert_eq!((left, width), (BAR_LEFT, 4.0));
            assert_eq!(top + height, BAR_FOOT);
        }
    }

    #[test]
    fn test_a_block_is_colored_for_each_hit_point_the_unit_has() {
        let whole = bar(unit(4, 4));
        assert_eq!((colored(&whole, GOOD), colored(&whole, LOST)), (4, 0));

        let wounded = bar(unit(2, 5));
        assert_eq!((colored(&wounded, FAIR), colored(&wounded, LOST)), (2, 3));
        // The blocks it has are at the foot of the bar
        let [red, green, blue] = FAIR.to_linear();
        let lowest = wounded.iter().find(|i| i.tint == [red, green, blue, 1.0]);
        let [_, top, _, height] = pixels(lowest.unwrap());
        assert_eq!(top + height, BAR_FOOT - LINE);
    }

    #[test]
    fn test_the_blocks_turn_from_green_to_yellow_to_red_as_the_unit_weakens() {
        let color = |hp, max_hp| unit(hp, max_hp).health_color();
        assert_eq!([color(5, 5), color(4, 5)], [GOOD, GOOD]);
        assert_eq!([color(3, 5), color(2, 5)], [FAIR, FAIR]);
        assert_eq!(color(1, 5), POOR);
        assert_eq!([color(3, 3), color(2, 3), color(1, 3)], [GOOD, FAIR, POOR]);
        assert_eq!([color(2, 2), color(1, 2)], [GOOD, FAIR]);
    }

    #[test]
    fn test_blocks_do_not_touch_each_other_or_the_frame() {
        let instances = bar(unit(3, 3));
        let frame = pixels(&instances[0]);
        let blocks: Vec<[f32; 4]> = instances[2..5].iter().map(pixels).collect();
        for block in &blocks {
            assert_eq!((block[2], block[3]), (BLOCK_WIDTH, BLOCK_HEIGHT));
            assert_eq!(block[0], frame[0] + LINE);
        }
        // From the foot up, a line apart
        assert_eq!(blocks[0][1] + BLOCK_HEIGHT, frame[1] + frame[3] - LINE);
        assert_eq!(blocks[1][1] + BLOCK_HEIGHT, blocks[0][1] - LINE);
        assert_eq!(blocks[2][1], frame[1] + LINE);
    }

    #[test]
    fn test_the_frame_of_a_fortified_unit_is_light() {
        let frame_of = |fortified| {
            let condition = UnitCondition {
                fortified,
                ..unit(3, 3)
            };
            bar(condition)[0].tint
        };
        assert_eq!(frame_of(true), [1.0; 4]);
        assert_eq!(frame_of(false), [0.0, 0.0, 0.0, 1.0]);
    }

    #[test]
    fn test_the_light_sits_on_top_of_the_bar() {
        for max_hp in [2, 5] {
            let instances = bar(unit(max_hp, max_hp));
            let frame = pixels(&instances[0]);
            let light = instances.last().unwrap();
            assert_eq!(light.atlas_rect, light_rect(0));
            assert_eq!(light.tint, [1.0; 4]);
            assert_eq!(pixels(light), [frame[0] - 1.0, frame[1] - 6.0, 6.0, 6.0]);
        }
    }

    #[test]
    fn test_the_light_tells_how_much_movement_is_left() {
        let light = |movement, max_movement| {
            let condition = UnitCondition {
                movement,
                max_movement,
                ..unit(3, 3)
            };
            condition.light()
        };
        // Movement is counted in thirds of a point
        assert_eq!(light(3, 3), 0);
        assert_eq!(light(2, 3), 2);
        assert_eq!(light(1, 3), 3);
        assert_eq!(light(0, 3), 4);
        assert_eq!(
            [light(6, 6), light(5, 6), light(3, 6), light(0, 6)],
            [0, 1, 2, 4]
        );
        assert_eq!(
            [light(9, 9), light(8, 9), light(1, 9), light(0, 9)],
            [0, 1, 3, 4]
        );
        // A unit that cannot move at all, or has more than its own
        assert_eq!([light(0, 0), light(5, 3)], [4, 0]);
    }

    #[test]
    fn test_a_unit_in_a_stack_has_a_line_under_its_bar_for_each_unit() {
        let lines = |stack| {
            let instances = bar(UnitCondition {
                stack,
                ..unit(3, 3)
            });
            let under = |i: &&SpriteInstance| pixels(i)[1] > BAR_FOOT;
            instances.iter().filter(under).count()
        };
        assert_eq!([lines(1), lines(2), lines(4), lines(9)], [0, 2, 4, 5]);
    }

    #[test]
    fn test_a_unit_with_many_hit_points_has_a_bar_of_ten_blocks() {
        let blocks = |hp, max_hp| unit(hp, max_hp).blocks();
        assert_eq!(blocks(10, 10), (10, 10));
        assert_eq!(blocks(1000, 1000), (10, 10));
        assert_eq!(blocks(500, 1000), (10, 5));
        // A block for what is left of one
        assert_eq!(blocks(1, 1000), (10, 1));
        assert_eq!(blocks(0, 1000), (10, 0));
        // And never none, or more than there are
        assert_eq!(blocks(3, 0), (1, 1));
        assert_eq!(blocks(9, 3), (3, 3));
    }

    #[test]
    fn test_the_bar_is_drawn_where_the_unit_is() {
        let instances = bar(unit(3, 3));
        assert!(instances.iter().all(|i| i.position == [4.0, 7.0]));
    }

    fn pixel(pixels: &[u8], x: u32, y: u32) -> [u8; 4] {
        let at = ((y * ATLAS_WIDTH + x) * 4) as usize;
        [pixels[at], pixels[at + 1], pixels[at + 2], pixels[at + 3]]
    }

    /// A sheet like that of the install: five lights, each of the color of its
    /// number, in frames of another color.
    fn sheet() -> PcxImage {
        let (width, height) = (36usize, 8usize);
        let mut data = vec![9u8; width * height * 4];
        for light in 0..5 {
            for y in 1..7 {
                for x in 0..6 {
                    let at = (y * width + 1 + light * 7 + x) * 4;
                    data[at..at + 4].copy_from_slice(&[light as u8 * 10, x as u8, y as u8, 255]);
                }
            }
        }
        PcxImage {
            width: width as u16,
            height: height as u16,
            data,
        }
    }

    #[test]
    fn test_the_lights_are_taken_from_their_frames_on_the_sheet() {
        let pixels = lights_of_sheet(&sheet()).unwrap();
        for light in 0..5u32 {
            for (x, y) in [(0u32, 0u32), (5, 0), (2, 3), (5, 5)] {
                let expected = [light as u8 * 10, x as u8, y as u8 + 1, 255];
                assert_eq!(pixel(&pixels, light * 6 + x, y), expected);
            }
        }
        // And the white square after them
        assert_eq!(pixel(&pixels, 30, 0), [255; 4]);
        assert_eq!(pixel(&pixels, 35, 5), [255; 4]);
    }

    #[test]
    fn test_a_sheet_too_small_for_the_lights_is_refused() {
        let mut small = sheet();
        small.height = 7;
        assert!(lights_of_sheet(&small).is_none());
    }

    #[test]
    fn test_without_art_there_are_five_plain_lights_and_the_white_square() {
        let pixels = plain_lights();
        let centers: Vec<[u8; 4]> = (0..5)
            .map(|light| pixel(&pixels, light * 6 + 3, 3))
            .collect();
        assert!(centers.iter().all(|center| center[3] == 255));
        // Each of a color of its own, the first green and the last red
        assert!(centers[0][1] > centers[0][0] && centers[4][0] > centers[4][1]);
        for pair in centers.windows(2) {
            assert_ne!(pair[0], pair[1]);
        }
        // With their corners cut
        assert_eq!(pixel(&pixels, 0, 0)[3], 0);
        assert_eq!(pixel(&pixels, 1, 0)[3], 255);
        assert_eq!(pixel(&pixels, 32, 2), [255; 4]);
    }

    #[test]
    fn test_plain_parts_of_the_bar_read_the_middle_of_the_white_square() {
        let [u, v, width, height] = PLAIN;
        let x = u * ATLAS_WIDTH as f32;
        assert!((30.0..36.0).contains(&x) && v == 0.5);
        assert_eq!((width, height), (0.0, 0.0));
    }
}
