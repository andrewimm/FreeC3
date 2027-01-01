//! The ring that turns under the selected unit.
//!
//! Civ3 keeps it as an animation rather than on a sprite sheet: one direction of
//! frames, each a little smaller than a tile, in which four markers travel around a
//! ring. The frames go into a texture one below the other and are drawn with the map
//! sprite pipeline, centered on the unit's tile.
//!
//! The animation is painted in greys, and its markers go from white to a dark grey
//! and back as it plays. Here the reticle is light laid over the map: how bright a
//! pixel is painted says how solid its white is, so the markers fade where they
//! would turn dark.

use std::path::Path;

use fc3_flic::FlicAnimation;

use crate::instances::SpriteInstance;
use crate::renderer::create_atlas_bind_group;
use crate::unit_atlas::resolve_case_insensitive;

/// Where a Civ3 install keeps the animation.
const RETICLE_FILE: &str = "Art/Animations/Cursor/Cursor.flc";

/// Sprite pixels per iso unit: a tile is 2×1 iso units and 128×64 pixels.
const PIXELS_PER_ISO_UNIT: f32 = 64.0;

/// The frames of the reticle: how many, how large and how long each one shows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReticleFrames {
    pub count: u32,
    pub width: u32,
    pub height: u32,
    pub frame_ms: u32,
}

impl ReticleFrames {
    /// The layout of an animation's first direction, or `None` when it has no frames.
    /// The ring frame that closes a direction repeats the first one and is left out.
    fn of(animation: &FlicAnimation) -> Option<Self> {
        let count = u32::from(animation.animation_length);
        let (width, height) = (u32::from(animation.width), u32::from(animation.height));
        let bytes = count as usize * width as usize * height as usize * 4;
        if count == 0 || animation.frame_data.len() < bytes {
            return None;
        }
        Some(ReticleFrames {
            count,
            width,
            height,
            frame_ms: animation.frame_delay.max(1),
        })
    }

    /// The frame showing `seconds` after the animation started; it plays in a loop.
    pub fn frame_at(&self, seconds: f32) -> u32 {
        let elapsed_ms = (seconds.max(0.0) * 1000.0) as u64;
        ((elapsed_ms / u64::from(self.frame_ms)) % u64::from(self.count)) as u32
    }

    /// Where a frame is in the texture, as [u, v, w, h].
    fn atlas_rect(&self, frame: u32) -> [f32; 4] {
        let step = 1.0 / self.count as f32;
        [0.0, frame as f32 * step, 1.0, step]
    }

    /// The reticle for a unit at `position`, in tile coordinates, at a time on the
    /// animation clock.
    pub fn instance(&self, position: [f32; 2], seconds: f32) -> SpriteInstance {
        let width = self.width as f32 / PIXELS_PER_ISO_UNIT;
        let height = self.height as f32 / PIXELS_PER_ISO_UNIT;
        SpriteInstance {
            position,
            quad: [-width / 2.0, -height / 2.0, width, height],
            atlas_rect: self.atlas_rect(self.frame_at(seconds)),
            tint: [1.0; 4],
        }
    }
}

/// Make light of the painted pixels of RGBA frames: each becomes white, as solid as
/// it was bright. Haze is that already, and shadow and the clear background stay.
fn paint_as_light(rgba: &mut [u8]) {
    for pixel in rgba.chunks_exact_mut(4) {
        if pixel[3] == u8::MAX {
            let brightness = pixel[0].max(pixel[1]).max(pixel[2]);
            pixel.copy_from_slice(&[u8::MAX, u8::MAX, u8::MAX, brightness]);
        }
    }
}

/// The reticle's frames as a texture, one frame below the other.
pub struct ReticleAtlas {
    pub bind_group: wgpu::BindGroup,
    pub frames: ReticleFrames,
}

impl ReticleAtlas {
    /// Load the reticle from a Civ3 install. `None` when the install has no such
    /// animation or it cannot be read; the caller then marks the selection itself.
    pub fn from_resource_dir(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layout: &wgpu::BindGroupLayout,
        resource_dir: &Path,
    ) -> Option<Self> {
        let path = resolve_case_insensitive(resource_dir, RETICLE_FILE)?;
        let data = std::fs::read(&path)
            .map_err(|e| log::warn!("Failed to read {}: {}", path.display(), e))
            .ok()?;
        let mut animation = fc3_flic::read_flic(&data)
            .map_err(|e| log::warn!("Failed to decode {}: {:?}", path.display(), e))
            .ok()?;
        let frames = ReticleFrames::of(&animation)?;
        paint_as_light(&mut animation.frame_data);

        // Frames follow one another in the decoded data, which is the texture's layout
        let atlas_height = frames.height * frames.count;
        let bytes = (frames.width * atlas_height * 4) as usize;
        let bind_group = create_atlas_bind_group(
            device,
            queue,
            layout,
            "reticle_atlas",
            frames.width,
            atlas_height,
            &animation.frame_data[..bytes],
        );
        Some(ReticleAtlas { bind_group, frames })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frames() -> ReticleFrames {
        ReticleFrames {
            count: 30,
            width: 96,
            height: 48,
            frame_ms: 80,
        }
    }

    fn animation(directions: u16, length: u16, pixels: usize) -> FlicAnimation {
        FlicAnimation {
            width: 4,
            height: 2,
            frame_count: directions * (length + 1),
            frame_delay: 0,
            num_animations: directions,
            animation_length: length,
            frame_data: vec![0; pixels * 4],
        }
    }

    #[test]
    fn test_reticle_frame_advances_with_the_clock_and_loops() {
        let frames = frames();

        assert_eq!(frames.frame_at(0.0), 0);
        assert_eq!(frames.frame_at(0.079), 0);
        assert_eq!(frames.frame_at(0.081), 1);
        assert_eq!(frames.frame_at(2.39), 29);
        // 30 frames of 80 ms: back at the start after 2.4 seconds
        assert_eq!(frames.frame_at(2.41), 0);
        assert_eq!(frames.frame_at(-1.0), 0);
    }

    #[test]
    fn test_reticle_frames_are_stacked_down_the_texture() {
        let frames = frames();

        assert_eq!(frames.atlas_rect(0), [0.0, 0.0, 1.0, 1.0 / 30.0]);
        let last = frames.atlas_rect(29);
        assert!((last[1] + last[3] - 1.0).abs() < 1e-6);
    }

    #[test]
    fn test_reticle_is_centered_on_the_units_tile_at_sprite_size() {
        let instance = frames().instance([3.5, 7.0], 0.0);

        assert_eq!(instance.position, [3.5, 7.0]);
        // 96×48 pixels are 1.5×0.75 iso units
        assert_eq!(instance.quad, [-0.75, -0.375, 1.5, 0.75]);
        assert_eq!(instance.tint, [1.0; 4]);
    }

    #[test]
    fn test_reticle_layout_leaves_out_the_ring_frame() {
        // One direction of three frames and its ring frame, 4×2 pixels each
        let frames = ReticleFrames::of(&animation(1, 3, 4 * 8)).unwrap();

        assert_eq!(frames.count, 3);
        assert_eq!((frames.width, frames.height), (4, 2));
        // A delay of zero would never advance
        assert_eq!(frames.frame_ms, 1);
    }

    #[test]
    fn test_a_painted_pixel_of_the_reticle_is_white_as_solid_as_it_was_bright() {
        let mut pixels = [
            [255, 255, 255, 255], // white stays solid
            [73, 73, 73, 255],    // a dark grey is a faint white
            [0, 0, 0, 255],       // and black is nothing
            [136, 136, 137, 255], // a tinted grey counts by its brightest part
        ]
        .concat();
        paint_as_light(&mut pixels);

        assert_eq!(pixels[0..4], [255, 255, 255, 255]);
        assert_eq!(pixels[4..8], [255, 255, 255, 73]);
        assert_eq!(pixels[8..12], [255, 255, 255, 0]);
        assert_eq!(pixels[12..16], [255, 255, 255, 137]);
    }

    #[test]
    fn test_haze_shadow_and_background_of_the_reticle_stay_as_they_are() {
        let before = [[255, 255, 255, 79], [0, 0, 0, 51], [0, 0, 0, 0]].concat();
        let mut pixels = before.clone();
        paint_as_light(&mut pixels);

        assert_eq!(pixels, before);
    }

    #[test]
    fn test_reticle_layout_refuses_an_animation_without_its_frames() {
        assert_eq!(ReticleFrames::of(&animation(1, 0, 8)), None);
        assert_eq!(ReticleFrames::of(&animation(1, 3, 2 * 8)), None);
    }
}
