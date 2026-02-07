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
}

impl AnimationState {
    pub fn new() -> Self {
        AnimationState {
            move_anims: HashMap::new(),
            combat_flashes: Vec::new(),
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
