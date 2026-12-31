// Prepended to every world-space shader: the camera and the transforms that use it.

struct CameraUniform {
    center: vec2<f32>,
    zoom: f32,       // pixels per iso unit
    aspect: f32,
    viewport_w: f32,
    viewport_h: f32,
    map_height: f32,
    wrap_y: f32,     // 0.0 = false, 1.0 = true
};

@group(0) @binding(0)
var<uniform> camera: CameraUniform;

// Which copy of the y-wrapped map a tile's diagonal falls in. Tile coords are whole
// numbers and junction coords sum to whole numbers; the +0.5 keeps GPU division
// rounding from putting something on the seam in the wrong band.
fn map_band(pos: vec2<f32>) -> f32 {
    return floor((pos.x + pos.y + 0.5) / camera.map_height);
}

// A tile's y with the y-axis wrap unrolled (see adjust_y_for_wrap in camera.rs).
fn unrolled_y(pos: vec2<f32>) -> f32 {
    if (camera.wrap_y > 0.5) {
        return pos.y - camera.map_height * map_band(pos);
    }
    return pos.y;
}

fn iso_to_clip(iso: vec2<f32>) -> vec4<f32> {
    let offset = (iso - camera.center) * camera.zoom;
    let clip_x = offset.x / (camera.viewport_w * 0.5);
    let clip_y = -offset.y / (camera.viewport_h * 0.5);
    return vec4<f32>(clip_x, clip_y, 0.0, 1.0);
}

