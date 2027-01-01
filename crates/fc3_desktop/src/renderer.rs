use std::path::Path;
use std::sync::Arc;

use fc3_pcx::PcxImage;
use wgpu::util::DeviceExt;
use winit::window::Window;

use crate::camera::CameraUniform;
use crate::city_atlas::CityAtlas;
use crate::city_screen::{Sheet, Sprite};
use crate::health_bar::HealthBarAtlas;
use crate::instances::{
    CityInstance, JunctionInstance, PathLineInstance, SelectionCircleInstance, SpriteInstance,
    TileInstance, UIRectInstance, UITexturedRectInstance, UnitInstance,
};
use crate::reticle::{ReticleAtlas, ReticleFrames};
use crate::team_colors::TeamPalettes;
use crate::terrain_atlas::TerrainAtlas;
use crate::text::{TextLayer, TextState};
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

    // Bind group layout shared by every atlas: a texture and its sampler
    atlas_layout: wgpu::BindGroupLayout,

    // Terrain texture atlas
    pub terrain_atlas: TerrainAtlas,

    // City sprite atlas
    pub city_atlas: CityAtlas,

    // Unit sprite atlases (per unit type)
    pub unit_atlas: UnitAtlasSet,
    /// The team palettes for the unit shader, and the row of each player in them
    /// when the install has palettes
    team_bind_group: wgpu::BindGroup,
    team_rows: Option<Vec<u32>>,

    // Pipelines
    // Map surface, in draw order: base terrain (junction sprites), terrain features
    // (sprites on tiles), grid, tile highlights, territory borders (sprites on tiles),
    // then fog of war (junction sprites again, multiply-blended).
    pub terrain_pipeline: wgpu::RenderPipeline,
    pub sprite_pipeline: wgpu::RenderPipeline,
    pub tile_pipeline: wgpu::RenderPipeline,
    pub highlight_pipeline: wgpu::RenderPipeline,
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
    pub box_right_size: [f32; 2], // pixel dimensions
    pub ui_chrome_buffer: Option<wgpu::Buffer>,
    // Which atlas each chrome instance uses: (atlas_index, start, count)
    // 0 = box_left, 1 = box_right
    pub ui_chrome_batches: Vec<(u32, u32, u32)>,

    // Instance data, one buffer per draw call
    junctions: InstanceBuffer,
    features: InstanceBuffer,
    tiles: InstanceBuffer,
    highlights: InstanceBuffer,
    /// Shade on the ground of some tiles, under what stands on them
    ground_shade: InstanceBuffer,
    borders: InstanceBuffer,
    units: InstanceBuffer,
    pub unit_batches: Vec<UnitDrawBatch>,
    cities: InstanceBuffer,
    minimap_backdrop: InstanceBuffer,
    minimap_tiles: InstanceBuffer,
    minimap_overlay: InstanceBuffer,
    path_lines: InstanceBuffer,
    selection_circles: InstanceBuffer,
    /// The selection reticle of the Civ3 install, when there is one
    reticle: Option<ReticleAtlas>,
    reticles: InstanceBuffer,
    /// The bars that tell how the units are, drawn over them
    health_bar_atlas: HealthBarAtlas,
    health_bars: InstanceBuffer,
    ui_rects: InstanceBuffer,
    modal_rects: InstanceBuffer,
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

    /// The sheets of the city screen in the order of `Sheet::ALL`, if the install has
    /// them all
    city_screen_sheets: Option<Vec<UIAtlas>>,
    city_screen: InstanceBuffer,
    /// The runs of `city_screen` that come from one sheet: the sheet, the first
    /// instance and how many
    city_screen_runs: Vec<(usize, u32, u32)>,
    /// The same for what the city screen draws over everything else, its own
    /// text too: the list of what the city could make
    city_screen_over: InstanceBuffer,
    city_screen_over_runs: Vec<(usize, u32, u32)>,
    /// Whether the units are drawn on the city screen's sheet instead of under it
    units_on_city_screen: bool,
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

        let atlas_layout = create_atlas_layout(&device);
        let terrain_atlas = match resource_dir {
            Some(dir) => TerrainAtlas::from_resource_dir(&device, &queue, &atlas_layout, dir),
            None => TerrainAtlas::fallback(&device, &queue, &atlas_layout),
        };
        let city_atlas = match resource_dir {
            Some(dir) => CityAtlas::from_resource_dir(&device, &queue, &atlas_layout, dir),
            None => CityAtlas::fallback(&device, &queue, &atlas_layout),
        };
        let reticle = resource_dir
            .and_then(|dir| ReticleAtlas::from_resource_dir(&device, &queue, &atlas_layout, dir));
        let health_bar_atlas = HealthBarAtlas::new(&device, &queue, &atlas_layout, resource_dir);
        // Filled in by `load_unit_art` once the mods have said which units exist
        let unit_atlas = UnitAtlasSet::fallback(&device, &queue, &atlas_layout);
        // The colors of each player's units, when the install has them
        let team_palettes = resource_dir.and_then(TeamPalettes::from_resource_dir);
        let team_layout = create_team_layout(&device);
        let team_bind_group =
            create_team_bind_group(&device, &queue, &team_layout, team_palettes.as_ref());
        let team_rows = team_palettes.map(|palettes| palettes.player_rows());

        let art_dir = resource_dir.map(|dir| dir.join("Art"));
        let load_single = |file: &str| {
            let path = art_dir.as_ref()?.join(file);
            UIAtlas::from_pcx_single(&device, &queue, &atlas_layout, &path, |idx| idx >= 254)
        };
        let load_box = |side: &str| {
            let dir = art_dir.as_ref()?.join("interface");
            UIAtlas::from_color_alpha_pcx(
                &device,
                &queue,
                &atlas_layout,
                &dir.join(format!("box {side} color.pcx")),
                &dir.join(format!("box {side} alpha.pcx")),
            )
        };

        // UI texture atlas: stack NormButtons / RollOverButtons / HighlightedButtons
        let (ui_atlas, ui_atlas_layer_height) = match &art_dir {
            Some(dir) => UIAtlas::from_pcx_stacked(
                &device,
                &queue,
                &atlas_layout,
                &[
                    "NormButtons.pcx",
                    "RollOverButtons.pcx",
                    "HighlightedButtons.pcx",
                ]
                .map(|name| dir.join("interface").join(name)),
            ),
            None => (UIAtlas::fallback(&device, &queue, &atlas_layout), 1),
        };
        let box_left_atlas = load_box("left");
        let box_right_atlas = load_box("right");
        let box_right_size = box_right_atlas
            .as_ref()
            .map_or([0.0; 2], |atlas| [atlas.width as f32, atlas.height as f32]);
        // Science advisor portrait
        let advisor_atlas = load_single("SmallHeads/popupSCIENCE.pcx");
        // Normal, hover and pressed buttons in bands of one sheet, 60 rows apart,
        // and one mask with the shapes of the three buttons for all the bands
        let menu_button_atlas = art_dir.as_ref().and_then(|dir| {
            let dir = dir.join("interface");
            UIAtlas::from_color_and_band_alpha_pcx(
                &device,
                &queue,
                &atlas_layout,
                (
                    &dir.join("menuButtons.pcx"),
                    &dir.join("menuButtonsAlpha.pcx"),
                ),
                (60, 3),
            )
        });
        let city_screen_sheets: Option<Vec<UIAtlas>> = Sheet::ALL
            .iter()
            .map(|sheet| load_single(sheet.path()))
            .collect();
        // Panel backgrounds, cut into 9 slices
        let dialog_atlas = load_single("popupborders.pcx");
        let mut nine_slice_registry = NineSliceRegistry::new();
        let dialog_nine_slice_id = dialog_atlas
            .as_ref()
            .map(|atlas| nine_slice_registry.register(dialog_nine_slice(atlas)));

        // Pipelines. World-space ones take the camera as group 0 and, when textured, an
        // atlas as group 1; the screen-space UI ones take no camera.
        let shader = |name: &str, source: &str| {
            device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(name),
                source: wgpu::ShaderSource::Wgsl(source.into()),
            })
        };
        let world_shader = |name: &str, source: &str| {
            shader(
                name,
                &[include_str!("shaders/camera.wgsl"), source].concat(),
            )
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
        let junction_shader = world_shader("terrain", include_str!("shaders/terrain.wgsl"));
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
                &[&camera_layout, &atlas_layout],
                JunctionInstance::desc(),
                fragment,
            )
        };
        let terrain_pipeline = junction_pipeline("terrain", ("fs_terrain", None));
        let fog_pipeline = junction_pipeline("fog", ("fs_fog", Some(multiply)));

        let sprite_pipeline = pipeline(
            "map_sprite",
            &world_shader("map_sprite", include_str!("shaders/map_sprite.wgsl")),
            &[&camera_layout, &atlas_layout],
            SpriteInstance::desc(),
        );
        let tile_shader = world_shader("tile", include_str!("shaders/tile.wgsl"));
        let tile_pipeline = pipeline(
            "tile",
            &tile_shader,
            &[&camera_layout],
            TileInstance::desc(),
        );
        let highlight_pipeline = create_pipeline(
            &device,
            surface_format,
            "highlight",
            &tile_shader,
            &[&camera_layout],
            TileInstance::desc(),
            ("fs_highlight", Some(wgpu::BlendState::ALPHA_BLENDING)),
        );
        let unit_pipeline = pipeline(
            "unit",
            &world_shader("unit", include_str!("shaders/unit.wgsl")),
            &[&camera_layout, &atlas_layout, &team_layout],
            UnitInstance::desc(),
        );
        let city_pipeline = pipeline(
            "city",
            &world_shader("city", include_str!("shaders/city.wgsl")),
            &[&camera_layout, &atlas_layout],
            CityInstance::desc(),
        );
        let path_line_pipeline = pipeline(
            "path_line",
            &world_shader("path_line", include_str!("shaders/path_line.wgsl")),
            &[&camera_layout],
            PathLineInstance::desc(),
        );
        let selection_circle_pipeline = pipeline(
            "selection_circle",
            &world_shader(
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
            &[&atlas_layout],
            UITexturedRectInstance::desc(),
        );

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
            atlas_layout,
            terrain_atlas,
            sprite_pipeline,
            city_atlas,
            unit_atlas,
            team_bind_group,
            team_rows,
            terrain_pipeline,
            tile_pipeline,
            highlight_pipeline,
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
            box_right_size,
            ui_chrome_buffer: None,
            ui_chrome_batches: Vec::new(),
            junctions: InstanceBuffer::default(),
            features: InstanceBuffer::default(),
            tiles: InstanceBuffer::default(),
            highlights: InstanceBuffer::default(),
            ground_shade: InstanceBuffer::default(),
            borders: InstanceBuffer::default(),
            units: InstanceBuffer::default(),
            unit_batches: Vec::new(),
            cities: InstanceBuffer::default(),
            minimap_backdrop: InstanceBuffer::default(),
            minimap_tiles: InstanceBuffer::default(),
            minimap_overlay: InstanceBuffer::default(),
            path_lines: InstanceBuffer::default(),
            selection_circles: InstanceBuffer::default(),
            reticle,
            reticles: InstanceBuffer::default(),
            health_bar_atlas,
            health_bars: InstanceBuffer::default(),
            ui_rects: InstanceBuffer::default(),
            modal_rects: InstanceBuffer::default(),
            ui_textured_rects: InstanceBuffer::default(),
            dialog_atlas,
            nine_slice_registry,
            dialog_nine_slices: InstanceBuffer::default(),
            dialog_nine_slice_id,
            advisor_atlas,
            advisor_rects: InstanceBuffer::default(),
            menu_button_atlas,
            menu_buttons: InstanceBuffer::default(),
            city_screen_sheets,
            city_screen: InstanceBuffer::default(),
            city_screen_runs: Vec::new(),
            city_screen_over: InstanceBuffer::default(),
            city_screen_over_runs: Vec::new(),
            units_on_city_screen: false,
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
        self.unit_atlas = UnitAtlasSet::from_resource_dir(
            &self.device,
            &self.queue,
            &self.atlas_layout,
            resource_dir,
            unit_art,
            self.team_rows.clone(),
        );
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

    /// Translucent tints over tiles.
    pub fn upload_ground_shade(&mut self, instances: &[TileInstance]) {
        self.ground_shade
            .upload(&self.device, &self.queue, "ground_shade", instances);
    }

    pub fn upload_highlights(&mut self, instances: &[TileInstance]) {
        self.highlights
            .upload(&self.device, &self.queue, "highlight_instances", instances);
    }

    /// The units, in batches by sprite sheet, and the bars that go over them.
    pub fn upload_units(
        &mut self,
        instances: &[UnitInstance],
        batches: Vec<UnitDrawBatch>,
        bars: &[SpriteInstance],
    ) {
        self.units_on_city_screen = false;
        self.upload_unit_instances(instances, batches, bars);
    }

    /// Units that stand on the city screen, not on the map behind it: they are
    /// drawn after its sheet.
    pub fn upload_units_on_city_screen(
        &mut self,
        instances: &[UnitInstance],
        batches: Vec<UnitDrawBatch>,
    ) {
        self.units_on_city_screen = true;
        self.upload_unit_instances(instances, batches, &[]);
    }

    fn upload_unit_instances(
        &mut self,
        instances: &[UnitInstance],
        batches: Vec<UnitDrawBatch>,
        bars: &[SpriteInstance],
    ) {
        self.unit_batches = batches;
        self.units
            .upload(&self.device, &self.queue, "unit_instances", instances);
        self.health_bars
            .upload(&self.device, &self.queue, "health_bar_instances", bars);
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

    /// Rectangles of popups, dialogs and the debug console, drawn over everything else.
    pub fn upload_modal_rects(&mut self, instances: &[UIRectInstance]) {
        self.modal_rects
            .upload(&self.device, &self.queue, "modal_rect_instances", instances);
    }

    /// The size in pixels of the frame in the bottom left corner, if the install has
    /// its art.
    pub fn box_left_size(&self) -> Option<[f32; 2]> {
        self.box_left_atlas
            .as_ref()
            .map(|atlas| [atlas.width as f32, atlas.height as f32])
    }

    /// Upload UI chrome instances (box left, box right) for the current frame.
    /// Each box is a full-texture quad positioned at the bottom corners.
    pub fn upload_ui_chrome(&mut self, vw: f32, vh: f32) {
        let mut instances = Vec::with_capacity(2);
        self.ui_chrome_batches.clear();
        for (index, atlas) in [&self.box_left_atlas, &self.box_right_atlas]
            .into_iter()
            .enumerate()
        {
            let Some(atlas) = atlas else {
                continue;
            };
            let (w, h) = (atlas.width as f32, atlas.height as f32);
            let x = if index == 0 { 0.0 } else { vw - w };
            self.ui_chrome_batches
                .push((index as u32, instances.len() as u32, 1));
            instances.push(UITexturedRectInstance {
                rect: [x, vh - h, w, h],
                atlas_rect: [0.0, 0.0, 1.0, 1.0], // full texture
                viewport: [vw, vh],
            });
        }
        write_instances(
            &self.device,
            &self.queue,
            "ui_chrome_instances",
            &mut self.ui_chrome_buffer,
            &instances,
        );
    }

    /// Whether the install has the art of the city screen.
    pub fn has_city_screen(&self) -> bool {
        self.city_screen_sheets.is_some()
    }

    /// What the city screen draws over the map, and what it draws over everything
    /// else, each from the back to the front; nothing when another screen is up.
    pub fn upload_city_screen(&mut self, sprites: &[Sprite], over: &[Sprite], viewport: [f32; 2]) {
        let (instances, runs) = self.city_screen_instances(sprites, viewport);
        self.city_screen_runs = runs;
        self.city_screen.upload(
            &self.device,
            &self.queue,
            "city_screen_instances",
            &instances,
        );
        let (instances, runs) = self.city_screen_instances(over, viewport);
        self.city_screen_over_runs = runs;
        self.city_screen_over.upload(
            &self.device,
            &self.queue,
            "city_screen_over_instances",
            &instances,
        );
    }

    /// The sprites of the city screen as instances, and the runs of them that
    /// come from one sheet: the sheet, the first instance and how many.
    fn city_screen_instances(
        &self,
        sprites: &[Sprite],
        viewport: [f32; 2],
    ) -> (Vec<UITexturedRectInstance>, Vec<(usize, u32, u32)>) {
        let mut instances = Vec::with_capacity(sprites.len());
        let mut runs: Vec<(usize, u32, u32)> = Vec::new();
        let Some(sheets) = &self.city_screen_sheets else {
            return (instances, runs);
        };
        for sprite in sprites {
            let Some(index) = Sheet::ALL.iter().position(|&sheet| sheet == sprite.sheet) else {
                continue;
            };
            let (width, height) = (sheets[index].width as f32, sheets[index].height as f32);
            let [x, y, w, h] = sprite.source;
            match runs.last_mut() {
                Some((sheet, _, count)) if *sheet == index => *count += 1,
                _ => runs.push((index, instances.len() as u32, 1)),
            }
            instances.push(UITexturedRectInstance {
                rect: sprite.rect,
                atlas_rect: [x / width, y / height, w / width, h / height],
                viewport,
            });
        }
        (instances, runs)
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

    /// The frames of the selection reticle, or `None` without the art for one: the
    /// selection is then marked with a circle.
    pub fn reticle_frames(&self) -> Option<ReticleFrames> {
        self.reticle.as_ref().map(|reticle| reticle.frames)
    }

    pub fn upload_reticles(&mut self, instances: &[SpriteInstance]) {
        self.reticles
            .upload(&self.device, &self.queue, "reticle_instances", instances);
    }

    pub fn upload_minimap_tiles(&mut self, instances: &[TileInstance]) {
        self.minimap_tiles.upload(
            &self.device,
            &self.queue,
            "minimap_tile_instances",
            instances,
        );
    }

    /// Upload what lies under the minimap's tiles, in pixels of its rectangle.
    pub fn upload_minimap_backdrop(&mut self, instances: &[UIRectInstance]) {
        self.minimap_backdrop.upload(
            &self.device,
            &self.queue,
            "minimap_backdrop_instances",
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
        text: &TextState,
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

            // Pass 1a': Shade on the ground, where the map has any
            self.ground_shade
                .draw(&mut render_pass, &self.highlight_pipeline, &camera_group);

            // Pass 1b: Terrain features (hills, mountains, forests), back to front
            self.features
                .draw(&mut render_pass, &self.sprite_pipeline, &map_groups);

            // Pass 1c: Grid lines (and, without the border art, solid territory borders)
            self.tiles
                .draw(&mut render_pass, &self.tile_pipeline, &camera_group);

            // Pass 1c': Hover, selection and combat highlights on tiles
            self.highlights
                .draw(&mut render_pass, &self.highlight_pipeline, &camera_group);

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

            // Pass 2.6: Selection circle or reticle (on top of tiles/path lines, below units)
            self.selection_circles.draw(
                &mut render_pass,
                &self.selection_circle_pipeline,
                &camera_group,
            );
            if let Some(reticle) = &self.reticle {
                self.reticles.draw(
                    &mut render_pass,
                    &self.sprite_pipeline,
                    &[&self.camera_bind_group, &reticle.bind_group],
                );
            }

            // Pass 3: Units (batched by unit type for per-type textures). Those
            // that stand on the city screen wait for its sheet
            let draw_units = |render_pass: &mut wgpu::RenderPass| {
                let Some(ref buf) = self.units.buffer else {
                    return;
                };
                render_pass.set_pipeline(&self.unit_pipeline);
                render_pass.set_bind_group(0, &self.camera_bind_group, &[]);
                render_pass.set_bind_group(2, &self.team_bind_group, &[]);
                render_pass.set_vertex_buffer(0, buf.slice(..));
                for batch in &self.unit_batches {
                    let bg = self
                        .unit_atlas
                        .bind_group(&batch.unit_type, &batch.anim_name);
                    render_pass.set_bind_group(1, bg, &[]);
                    render_pass.draw(0..6, batch.start..batch.start + batch.count);
                }
            };
            if !self.units_on_city_screen {
                draw_units(&mut render_pass);
            }

            // Pass 3.1: The bars of the units, over all of them
            self.health_bars.draw(
                &mut render_pass,
                &self.sprite_pipeline,
                &[&self.camera_bind_group, &self.health_bar_atlas.bind_group],
            );

            // Pass 3.4: The city screen, through whose background the map shows
            if let (Some(sheets), Some(buffer)) =
                (&self.city_screen_sheets, &self.city_screen.buffer)
            {
                render_pass.set_pipeline(&self.ui_textured_rect_pipeline);
                render_pass.set_vertex_buffer(0, buffer.slice(..));
                for &(sheet, start, count) in &self.city_screen_runs {
                    render_pass.set_bind_group(0, &sheets[sheet].bind_group, &[]);
                    render_pass.draw(0..6, start..start + count);
                }
            }
            if self.units_on_city_screen {
                draw_units(&mut render_pass);
            }

            // Pass 3.5: UI rectangles (screen-space, alpha-blended)
            self.ui_rects
                .draw(&mut render_pass, &self.ui_rect_pipeline, &[]);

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
                self.minimap_backdrop
                    .draw(&mut render_pass, &self.ui_rect_pipeline, &[]);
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

            // Pass 4: Text of everything so far
            text.draw(TextLayer::Base, &mut render_pass);

            // Pass 5: Popups, dialogs and the debug console, covering all of the above
            // including its text
            self.modal_rects
                .draw(&mut render_pass, &self.ui_rect_pipeline, &[]);

            // Pass 5.05: What the city screen draws over its own text
            if let (Some(sheets), Some(buffer)) =
                (&self.city_screen_sheets, &self.city_screen_over.buffer)
            {
                render_pass.set_pipeline(&self.ui_textured_rect_pipeline);
                render_pass.set_vertex_buffer(0, buffer.slice(..));
                for &(sheet, start, count) in &self.city_screen_over_runs {
                    render_pass.set_bind_group(0, &sheets[sheet].bind_group, &[]);
                    render_pass.draw(0..6, start..start + count);
                }
            }

            // Pass 5.1: Dialog 9-slice panels (screen-space, dialog atlas)
            if let Some(ref atlas) = self.dialog_atlas {
                self.dialog_nine_slices.draw(
                    &mut render_pass,
                    &self.ui_textured_rect_pipeline,
                    &[&atlas.bind_group],
                );
            }

            // Pass 5.2: Advisor portraits
            if let Some(ref atlas) = self.advisor_atlas {
                self.advisor_rects.draw(
                    &mut render_pass,
                    &self.ui_textured_rect_pipeline,
                    &[&atlas.bind_group],
                );
            }

            // Pass 5.3: Text of the popups, dialogs and the debug console
            text.draw(TextLayer::Modal, &mut render_pass);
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

/// The 9 slices of a dialog panel on the `popupborders.pcx` sheet: a 3×3 block of
/// 61×44 pieces with 1px gutters, whose top left piece is at (251, 1).
fn dialog_nine_slice(atlas: &UIAtlas) -> NineSliceImage {
    let (w, h) = (atlas.width as f32, atlas.height as f32);
    NineSliceImage {
        // Shrink each UV rect by half a texel per side, so that edge samples land on
        // texel centers and do not bleed into the gutters
        uv_rects: std::array::from_fn(|piece| {
            let x = 251.0 + (piece % 3) as f32 * 62.0;
            let y = 1.0 + (piece / 3) as f32 * 45.0;
            [(x + 0.5) / w, (y + 0.5) / h, 60.0 / w, 43.0 / h]
        }),
        sizes: [61.0, 61.0, 61.0, 44.0, 44.0, 44.0],
    }
}

fn create_atlas_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("atlas_layout"),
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
    })
}

/// Upload an RGBA image as a texture sampled without filtering, in a bind group with the
/// shared atlas layout.
pub fn create_atlas_bind_group(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    layout: &wgpu::BindGroupLayout,
    label: &str,
    width: u32,
    height: u32,
    rgba_data: &[u8],
) -> wgpu::BindGroup {
    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let view = upload_texture(device, queue, label, format, (width, height), rgba_data);
    atlas_bind_group(device, layout, label, &view)
}

/// The same for an image whose bytes are not all colors: the shader gets them as they
/// are stored, and makes of them what it knows them to be.
pub fn create_raw_atlas_bind_group(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    layout: &wgpu::BindGroupLayout,
    label: &str,
    width: u32,
    height: u32,
    rgba_data: &[u8],
) -> wgpu::BindGroup {
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let view = upload_texture(device, queue, label, format, (width, height), rgba_data);
    atlas_bind_group(device, layout, label, &view)
}

fn upload_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    format: wgpu::TextureFormat,
    (width, height): (u32, u32),
    rgba_data: &[u8],
) -> wgpu::TextureView {
    let texture_size = wgpu::Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    };

    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: texture_size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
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

    texture.create_view(&wgpu::TextureViewDescriptor::default())
}

fn atlas_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    label: &str,
    texture_view: &wgpu::TextureView,
) -> wgpu::BindGroup {
    let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some(label),
        address_mode_u: wgpu::AddressMode::ClampToEdge,
        address_mode_v: wgpu::AddressMode::ClampToEdge,
        address_mode_w: wgpu::AddressMode::ClampToEdge,
        mag_filter: wgpu::FilterMode::Nearest,
        min_filter: wgpu::FilterMode::Nearest,
        mipmap_filter: wgpu::MipmapFilterMode::Nearest,
        ..Default::default()
    });

    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some(label),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(texture_view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(&sampler),
            },
        ],
    })
}

/// The layout of the team palettes: one texture that the unit shader reads texel by
/// texel, a row for each set of colors.
fn create_team_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("team_layout"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                multisampled: false,
                view_dimension: wgpu::TextureViewDimension::D2,
                sample_type: wgpu::TextureSampleType::Float { filterable: false },
            },
            count: None,
        }],
    })
}

/// The team palettes as a texture. Without any, a single texel stands in: no sprite
/// has a pixel that asks for one.
fn create_team_bind_group(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    layout: &wgpu::BindGroupLayout,
    palettes: Option<&TeamPalettes>,
) -> wgpu::BindGroup {
    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let label = "team_palettes";
    let view = match palettes {
        Some(palettes) => {
            let size = (fc3_flic::TEAM_COLORS as u32, palettes.rows());
            upload_texture(device, queue, label, format, size, &palettes.rgba())
        }
        None => upload_texture(device, queue, label, format, (1, 1), &[0, 0, 0, 255]),
    };
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some(label),
        layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::TextureView(&view),
        }],
    })
}

/// Read and decode a PCX file, or log why that failed. Palette indices for which
/// `is_transparent` holds become transparent pixels.
pub fn load_pcx(path: &Path, is_transparent: impl Fn(u8) -> bool) -> Option<PcxImage> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) => {
            log::warn!("Failed to read {}: {}", path.display(), e);
            return None;
        }
    };
    match fc3_pcx::read_pcx_with_transparency(&bytes, is_transparent) {
        Ok(image) => Some(image),
        Err(e) => {
            log::warn!("Failed to decode {}: {}", path.display(), e);
            None
        }
    }
}
