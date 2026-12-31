//! The minimap's tiles, extent and viewport outline.

use std::collections::HashMap;

use fc3_core::protocol::PlayerView;
use fc3_core::tile::Visibility;
use fc3_core::types::PlayerId;

use crate::camera::{adjust_y_for_wrap, logical_to_iso, Camera};
use crate::colors::{ownership_tint, player_color, terrain_color, vegetation_tint};
use crate::instances::{TileInstance, UIRectInstance};

/// Compute the iso center and extent for the minimap, accounting for wrap_y.
pub fn minimap_iso_extent(map_width: f32, map_height: f32, wrap_y: bool) -> (f32, f32, f32, f32) {
    if wrap_y {
        // With wrap_y: iso_x ∈ [-H, 2W], iso_y ∈ [0, H/2]
        let cx = (2.0 * map_width - map_height) / 2.0;
        let cy = map_height / 4.0;
        let w = 2.0 * map_width + map_height;
        let h = map_height / 2.0;
        (cx, cy, w, h)
    } else {
        let (cx, cy) = logical_to_iso(map_width / 2.0, map_height / 2.0);
        let w = map_width + map_height;
        let h = (map_width + map_height) / 2.0;
        (cx, cy, w, h)
    }
}

/// Build simplified tile instances for the minimap (no borders, no wrapping).
pub fn build_minimap_tiles(view: &PlayerView) -> Vec<TileInstance> {
    let mut instances = Vec::with_capacity(view.visible_tiles.len());

    // Build a set of unit positions and city positions for dots
    let mut unit_positions: HashMap<(u32, u32), PlayerId> = HashMap::new();
    for unit in &view.known_units {
        unit_positions
            .entry((unit.position.x, unit.position.y))
            .or_insert(unit.owner);
    }

    let mut city_positions: HashMap<(u32, u32), PlayerId> = HashMap::new();
    for city in view.own_cities.iter().chain(view.known_cities.iter()) {
        city_positions
            .entry((city.position.x, city.position.y))
            .or_insert(city.owner);
    }

    for tile in &view.visible_tiles {
        let mut color = terrain_color(tile.terrain);
        color = vegetation_tint(color, tile.vegetation);

        // Ownership tint
        if let Some(owner) = tile.owner {
            color = ownership_tint(color, owner);
        }

        // City dot: override with bright player color
        if let Some(&owner) = city_positions.get(&(tile.coord.x, tile.coord.y)) {
            let pc = player_color(owner);
            color = [pc[0] * 0.9 + 0.1, pc[1] * 0.9 + 0.1, pc[2] * 0.9 + 0.1];
        }
        // Unit dot: override with player color (cities take priority above)
        else if let Some(&owner) = unit_positions.get(&(tile.coord.x, tile.coord.y)) {
            if tile.visibility == Visibility::Visible {
                color = player_color(owner);
            }
        }

        instances.push(TileInstance {
            position: [tile.coord.x as f32, tile.coord.y as f32],
            color,
            border_color: [0.0; 3],
            border_mask: 0.0,
            base_alpha: 1.0,
        });
    }

    instances
}

/// Compute the iso bounding box of all revealed/visible tiles for adaptive minimap scaling.
/// Returns (center_x, center_y, width, height) in iso space, or None if no tiles are revealed.
/// The extent is capped to the full map extent so it never exceeds it.
pub fn minimap_visible_extent(
    view: &PlayerView,
    map_width: f32,
    map_height: f32,
    wrap_y: bool,
) -> Option<(f32, f32, f32, f32)> {
    let mut min_ix = f32::MAX;
    let mut max_ix = f32::MIN;
    let mut min_iy = f32::MAX;
    let mut max_iy = f32::MIN;
    let mut has_revealed = false;

    for tile in &view.visible_tiles {
        if tile.visibility == Visibility::Unseen {
            continue;
        }
        has_revealed = true;
        let lx = tile.coord.x as f32;
        let ly = tile.coord.y as f32;
        let display_y = adjust_y_for_wrap(lx, ly, map_height, wrap_y);
        let (ix, iy) = logical_to_iso(lx, display_y);
        min_ix = min_ix.min(ix);
        max_ix = max_ix.max(ix);
        min_iy = min_iy.min(iy);
        max_iy = max_iy.max(iy);
    }

    if !has_revealed {
        return None;
    }

    // Add padding (1.5 tiles in iso space)
    let padding = 1.5;
    min_ix -= padding;
    max_ix += padding;
    min_iy -= padding * 0.5;
    max_iy += padding * 0.5;

    // Cap to full map extent
    let (full_cx, full_cy, full_w, full_h) = minimap_iso_extent(map_width, map_height, wrap_y);
    let full_min_ix = full_cx - full_w / 2.0;
    let full_max_ix = full_cx + full_w / 2.0;
    let full_min_iy = full_cy - full_h / 2.0;
    let full_max_iy = full_cy + full_h / 2.0;
    min_ix = min_ix.max(full_min_ix);
    max_ix = max_ix.min(full_max_ix);
    min_iy = min_iy.max(full_min_iy);
    max_iy = max_iy.min(full_max_iy);

    // Enforce a minimum extent so the minimap doesn't zoom in ridiculously
    let min_extent = 8.0;
    let w = (max_ix - min_ix).max(min_extent);
    let h = (max_iy - min_iy).max(min_extent * 0.5);
    let cx = (min_ix + max_ix) / 2.0;
    let cy = (min_iy + max_iy) / 2.0;

    Some((cx, cy, w, h))
}

/// Build UIRectInstance line segments for the camera viewport indicator on the minimap.
/// Returns up to 4 rect instances forming a white rectangle outline.
pub fn build_minimap_viewport_indicator(
    camera: &Camera,
    minimap_center: [f32; 2],
    minimap_zoom: f32,
    minimap_w: f32,
    minimap_h: f32,
) -> Vec<UIRectInstance> {
    // Main camera viewport bounds in iso space
    let iso_half_w = camera.viewport_width / (2.0 * camera.zoom);
    let iso_half_h = camera.viewport_height / (2.0 * camera.zoom);
    let iso_left = camera.center_x - iso_half_w;
    let iso_right = camera.center_x + iso_half_w;
    let iso_top = camera.center_y - iso_half_h;
    let iso_bottom = camera.center_y + iso_half_h;

    // Convert iso coords to minimap pixel coords (relative to minimap top-left)
    let to_mm_x = |ix: f32| (ix - minimap_center[0]) * minimap_zoom + minimap_w / 2.0;
    let to_mm_y = |iy: f32| (iy - minimap_center[1]) * minimap_zoom + minimap_h / 2.0;

    let mm_left = to_mm_x(iso_left).clamp(0.0, minimap_w);
    let mm_right = to_mm_x(iso_right).clamp(0.0, minimap_w);
    let mm_top = to_mm_y(iso_top).clamp(0.0, minimap_h);
    let mm_bottom = to_mm_y(iso_bottom).clamp(0.0, minimap_h);

    let box_w = mm_right - mm_left;
    let box_h = mm_bottom - mm_top;

    // If the viewport covers most of the minimap, don't draw (not useful)
    if box_w >= minimap_w - 2.0 && box_h >= minimap_h - 2.0 {
        return Vec::new();
    }

    let line_w = 1.0f32;
    let color = [1.0, 1.0, 1.0, 0.8]; // White, slightly transparent
    let viewport = [minimap_w, minimap_h];

    vec![
        // Top edge
        UIRectInstance {
            rect: [mm_left, mm_top, box_w, line_w],
            color,
            viewport,
        },
        // Bottom edge
        UIRectInstance {
            rect: [mm_left, mm_bottom - line_w, box_w, line_w],
            color,
            viewport,
        },
        // Left edge
        UIRectInstance {
            rect: [mm_left, mm_top, line_w, box_h],
            color,
            viewport,
        },
        // Right edge
        UIRectInstance {
            rect: [mm_right - line_w, mm_top, line_w, box_h],
            color,
            viewport,
        },
    ]
}
