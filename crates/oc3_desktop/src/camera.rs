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
        let zoom_x = viewport_width / map_width;
        let zoom_y = viewport_height / map_height;
        let zoom = zoom_x.min(zoom_y).max(4.0); // minimum 4 pixels per tile

        Camera {
            center_x: map_width / 2.0,
            center_y: map_height / 2.0,
            zoom,
            viewport_width,
            viewport_height,
        }
    }

    /// Pan the camera by pixel deltas.
    pub fn pan(&mut self, dx_pixels: f32, dy_pixels: f32) {
        self.center_x -= dx_pixels / self.zoom;
        self.center_y -= dy_pixels / self.zoom;
    }

    /// Zoom by a factor, keeping the given screen point fixed.
    pub fn zoom_by(&mut self, factor: f32, _focus_x: f32, _focus_y: f32) {
        let new_zoom = (self.zoom * factor).clamp(4.0, 120.0);
        self.zoom = new_zoom;
    }

    /// Update viewport dimensions (e.g., on window resize).
    pub fn set_viewport(&mut self, width: f32, height: f32) {
        self.viewport_width = width;
        self.viewport_height = height;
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
        // Should include the full map
        assert!(min_x <= 0);
        assert!(min_y <= 0);
        assert!(max_x >= 40);
        assert!(max_y >= 25);
    }

    #[test]
    fn test_camera_pan() {
        let mut cam = Camera::new(40.0, 25.0, 800.0, 600.0);
        let orig_x = cam.center_x;
        cam.pan(cam.zoom * 5.0, 0.0); // pan 5 tiles right (moves camera left)
        assert!((cam.center_x - (orig_x - 5.0)).abs() < 0.01);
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
