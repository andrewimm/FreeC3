// Map sprite shader — terrain atlas sprites placed on tiles of the game grid.
//
// Used for the terrain features that stand taller than a tile (hills, mountains,
// forests). Each instance gives its tile and a quad relative to that tile's center,
// so a sprite can rise above its diamond and overlap the tiles behind it. Instances
// are drawn in buffer order: the caller sorts them back to front.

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
    let adj_y = unrolled_y(instance.position);

    let iso_center = vec2<f32>(
        instance.position.x - adj_y,
        (instance.position.x + adj_y + 1.0) * 0.5
    );
    let corner = QUAD_CORNERS[vertex_index];
    let iso_pos = iso_center + instance.quad.xy + corner * instance.quad.zw;

    var out: VertexOutput;
    out.clip_position = iso_to_clip(iso_pos);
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
