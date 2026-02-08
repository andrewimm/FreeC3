use std::collections::HashMap;
use std::path::Path;

use oc3_core::tile::Terrain;

/// Civ3 tile dimensions in pixels.
const TILE_W: u32 = 128;
const TILE_H: u32 = 64;

/// Configuration for extracting a terrain tile from a PCX file.
struct TerrainTextureConfig {
    /// PCX filename relative to Art/Terrain/ (e.g. "xtgc.pcx")
    filename: &'static str,
    /// Source rect within the PCX: (x, y) top-left corner in pixels
    src_x: u32,
    src_y: u32,
}

/// Returns terrain texture configs. Initially just grassland.
fn terrain_configs() -> Vec<(Terrain, TerrainTextureConfig)> {
    vec![(
        Terrain::Grassland,
        TerrainTextureConfig {
            filename: "xggc.pcx",
            src_x: 129,
            src_y: 1,
        },
    )]
}

/// Holds a GPU texture atlas of terrain tiles and per-terrain UV rects.
pub struct TerrainAtlas {
    pub bind_group_layout: wgpu::BindGroupLayout,
    pub bind_group: wgpu::BindGroup,
    regions: HashMap<Terrain, [f32; 4]>,
}

impl TerrainAtlas {
    /// Create a 1x1 white fallback texture (no terrain textures loaded).
    pub fn fallback(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let (bind_group_layout, bind_group) =
            create_atlas_texture(device, queue, 1, 1, &[255, 255, 255, 255]);
        TerrainAtlas {
            bind_group_layout,
            bind_group,
            regions: HashMap::new(),
        }
    }

    /// Load terrain textures from a Civ3 resource directory and build the atlas.
    /// Falls back gracefully for missing or corrupt files.
    pub fn from_resource_dir(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        resource_dir: &Path,
    ) -> Self {
        let configs = terrain_configs();
        if configs.is_empty() {
            return Self::fallback(device, queue);
        }

        let terrain_art_dir = resource_dir.join("Art").join("Terrain");

        // Load each terrain's tile data
        let mut loaded: Vec<(Terrain, Vec<u8>)> = Vec::new();
        for (terrain, config) in &configs {
            let pcx_path = terrain_art_dir.join(config.filename);
            match load_terrain_tile(&pcx_path, config.src_x, config.src_y) {
                Ok(rgba) => {
                    loaded.push((*terrain, rgba));
                }
                Err(e) => {
                    log::warn!(
                        "Failed to load terrain texture {:?} from {}: {}",
                        terrain,
                        pcx_path.display(),
                        e
                    );
                }
            }
        }

        if loaded.is_empty() {
            log::warn!("No terrain textures loaded, using fallback");
            return Self::fallback(device, queue);
        }

        // Build horizontal strip atlas
        let atlas_w = TILE_W * loaded.len() as u32;
        let atlas_h = TILE_H;
        let mut atlas_data = vec![0u8; (atlas_w * atlas_h * 4) as usize];

        let mut regions = HashMap::new();
        for (i, (terrain, tile_rgba)) in loaded.iter().enumerate() {
            let x_offset = i as u32 * TILE_W;
            // Copy tile pixels into atlas row by row
            for row in 0..TILE_H {
                let src_start = (row * TILE_W * 4) as usize;
                let src_end = src_start + (TILE_W * 4) as usize;
                let dst_start = ((row * atlas_w + x_offset) * 4) as usize;
                let dst_end = dst_start + (TILE_W * 4) as usize;
                if src_end <= tile_rgba.len() {
                    atlas_data[dst_start..dst_end].copy_from_slice(&tile_rgba[src_start..src_end]);
                }
            }

            // UV rect: [u, v, w, h] normalized to atlas dimensions
            let u = x_offset as f32 / atlas_w as f32;
            let v = 0.0;
            let w = TILE_W as f32 / atlas_w as f32;
            let h = 1.0; // full height of atlas
            regions.insert(*terrain, [u, v, w, h]);
        }

        log::info!(
            "Built terrain atlas: {}x{} with {} terrain(s)",
            atlas_w,
            atlas_h,
            regions.len()
        );

        let (bind_group_layout, bind_group) =
            create_atlas_texture(device, queue, atlas_w, atlas_h, &atlas_data);

        TerrainAtlas {
            bind_group_layout,
            bind_group,
            regions,
        }
    }

    /// Returns atlas UV rect for a terrain type, or [0,0,0,0] if no texture loaded.
    pub fn get_rect(&self, terrain: Terrain) -> [f32; 4] {
        self.regions.get(&terrain).copied().unwrap_or([0.0; 4])
    }
}

/// Load a single terrain tile from a PCX file, extracting a TILE_W x TILE_H subrect.
fn load_terrain_tile(
    pcx_path: &Path,
    src_x: u32,
    src_y: u32,
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let file_data = std::fs::read(pcx_path)?;
    let image = oc3_pcx::read_pcx(&file_data)?;

    let img_w = image.width as u32;
    let img_h = image.height as u32;

    if src_x + TILE_W > img_w || src_y + TILE_H > img_h {
        return Err(format!(
            "Subrect ({},{})..({},{}) exceeds image {}x{}",
            src_x,
            src_y,
            src_x + TILE_W,
            src_y + TILE_H,
            img_w,
            img_h
        )
        .into());
    }

    let mut out = vec![0u8; (TILE_W * TILE_H * 4) as usize];
    for row in 0..TILE_H {
        let src_row_start = ((src_y + row) * img_w + src_x) as usize * 4;
        let src_row_end = src_row_start + (TILE_W as usize * 4);
        let dst_row_start = (row * TILE_W) as usize * 4;
        let dst_row_end = dst_row_start + (TILE_W as usize * 4);
        out[dst_row_start..dst_row_end].copy_from_slice(&image.data[src_row_start..src_row_end]);
    }

    Ok(out)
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
