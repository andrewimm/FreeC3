// Tile instanced rendering shader — isometric diamond tiles on the game grid.
// Renders grid lines and territory borders with alpha blending over the textured map
// (base terrain from terrain.wgsl, features from map_sprite.wgsl). With base_alpha = 1
// the tile is a flat-colored diamond instead (minimap, city view, and the no-assets
// fallback).

struct TileInstance {
    @location(0) position: vec2<f32>,
    @location(1) color: vec3<f32>,
    @location(2) border_color: vec3<f32>,
    @location(3) border_mask: f32,     // edges with a border: NE=1, SE=2, SW=4, NW=8;
                                       // edges with a river, drawn as a line: the same times 16
    @location(4) base_alpha: f32,      // 1.0 = fill the diamond with color; 0.0 = grid and borders only
};

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) color: vec3<f32>,
    @location(1) local_uv: vec2<f32>,
    @location(2) border_color: vec3<f32>,
    @location(3) border_mask: f32,
    @location(4) base_alpha: f32,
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
    instance: TileInstance,
) -> VertexOutput {
    let adj_y = unrolled_y(instance.position);

    // Iso center of tile: logical_to_iso(col + 0.5, row + 0.5)
    let iso_center = vec2<f32>(
        instance.position.x - adj_y,
        (instance.position.x + adj_y + 1.0) * 0.5
    );
    let iso_pos = iso_center + DIAMOND_VERTS[vertex_index];

    var out: VertexOutput;
    out.clip_position = iso_to_clip(iso_pos);
    out.color = instance.color;
    out.local_uv = DIAMOND_UVS[vertex_index];
    out.border_color = instance.border_color;
    out.border_mask = instance.border_mask;
    out.base_alpha = instance.base_alpha;
    return out;
}

// Highlight: a plain translucent diamond over a tile that is already drawn.
@fragment
fn fs_highlight(in: VertexOutput) -> @location(0) vec4<f32> {
    return vec4<f32>(in.color, in.base_alpha);
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    var color = vec4<f32>(in.color, in.base_alpha);

    let uv = in.local_uv;
    let d_sum = uv.x + uv.y;
    let d_diff = uv.x - uv.y;

    // Distance to each diamond edge (positive = inside)
    let near_tl = d_sum - 0.5;       // top-left edge (W)
    let near_tr = 0.5 - d_diff;      // top-right edge (N)
    let near_br = 1.5 - d_sum;       // bottom-right edge (E)
    let near_bl = d_diff + 0.5;      // bottom-left edge (S)

    // Grid lines along diamond edges: darken whatever is underneath by half
    let edge_width = 0.04;
    let grid_color = vec3<f32>(0.15, 0.15, 0.15);
    let dist_to_edge = min(min(near_tl, near_tr), min(near_br, near_bl));
    if dist_to_edge < edge_width {
        if color.a > 0.5 {
            color = vec4<f32>(mix(color.rgb, grid_color, 0.5), 1.0);
        } else {
            color = vec4<f32>(grid_color, 0.5);
        }
    }

    let mask = u32(in.border_mask);

    // Rivers along specific diamond edges, where there are no sprites for them
    let river_width = 0.07;
    let river_color = vec3<f32>(0.08, 0.27, 0.75);
    var on_river = false;
    if (mask & 16u) != 0u && near_tr < river_width { on_river = true; }
    if (mask & 32u) != 0u && near_br < river_width { on_river = true; }
    if (mask & 64u) != 0u && near_bl < river_width { on_river = true; }
    if (mask & 128u) != 0u && near_tl < river_width { on_river = true; }
    if on_river {
        color = vec4<f32>(river_color, 1.0);
    }

    // Territory borders on specific diamond edges
    let border_width = 0.08;
    var on_border = false;
    if (mask & 1u) != 0u && near_tr < border_width { on_border = true; }  // N
    if (mask & 2u) != 0u && near_br < border_width { on_border = true; }  // E
    if (mask & 4u) != 0u && near_bl < border_width { on_border = true; }  // S
    if (mask & 8u) != 0u && near_tl < border_width { on_border = true; }  // W
    if on_border {
        color = vec4<f32>(in.border_color, 1.0);
    }

    return color;
}
