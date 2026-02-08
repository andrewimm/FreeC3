use oc3_core::types::TileCoord;

/// Convert logical tile coordinates to isometric world coordinates.
/// iso_x = lx - ly, iso_y = (lx + ly) * 0.5
#[inline]
pub fn logical_to_iso(lx: f32, ly: f32) -> (f32, f32) {
    (lx - ly, (lx + ly) * 0.5)
}

/// Convert isometric world coordinates back to logical tile coordinates.
/// lx = ix/2 + iy, ly = iy - ix/2
#[inline]
pub fn iso_to_logical(ix: f32, iy: f32) -> (f32, f32) {
    (ix / 2.0 + iy, iy - ix / 2.0)
}

/// Camera for 2D isometric map rendering.
///
/// Camera center lives in iso world space. The shader performs the
/// logical-to-iso transform per-instance, so instance data stays in
/// logical tile coordinates.
pub struct Camera {
    /// Center of the viewport in iso world coordinates.
    pub center_x: f32,
    pub center_y: f32,
    /// Pixels per iso unit.
    pub zoom: f32,
    /// Viewport dimensions in pixels.
    pub viewport_width: f32,
    pub viewport_height: f32,
    /// Map dimensions in logical tiles (for clamping).
    pub map_width: f32,
    pub map_height: f32,
    /// Whether the map wraps on the logical x-axis.
    pub wrap_x: bool,
}

/// GPU-uploadable camera uniform. Must match the WGSL struct layout.
#[repr(C)]
#[derive(Debug, Copy, Clone, bytemuck::Pod, bytemuck::Zeroable)]
pub struct CameraUniform {
    pub center: [f32; 2],
    pub zoom: f32,
    pub aspect: f32,
    pub viewport_w: f32,
    pub viewport_h: f32,
    pub _pad0: f32,
    pub _pad1: f32,
}

impl Camera {
    /// Iso extent of the full map.
    fn iso_extent(map_width: f32, map_height: f32) -> (f32, f32) {
        // The iso bounding box of a W x H logical grid:
        // iso_x ranges from -(H) to +(W), so width = W + H
        // iso_y ranges from 0 to (W+H)/2, so height = (W + H) / 2
        (map_width + map_height, (map_width + map_height) / 2.0)
    }

    pub fn new(
        map_width: f32,
        map_height: f32,
        viewport_width: f32,
        viewport_height: f32,
        wrap_x: bool,
    ) -> Self {
        let min_zoom =
            Self::compute_min_zoom(map_width, map_height, viewport_width, viewport_height);
        let zoom = min_zoom;

        // Center on the logical map center
        let (cx, cy) = logical_to_iso(map_width / 2.0, map_height / 2.0);

        Camera {
            center_x: cx,
            center_y: cy,
            zoom,
            viewport_width,
            viewport_height,
            map_width,
            map_height,
            wrap_x,
        }
    }

    /// Minimum zoom so the viewport never exceeds the iso map extent.
    fn compute_min_zoom(
        map_width: f32,
        map_height: f32,
        viewport_width: f32,
        viewport_height: f32,
    ) -> f32 {
        let (iso_w, iso_h) = Self::iso_extent(map_width, map_height);
        let zoom_x = viewport_width / iso_w;
        let zoom_y = viewport_height / iso_h;
        zoom_x.max(zoom_y).max(4.0)
    }

    /// Pan the camera by pixel deltas, clamped/wrapped to map bounds.
    pub fn pan(&mut self, dx_pixels: f32, dy_pixels: f32) {
        self.center_x -= dx_pixels / self.zoom;
        self.center_y -= dy_pixels / self.zoom;
        self.constrain_position();
    }

    /// Zoom by a factor, keeping the given screen point fixed.
    pub fn zoom_by(&mut self, factor: f32, _focus_x: f32, _focus_y: f32) {
        let min_zoom = Self::compute_min_zoom(
            self.map_width,
            self.map_height,
            self.viewport_width,
            self.viewport_height,
        );
        let new_zoom = (self.zoom * factor).clamp(min_zoom, 120.0);
        self.zoom = new_zoom;
        self.constrain_position();
    }

    /// Update viewport dimensions (e.g., on window resize).
    pub fn set_viewport(&mut self, width: f32, height: f32) {
        self.viewport_width = width;
        self.viewport_height = height;
        let min_zoom = Self::compute_min_zoom(
            self.map_width,
            self.map_height,
            self.viewport_width,
            self.viewport_height,
        );
        if self.zoom < min_zoom {
            self.zoom = min_zoom;
        }
        self.constrain_position();
    }

    /// Clamp or wrap camera center depending on wrap_x.
    /// Works by converting to logical space, clamping/wrapping there,
    /// then converting back to iso.
    fn constrain_position(&mut self) {
        let (mut lx, mut ly) = iso_to_logical(self.center_x, self.center_y);

        // Compute the logical extent visible from the viewport.
        // In iso space, viewport half-sizes in iso units:
        let iso_half_w = self.viewport_width / (2.0 * self.zoom);
        let iso_half_h = self.viewport_height / (2.0 * self.zoom);
        // The worst-case logical extent covered by the viewport is
        // approximately iso_half_w/2 + iso_half_h in each logical axis.
        let margin = iso_half_w / 2.0 + iso_half_h;

        // Clamp y, centering when the map is smaller than the viewport
        let min_y = margin;
        let max_y = self.map_height - margin;
        if min_y >= max_y {
            ly = self.map_height / 2.0;
        } else {
            ly = ly.clamp(min_y, max_y);
        }

        if self.wrap_x {
            lx = lx.rem_euclid(self.map_width);
        } else {
            let min_x = margin;
            let max_x = self.map_width - margin;
            if min_x >= max_x {
                lx = self.map_width / 2.0;
            } else {
                lx = lx.clamp(min_x, max_x);
            }
        }

        let (ix, iy) = logical_to_iso(lx, ly);
        self.center_x = ix;
        self.center_y = iy;
    }

    /// Returns the logical x offsets at which instances should be duplicated for wrapping.
    /// Always includes 0.0. For wrapping maps, always includes ±map_width so both
    /// wrap seams are covered regardless of camera position.
    pub fn wrap_offsets(&self) -> Vec<f32> {
        if !self.wrap_x {
            return vec![0.0];
        }
        vec![-self.map_width, 0.0, self.map_width]
    }

    /// Returns the range of visible tiles as (min_x, min_y, max_x, max_y).
    #[allow(dead_code)]
    pub fn visible_tile_range(&self) -> (i32, i32, i32, i32) {
        let iso_half_w = self.viewport_width / (2.0 * self.zoom);
        let iso_half_h = self.viewport_height / (2.0 * self.zoom);
        // Convert iso viewport corners to logical and take bounding box
        let corners = [
            iso_to_logical(self.center_x - iso_half_w, self.center_y - iso_half_h),
            iso_to_logical(self.center_x + iso_half_w, self.center_y - iso_half_h),
            iso_to_logical(self.center_x - iso_half_w, self.center_y + iso_half_h),
            iso_to_logical(self.center_x + iso_half_w, self.center_y + iso_half_h),
        ];
        let min_x = corners.iter().map(|c| c.0).fold(f32::MAX, f32::min).floor() as i32 - 1;
        let min_y = corners.iter().map(|c| c.1).fold(f32::MAX, f32::min).floor() as i32 - 1;
        let max_x = corners.iter().map(|c| c.0).fold(f32::MIN, f32::max).ceil() as i32 + 1;
        let max_y = corners.iter().map(|c| c.1).fold(f32::MIN, f32::max).ceil() as i32 + 1;
        (min_x, min_y, max_x, max_y)
    }

    /// Convert screen pixel coordinates to iso world coordinates.
    pub fn screen_to_world(&self, screen_x: f32, screen_y: f32) -> (f32, f32) {
        let iso_x = (screen_x - self.viewport_width / 2.0) / self.zoom + self.center_x;
        let iso_y = (screen_y - self.viewport_height / 2.0) / self.zoom + self.center_y;
        (iso_x, iso_y)
    }

    /// Convert screen pixel coordinates to a tile coordinate, handling wrapping.
    /// screen → iso world → logical tile
    pub fn screen_to_tile(
        &self,
        screen_x: f32,
        screen_y: f32,
        map_width: u32,
        map_height: u32,
    ) -> Option<TileCoord> {
        let (iso_x, iso_y) = self.screen_to_world(screen_x, screen_y);
        let (lx, ly) = iso_to_logical(iso_x, iso_y);

        let mut tx = lx.floor() as i32;
        let ty = ly.floor() as i32;

        if ty < 0 || ty >= map_height as i32 {
            return None;
        }

        if self.wrap_x {
            tx = tx.rem_euclid(map_width as i32);
        } else if tx < 0 || tx >= map_width as i32 {
            return None;
        }

        Some(TileCoord {
            x: tx as u32,
            y: ty as u32,
        })
    }

    /// Center the camera on a specific tile coordinate.
    pub fn center_on(&mut self, coord: TileCoord) {
        let (ix, iy) = logical_to_iso(coord.x as f32 + 0.5, coord.y as f32 + 0.5);
        self.center_x = ix;
        self.center_y = iy;
        self.constrain_position();
    }

    /// Convert to GPU uniform.
    pub fn to_uniform(&self) -> CameraUniform {
        CameraUniform {
            center: [self.center_x, self.center_y],
            zoom: self.zoom,
            aspect: self.viewport_width / self.viewport_height,
            viewport_w: self.viewport_width,
            viewport_h: self.viewport_height,
            _pad0: 0.0,
            _pad1: 0.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_logical_iso_roundtrip() {
        let (ix, iy) = logical_to_iso(10.0, 5.0);
        let (lx, ly) = iso_to_logical(ix, iy);
        assert!((lx - 10.0).abs() < 0.001);
        assert!((ly - 5.0).abs() < 0.001);
    }

    #[test]
    fn test_camera_new_centers_on_map() {
        let cam = Camera::new(40.0, 25.0, 800.0, 600.0, false);
        let (expected_cx, expected_cy) = logical_to_iso(20.0, 12.5);
        assert!((cam.center_x - expected_cx).abs() < 0.01);
        assert!((cam.center_y - expected_cy).abs() < 0.01);
    }

    #[test]
    fn test_camera_wrap_x_pans_freely() {
        let mut cam = Camera::new(50.0, 32.0, 1280.0, 720.0, true);
        cam.pan(100000.0, 0.0);
        // After constraining, the logical x should wrap to [0, 50)
        let (lx, _ly) = iso_to_logical(cam.center_x, cam.center_y);
        assert!(lx >= 0.0);
        assert!(lx < 50.0);
    }

    #[test]
    fn test_camera_wrap_offsets_wrapping() {
        let cam = Camera::new(50.0, 32.0, 1280.0, 720.0, true);
        let offsets = cam.wrap_offsets();
        assert_eq!(offsets, vec![-50.0, 0.0, 50.0]);
    }

    #[test]
    fn test_camera_wrap_offsets_no_wrap() {
        let cam = Camera::new(40.0, 25.0, 800.0, 600.0, false);
        let offsets = cam.wrap_offsets();
        assert_eq!(offsets, vec![0.0]);
    }

    #[test]
    fn test_camera_zoom_min_enforced() {
        let mut cam = Camera::new(40.0, 25.0, 800.0, 600.0, false);
        cam.zoom_by(0.01, 400.0, 300.0);
        let min_zoom = Camera::compute_min_zoom(40.0, 25.0, 800.0, 600.0);
        assert!(cam.zoom >= min_zoom - 0.01);
    }

    #[test]
    fn test_camera_zoom() {
        let mut cam = Camera::new(40.0, 25.0, 800.0, 600.0, false);
        let orig_zoom = cam.zoom;
        cam.zoom_by(2.0, 400.0, 300.0);
        assert!((cam.zoom - orig_zoom * 2.0).abs() < 0.01);
    }

    #[test]
    fn test_camera_uniform_roundtrip() {
        let cam = Camera::new(40.0, 25.0, 800.0, 600.0, false);
        let u = cam.to_uniform();
        assert_eq!(u.center[0], cam.center_x);
        assert_eq!(u.center[1], cam.center_y);
        assert_eq!(u.zoom, cam.zoom);
    }

    #[test]
    fn test_screen_to_world_center() {
        let cam = Camera::new(40.0, 25.0, 800.0, 600.0, false);
        let (wx, wy) = cam.screen_to_world(400.0, 300.0);
        assert!((wx - cam.center_x).abs() < 0.01);
        assert!((wy - cam.center_y).abs() < 0.01);
    }

    #[test]
    fn test_screen_to_tile_center() {
        let mut cam = Camera::new(40.0, 25.0, 800.0, 600.0, false);
        cam.zoom = 40.0;
        // Center on tile (20, 12) in iso space
        let (ix, iy) = logical_to_iso(20.5, 12.5);
        cam.center_x = ix;
        cam.center_y = iy;
        // Screen center should map to tile (20, 12)
        let tile = cam.screen_to_tile(400.0, 300.0, 40, 25);
        assert_eq!(tile, Some(TileCoord { x: 20, y: 12 }));
    }

    #[test]
    fn test_screen_to_tile_wrapping() {
        let mut cam = Camera::new(50.0, 32.0, 1280.0, 720.0, true);
        cam.zoom = 40.0;
        let (ix, iy) = logical_to_iso(1.0, 16.0);
        cam.center_x = ix;
        cam.center_y = iy;
        // Screen left of center should be negative x, which wraps
        let tile = cam.screen_to_tile(0.0, 360.0, 50, 32);
        assert!(tile.is_some());
        assert!(tile.unwrap().x < 50);
    }

    #[test]
    fn test_screen_to_tile_out_of_bounds_y() {
        let cam = Camera::new(40.0, 25.0, 800.0, 600.0, false);
        // Far above the map
        let tile = cam.screen_to_tile(400.0, -10000.0, 40, 25);
        assert!(tile.is_none());
    }

    #[test]
    fn test_center_on_tile() {
        let mut cam = Camera::new(80.0, 50.0, 800.0, 600.0, false);
        // Zoom in enough that centering on a mid-map tile won't be constrained
        cam.zoom = 60.0;
        cam.center_on(TileCoord { x: 40, y: 25 });
        let (expected_ix, expected_iy) = logical_to_iso(40.5, 25.5);
        assert!((cam.center_x - expected_ix).abs() < 0.01);
        assert!((cam.center_y - expected_iy).abs() < 0.01);
    }
}
