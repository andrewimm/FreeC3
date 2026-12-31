// Junction sprite shader — base terrain and fog of war.
//
// Civ3's terrain sheets (xtgc.pcx etc.) and FogOfWar.pcx hold *junction* sprites:
// the four corners of each 128x64 diamond are the centers of four neighboring
// tiles, and the sprite index encodes the state (terrain or visibility) of those
// four tiles. A junction sprite is therefore drawn half a tile away from the game
// grid, so its corners land on tile centers. The instance position is the logical
// coordinate of the N-corner tile plus (0.5, 0.5).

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

struct JunctionInstance {
    @location(0) position: vec2<f32>,
    @location(1) wrap_band: f32,          // seam copy: +1 = at the band's top edge, -1 = at its bottom edge
    @location(2) color: vec3<f32>,        // flat fallback where the terrain sprite has no texel
    @location(3) terrain_rect: vec4<f32>, // [u, v, w, h] in atlas UV space; all-zero = color-only
    @location(4) fog_rect: vec4<f32>,     // fog of war sprite; all-zero = no fog
};

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) color: vec3<f32>,
    @location(1) local_uv: vec2<f32>,
    @location(2) terrain_rect: vec4<f32>,
    @location(3) fog_rect: vec4<f32>,
};

// Diamond vertices relative to iso center (width=2, height=1 in iso space)
var<private> DIAMOND_VERTS: array<vec2<f32>, 6> = array<vec2<f32>, 6>(
    vec2<f32>(0.0, -0.5),  // top
    vec2<f32>(1.0, 0.0),   // right
    vec2<f32>(0.0, 0.5),   // bottom
    vec2<f32>(0.0, -0.5),  // top
    vec2<f32>(0.0, 0.5),   // bottom
    vec2<f32>(-1.0, 0.0),  // left
);

// UVs for diamond-in-rectangle texture mapping
var<private> DIAMOND_UVS: array<vec2<f32>, 6> = array<vec2<f32>, 6>(
    vec2<f32>(0.5, 0.0),   // top
    vec2<f32>(1.0, 0.5),   // right
    vec2<f32>(0.5, 1.0),   // bottom
    vec2<f32>(0.5, 0.0),   // top
    vec2<f32>(0.5, 1.0),   // bottom
    vec2<f32>(0.0, 0.5),   // left
);

@vertex
fn vs_main(
    @builtin(vertex_index) vertex_index: u32,
    instance: JunctionInstance,
) -> VertexOutput {
    // Apply y-axis wrapping adjustment if active. Junction coords sum to whole
    // numbers; the +0.5 keeps GPU division rounding from putting a seam sprite in the
    // wrong band. Sprites that straddle the seam of the unrolled map are instanced
    // twice, the copy shifted by a band.
    var adj_y = instance.position.y;
    if (camera.wrap_y > 0.5) {
        let band = floor((instance.position.x + instance.position.y + 0.5) / camera.map_height) + instance.wrap_band;
        adj_y = instance.position.y - camera.map_height * band;
    }

    // A seam copy contributes only the quarter that lies on an edge tile: its S
    // quadrant at the top edge, its N quadrant at the bottom edge.
    var vert = DIAMOND_VERTS[vertex_index];
    var uv = DIAMOND_UVS[vertex_index];
    if (instance.wrap_band != 0.0) {
        let quadrant = vec2<f32>(0.0, 0.25 * instance.wrap_band);
        vert = vert * 0.5 + quadrant;
        uv = (uv - 0.5) * 0.5 + 0.5 + quadrant;
    }

    let iso_center = vec2<f32>(
        instance.position.x - adj_y,
        (instance.position.x + adj_y + 1.0) * 0.5
    );
    let iso_pos = iso_center + vert;

    let offset = (iso_pos - camera.center) * camera.zoom;
    let clip_x = offset.x / (camera.viewport_w * 0.5);
    let clip_y = -offset.y / (camera.viewport_h * 0.5);

    var out: VertexOutput;
    out.clip_position = vec4<f32>(clip_x, clip_y, 0.0, 1.0);
    out.color = instance.color;
    out.local_uv = uv;
    out.terrain_rect = instance.terrain_rect;
    out.fog_rect = instance.fog_rect;
    return out;
}

// Base terrain: opaque.
@fragment
fn fs_terrain(in: VertexOutput) -> @location(0) vec4<f32> {
    var color = in.color;
    if in.terrain_rect.z > 0.0 {
        let uv = in.terrain_rect.xy + in.local_uv * in.terrain_rect.zw;
        let texel = textureSampleLevel(terrain_texture, terrain_sampler, uv, 0.0);
        if texel.a > 0.5 {
            color = texel.rgb;
        }
    }
    return vec4<f32>(color, 1.0);
}

// Fog of war: drawn with multiply blending over everything on the map surface.
// Black fully hides, white leaves unchanged, gray dims; transparent texels are
// fully visible and left untouched.
@fragment
fn fs_fog(in: VertexOutput) -> @location(0) vec4<f32> {
    if in.fog_rect.z <= 0.0 {
        discard;
    }
    let uv = in.fog_rect.xy + in.local_uv * in.fog_rect.zw;
    let fog = textureSampleLevel(terrain_texture, terrain_sampler, uv, 0.0);
    if fog.a <= 0.5 {
        discard;
    }
    return vec4<f32>(fog.rgb, 1.0);
}
