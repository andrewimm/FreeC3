//! The colors of the players on unit sprites.
//!
//! A unit's animation is drawn in the colors of a stand-in owner: the first
//! `TEAM_COLORS` entries of its palette. Civ3 keeps a set of those entries for every
//! color a civilization can have, in `Art/Units/Palettes/ntp00.pcx` and up: each file
//! is a single pixel with a palette. The sets go into one texture, a row each, and the
//! unit shader looks up the pixels that `fc3_flic::read_flic_team` marks in the row
//! of the unit's owner.

use std::path::Path;

use fc3_core::types::PlayerId;
use fc3_flic::TEAM_COLORS;

use crate::colors::{player_color, Srgb};
use crate::unit_atlas::resolve_case_insensitive;

/// The colors that one owner's units take, by palette index.
type ColorSet = [[u8; 3]; TEAM_COLORS];

/// The entry a set is known by. The first 16 are shades of one color from light to
/// dark, and this is the one in the middle.
const MAIN_SHADE: usize = 7;

/// The color sets of the install.
pub struct TeamPalettes {
    sets: Vec<ColorSet>,
}

impl TeamPalettes {
    /// Reads the sets, which are numbered from 00 without a gap. None when the
    /// install has none: units are then drawn in the colors of their files.
    pub fn from_resource_dir(resource_dir: &Path) -> Option<Self> {
        let mut sets = Vec::new();
        loop {
            let file = format!("Art/Units/Palettes/ntp{:02}.pcx", sets.len());
            let Some(path) = resolve_case_insensitive(resource_dir, &file) else {
                break;
            };
            let palette = std::fs::read(&path)
                .ok()
                .and_then(|bytes| fc3_pcx::read_pcx_palette(&bytes).ok());
            let Some(palette) = palette else {
                log::warn!("Failed to read the palette of {}", path.display());
                break;
            };
            let mut set = [[0; 3]; TEAM_COLORS];
            set.copy_from_slice(&palette[..TEAM_COLORS]);
            sets.push(set);
        }
        log::info!("Loaded {} sets of team colors", sets.len());
        (!sets.is_empty()).then_some(TeamPalettes { sets })
    }

    /// How many sets there are: the height of the texture.
    pub fn rows(&self) -> u32 {
        self.sets.len() as u32
    }

    /// The sets as an RGBA image, `TEAM_COLORS` wide, with a row for each.
    pub fn rgba(&self) -> Vec<u8> {
        let colors = self.sets.iter().flatten();
        colors.flat_map(|&[r, g, b]| [r, g, b, 255]).collect()
    }

    /// The row of each player's set, by player number. The players are given the
    /// sets nearest to their colors in the rest of the interface.
    pub fn player_rows(&self) -> Vec<u32> {
        let sets: Vec<Srgb> = self.sets.iter().map(|set| srgb(set[MAIN_SHADE])).collect();
        let players = (0..self.sets.len()).map(|player| player_color(PlayerId(player as u8)));
        nearest_sets(&sets, &players.collect::<Vec<_>>())
    }
}

fn srgb(color: [u8; 3]) -> Srgb {
    Srgb(color.map(|channel| f32::from(channel) / 255.0))
}

/// For each wanted color in turn, the set whose color is nearest to it among those
/// that no earlier one took. Once all are taken, sets are shared.
fn nearest_sets(sets: &[Srgb], wanted: &[Srgb]) -> Vec<u32> {
    let distance = |a: Srgb, b: Srgb| -> f32 {
        let channels = a.0.iter().zip(b.0);
        channels.map(|(a, b)| (a - b) * (a - b)).sum()
    };
    let mut taken = vec![false; sets.len()];
    let mut rows = Vec::with_capacity(wanted.len());
    for &color in wanted {
        if taken.iter().all(|&taken| taken) {
            taken.fill(false);
        }
        let free = (0..sets.len()).filter(|&set| !taken[set]);
        let nearest = free.min_by(|&a, &b| {
            let (a, b) = (distance(sets[a], color), distance(sets[b], color));
            a.total_cmp(&b)
        });
        let Some(nearest) = nearest else {
            // There are no sets at all
            rows.push(0);
            continue;
        };
        taken[nearest] = true;
        rows.push(nearest as u32);
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: Srgb = Srgb([0.9, 0.1, 0.1]);
    const DARK_RED: Srgb = Srgb([0.6, 0.0, 0.0]);
    const BLUE: Srgb = Srgb([0.1, 0.2, 0.9]);
    const GREY: Srgb = Srgb([0.5, 0.5, 0.5]);

    #[test]
    fn test_each_player_gets_the_set_nearest_to_their_color() {
        let sets = [GREY, BLUE, DARK_RED, RED];
        let rows = nearest_sets(&sets, &[Srgb([0.2, 0.3, 1.0]), Srgb([1.0, 0.2, 0.2])]);
        assert_eq!(rows, [1, 3]);
    }

    #[test]
    fn test_no_two_players_share_a_set_while_there_are_enough() {
        let sets = [GREY, BLUE, DARK_RED, RED];
        // Two players of the same red: the second takes the next nearest
        let rows = nearest_sets(&sets, &[RED, RED, RED]);
        assert_eq!(rows, [3, 2, 0]);
    }

    #[test]
    fn test_sets_are_shared_when_there_are_more_players_than_sets() {
        let rows = nearest_sets(&[BLUE, RED], &[RED, RED, RED, BLUE]);
        assert_eq!(rows, [1, 0, 1, 0]);
        assert_eq!(nearest_sets(&[], &[RED]), [0]);
    }

    #[test]
    fn test_sets_are_laid_out_one_to_a_row() {
        let mut first = [[0; 3]; TEAM_COLORS];
        let mut second = [[0; 3]; TEAM_COLORS];
        first[0] = [1, 2, 3];
        second[TEAM_COLORS - 1] = [4, 5, 6];
        let palettes = TeamPalettes {
            sets: vec![first, second],
        };

        let image = palettes.rgba();

        assert_eq!(palettes.rows(), 2);
        assert_eq!(image.len(), TEAM_COLORS * 2 * 4);
        assert_eq!(image[..4], [1, 2, 3, 255]);
        assert_eq!(image[image.len() - 4..], [4, 5, 6, 255]);
    }

    #[test]
    fn test_unit_shader_knows_the_alpha_that_marks_a_team_pixel() {
        let shader = include_str!("shaders/unit.wgsl");
        let constant = format!("const TEAM_ALPHA: f32 = {}.0;", fc3_flic::TEAM_ALPHA);
        assert!(shader.contains(&constant));
    }
}
