use std::collections::HashMap;

use oc3_core::id::UnitId;
use oc3_core::types::TileCoord;

/// Default move duration when no RUN timing data is available.
const DEFAULT_MOVE_DURATION: f32 = 0.3;

/// Visual position for a unit (may differ from logical position during animation).
#[derive(Debug, Clone, Copy)]
pub struct VisualPos {
    pub x: f32,
    pub y: f32,
}

/// A pending unit movement animation.
#[derive(Debug)]
struct MoveAnim {
    from: VisualPos,
    to: VisualPos,
    elapsed: f32,
    duration: f32,
}

/// A combat flash animation on a tile.
#[derive(Debug)]
struct CombatFlash {
    pub tile: TileCoord,
    pub elapsed: f32,
    pub duration: f32,
}

/// Manages all visual animations.
pub struct AnimationState {
    move_anims: HashMap<UnitId, MoveAnim>,
    combat_flashes: Vec<CombatFlash>,
    /// Accumulated real time (seconds) used as a global animation clock.
    anim_time: f32,
    /// Per-unit-type RUN cycle durations (unit_type_name → seconds).
    run_durations: HashMap<String, f32>,
}

impl AnimationState {
    pub fn new() -> Self {
        AnimationState {
            move_anims: HashMap::new(),
            combat_flashes: Vec::new(),
            anim_time: 0.0,
            run_durations: HashMap::new(),
        }
    }

    /// Set per-unit-type RUN cycle durations (from INI [Timing] data).
    pub fn set_run_durations(&mut self, durations: HashMap<String, f32>) {
        self.run_durations = durations;
    }

    /// Start a movement animation for a unit.
    /// Duration is looked up from run_durations for the unit type, falling back to default.
    pub fn start_move(
        &mut self,
        unit_id: UnitId,
        from: TileCoord,
        to: TileCoord,
        unit_type: &str,
    ) {
        let duration = self
            .run_durations
            .get(unit_type)
            .copied()
            .unwrap_or(DEFAULT_MOVE_DURATION);
        self.move_anims.insert(
            unit_id,
            MoveAnim {
                from: VisualPos {
                    x: from.x as f32,
                    y: from.y as f32,
                },
                to: VisualPos {
                    x: to.x as f32,
                    y: to.y as f32,
                },
                elapsed: 0.0,
                duration,
            },
        );
    }

    /// Start a combat flash on a tile.
    pub fn start_combat_flash(&mut self, tile: TileCoord) {
        self.combat_flashes.push(CombatFlash {
            tile,
            elapsed: 0.0,
            duration: 0.3,
        });
    }

    /// Advance all animations by dt seconds. Returns true if any animation is active.
    pub fn update(&mut self, dt: f32) -> bool {
        let mut any_active = false;

        // Advance the global animation clock
        self.anim_time += dt;

        // Update move animations
        self.move_anims.retain(|_, anim| {
            anim.elapsed += dt;
            if anim.elapsed < anim.duration {
                any_active = true;
                true
            } else {
                false
            }
        });

        // Update combat flashes
        self.combat_flashes.retain(|flash| {
            if flash.elapsed < flash.duration {
                any_active = true;
                true
            } else {
                false
            }
        });
        for flash in &mut self.combat_flashes {
            flash.elapsed += dt;
        }

        any_active
    }

    /// Returns the current idle animation frame for a unit, desynchronized per unit.
    /// `frames_per_dir` is the total frame count for this unit type's animation.
    pub fn idle_frame(&self, unit_id: UnitId, frames_per_dir: u32) -> u32 {
        if frames_per_dir <= 1 {
            return 0;
        }
        // ~150ms per frame (~6.67 fps) for a relaxed idle animation
        const FRAME_DURATION: f32 = 0.15;
        let global_frame = (self.anim_time / FRAME_DURATION) as u32;
        // Offset by unit index + generation to desynchronize different units
        let offset = unit_id.index.wrapping_mul(7).wrapping_add(unit_id.generation);
        (global_frame.wrapping_add(offset)) % frames_per_dir
    }

    /// Returns the LERP progress (0.0 to 1.0) for a moving unit, or None if not moving.
    pub fn move_progress(&self, unit_id: UnitId) -> Option<f32> {
        self.move_anims
            .get(&unit_id)
            .map(|anim| (anim.elapsed / anim.duration).min(1.0))
    }

    /// Returns the run animation frame synced to movement progress, or None if not moving.
    pub fn run_frame(&self, unit_id: UnitId, frames_per_dir: u32) -> Option<u32> {
        if frames_per_dir <= 1 {
            return self.move_progress(unit_id).map(|_| 0);
        }
        self.move_progress(unit_id).map(|progress| {
            let frame = (progress * frames_per_dir as f32) as u32;
            frame.min(frames_per_dir - 1)
        })
    }

    /// Returns true if a unit is currently in a move animation.
    pub fn is_moving(&self, unit_id: UnitId) -> bool {
        self.move_anims.contains_key(&unit_id)
    }

    /// Get the visual position for a unit (animated or logical).
    pub fn visual_position(&self, unit_id: UnitId, logical: TileCoord) -> VisualPos {
        if let Some(anim) = self.move_anims.get(&unit_id) {
            let t = (anim.elapsed / anim.duration).min(1.0);
            // Smooth step
            let t = t * t * (3.0 - 2.0 * t);
            VisualPos {
                x: anim.from.x + (anim.to.x - anim.from.x) * t,
                y: anim.from.y + (anim.to.y - anim.from.y) * t,
            }
        } else {
            VisualPos {
                x: logical.x as f32,
                y: logical.y as f32,
            }
        }
    }

    /// Get combat flash tiles with their intensity (0-1).
    pub fn combat_flash_tiles(&self) -> Vec<(TileCoord, f32)> {
        self.combat_flashes
            .iter()
            .map(|flash| {
                let intensity = 1.0 - (flash.elapsed / flash.duration).min(1.0);
                (flash.tile, intensity)
            })
            .collect()
    }
}
