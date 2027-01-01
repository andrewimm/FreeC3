use fc3_core::tile::{Terrain, Vegetation};
use fc3_core::types::{ImprovementId, PlayerId};

/// A color as it is meant to look on screen, sRGB-encoded with channels from 0 to 1.
///
/// The render target and the textures are sRGB, so the shaders calculate in linear
/// light. A color goes into GPU instance data through `to_linear`, and nothing else
/// converts it; being a type of its own keeps it from getting there without.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Srgb(pub [f32; 3]);

impl Srgb {
    pub const WHITE: Srgb = Srgb([1.0; 3]);

    pub fn to_linear(self) -> [f32; 3] {
        self.0.map(|c| {
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        })
    }

    /// Blend `t` of `tint` into this color.
    pub fn mix(self, tint: Srgb, t: f32) -> Srgb {
        Srgb(std::array::from_fn(|i| {
            self.0[i] * (1.0 - t) + tint.0[i] * t
        }))
    }

    /// Scale the brightness by `factor` (0 is black, 1 leaves the color as it is).
    pub fn darken(self, factor: f32) -> Srgb {
        Srgb(self.0.map(|c| c * factor))
    }

    /// Add `amount` to every channel.
    pub fn brighten(self, amount: f32) -> Srgb {
        Srgb(self.0.map(|c| (c + amount).min(1.0)))
    }
}

/// Map terrain types to colors for rendering.
pub fn terrain_color(terrain: Terrain) -> Srgb {
    Srgb(match terrain {
        Terrain::Grassland => [0.30, 0.60, 0.20],
        Terrain::Plains => [0.70, 0.65, 0.30],
        Terrain::Desert => [0.90, 0.85, 0.55],
        Terrain::Tundra => [0.70, 0.75, 0.70],
        Terrain::Hill => [0.55, 0.50, 0.30],
        Terrain::Mountain => [0.50, 0.48, 0.45],
        Terrain::Coast => [0.35, 0.55, 0.80],
        Terrain::Sea => [0.25, 0.42, 0.70],
        Terrain::Ocean => [0.15, 0.30, 0.60],
        Terrain::Ice => [0.85, 0.90, 0.95],
    })
}

/// Apply a vegetation tint over a base terrain color.
/// Uses 75% vegetation color + 25% base terrain for strong visual distinction.
pub fn vegetation_tint(base: Srgb, vegetation: Vegetation) -> Srgb {
    let (tint, t) = match vegetation {
        Vegetation::None => return base,
        Vegetation::Forest => ([0.15, 0.45, 0.15], 0.75),
        Vegetation::Jungle => ([0.10, 0.40, 0.10], 0.75),
    };
    base.mix(Srgb(tint), t)
}

/// Map player IDs to distinct, high-contrast colors.
pub fn player_color(player: PlayerId) -> Srgb {
    Srgb(match player.0 {
        0 => [0.90, 0.20, 0.20], // Red
        1 => [0.20, 0.50, 0.90], // Blue
        2 => [0.20, 0.80, 0.20], // Green
        3 => [0.85, 0.70, 0.10], // Yellow
        4 => [0.70, 0.30, 0.85], // Purple
        5 => [0.90, 0.50, 0.15], // Orange
        6 => [0.15, 0.80, 0.80], // Cyan
        7 => [0.85, 0.40, 0.60], // Pink
        _ => [0.60, 0.60, 0.60], // Gray fallback
    })
}

/// Brown road tint: blend terrain color with brown.
pub fn road_tint(base: Srgb) -> Srgb {
    base.mix(Srgb([0.55, 0.40, 0.25]), 0.3)
}

/// Subtle improvement tint: mine=brown/amber, irrigation=blue-green.
pub fn improvement_tint(base: Srgb, improvement: ImprovementId) -> Srgb {
    let (tint, t) = match improvement.0 {
        1 => ([0.65, 0.45, 0.20], 0.25), // Mine: amber/brown
        2 => ([0.20, 0.55, 0.50], 0.25), // Irrigation: blue-green
        _ => return base,
    };
    base.mix(Srgb(tint), t)
}

/// Blend player ownership color into tile at 15%.
pub fn ownership_tint(base: Srgb, player: PlayerId) -> Srgb {
    base.mix(player_color(player), 0.15)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What an sRGB render target does with the linear value it is given.
    fn encode(linear: [f32; 3]) -> [f32; 3] {
        linear.map(|c| {
            if c <= 0.0031308 {
                c * 12.92
            } else {
                1.055 * c.powf(1.0 / 2.4) - 0.055
            }
        })
    }

    #[test]
    fn test_colors_reach_the_screen_as_written() {
        let players = (0..9).map(|i| player_color(PlayerId(i)));
        let limits = [Srgb([0.0; 3]), Srgb([0.02; 3]), Srgb::WHITE];
        for color in players.chain(limits) {
            let shown = encode(color.to_linear());
            for (shown, written) in shown.iter().zip(color.0) {
                assert!((shown - written).abs() < 1e-3, "{color:?} shows as {shown}");
            }
        }
    }

    #[test]
    fn test_tints_blend_toward_the_tint_color() {
        let base = Srgb([0.2, 0.4, 0.6]);
        assert_eq!(base.mix(Srgb::WHITE, 0.0), base);
        assert_eq!(base.mix(Srgb::WHITE, 1.0), Srgb::WHITE);
        assert_eq!(base.brighten(0.5).0[2], 1.0);
    }
}
