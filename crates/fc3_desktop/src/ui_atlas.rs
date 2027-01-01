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
        let (pixels, _) = color.data.as_chunks_mut::<4>();
        let (alphas, _) = alpha.data.as_chunks::<4>();
        for (pixel, alpha) in pixels.iter_mut().zip(alphas) {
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

    /// Load a texture from a color PCX and an alpha PCX that holds the shapes of
    /// one band of it only: a sheet of buttons in several states, each state
    /// `pitch` rows below the last, has one mask for all of them. The mask is laid
    /// over each of the first `bands` bands, and the rest of the sheet is left
    /// transparent.
    pub fn from_color_and_band_alpha_pcx(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layout: &wgpu::BindGroupLayout,
        (color_path, alpha_path): (&Path, &Path),
        (pitch, bands): (usize, usize),
    ) -> Option<Self> {
        let mut color = load_pcx(color_path, |_| false)?;
        let alpha = load_pcx(alpha_path, |_| false)?;
        if alpha.width != color.width {
            log::warn!(
                "Color/alpha PCX width mismatch: {} vs {}",
                color.width,
                alpha.width
            );
            return None;
        }
        let width = color.width as usize;
        let (alphas, _) = alpha.data.as_chunks::<4>();
        let mask: Vec<u8> = alphas.iter().map(|pixel| pixel[0]).collect();
        apply_band_alpha(&mut color.data, width, &mask, pitch, bands);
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

/// Gives the RGBA pixels of a sheet, `width` across, the alpha of a mask as wide:
/// the mask's rows lie over the first rows of each of the sheet's first `bands`
/// bands of `pitch` rows. A pixel that no row of the mask covers is transparent.
fn apply_band_alpha(pixels: &mut [u8], width: usize, mask: &[u8], pitch: usize, bands: usize) {
    if width == 0 || pitch == 0 {
        return;
    }
    for (row, pixels) in pixels.chunks_exact_mut(width * 4).enumerate() {
        let (band, row_in_band) = (row / pitch, row % pitch);
        let covered = mask
            .chunks_exact(width)
            .nth(row_in_band)
            .filter(|_| band < bands);
        for (column, pixel) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            pixel[3] = covered.map_or(0, |mask| mask[column]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The alpha of each pixel of a sheet, row by row.
    fn alphas(pixels: &[u8], width: usize) -> Vec<Vec<u8>> {
        let row = |row: &[u8]| row.chunks_exact(4).map(|pixel| pixel[3]).collect();
        pixels.chunks_exact(width * 4).map(row).collect()
    }

    #[test]
    fn test_one_mask_gives_every_band_of_a_sheet_its_alpha() {
        // A sheet of 2 by 7, opaque all over: three bands of two rows and a row more
        let mut sheet = vec![255u8; 2 * 7 * 4];
        // The mask has the first row of a band only
        let mask = [200, 0];
        apply_band_alpha(&mut sheet, 2, &mask, 2, 3);
        assert_eq!(
            alphas(&sheet, 2),
            [
                [200, 0],
                [0, 0],
                [200, 0],
                [0, 0],
                [200, 0],
                [0, 0],
                // Past the last band nothing shows
                [0, 0]
            ]
        );
        // The colors are as they were
        assert!(sheet.chunks_exact(4).all(|pixel| pixel[..3] == [255; 3]));
    }

    #[test]
    fn test_a_mask_taller_than_a_band_is_cut_at_the_next_band() {
        let mut sheet = vec![255u8; 2 * 4];
        let mask = [10, 20, 30];
        apply_band_alpha(&mut sheet, 1, &mask, 2, 1);
        assert_eq!(alphas(&sheet, 1), [[10], [20]]);
    }
}
