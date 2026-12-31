use std::path::Path;

use crate::renderer::{create_atlas_bind_group, load_pcx};

/// Holds a GPU texture for city sprites loaded from a Civ3 PCX sprite sheet.
///
/// The sprite sheet (e.g. rEURO.PCX) is a 3×4 grid:
///   columns = city size (town, city, metropolis)
///   rows    = era (ancient, medieval, industrial, modern)
///   Each sprite is 167×95 pixels.
pub struct CityAtlas {
    pub bind_group: wgpu::BindGroup,
    atlas_w: u32,
    atlas_h: u32,
}

const SPRITE_W: u32 = 167;
const SPRITE_H: u32 = 95;
const GRID_COLS: u32 = 3;
const GRID_ROWS: u32 = 4;

impl CityAtlas {
    /// Create a 1×1 transparent fallback (no city sprites loaded).
    pub fn fallback(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layout: &wgpu::BindGroupLayout,
    ) -> Self {
        Self::new(device, queue, layout, 1, 1, &[0, 0, 0, 0])
    }

    /// Load city sprites from a Civ3 resource directory.
    /// Looks for Art/Cities/rEURO.PCX (European cities).
    pub fn from_resource_dir(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layout: &wgpu::BindGroupLayout,
        resource_dir: &Path,
    ) -> Self {
        let pcx_path = resource_dir.join("Art").join("Cities").join("rEURO.PCX");
        let Some(image) = load_pcx(&pcx_path, |idx| idx >= 254) else {
            return Self::fallback(device, queue, layout);
        };
        let (width, height) = (image.width as u32, image.height as u32);
        log::info!(
            "Loaded city atlas: {}x{} from {}",
            width,
            height,
            pcx_path.display()
        );
        Self::new(device, queue, layout, width, height, &image.data)
    }

    fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layout: &wgpu::BindGroupLayout,
        width: u32,
        height: u32,
        rgba: &[u8],
    ) -> Self {
        CityAtlas {
            bind_group: create_atlas_bind_group(
                device,
                queue,
                layout,
                "city_atlas",
                width,
                height,
                rgba,
            ),
            atlas_w: width,
            atlas_h: height,
        }
    }

    /// Returns atlas UV rect [u, v, w, h] for a city sprite.
    /// `col` = size (0=town, 1=city, 2=metropolis)
    /// `row` = era (0=ancient, 1=medieval, 2=industrial, 3=modern)
    pub fn get_rect(&self, col: u32, row: u32) -> [f32; 4] {
        if self.atlas_w <= 1 {
            return [0.0; 4];
        }
        let col = col.min(GRID_COLS - 1);
        let row = row.min(GRID_ROWS - 1);
        let px_x = col * SPRITE_W;
        let px_y = row * SPRITE_H;
        [
            px_x as f32 / self.atlas_w as f32,
            px_y as f32 / self.atlas_h as f32,
            SPRITE_W as f32 / self.atlas_w as f32,
            SPRITE_H as f32 / self.atlas_h as f32,
        ]
    }
}
