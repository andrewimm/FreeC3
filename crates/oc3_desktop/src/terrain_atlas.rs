use std::collections::HashSet;
use std::path::Path;

use oc3_core::tile::Terrain;

/// Configuration for a Civ3 terrain PCX file.
/// Each PCX is a 9×9 grid of tiles encoding 3^4 = 81 neighbor-transition variants
/// for 3 terrain types.
struct TerrainFileConfig {
    filename: &'static str,
    terrains: [Terrain; 3],
}

/// Metadata for a loaded PCX file within the atlas.
struct LoadedFile {
    terrains: [Terrain; 3],
    tile_w: u32,
    tile_h: u32,
    y_offset: u32, // pixel offset in the vertical atlas
}

/// The 6 Civ3 terrain PCX files covering Grassland, Plains, Desert, Tundra, and Coast.
fn terrain_file_configs() -> Vec<TerrainFileConfig> {
    use Terrain::*;
    vec![
        TerrainFileConfig {
            filename: "xggc.pcx",
            terrains: [Grassland, Grassland, Coast],
        },
        TerrainFileConfig {
            filename: "xtgc.pcx",
            terrains: [Tundra, Grassland, Coast],
        },
        TerrainFileConfig {
            filename: "xdgc.pcx",
            terrains: [Desert, Grassland, Coast],
        },
        TerrainFileConfig {
            filename: "xdgp.pcx",
            terrains: [Desert, Grassland, Plains],
        },
        TerrainFileConfig {
            filename: "xdpc.pcx",
            terrains: [Desert, Plains, Coast],
        },
        TerrainFileConfig {
            filename: "xpgc.pcx",
            terrains: [Plains, Grassland, Coast],
        },
    ]
}

/// Metadata for a loaded overlay file (e.g. hills) within the atlas.
struct OverlayFile {
    tile_w: u32,
    tile_h: u32,
    grid_cols: u32,
    y_offset: u32, // pixel offset in the vertical atlas
}

/// Holds a GPU texture atlas of terrain tiles and per-file metadata for variant lookup.
pub struct TerrainAtlas {
    pub bind_group_layout: wgpu::BindGroupLayout,
    pub bind_group: wgpu::BindGroup,
    files: Vec<LoadedFile>,
    hill: Option<OverlayFile>,
    atlas_w: u32,
    atlas_h: u32,
}

impl TerrainAtlas {
    /// Create a 1×1 white fallback texture (no terrain textures loaded).
    pub fn fallback(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let (bind_group_layout, bind_group) =
            create_atlas_texture(device, queue, 1, 1, &[255, 255, 255, 255]);
        TerrainAtlas {
            bind_group_layout,
            bind_group,
            files: Vec::new(),
            hill: None,
            atlas_w: 1,
            atlas_h: 1,
        }
    }

    /// Load terrain textures from a Civ3 resource directory and build the atlas.
    /// Each PCX file is loaded as a full image and stacked vertically.
    pub fn from_resource_dir(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        resource_dir: &Path,
    ) -> Self {
        let configs = terrain_file_configs();
        let terrain_art_dir = resource_dir.join("Art").join("Terrain");

        // Load each PCX file as a full RGBA image
        struct RawFile {
            terrains: [Terrain; 3],
            width: u32,
            height: u32,
            data: Vec<u8>,
        }

        let mut raw_files: Vec<RawFile> = Vec::new();
        for config in &configs {
            let pcx_path = terrain_art_dir.join(config.filename);
            match std::fs::read(&pcx_path) {
                Ok(file_data) => match oc3_pcx::read_pcx(&file_data) {
                    Ok(image) => {
                        raw_files.push(RawFile {
                            terrains: config.terrains,
                            width: image.width as u32,
                            height: image.height as u32,
                            data: image.data,
                        });
                    }
                    Err(e) => {
                        log::warn!(
                            "Failed to decode PCX {}: {}",
                            pcx_path.display(),
                            e
                        );
                    }
                },
                Err(e) => {
                    log::warn!(
                        "Failed to read {}: {}",
                        pcx_path.display(),
                        e
                    );
                }
            }
        }

        if raw_files.is_empty() {
            log::warn!("No terrain PCX files loaded, using fallback");
            return Self::fallback(device, queue);
        }

        // Load hill overlay (xhills.pcx) — 4×4 grid
        struct RawOverlay {
            width: u32,
            height: u32,
            data: Vec<u8>,
        }
        let mut hill_raw: Option<RawOverlay> = None;
        let hills_path = terrain_art_dir.join("xhills.pcx");
        match std::fs::read(&hills_path) {
            Ok(file_data) => match oc3_pcx::read_pcx(&file_data) {
                Ok(image) => {
                    hill_raw = Some(RawOverlay {
                        width: image.width as u32,
                        height: image.height as u32,
                        data: image.data,
                    });
                }
                Err(e) => {
                    log::warn!("Failed to decode xhills.pcx: {}", e);
                }
            },
            Err(e) => {
                log::warn!("Failed to read xhills.pcx: {}", e);
            }
        }

        // All PCX files should have the same width; use the first as canonical
        let atlas_w = raw_files[0].width;
        let mut atlas_h: u32 = 0;
        let mut files: Vec<LoadedFile> = Vec::new();

        for raw in &raw_files {
            let tile_w = raw.width / 9;
            let tile_h = raw.height / 9;
            files.push(LoadedFile {
                terrains: raw.terrains,
                tile_w,
                tile_h,
                y_offset: atlas_h,
            });
            atlas_h += raw.height;
        }

        // Add hill overlay to atlas height
        let hill = hill_raw.as_ref().map(|h| {
            let ov = OverlayFile {
                tile_w: h.width / 4,
                tile_h: h.height / 4,
                grid_cols: 4,
                y_offset: atlas_h,
            };
            atlas_h += h.height;
            ov
        });

        // Build vertical atlas: stack all PCX images top to bottom
        let mut atlas_data = vec![0u8; (atlas_w * atlas_h * 4) as usize];
        let mut y_cursor: u32 = 0;
        for raw in &raw_files {
            let copy_w = raw.width.min(atlas_w);
            for row in 0..raw.height {
                let src_start = (row * raw.width * 4) as usize;
                let src_end = src_start + (copy_w * 4) as usize;
                let dst_start = ((y_cursor + row) * atlas_w * 4) as usize;
                let dst_end = dst_start + (copy_w * 4) as usize;
                if src_end <= raw.data.len() && dst_end <= atlas_data.len() {
                    atlas_data[dst_start..dst_end]
                        .copy_from_slice(&raw.data[src_start..src_end]);
                }
            }
            y_cursor += raw.height;
        }

        // Append hill overlay image
        if let Some(h) = &hill_raw {
            let copy_w = h.width.min(atlas_w);
            for row in 0..h.height {
                let src_start = (row * h.width * 4) as usize;
                let src_end = src_start + (copy_w * 4) as usize;
                let dst_start = ((y_cursor + row) * atlas_w * 4) as usize;
                let dst_end = dst_start + (copy_w * 4) as usize;
                if src_end <= h.data.len() && dst_end <= atlas_data.len() {
                    atlas_data[dst_start..dst_end]
                        .copy_from_slice(&h.data[src_start..src_end]);
                }
            }
        }

        log::info!(
            "Built terrain atlas: {}x{} with {} terrain + {} overlay PCX file(s)",
            atlas_w,
            atlas_h,
            files.len(),
            if hill.is_some() { 1 } else { 0 },
        );

        let (bind_group_layout, bind_group) =
            create_atlas_texture(device, queue, atlas_w, atlas_h, &atlas_data);

        TerrainAtlas {
            bind_group_layout,
            bind_group,
            files,
            hill,
            atlas_w,
            atlas_h,
        }
    }

    /// Returns atlas UV rect for a terrain tile given its center terrain and
    /// 4 edge-sharing neighbors [N, W, E, S].
    ///
    /// The 9×9 grid in each PCX encodes 3^4 = 81 variants:
    ///   index = N_slot×1 + W_slot×3 + E_slot×9 + S_slot×27
    ///   col = index % 9,  row = index / 9
    pub fn get_rect(&self, center: Terrain, neighbors: [Terrain; 4]) -> [f32; 4] {
        if self.files.is_empty() {
            return [0.0; 4];
        }

        // Collect all unique terrains we need to represent
        let mut needed: HashSet<Terrain> = HashSet::new();
        needed.insert(center);
        for &n in &neighbors {
            needed.insert(n);
        }

        // Find the best file: must contain all needed terrains (deduplicated).
        // Prefer files that contain the center terrain.
        let file = match self.select_file(center, &needed) {
            Some(f) => f,
            None => return [0.0; 4],
        };

        // Map each neighbor to a slot (0, 1, or 2) in the file's terrain triplet.
        // If a neighbor terrain isn't in the file, substitute the center terrain's slot.
        let center_slot = terrain_slot(&file.terrains, center);
        let n_slot = terrain_slot_or(&file.terrains, neighbors[0], center_slot);
        let w_slot = terrain_slot_or(&file.terrains, neighbors[1], center_slot);
        let e_slot = terrain_slot_or(&file.terrains, neighbors[2], center_slot);
        let s_slot = terrain_slot_or(&file.terrains, neighbors[3], center_slot);

        let index = n_slot + w_slot * 3 + e_slot * 9 + s_slot * 27;
        let col = index % 9;
        let row = index / 9;

        let px_x = col * file.tile_w;
        let px_y = file.y_offset + row * file.tile_h;

        [
            px_x as f32 / self.atlas_w as f32,
            px_y as f32 / self.atlas_h as f32,
            file.tile_w as f32 / self.atlas_w as f32,
            file.tile_h as f32 / self.atlas_h as f32,
        ]
    }

    /// Select the best PCX file for the given center terrain and needed terrain set.
    fn select_file(&self, center: Terrain, needed: &HashSet<Terrain>) -> Option<&LoadedFile> {
        // Only terrains covered by PCX files
        if !is_pcx_terrain(center) {
            return None;
        }

        let mut best: Option<&LoadedFile> = None;
        let mut best_score: i32 = -1;

        for file in &self.files {
            let file_set: HashSet<Terrain> = file.terrains.iter().copied().collect();

            // File must contain the center terrain
            if !file_set.contains(&center) {
                continue;
            }

            // Score: how many of the needed terrains does this file cover?
            let mut score: i32 = 0;
            for t in needed {
                if file_set.contains(t) {
                    score += 1;
                }
            }

            if score > best_score {
                best_score = score;
                best = Some(file);
            }
        }

        best
    }

    /// Returns atlas UV rect for a hill overlay tile given 4 diagonal neighbors.
    ///
    /// `diag_elevated` = [NW, NE, SE, SW] — true if that diagonal neighbor is
    /// a Hill or Mountain.
    ///
    /// The xhills.pcx is a 4×4 grid indexed by a 4-bit bitmask:
    ///   NW=1, NE=2, SE=4, SW=8
    ///   col = mask % 4,  row = mask / 4
    pub fn get_hill_rect(&self, diag_elevated: [bool; 4]) -> [f32; 4] {
        let hill = match &self.hill {
            Some(h) => h,
            None => return [0.0; 4],
        };

        let mask = diag_elevated[0] as u32       // NW = 1
            | (diag_elevated[1] as u32) << 1     // NE = 2
            | (diag_elevated[2] as u32) << 2     // SE = 4
            | (diag_elevated[3] as u32) << 3;    // SW = 8

        let col = mask % hill.grid_cols;
        let row = mask / hill.grid_cols;

        let px_x = col * hill.tile_w;
        let px_y = hill.y_offset + row * hill.tile_h;

        [
            px_x as f32 / self.atlas_w as f32,
            px_y as f32 / self.atlas_h as f32,
            hill.tile_w as f32 / self.atlas_w as f32,
            hill.tile_h as f32 / self.atlas_h as f32,
        ]
    }
}

/// Terrains that have PCX transition files.
fn is_pcx_terrain(t: Terrain) -> bool {
    matches!(
        t,
        Terrain::Grassland | Terrain::Plains | Terrain::Desert | Terrain::Tundra | Terrain::Coast
    )
}

/// Find the slot index (0, 1, or 2) for a terrain in a file's terrain triplet.
/// Returns the first matching slot.
fn terrain_slot(terrains: &[Terrain; 3], target: Terrain) -> u32 {
    for (i, &t) in terrains.iter().enumerate() {
        if t == target {
            return i as u32;
        }
    }
    0
}

/// Find the slot for a terrain, or return a fallback slot if not found.
fn terrain_slot_or(terrains: &[Terrain; 3], target: Terrain, fallback: u32) -> u32 {
    for (i, &t) in terrains.iter().enumerate() {
        if t == target {
            return i as u32;
        }
    }
    fallback
}

/// Create a GPU texture + sampler + bind group for the terrain atlas.
fn create_atlas_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    width: u32,
    height: u32,
    rgba_data: &[u8],
) -> (wgpu::BindGroupLayout, wgpu::BindGroup) {
    let texture_size = wgpu::Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    };

    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("terrain_atlas"),
        size: texture_size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });

    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        rgba_data,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(4 * width),
            rows_per_image: Some(height),
        },
        texture_size,
    );

    let texture_view = texture.create_view(&wgpu::TextureViewDescriptor::default());

    let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("terrain_sampler"),
        address_mode_u: wgpu::AddressMode::ClampToEdge,
        address_mode_v: wgpu::AddressMode::ClampToEdge,
        address_mode_w: wgpu::AddressMode::ClampToEdge,
        mag_filter: wgpu::FilterMode::Nearest,
        min_filter: wgpu::FilterMode::Nearest,
        mipmap_filter: wgpu::MipmapFilterMode::Nearest,
        ..Default::default()
    });

    let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("terrain_atlas_layout"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    multisampled: false,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
        ],
    });

    let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("terrain_atlas_bind_group"),
        layout: &bind_group_layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&texture_view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(&sampler),
            },
        ],
    });

    (bind_group_layout, bind_group)
}
