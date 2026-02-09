use std::path::Path;

/// Holds a GPU texture atlas for unit sprites loaded from Civ3 FLIC animation files.
///
/// The atlas is a grid of `num_directions` columns x `frames_per_dir` rows.
/// Column = direction index (0=SW, 1=S, 2=SE, 3=E, 4=NE, 5=N, 6=NW, 7=W)
/// Row = frame index within that direction.
pub struct UnitAtlas {
    pub bind_group_layout: wgpu::BindGroupLayout,
    pub bind_group: wgpu::BindGroup,
    num_directions: u32,
    frames_per_dir: u32,
    sprite_w: u32,
    sprite_h: u32,
    atlas_w: u32,
    atlas_h: u32,
}

impl UnitAtlas {
    /// Create a 1x1 transparent fallback (no unit sprites loaded).
    pub fn fallback(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let (bind_group_layout, bind_group) =
            create_unit_texture(device, queue, 1, 1, &[0, 0, 0, 0]);
        UnitAtlas {
            bind_group_layout,
            bind_group,
            num_directions: 1,
            frames_per_dir: 1,
            sprite_w: 1,
            sprite_h: 1,
            atlas_w: 1,
            atlas_h: 1,
        }
    }

    /// Load unit sprites from a Civ3 resource directory.
    /// Looks for Art/Units/warrior/warriorDefault.flc.
    pub fn from_resource_dir(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        resource_dir: &Path,
    ) -> Self {
        let flc_path = resource_dir
            .join("Art")
            .join("Units")
            .join("warrior")
            .join("warriorDefault.flc");

        let file_data = match std::fs::read(&flc_path) {
            Ok(data) => data,
            Err(e) => {
                log::warn!("Failed to read {}: {}", flc_path.display(), e);
                return Self::fallback(device, queue);
            }
        };

        let flic = match oc3_flic::read_flic(&file_data) {
            Ok(f) => f,
            Err(e) => {
                log::warn!("Failed to decode {}: {:?}", flc_path.display(), e);
                return Self::fallback(device, queue);
            }
        };

        let num_directions = flic.num_animations as u32;
        let frames_per_dir = flic.animation_length as u32;
        let sprite_w = flic.width as u32;
        let sprite_h = flic.height as u32;

        if num_directions == 0 || frames_per_dir == 0 {
            log::warn!("FLIC has 0 directions or 0 frames per direction");
            return Self::fallback(device, queue);
        }

        let atlas_w = sprite_w * num_directions;
        let atlas_h = sprite_h * frames_per_dir;
        let bytes_per_pixel = 4u32;
        let bytes_per_frame = (sprite_w * sprite_h * bytes_per_pixel) as usize;

        let mut atlas_data = vec![0u8; (atlas_w * atlas_h * bytes_per_pixel) as usize];

        // Copy each frame into its grid cell, skipping ring frames.
        // FLIC frames are stored sequentially: direction 0 frames then direction 1 frames, etc.
        // Each direction has (animation_length + 1) frames; the last is the ring frame (duplicate).
        let total_per_dir = frames_per_dir + 1; // including ring frame
        for dir in 0..num_directions {
            for frame in 0..frames_per_dir {
                let src_frame_idx = (dir * total_per_dir + frame) as usize;
                let src_offset = src_frame_idx * bytes_per_frame;

                if src_offset + bytes_per_frame > flic.frame_data.len() {
                    continue;
                }

                // Destination: column=dir, row=frame in the atlas grid
                let dst_x = dir * sprite_w;
                let dst_y = frame * sprite_h;

                for row in 0..sprite_h {
                    let src_row_start =
                        src_offset + (row * sprite_w * bytes_per_pixel) as usize;
                    let dst_row_start = ((dst_y + row) * atlas_w + dst_x) as usize
                        * bytes_per_pixel as usize;
                    let row_bytes = (sprite_w * bytes_per_pixel) as usize;

                    if src_row_start + row_bytes <= flic.frame_data.len()
                        && dst_row_start + row_bytes <= atlas_data.len()
                    {
                        atlas_data[dst_row_start..dst_row_start + row_bytes]
                            .copy_from_slice(&flic.frame_data[src_row_start..src_row_start + row_bytes]);
                    }
                }
            }
        }

        log::info!(
            "Loaded unit atlas: {}x{} ({}dirs x {}frames, sprite {}x{}) from {}",
            atlas_w,
            atlas_h,
            num_directions,
            frames_per_dir,
            sprite_w,
            sprite_h,
            flc_path.display()
        );

        let (bind_group_layout, bind_group) =
            create_unit_texture(device, queue, atlas_w, atlas_h, &atlas_data);

        UnitAtlas {
            bind_group_layout,
            bind_group,
            num_directions,
            frames_per_dir,
            sprite_w,
            sprite_h,
            atlas_w,
            atlas_h,
        }
    }

    /// Returns the sprite iso-space dimensions [width, height].
    /// Uses 64 px per iso unit to match terrain tile density (128x64 px = 2x1 iso).
    pub fn sprite_iso_size(&self) -> [f32; 2] {
        const PX_PER_ISO: f32 = 64.0;
        if self.atlas_w <= 1 {
            return [0.0, 0.0];
        }
        [
            self.sprite_w as f32 / PX_PER_ISO,
            self.sprite_h as f32 / PX_PER_ISO,
        ]
    }

    /// Returns atlas UV rect [u, v, w, h] for a given direction and frame.
    pub fn get_rect(&self, direction: u32, frame: u32) -> [f32; 4] {
        if self.atlas_w <= 1 {
            return [0.0; 4];
        }
        let dir = direction.min(self.num_directions - 1);
        let fr = frame.min(self.frames_per_dir - 1);
        let px_x = dir * self.sprite_w;
        let px_y = fr * self.sprite_h;
        [
            px_x as f32 / self.atlas_w as f32,
            px_y as f32 / self.atlas_h as f32,
            self.sprite_w as f32 / self.atlas_w as f32,
            self.sprite_h as f32 / self.atlas_h as f32,
        ]
    }

}

fn create_unit_texture(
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
        label: Some("unit_atlas"),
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
        label: Some("unit_sampler"),
        address_mode_u: wgpu::AddressMode::ClampToEdge,
        address_mode_v: wgpu::AddressMode::ClampToEdge,
        address_mode_w: wgpu::AddressMode::ClampToEdge,
        mag_filter: wgpu::FilterMode::Nearest,
        min_filter: wgpu::FilterMode::Nearest,
        mipmap_filter: wgpu::MipmapFilterMode::Nearest,
        ..Default::default()
    });

    let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("unit_atlas_layout"),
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
        label: Some("unit_atlas_bind_group"),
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
