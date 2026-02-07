// Tile instanced rendering shader
// Renders terrain tiles with fog of war, ownership tint, and grid lines

struct CameraUniform {
    center: vec2<f32>,
    zoom: f32,
    aspect: f32,
    viewport_w: f32,
    viewport_h: f32,
    _pad0: f32,
    _pad1: f32,
};

@group(0) @binding(0)
var<uniform> camera: CameraUniform;

struct TileInstance {
    @location(0) position: vec2<f32>,
    @location(1) color: vec3<f32>,
    @location(2) visibility: f32,      // 0=hidden, 1=revealed, 2=visible
    @location(3) border_color: vec3<f32>,
    @location(4) border_mask: f32,     // 4-bit bitmask: N=1, E=2, S=4, W=8
};

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) color: vec3<f32>,
    @location(1) visibility: f32,
    @location(2) local_uv: vec2<f32>,
    @location(3) border_color: vec3<f32>,
    @location(4) border_mask: f32,
};

// Quad vertices: two triangles forming a unit square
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
    instance: TileInstance,
) -> VertexOutput {
    let local = QUAD_VERTICES[vertex_index];
    let world_pos = instance.position + local;

    // Camera transform: center on camera, scale by zoom
    let offset = (world_pos - camera.center) * camera.zoom;
    let clip_x = offset.x / (camera.viewport_w * 0.5);
    let clip_y = -offset.y / (camera.viewport_h * 0.5);

    var out: VertexOutput;
    out.clip_position = vec4<f32>(clip_x, clip_y, 0.0, 1.0);
    out.color = instance.color;
    out.visibility = instance.visibility;
    out.local_uv = local;
    out.border_color = instance.border_color;
    out.border_mask = instance.border_mask;
    return out;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    // Hidden tiles: fully black
    if in.visibility < 0.5 {
        return vec4<f32>(0.05, 0.05, 0.05, 1.0);
    }

    var color = in.color;

    // Revealed tiles: dim to 40% brightness
    if in.visibility < 1.5 {
        color = color * 0.4;
    }

    // Grid lines
    let edge_width = 0.03;
    let uv = in.local_uv;
    if uv.x < edge_width || uv.x > (1.0 - edge_width) || uv.y < edge_width || uv.y > (1.0 - edge_width) {
        color = mix(color, vec3<f32>(0.15, 0.15, 0.15), 0.5);
    }

    // Territory border edges (2-3px thick colored lines)
    let border_width = 0.06;
    let mask = u32(in.border_mask);
    if (mask & 1u) != 0u && uv.y < border_width {
        color = in.border_color;
    }
    if (mask & 2u) != 0u && uv.x > (1.0 - border_width) {
        color = in.border_color;
    }
    if (mask & 4u) != 0u && uv.y > (1.0 - border_width) {
        color = in.border_color;
    }
    if (mask & 8u) != 0u && uv.x < border_width {
        color = in.border_color;
    }

    return vec4<f32>(color, 1.0);
}
