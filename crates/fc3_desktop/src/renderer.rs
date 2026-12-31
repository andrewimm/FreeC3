use std::path::Path;
use std::sync::Arc;

use wgpu::util::DeviceExt;
use winit::window::Window;

use crate::camera::CameraUniform;
use crate::city_atlas::CityAtlas;
use crate::instances::{
    CityInstance, JunctionInstance, PathLineInstance, SelectionCircleInstance, SpriteInstance,
    TileInstance, UIRectInstance, UITexturedRectInstance, UnitInstance,
};
use crate::terrain_atlas::TerrainAtlas;
use crate::ui_atlas::UIAtlas;
use crate::ui_component::{NineSliceId, NineSliceImage, NineSliceRegistry};
use crate::unit_atlas::UnitAtlasSet;

/// A batch of unit instances sharing the same texture atlas (same unit type + animation).
pub struct UnitDrawBatch {
    pub unit_type: String,
    pub anim_name: String,
    pub start: u32,
    pub count: u32,
}

/// Per-instance vertex data for one draw call, rewritten every frame.
#[derive(Default)]
struct InstanceBuffer {
    buffer: Option<wgpu::Buffer>,
    count: u32,
}

impl InstanceBuffer {
    fn upload<T: bytemuck::NoUninit>(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        label: &str,
        instances: &[T],
    ) {
        self.count = instances.len() as u32;
        write_instances(device, queue, label, &mut self.buffer, instances);
    }

    /// Draw one quad per instance with `pipeline`, or nothing when there are none.
    fn draw(
        &self,
        pass: &mut wgpu::RenderPass,
        pipeline: &wgpu::RenderPipeline,
        bind_groups: &[&wgpu::BindGroup],
    ) {
        let Some(buffer) = self.buffer.as_ref().filter(|_| self.count > 0) else {
            return;
        };
        pass.set_pipeline(pipeline);
        for (index, bind_group) in bind_groups.iter().enumerate() {
            pass.set_bind_group(index as u32, *bind_group, &[]);
        }
        pass.set_vertex_buffer(0, buffer.slice(..));
        pass.draw(0..6, 0..self.count);
    }
}

/// Copy instances into a vertex buffer, creating a new one only when there is none yet
/// or the data has outgrown it.
fn write_instances<T: bytemuck::NoUninit>(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    buffer: &mut Option<wgpu::Buffer>,
    instances: &[T],
) {
    if instances.is_empty() {
        return;
    }
    let contents: &[u8] = bytemuck::cast_slice(instances);
    match buffer {
        Some(buffer) if buffer.size() >= contents.len() as u64 => {
            queue.write_buffer(buffer, 0, contents);
        }
        _ => {
            *buffer = Some(
                device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some(label),
                    contents,
                    usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                }),
            );
        }
    }
}

pub struct Renderer {
    pub surface: wgpu::Surface<'static>,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub config: wgpu::SurfaceConfiguration,
    pub window: Arc<Window>,

    // Camera uniform
    pub camera_buffer: wgpu::Buffer,
    pub camera_bind_group: wgpu::BindGroup,

    // Minimap camera (separate uniform for minimap viewport)
    pub minimap_camera_buffer: wgpu::Buffer,
    pub minimap_camera_bind_group: wgpu::BindGroup,

    // Terrain texture atlas
    pub terrain_atlas: TerrainAtlas,

    // City sprite atlas
    pub city_atlas: CityAtlas,

    // Unit sprite atlases (per unit type)
    pub unit_atlas: UnitAtlasSet,

    // Pipelines
    // Map surface, in draw order: base terrain (junction sprites), terrain features
    // (sprites on tiles), grid, territory borders (sprites on tiles), then fog of war
    // (junction sprites again, multiply-blended).
    pub terrain_pipeline: wgpu::RenderPipeline,
    pub sprite_pipeline: wgpu::RenderPipeline,
    pub tile_pipeline: wgpu::RenderPipeline,
    pub fog_pipeline: wgpu::RenderPipeline,
    pub unit_pipeline: wgpu::RenderPipeline,
    pub city_pipeline: wgpu::RenderPipeline,

    // Path line pipeline (world-space, alpha blended)
    pub path_line_pipeline: wgpu::RenderPipeline,

    // Selection circle pipeline (world-space, alpha blended)
    pub selection_circle_pipeline: wgpu::RenderPipeline,

    // UI rect pipeline (no bind group — screen-space)
    pub ui_rect_pipeline: wgpu::RenderPipeline,

    // UI textured rect pipeline (bind group 0 = ui_atlas texture + sampler)
    // The atlas stacks NormButtons / RollOverButtons / HighlightedButtons vertically.
    pub ui_atlas: UIAtlas,
    pub ui_atlas_layer_height: u32,
    pub ui_textured_rect_pipeline: wgpu::RenderPipeline,

    // UI chrome atlases (box left / box right)
    pub box_left_atlas: Option<UIAtlas>,
    pub box_right_atlas: Option<UIAtlas>,
    pub box_left_size: [f32; 2],  // pixel dimensions
    pub box_right_size: [f32; 2], // pixel dimensions
    pub ui_chrome_buffer: Option<wgpu::Buffer>,
    pub ui_chrome_count: u32,
    // Which atlas each chrome instance uses: (atlas_index, start, count)
    // 0 = box_left, 1 = box_right
    pub ui_chrome_batches: Vec<(u32, u32, u32)>,

    // Instance data, one buffer per draw call
    junctions: InstanceBuffer,
    features: InstanceBuffer,
    tiles: InstanceBuffer,
    borders: InstanceBuffer,
    units: InstanceBuffer,
    pub unit_batches: Vec<UnitDrawBatch>,
    cities: InstanceBuffer,
    minimap_tiles: InstanceBuffer,
    minimap_overlay: InstanceBuffer,
    path_lines: InstanceBuffer,
    selection_circles: InstanceBuffer,
    ui_rects: InstanceBuffer,
    ui_textured_rects: InstanceBuffer,

    // Dialog atlas (9-slice panel background)
    pub dialog_atlas: Option<UIAtlas>,
    pub nine_slice_registry: NineSliceRegistry,
    dialog_nine_slices: InstanceBuffer,
    pub dialog_nine_slice_id: Option<NineSliceId>,

    // Advisor portrait atlas
    pub advisor_atlas: Option<UIAtlas>,
    advisor_rects: InstanceBuffer,

    // Menu button atlas (single PCX with all states baked in)
    pub menu_button_atlas: Option<UIAtlas>,
    menu_buttons: InstanceBuffer,
}

impl Renderer {
    pub fn new(window: Arc<Window>, resource_dir: Option<&Path>) -> Self {
        let size = window.inner_size();

        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends: wgpu::Backends::all(),
            ..Default::default()
        });

        let surface = instance.create_surface(window.clone()).unwrap();

        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::default(),
            compatible_surface: Some(&surface),
            force_fallback_adapter: false,
        }))
        .unwrap();

        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("fc3_device"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::default(),
            ..Default::default()
        }))
        .unwrap();

        let surface_caps = surface.get_capabilities(&adapter);
        let surface_format = surface_caps
            .formats
            .iter()
            .find(|f| f.is_srgb())
            .copied()
            .unwrap_or(surface_caps.formats[0]);

        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format: surface_format,
            width: size.width.max(1),
            height: size.height.max(1),
            present_mode: wgpu::PresentMode::AutoVsync,
            alpha_mode: surface_caps.alpha_modes[0],
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
        };
        surface.configure(&device, &config);

        // Placeholder until the first frame sets the real cameras
        let camera_uniform = CameraUniform {
            center: [0.0, 0.0],
            zoom: 20.0,
            aspect: 1.0,
            viewport_w: size.width as f32,
            viewport_h: size.height as f32,
            map_height: 0.0,
            wrap_y: 0.0,
        };
        let camera_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
            label: Some("camera_bind_group_layout"),
        });
        // The minimap draws the same map through a camera of its own
        let create_camera = |label: &str| {
            let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some(label),
                contents: bytemuck::bytes_of(&camera_uniform),
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            });
            let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                layout: &camera_layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: buffer.as_entire_binding(),
                }],
                label: Some(label),
            });
            (buffer, bind_group)
        };
        let (camera_buffer, camera_bind_group) = create_camera("camera");
        let (minimap_camera_buffer, minimap_camera_bind_group) = create_camera("minimap_camera");

        // Terrain texture atlas
        let terrain_atlas = match resource_dir {
            Some(dir) => TerrainAtlas::from_resource_dir(&device, &queue, dir),
            None => TerrainAtlas::fallback(&device, &queue),
        };

        // City sprite atlas
        let city_atlas = match resource_dir {
            Some(dir) => CityAtlas::from_resource_dir(&device, &queue, dir),
            None => CityAtlas::fallback(&device, &queue),
        };

        // Unit sprite atlases (per unit type, loaded from INI → FLIC)
        let unit_atlas = match resource_dir {
            Some(dir) => UnitAtlasSet::from_resource_dir(&device, &queue, dir, &[]),
            None => UnitAtlasSet::fallback(&device, &queue),
        };

        // UI texture atlas: stack NormButtons / RollOverButtons / HighlightedButtons
        let (ui_atlas, ui_atlas_layer_height) = match resource_dir {
            Some(dir) => {
                let iface = dir.join("Art").join("interface");
                let norm = iface.join("NormButtons.pcx");
                let hover = iface.join("RollOverButtons.pcx");
                let active = iface.join("HighlightedButtons.pcx");
                UIAtlas::from_pcx_stacked(
                    &device,
                    &queue,
                    &[norm.as_path(), hover.as_path(), active.as_path()],
                )
            }
            None => (UIAtlas::fallback(&device, &queue), 1),
        };

        // Pipelines. World-space ones take the camera as group 0 and, when textured, an
        // atlas as group 1; the screen-space UI ones take no camera.
        let shader = |name: &str, source: &str| {
            device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(name),
                source: wgpu::ShaderSource::Wgsl(source.into()),
            })
        };
        let pipeline = |name: &str,
                        shader: &wgpu::ShaderModule,
                        bind_group_layouts: &[&wgpu::BindGroupLayout],
                        instances: wgpu::VertexBufferLayout<'static>| {
            create_pipeline(
                &device,
                surface_format,
                name,
                shader,
                bind_group_layouts,
                instances,
                ("fs_main", Some(wgpu::BlendState::ALPHA_BLENDING)),
            )
        };
        // Base terrain and fog of war share a vertex stage and instance buffer. Fog
        // multiplies what is already drawn: result = fog.rgb * dst.rgb
        let junction_shader = shader("terrain", include_str!("shaders/terrain.wgsl"));
        let multiply = wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::Dst,
                dst_factor: wgpu::BlendFactor::Zero,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::Zero,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
        };
        let junction_pipeline = |name: &str, fragment| {
            create_pipeline(
                &device,
                surface_format,
                name,
                &junction_shader,
                &[&camera_layout, &terrain_atlas.bind_group_layout],
                JunctionInstance::desc(),
                fragment,
            )
        };
        let terrain_pipeline = junction_pipeline("terrain", ("fs_terrain", None));
        let fog_pipeline = junction_pipeline("fog", ("fs_fog", Some(multiply)));

        let sprite_pipeline = pipeline(
            "map_sprite",
            &shader("map_sprite", include_str!("shaders/map_sprite.wgsl")),
            &[&camera_layout, &terrain_atlas.bind_group_layout],
            SpriteInstance::desc(),
        );
        let tile_pipeline = pipeline(
            "tile",
            &shader("tile", include_str!("shaders/tile.wgsl")),
            &[&camera_layout],
            TileInstance::desc(),
        );
        let unit_pipeline = pipeline(
            "unit",
            &shader("unit", include_str!("shaders/unit.wgsl")),
            &[&camera_layout, &unit_atlas.bind_group_layout],
            UnitInstance::desc(),
        );
        let city_pipeline = pipeline(
            "city",
            &shader("city", include_str!("shaders/city.wgsl")),
            &[&camera_layout, &city_atlas.bind_group_layout],
            CityInstance::desc(),
        );
        let path_line_pipeline = pipeline(
            "path_line",
            &shader("path_line", include_str!("shaders/path_line.wgsl")),
            &[&camera_layout],
            PathLineInstance::desc(),
        );
        let selection_circle_pipeline = pipeline(
            "selection_circle",
            &shader(
                "selection_circle",
                include_str!("shaders/selection_circle.wgsl"),
            ),
            &[&camera_layout],
            SelectionCircleInstance::desc(),
        );
        let ui_rect_pipeline = pipeline(
            "ui_rect",
            &shader("ui_rect", include_str!("shaders/ui_rect.wgsl")),
            &[],
            UIRectInstance::desc(),
        );
        let ui_textured_rect_pipeline = pipeline(
            "ui_textured_rect",
            &shader(
                "ui_textured_rect",
                include_str!("shaders/ui_textured_rect.wgsl"),
            ),
            &[&ui_atlas.bind_group_layout],
            UITexturedRectInstance::desc(),
        );

        // Load box left/right chrome atlases (color + alpha PCX pairs)
        let (box_left_atlas, box_left_size) = match resource_dir {
            Some(dir) => {
                let iface = dir.join("Art").join("interface");
                let color = iface.join("box left color.pcx");
                let alpha = iface.join("box left alpha.pcx");
                match UIAtlas::from_color_alpha_pcx(&device, &queue, &color, &alpha) {
                    Some(atlas) => {
                        let size = [atlas.width as f32, atlas.height as f32];
                        (Some(atlas), size)
                    }
                    None => (None, [0.0, 0.0]),
                }
            }
            None => (None, [0.0, 0.0]),
        };
        let (box_right_atlas, box_right_size) = match resource_dir {
            Some(dir) => {
                let iface = dir.join("Art").join("interface");
                let color = iface.join("box right color.pcx");
                let alpha = iface.join("box right alpha.pcx");
                match UIAtlas::from_color_alpha_pcx(&device, &queue, &color, &alpha) {
                    Some(atlas) => {
                        let size = [atlas.width as f32, atlas.height as f32];
                        (Some(atlas), size)
                    }
                    None => (None, [0.0, 0.0]),
                }
            }
            None => (None, [0.0, 0.0]),
        };

        // Load dialog atlas for 9-slice panel backgrounds
        let mut nine_slice_registry = NineSliceRegistry::new();
        let (dialog_atlas, dialog_nine_slice_id) = match resource_dir {
            Some(dir) => {
                let pcx_path = dir.join("Art").join("popupborders.pcx");
                match UIAtlas::from_pcx_single(&device, &queue, &pcx_path, |idx| idx >= 254) {
                    Some(atlas) => {
                        // The sprite sheet is 500x300 with 9 pieces separated by
                        // 1px gutters. UV rects use a half-texel inset to prevent
                        // edge fragments from bleeding into adjacent separator pixels.
                        //   Col 0: x=251  Col 1: x=313  Col 2: x=375
                        //   Row 0: y=1    Row 1: y=46   Row 2: y=91
                        let aw = atlas.width as f32;
                        let ah = atlas.height as f32;
                        let pieces: [(f32, f32, f32, f32); 9] = [
                            (251.0, 1.0, 61.0, 44.0),  // NW
                            (313.0, 1.0, 61.0, 44.0),  // N
                            (375.0, 1.0, 61.0, 44.0),  // NE
                            (251.0, 46.0, 61.0, 44.0), // W
                            (313.0, 46.0, 61.0, 44.0), // C
                            (375.0, 46.0, 61.0, 44.0), // E
                            (251.0, 91.0, 61.0, 44.0), // SW
                            (313.0, 91.0, 61.0, 44.0), // S
                            (375.0, 91.0, 61.0, 44.0), // SE
                        ];
                        // Half-texel inset: shrink UV rect by 0.5 texels on each
                        // side so edge samples land on texel centers, not boundaries.
                        let uv_rects: [[f32; 4]; 9] = pieces.map(|(px, py, pw, ph)| {
                            [
                                (px + 0.5) / aw,
                                (py + 0.5) / ah,
                                (pw - 1.0) / aw,
                                (ph - 1.0) / ah,
                            ]
                        });
                        let id = nine_slice_registry.register(NineSliceImage {
                            uv_rects,
                            sizes: [61.0, 61.0, 61.0, 44.0, 44.0, 44.0],
                        });
                        (Some(atlas), Some(id))
                    }
                    None => (None, None),
                }
            }
            None => (None, None),
        };

        // Load advisor portrait atlas (science advisor for now)
        let advisor_atlas = match resource_dir {
            Some(dir) => {
                let pcx_path = dir.join("Art").join("SmallHeads").join("popupSCIENCE.pcx");
                UIAtlas::from_pcx_single(&device, &queue, &pcx_path, |idx| idx >= 254)
            }
            None => None,
        };

        // Menu button atlas (single PCX with normal/hover/active states at known offsets)
        let menu_button_atlas = match resource_dir {
            Some(dir) => {
                let pcx_path = dir.join("Art").join("interface").join("menuButtons.pcx");
                UIAtlas::from_pcx_single(&device, &queue, &pcx_path, |idx| idx >= 254)
            }
            None => None,
        };

        Renderer {
            surface,
            device,
            queue,
            config,
            window,
            camera_buffer,
            camera_bind_group,
            minimap_camera_buffer,
            minimap_camera_bind_group,
            terrain_atlas,
            sprite_pipeline,
            city_atlas,
            unit_atlas,
            terrain_pipeline,
            tile_pipeline,
            fog_pipeline,
            unit_pipeline,
            city_pipeline,
            path_line_pipeline,
            selection_circle_pipeline,
            ui_rect_pipeline,
            ui_atlas,
            ui_atlas_layer_height,
            ui_textured_rect_pipeline,
            box_left_atlas,
            box_right_atlas,
            box_left_size,
            box_right_size,
            ui_chrome_buffer: None,
            ui_chrome_count: 0,
            ui_chrome_batches: Vec::new(),
            junctions: InstanceBuffer::default(),
            features: InstanceBuffer::default(),
            tiles: InstanceBuffer::default(),
            borders: InstanceBuffer::default(),
            units: InstanceBuffer::default(),
            unit_batches: Vec::new(),
            cities: InstanceBuffer::default(),
            minimap_tiles: InstanceBuffer::default(),
            minimap_overlay: InstanceBuffer::default(),
            path_lines: InstanceBuffer::default(),
            selection_circles: InstanceBuffer::default(),
            ui_rects: InstanceBuffer::default(),
            ui_textured_rects: InstanceBuffer::default(),
            dialog_atlas,
            nine_slice_registry,
            dialog_nine_slices: InstanceBuffer::default(),
            dialog_nine_slice_id,
            advisor_atlas,
            advisor_rects: InstanceBuffer::default(),
            menu_button_atlas,
            menu_buttons: InstanceBuffer::default(),
        }
    }

    pub fn resize(&mut self, new_size: winit::dpi::PhysicalSize<u32>) {
        if new_size.width > 0 && new_size.height > 0 {
            self.config.width = new_size.width;
            self.config.height = new_size.height;
            self.surface.configure(&self.device, &self.config);
        }
    }

    /// Load per-unit-type sprite atlases from a resource directory.
    /// Called after the game engine has loaded mods and we know which unit types exist.
    pub fn load_unit_art(&mut self, resource_dir: &Path, unit_art: &[(String, String)]) {
        self.unit_atlas =
            UnitAtlasSet::from_resource_dir(&self.device, &self.queue, resource_dir, unit_art);
    }

    pub fn update_camera(&self, uniform: &CameraUniform) {
        self.queue
            .write_buffer(&self.camera_buffer, 0, bytemuck::cast_slice(&[*uniform]));
    }

    pub fn upload_junctions(&mut self, instances: &[JunctionInstance]) {
        self.junctions
            .upload(&self.device, &self.queue, "junction_instances", instances);
    }

    /// Terrain feature sprites, already sorted back to front.
    pub fn upload_features(&mut self, instances: &[SpriteInstance]) {
        self.features
            .upload(&self.device, &self.queue, "feature_instances", instances);
    }

    /// Territory border sprites.
    pub fn upload_borders(&mut self, instances: &[SpriteInstance]) {
        self.borders
            .upload(&self.device, &self.queue, "border_instances", instances);
    }

    pub fn upload_tiles(&mut self, instances: &[TileInstance]) {
        self.tiles
            .upload(&self.device, &self.queue, "tile_instances", instances);
    }

    pub fn upload_units(&mut self, instances: &[UnitInstance], batches: Vec<UnitDrawBatch>) {
        self.unit_batches = batches;
        self.units
            .upload(&self.device, &self.queue, "unit_instances", instances);
    }

    pub fn update_minimap_camera(&self, uniform: &CameraUniform) {
        self.queue.write_buffer(
            &self.minimap_camera_buffer,
            0,
            bytemuck::cast_slice(&[*uniform]),
        );
    }

    pub fn upload_ui_rects(&mut self, instances: &[UIRectInstance]) {
        self.ui_rects
            .upload(&self.device, &self.queue, "ui_rect_instances", instances);
    }

    /// Upload UI chrome instances (box left, box right) for the current frame.
    /// Each box is a full-texture quad positioned at the bottom corners.
    pub fn upload_ui_chrome(&mut self, vw: f32, vh: f32) {
        let mut instances: Vec<UITexturedRectInstance> = Vec::new();
        let mut batches: Vec<(u32, u32, u32)> = Vec::new(); // (atlas_idx, start, count)

        if self.box_left_atlas.is_some() {
            let w = self.box_left_size[0];
            let h = self.box_left_size[1];
            let start = instances.len() as u32;
            instances.push(UITexturedRectInstance {
                rect: [0.0, vh - h, w, h],
                atlas_rect: [0.0, 0.0, 1.0, 1.0], // full texture
                viewport: [vw, vh],
            });
            batches.push((0, start, 1));
        }
        if self.box_right_atlas.is_some() {
            let w = self.box_right_size[0];
            let h = self.box_right_size[1];
            let start = instances.len() as u32;
            instances.push(UITexturedRectInstance {
                rect: [vw - w, vh - h, w, h],
                atlas_rect: [0.0, 0.0, 1.0, 1.0], // full texture
                viewport: [vw, vh],
            });
            batches.push((1, start, 1));
        }

        self.ui_chrome_count = instances.len() as u32;
        self.ui_chrome_batches = batches;
        write_instances(
            &self.device,
            &self.queue,
            "ui_chrome_instances",
            &mut self.ui_chrome_buffer,
            &instances,
        );
    }

    pub fn upload_ui_textured_rects(&mut self, instances: &[UITexturedRectInstance]) {
        self.ui_textured_rects.upload(
            &self.device,
            &self.queue,
            "ui_textured_rect_instances",
            instances,
        );
    }

    pub fn upload_menu_buttons(&mut self, instances: &[UITexturedRectInstance]) {
        self.menu_buttons.upload(
            &self.device,
            &self.queue,
            "menu_button_instances",
            instances,
        );
    }

    pub fn upload_advisor_rects(&mut self, instances: &[UITexturedRectInstance]) {
        self.advisor_rects
            .upload(&self.device, &self.queue, "advisor_instances", instances);
    }

    pub fn upload_dialog_nine_slices(&mut self, instances: &[UITexturedRectInstance]) {
        self.dialog_nine_slices.upload(
            &self.device,
            &self.queue,
            "dialog_nine_slice_instances",
            instances,
        );
    }

    pub fn upload_path_lines(&mut self, instances: &[PathLineInstance]) {
        self.path_lines
            .upload(&self.device, &self.queue, "path_line_instances", instances);
    }

    pub fn upload_selection_circles(&mut self, instances: &[SelectionCircleInstance]) {
        self.selection_circles.upload(
            &self.device,
            &self.queue,
            "selection_circle_instances",
            instances,
        );
    }

    pub fn upload_minimap_tiles(&mut self, instances: &[TileInstance]) {
        self.minimap_tiles.upload(
            &self.device,
            &self.queue,
            "minimap_tile_instances",
            instances,
        );
    }

    pub fn upload_minimap_overlay(&mut self, instances: &[UIRectInstance]) {
        self.minimap_overlay.upload(
            &self.device,
            &self.queue,
            "minimap_overlay_instances",
            instances,
        );
    }

    pub fn upload_cities(&mut self, instances: &[CityInstance]) {
        self.cities
            .upload(&self.device, &self.queue, "city_instances", instances);
    }

    pub fn render_with_minimap(
        &self,
        text_renderer: Option<(
            &glyphon::TextRenderer,
            &glyphon::TextAtlas,
            &glyphon::Viewport,
        )>,
        minimap_rect: Option<[f32; 4]>, // [x, y, width, height] in pixels
    ) -> Result<(), wgpu::SurfaceError> {
        let output = self.surface.get_current_texture()?;
        let view = output
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("render_encoder"),
            });

        {
            let mut render_pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("main_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.0,
                            g: 0.0,
                            b: 0.0,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                    depth_slice: None,
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });

            let map_groups = [&self.camera_bind_group, &self.terrain_atlas.bind_group];
            let camera_group = [&self.camera_bind_group];

            // Pass 1a: Base terrain (junction sprites)
            self.junctions
                .draw(&mut render_pass, &self.terrain_pipeline, &map_groups);

            // Pass 1b: Terrain features (hills, mountains, forests), back to front
            self.features
                .draw(&mut render_pass, &self.sprite_pipeline, &map_groups);

            // Pass 1c: Grid lines (and, without the border art, solid territory borders)
            self.tiles
                .draw(&mut render_pass, &self.tile_pipeline, &camera_group);

            // Pass 1d: Territory borders
            self.borders
                .draw(&mut render_pass, &self.sprite_pipeline, &map_groups);

            // Pass 1e: Fog of war over the map surface (same junction instances)
            self.junctions
                .draw(&mut render_pass, &self.fog_pipeline, &map_groups);

            // Pass 2: Cities
            self.cities.draw(
                &mut render_pass,
                &self.city_pipeline,
                &[&self.camera_bind_group, &self.city_atlas.bind_group],
            );

            // Pass 2.5: Path lines (on top of tiles/cities, below units)
            self.path_lines
                .draw(&mut render_pass, &self.path_line_pipeline, &camera_group);

            // Pass 2.6: Selection circle (on top of tiles/path lines, below units)
            self.selection_circles.draw(
                &mut render_pass,
                &self.selection_circle_pipeline,
                &camera_group,
            );

            // Pass 3: Units (batched by unit type for per-type textures)
            if let Some(ref buf) = self.units.buffer {
                render_pass.set_pipeline(&self.unit_pipeline);
                render_pass.set_bind_group(0, &self.camera_bind_group, &[]);
                render_pass.set_vertex_buffer(0, buf.slice(..));
                for batch in &self.unit_batches {
                    let bg = self
                        .unit_atlas
                        .bind_group(&batch.unit_type, &batch.anim_name);
                    render_pass.set_bind_group(1, bg, &[]);
                    render_pass.draw(0..6, batch.start..batch.start + batch.count);
                }
            }

            // Pass 3.5: UI rectangles (screen-space, alpha-blended)
            self.ui_rects
                .draw(&mut render_pass, &self.ui_rect_pipeline, &[]);

            // Pass 3.55: Dialog 9-slice panels (screen-space, dialog atlas)
            if let Some(ref atlas) = self.dialog_atlas {
                self.dialog_nine_slices.draw(
                    &mut render_pass,
                    &self.ui_textured_rect_pipeline,
                    &[&atlas.bind_group],
                );
            }

            // Pass 3.56: Advisor portraits (on top of dialog background, below text)
            if let Some(ref atlas) = self.advisor_atlas {
                self.advisor_rects.draw(
                    &mut render_pass,
                    &self.ui_textured_rect_pipeline,
                    &[&atlas.bind_group],
                );
            }

            // Pass 3.6: UI chrome boxes (box left, box right — each with own atlas)
            if let Some(ref buf) = self.ui_chrome_buffer {
                render_pass.set_pipeline(&self.ui_textured_rect_pipeline);
                render_pass.set_vertex_buffer(0, buf.slice(..));
                for &(atlas_idx, start, count) in &self.ui_chrome_batches {
                    let bg = match atlas_idx {
                        0 => self.box_left_atlas.as_ref().map(|a| &a.bind_group),
                        1 => self.box_right_atlas.as_ref().map(|a| &a.bind_group),
                        _ => None,
                    };
                    if let Some(bg) = bg {
                        render_pass.set_bind_group(0, bg, &[]);
                        render_pass.draw(0..6, start..start + count);
                    }
                }
            }

            // Pass 3.7: Minimap (renders on top of left chrome box)
            if let Some(rect) = minimap_rect.filter(|_| self.minimap_tiles.count > 0) {
                render_pass.set_viewport(rect[0], rect[1], rect[2], rect[3], 0.0, 1.0);
                self.minimap_tiles.draw(
                    &mut render_pass,
                    &self.tile_pipeline,
                    &[&self.minimap_camera_bind_group],
                );

                // Pass 3.7b: Minimap viewport overlay (white box showing camera bounds)
                self.minimap_overlay
                    .draw(&mut render_pass, &self.ui_rect_pipeline, &[]);

                // Reset viewport
                render_pass.set_viewport(
                    0.0,
                    0.0,
                    self.config.width as f32,
                    self.config.height as f32,
                    0.0,
                    1.0,
                );
            }

            // Pass 3.8: UI textured rectangles (screen-space, atlas-sampled)
            self.ui_textured_rects.draw(
                &mut render_pass,
                &self.ui_textured_rect_pipeline,
                &[&self.ui_atlas.bind_group],
            );

            // Pass 3.9: Menu buttons (top-left, own atlas)
            if let Some(ref atlas) = self.menu_button_atlas {
                self.menu_buttons.draw(
                    &mut render_pass,
                    &self.ui_textured_rect_pipeline,
                    &[&atlas.bind_group],
                );
            }

            // Pass 4: Text overlays
            if let Some((tr, atlas, viewport)) = text_renderer {
                let _ = tr.render(atlas, viewport, &mut render_pass);
            }
        }

        self.queue.submit(std::iter::once(encoder.finish()));
        output.present();

        Ok(())
    }
}

/// Create a pipeline that draws a quad per instance. `fragment` is the entry point of
/// the fragment stage and how it blends.
fn create_pipeline(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    name: &str,
    shader: &wgpu::ShaderModule,
    bind_group_layouts: &[&wgpu::BindGroupLayout],
    instances: wgpu::VertexBufferLayout<'static>,
    fragment: (&str, Option<wgpu::BlendState>),
) -> wgpu::RenderPipeline {
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(name),
        bind_group_layouts,
        ..Default::default()
    });
    let (fragment_entry, blend) = fragment;

    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(name),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_main"),
            buffers: &[instances],
            compilation_options: Default::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some(fragment_entry),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend,
                write_mask: wgpu::ColorWrites::ALL,
            })],
            compilation_options: Default::default(),
        }),
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            ..Default::default()
        },
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    })
}
