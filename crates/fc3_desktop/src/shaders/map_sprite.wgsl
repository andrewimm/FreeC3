// Map sprite shader — terrain atlas sprites placed on tiles of the game grid.
//
// Used for the terrain features that stand taller than a tile (hills, mountains,
// forests). Each instance gives its tile and a quad relative to that tile's center,
// so a sprite can rise above its diamond and overlap the tiles behind it. Instances
// are drawn in buffer order: the caller sorts them back to front.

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

@group(1) @binding(0) var terrain_texture: texture_2d<f32>;
@group(1) @binding(1) var terrain_sampler: sampler;

struct SpriteInstance {
    @location(0) position: vec2<f32>,   // tile coordinate
    @location(1) quad: vec4<f32>,       // [left, top, width, height] in iso units, from the tile center
    @location(2) atlas_rect: vec4<f32>, // [u, v, w, h] in atlas UV space
    @location(3) tint: vec4<f32>,       // multiplies the texel
};

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) tint: vec4<f32>,
};

var<private> QUAD_CORNERS: array<vec2<f32>, 6> = array<vec2<f32>, 6>(
    vec2<f32>(0.0, 0.0),
    vec2<f32>(1.0, 0.0),
    vec2<f32>(1.0, 1.0),
    vec2<f32>(0.0, 0.0),
    vec2<f32>(1.0, 1.0),
    vec2<f32>(0.0, 1.0),
);

@vertex
fn vs_main(
    @builtin(vertex_index) vertex_index: u32,
    instance: SpriteInstance,
) -> VertexOutput {
    // Apply y-axis wrapping adjustment if active. Tile coords are whole numbers; the
    // +0.5 keeps GPU division rounding from putting a seam tile in the wrong band.
    var adj_y = instance.position.y;
    if (camera.wrap_y > 0.5) {
        adj_y = instance.position.y - camera.map_height * floor((instance.position.x + instance.position.y + 0.5) / camera.map_height);
    }

    let iso_center = vec2<f32>(
        instance.position.x - adj_y,
        (instance.position.x + adj_y + 1.0) * 0.5
    );
    let corner = QUAD_CORNERS[vertex_index];
    let iso_pos = iso_center + instance.quad.xy + corner * instance.quad.zw;

    let offset = (iso_pos - camera.center) * camera.zoom;
    let clip_x = offset.x / (camera.viewport_w * 0.5);
    let clip_y = -offset.y / (camera.viewport_h * 0.5);

    var out: VertexOutput;
    out.clip_position = vec4<f32>(clip_x, clip_y, 0.0, 1.0);
    out.uv = instance.atlas_rect.xy + corner * instance.atlas_rect.zw;
    out.tint = instance.tint;
    return out;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    let texel = textureSampleLevel(terrain_texture, terrain_sampler, in.uv, 0.0);
    let color = texel * in.tint;
    if color.a < 0.01 {
        discard;
    }
    return color;
}
