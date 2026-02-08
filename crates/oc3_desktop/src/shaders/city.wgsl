// City instanced rendering shader — isometric projection
// Renders filled square with border for city markers

struct CameraUniform {
    center: vec2<f32>,
    zoom: f32,
    aspect: f32,
    viewport_w: f32,
    viewport_h: f32,
    map_height: f32,
    wrap_y: f32,     // 0.0 = false, 1.0 = true
};

@group(0) @binding(0)
var<uniform> camera: CameraUniform;

struct CityInstance {
    @location(0) position: vec2<f32>,  // tile position
    @location(1) color: vec3<f32>,     // player color
    @location(2) population: f32,      // for sizing
};

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) color: vec3<f32>,
    @location(1) local_uv: vec2<f32>,
};

var<private> QUAD_VERTICES: array<vec2<f32>, 6> = array<vec2<f32>, 6>(
    vec2<f32>(0.0, 0.0),
    vec2<f32>(1.0, 0.0),
    vec2<f32>(0.0, 1.0),
    vec2<f32>(1.0, 0.0),
    vec2<f32>(1.0, 1.0),
    vec2<f32>(0.0, 1.0),
);

@vertex
fn vs_main(
    @builtin(vertex_index) vertex_index: u32,
    instance: CityInstance,
) -> VertexOutput {
    let local = QUAD_VERTICES[vertex_index];

    // Apply y-axis wrapping adjustment if active
    var adj_y = instance.position.y;
    if (camera.wrap_y > 0.5) {
        adj_y = instance.position.y - camera.map_height * floor((instance.position.x + instance.position.y) / camera.map_height);
    }

    // Compute iso center of tile
    let city_size = 0.7;
    let tile_pos = vec2<f32>(instance.position.x, adj_y) + vec2<f32>(0.5, 0.5);
    let iso_center = vec2<f32>(
        tile_pos.x - tile_pos.y,
        (tile_pos.x + tile_pos.y) * 0.5
    );

    // City quad: axis-aligned rectangle in iso space centered at iso_center
    let half_w = city_size;       // half of iso tile width * city_size
    let half_h = city_size * 0.5; // half of iso tile height * city_size
    let world_pos = iso_center + vec2<f32>(
        (local.x - 0.5) * half_w * 2.0,
        (local.y - 0.5) * half_h * 2.0
    );

    let offset = (world_pos - camera.center) * camera.zoom;
    let clip_x = offset.x / (camera.viewport_w * 0.5);
    let clip_y = -offset.y / (camera.viewport_h * 0.5);

    var out: VertexOutput;
    out.clip_position = vec4<f32>(clip_x, clip_y, 0.0, 1.0);
    out.color = instance.color;
    out.local_uv = local;
    return out;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    let uv = in.local_uv;

    // Outer border
    let outer_border = 0.06;
    if uv.x < outer_border || uv.x > (1.0 - outer_border) || uv.y < outer_border || uv.y > (1.0 - outer_border) {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }

    // Inner contrast square
    let inner_border = 0.15;
    if uv.x < inner_border || uv.x > (1.0 - inner_border) || uv.y < inner_border || uv.y > (1.0 - inner_border) {
        return vec4<f32>(in.color, 1.0);
    }

    // Inner fill: lighter version of player color
    let inner_color = mix(in.color, vec3<f32>(1.0, 1.0, 1.0), 0.3);
    return vec4<f32>(inner_color, 1.0);
}
