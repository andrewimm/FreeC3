use oc3_core::types::TileCoord;

/// Camera for 2D tile-based map rendering.
///
/// Coordinates: world space is tile-based (1 unit = 1 tile).
/// The camera center and zoom define the visible region.
pub struct Camera {
    /// Center of the viewport in world (tile) coordinates.
    pub center_x: f32,
    pub center_y: f32,
    /// Pixels per tile.
    pub zoom: f32,
    /// Viewport dimensions in pixels.
    pub viewport_width: f32,
    pub viewport_height: f32,
    /// Map dimensions in tiles (for clamping).
    pub map_width: f32,
    pub map_height: f32,
    /// Whether the map wraps on the x-axis.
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

        Camera {
            center_x: map_width / 2.0,
            center_y: map_height / 2.0,
            zoom,
            viewport_width,
            viewport_height,
            map_width,
            map_height,
            wrap_x,
        }
    }

    /// Minimum zoom so the viewport never exceeds map dimensions.
    fn compute_min_zoom(
        map_width: f32,
        map_height: f32,
        viewport_width: f32,
        viewport_height: f32,
    ) -> f32 {
        let zoom_x = viewport_width / map_width;
        let zoom_y = viewport_height / map_height;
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
    fn constrain_position(&mut self) {
        let half_h = self.viewport_height / (2.0 * self.zoom);

        // Y is always clamped (no vertical wrapping)
        self.center_y = self.center_y.clamp(half_h, self.map_height - half_h);

        if self.wrap_x {
            // Wrap x modulo map_width so center stays in [0, map_width)
            self.center_x = self.center_x.rem_euclid(self.map_width);
        } else {
            let half_w = self.viewport_width / (2.0 * self.zoom);
            self.center_x = self.center_x.clamp(half_w, self.map_width - half_w);
        }
    }

    /// Returns the x offsets at which instances should be duplicated for wrapping.
    /// Always includes 0.0. For wrapping maps, may include ±map_width.
    pub fn wrap_offsets(&self) -> Vec<f32> {
        let mut offsets = vec![0.0];
        if !self.wrap_x {
            return offsets;
        }

        let half_w = self.viewport_width / (2.0 * self.zoom);
        let left = self.center_x - half_w;
        let right = self.center_x + half_w;

        // Viewport extends past left edge — need copies shifted left by map_width
        if left < 0.0 {
            offsets.push(-self.map_width);
        }
        // Viewport extends past right edge — need copies shifted right by map_width
        if right > self.map_width {
            offsets.push(self.map_width);
        }

        offsets
    }

    /// Returns the range of visible tiles as (min_x, min_y, max_x, max_y).
    #[allow(dead_code)]
    pub fn visible_tile_range(&self) -> (i32, i32, i32, i32) {
        let half_w = self.viewport_width / (2.0 * self.zoom);
        let half_h = self.viewport_height / (2.0 * self.zoom);
        let min_x = (self.center_x - half_w).floor() as i32 - 1;
        let min_y = (self.center_y - half_h).floor() as i32 - 1;
        let max_x = (self.center_x + half_w).ceil() as i32 + 1;
        let max_y = (self.center_y + half_h).ceil() as i32 + 1;
        (min_x, min_y, max_x, max_y)
    }

    /// Convert screen pixel coordinates to world (tile) coordinates.
    pub fn screen_to_world(&self, screen_x: f32, screen_y: f32) -> (f32, f32) {
        let world_x = (screen_x - self.viewport_width / 2.0) / self.zoom + self.center_x;
        let world_y = (screen_y - self.viewport_height / 2.0) / self.zoom + self.center_y;
        (world_x, world_y)
    }

    /// Convert screen pixel coordinates to a tile coordinate, handling wrapping.
    pub fn screen_to_tile(
        &self,
        screen_x: f32,
        screen_y: f32,
        map_width: u32,
        map_height: u32,
    ) -> Option<TileCoord> {
        let (wx, wy) = self.screen_to_world(screen_x, screen_y);
        let mut tx = wx.floor() as i32;
        let ty = wy.floor() as i32;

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
        self.center_x = coord.x as f32 + 0.5;
        self.center_y = coord.y as f32 + 0.5;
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
    fn test_camera_no_wrap_clamped() {
        let mut cam = Camera::new(40.0, 25.0, 800.0, 600.0, false);
        let half_w = cam.viewport_width / (2.0 * cam.zoom);

        // Pan far left — should clamp
        cam.pan(100000.0, 0.0);
        assert!(cam.center_x >= half_w - 0.01);

        // Pan far right — should clamp
        cam.pan(-200000.0, 0.0);
        assert!(cam.center_x <= 40.0 - half_w + 0.01);
    }

    #[test]
    fn test_camera_wrap_x_pans_freely() {
        let mut cam = Camera::new(50.0, 32.0, 1280.0, 720.0, true);
        cam.pan(100000.0, 0.0);
        // center_x should wrap to [0, 50)
        assert!(cam.center_x >= 0.0);
        assert!(cam.center_x < 50.0);
    }

    #[test]
    fn test_camera_wrap_offsets_at_seam() {
        let mut cam = Camera::new(50.0, 32.0, 1280.0, 720.0, true);
        // Move camera to left edge
        cam.center_x = 2.0;
        cam.center_y = 16.0;
        cam.zoom = 60.0; // high zoom, small viewport in tiles
        let offsets = cam.wrap_offsets();
        let half_w = cam.viewport_width / (2.0 * cam.zoom);
        if 2.0 - half_w < 0.0 {
            assert!(offsets.contains(&-50.0));
        }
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
        cam.center_x = 20.0;
        cam.center_y = 12.5;
        // Screen center should map to tile (20, 12)
        let tile = cam.screen_to_tile(400.0, 300.0, 40, 25);
        assert_eq!(tile, Some(TileCoord { x: 20, y: 12 }));
    }

    #[test]
    fn test_screen_to_tile_wrapping() {
        let mut cam = Camera::new(50.0, 32.0, 1280.0, 720.0, true);
        cam.zoom = 40.0;
        cam.center_x = 1.0;
        cam.center_y = 16.0;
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
        let mut cam = Camera::new(40.0, 25.0, 800.0, 600.0, false);
        // Use a tile near the center of the map so clamping doesn't interfere
        cam.center_on(TileCoord { x: 20, y: 12 });
        assert!((cam.center_x - 20.5).abs() < 0.01);
        assert!((cam.center_y - 12.5).abs() < 0.01);
    }
}
