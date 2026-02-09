use std::collections::HashMap;

use oc3_core::id::UnitId;
use oc3_core::types::TileCoord;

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
}

impl AnimationState {
    pub fn new() -> Self {
        AnimationState {
            move_anims: HashMap::new(),
            combat_flashes: Vec::new(),
            anim_time: 0.0,
        }
    }

    /// Start a movement animation for a unit.
    pub fn start_move(&mut self, unit_id: UnitId, from: TileCoord, to: TileCoord) {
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
                duration: 0.2,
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
