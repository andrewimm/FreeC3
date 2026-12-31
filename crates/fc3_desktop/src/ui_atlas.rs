use std::path::{Path, PathBuf};

use crate::renderer::{create_atlas_bind_group, load_pcx};

/// A GPU texture loaded from a PCX file, for use as a UI atlas.
pub struct UIAtlas {
    pub bind_group: wgpu::BindGroup,
    pub width: u32,
    pub height: u32,
}

impl UIAtlas {
    fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layout: &wgpu::BindGroupLayout,
        width: u32,
        height: u32,
        rgba: &[u8],
    ) -> Self {
        UIAtlas {
            bind_group: create_atlas_bind_group(
                device, queue, layout, "ui_atlas", width, height, rgba,
            ),
            width,
            height,
        }
    }

    /// Load multiple PCX files and stack them vertically into one atlas.
    /// All PCX files must have the same width. The combined height is the sum.
    /// Returns the atlas plus the height of each individual layer (for UV offsets).
    /// If any file is missing the atlas is the fallback.
    pub fn from_pcx_stacked(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layout: &wgpu::BindGroupLayout,
        pcx_paths: &[PathBuf],
    ) -> (Self, u32) {
        let images: Option<Vec<_>> = pcx_paths
            .iter()
            .map(|path| load_pcx(path, |idx| idx >= 254 || idx == 70))
            .collect();
        let images = images.unwrap_or_default();
        let Some(first) = images.first() else {
            return (Self::fallback(device, queue, layout), 1);
        };
        let width = first.width as u32;
        let height = images.iter().map(|image| image.height as u32).sum();
        let stacked = images
            .iter()
            .map(|image| image.data.as_slice())
            .collect::<Vec<_>>()
            .concat();
        log::info!(
            "Loaded stacked UI atlas: {}x{} ({} layers)",
            width,
            height,
            images.len()
        );
        (
            Self::new(device, queue, layout, width, height, &stacked),
            first.height as u32,
        )
    }

    /// Load a texture from a color PCX and an alpha PCX.
    /// The color PCX provides RGB; the alpha PCX provides alpha (from any color channel,
    /// mapped linearly: 255 = fully opaque, 0 = fully transparent).
    pub fn from_color_alpha_pcx(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layout: &wgpu::BindGroupLayout,
        color_path: &Path,
        alpha_path: &Path,
    ) -> Option<Self> {
        let mut color = load_pcx(color_path, |idx| idx >= 254)?;
        let alpha = load_pcx(alpha_path, |idx| idx >= 254)?;
        if (alpha.width, alpha.height) != (color.width, color.height) {
            log::warn!(
                "Color/alpha PCX dimension mismatch: {}x{} vs {}x{}",
                color.width,
                color.height,
                alpha.width,
                alpha.height
            );
            return None;
        }
        for (pixel, alpha) in color
            .data
            .chunks_exact_mut(4)
            .zip(alpha.data.chunks_exact(4))
        {
            pixel[3] = alpha[0];
        }
        let (width, height) = (color.width as u32, color.height as u32);
        log::info!(
            "Loaded color+alpha UI atlas: {}x{} from {} + {}",
            width,
            height,
            color_path.display(),
            alpha_path.display()
        );
        Some(Self::new(device, queue, layout, width, height, &color.data))
    }

    /// Load a single PCX file with a caller-provided transparency predicate.
    pub fn from_pcx_single(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layout: &wgpu::BindGroupLayout,
        pcx_path: &Path,
        is_transparent: impl Fn(u8) -> bool,
    ) -> Option<Self> {
        let image = load_pcx(pcx_path, is_transparent)?;
        let (width, height) = (image.width as u32, image.height as u32);
        log::info!(
            "Loaded single PCX UI atlas: {}x{} from {}",
            width,
            height,
            pcx_path.display()
        );
        Some(Self::new(device, queue, layout, width, height, &image.data))
    }

    /// Create a 1x1 white fallback texture.
    pub fn fallback(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layout: &wgpu::BindGroupLayout,
    ) -> Self {
        Self::new(device, queue, layout, 1, 1, &[255, 255, 255, 255])
    }
}
