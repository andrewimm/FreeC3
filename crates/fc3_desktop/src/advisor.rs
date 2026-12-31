//! Civ3's advisor portraits: each sheet in Art/SmallHeads/ is a 4×4 grid of
//! 150×150 pictures.

/// Rows in the advisor atlas (top to bottom).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub enum Age {
    Ancient,
    Medieval,
    Industrial,
    Modern,
}

/// Columns in the advisor atlas (left to right).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub enum Emotion {
    Happy,
    Angry,
    Sad,
    Surprised,
}

const CELL_SIZE: f32 = 150.0;

/// Compute the normalized UV rect `[u, v, w, h]` for a given age + emotion
/// within an advisor atlas of the given pixel dimensions.
pub fn advisor_uv_rect(
    age: Age,
    emotion: Emotion,
    atlas_width: u32,
    atlas_height: u32,
) -> [f32; 4] {
    let px = emotion as usize as f32 * CELL_SIZE;
    let py = age as usize as f32 * CELL_SIZE;
    let aw = atlas_width as f32;
    let ah = atlas_height as f32;

    // Half-texel inset to prevent edge sampling artifacts.
    [
        (px + 0.5) / aw,
        (py + 0.5) / ah,
        (CELL_SIZE - 1.0) / aw,
        (CELL_SIZE - 1.0) / ah,
    ]
}
