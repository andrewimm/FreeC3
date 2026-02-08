// Unit instanced rendering shader — isometric projection
// Renders circle (military) and diamond (civilian) shapes using SDF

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

struct UnitInstance {
    @location(0) position: vec2<f32>,  // tile center
    @location(1) color: vec3<f32>,     // player color
    @location(2) shape: f32,           // 0=circle, 1=diamond
    @location(3) hp_frac: f32,         // 0.0-1.0 HP fraction
    @location(4) offset: vec2<f32>,    // stacking offset
};

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) color: vec3<f32>,
    @location(1) local_uv: vec2<f32>,
    @location(2) shape: f32,
    @location(3) hp_frac: f32,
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
    instance: UnitInstance,
) -> VertexOutput {
    let local = QUAD_VERTICES[vertex_index];

    // Apply y-axis wrapping adjustment if active
    var adj_y = instance.position.y;
    if (camera.wrap_y > 0.5) {
        adj_y = instance.position.y - camera.map_height * floor((instance.position.x + instance.position.y) / camera.map_height);
    }

    // Compute iso center of the tile
    let unit_size = 0.6;
    let tile_pos = vec2<f32>(instance.position.x, adj_y) + instance.offset + vec2<f32>(0.5, 0.5);
    let iso_center = vec2<f32>(
        tile_pos.x - tile_pos.y,
        (tile_pos.x + tile_pos.y) * 0.5
    );

    // Unit quad: axis-aligned rectangle in iso space centered at iso_center
    // Width proportional to iso tile width (2.0), height to tile height (1.0)
    let half_w = unit_size;       // half of iso tile width * unit_size
    let half_h = unit_size * 0.5; // half of iso tile height * unit_size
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
    out.shape = instance.shape;
    out.hp_frac = instance.hp_frac;
    return out;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    let uv = in.local_uv * 2.0 - 1.0; // [-1, 1]

    var dist: f32;
    if in.shape < 0.5 {
        // Circle SDF
        dist = length(uv) - 0.75;
    } else {
        // Diamond SDF
        let d = abs(uv);
        dist = (d.x + d.y) - 0.75;
    }

    // Discard outside shape
    if dist > 0.05 {
        discard;
    }

    // Black outline
    if dist > -0.08 {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }

    var color = in.color;

    // HP bar at bottom (below the main shape)
    let bar_y = in.local_uv.y;
    if bar_y > 0.85 && in.local_uv.x > 0.15 && in.local_uv.x < 0.85 {
        let bar_frac = (in.local_uv.x - 0.15) / 0.7;
        if bar_frac <= in.hp_frac {
            // Green for healthy, red for damaged
            let hp_color = mix(vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(0.0, 1.0, 0.0), in.hp_frac);
            return vec4<f32>(hp_color, 1.0);
        } else {
            return vec4<f32>(0.2, 0.2, 0.2, 1.0);
        }
    }

    return vec4<f32>(color, 1.0);
}
