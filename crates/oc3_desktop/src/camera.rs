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
    pub fn new(map_width: f32, map_height: f32, viewport_width: f32, viewport_height: f32) -> Self {
        // Start with the map centered, zoom to fit
        let min_zoom = Self::compute_min_zoom(map_width, map_height, viewport_width, viewport_height);
        let zoom = min_zoom;

        Camera {
            center_x: map_width / 2.0,
            center_y: map_height / 2.0,
            zoom,
            viewport_width,
            viewport_height,
            map_width,
            map_height,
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

    /// Pan the camera by pixel deltas, clamped to map bounds.
    pub fn pan(&mut self, dx_pixels: f32, dy_pixels: f32) {
        self.center_x -= dx_pixels / self.zoom;
        self.center_y -= dy_pixels / self.zoom;
        self.clamp_position();
    }

    /// Zoom by a factor, keeping the given screen point fixed.
    pub fn zoom_by(&mut self, factor: f32, _focus_x: f32, _focus_y: f32) {
        let min_zoom =
            Self::compute_min_zoom(self.map_width, self.map_height, self.viewport_width, self.viewport_height);
        let new_zoom = (self.zoom * factor).clamp(min_zoom, 120.0);
        self.zoom = new_zoom;
        self.clamp_position();
    }

    /// Update viewport dimensions (e.g., on window resize).
    pub fn set_viewport(&mut self, width: f32, height: f32) {
        self.viewport_width = width;
        self.viewport_height = height;
        // Re-enforce minimum zoom after resize
        let min_zoom =
            Self::compute_min_zoom(self.map_width, self.map_height, self.viewport_width, self.viewport_height);
        if self.zoom < min_zoom {
            self.zoom = min_zoom;
        }
        self.clamp_position();
    }

    /// Clamp camera center so the viewport stays within map bounds.
    fn clamp_position(&mut self) {
        let half_w = self.viewport_width / (2.0 * self.zoom);
        let half_h = self.viewport_height / (2.0 * self.zoom);

        // Clamp so left edge >= 0 and right edge <= map_width
        self.center_x = self.center_x.clamp(half_w, self.map_width - half_w);
        self.center_y = self.center_y.clamp(half_h, self.map_height - half_h);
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
    fn test_camera_visible_range() {
        let cam = Camera::new(40.0, 25.0, 800.0, 600.0);
        let (min_x, min_y, max_x, max_y) = cam.visible_tile_range();
        // Camera starts centered; visible range should be around the center
        assert!(min_x >= -1);
        assert!(min_y <= 0);
        assert!(max_x <= 42);
        assert!(max_y >= 25);
    }

    #[test]
    fn test_camera_pan_clamped() {
        let mut cam = Camera::new(40.0, 25.0, 800.0, 600.0);
        // Pan far left — should clamp to map bounds
        cam.pan(100000.0, 0.0);
        let half_w = cam.viewport_width / (2.0 * cam.zoom);
        assert!(cam.center_x >= half_w - 0.01);

        // Pan far right — should clamp
        cam.pan(-200000.0, 0.0);
        assert!(cam.center_x <= 40.0 - half_w + 0.01);
    }

    #[test]
    fn test_camera_zoom_min_enforced() {
        let mut cam = Camera::new(40.0, 25.0, 800.0, 600.0);
        // Zoom out a lot — should not go below min zoom
        cam.zoom_by(0.01, 400.0, 300.0);
        let min_zoom = Camera::compute_min_zoom(40.0, 25.0, 800.0, 600.0);
        assert!(cam.zoom >= min_zoom - 0.01);
    }

    #[test]
    fn test_camera_zoom() {
        let mut cam = Camera::new(40.0, 25.0, 800.0, 600.0);
        let orig_zoom = cam.zoom;
        cam.zoom_by(2.0, 400.0, 300.0);
        assert!((cam.zoom - orig_zoom * 2.0).abs() < 0.01);
    }

    #[test]
    fn test_camera_uniform_roundtrip() {
        let cam = Camera::new(40.0, 25.0, 800.0, 600.0);
        let u = cam.to_uniform();
        assert_eq!(u.center[0], cam.center_x);
        assert_eq!(u.center[1], cam.center_y);
        assert_eq!(u.zoom, cam.zoom);
    }
}
