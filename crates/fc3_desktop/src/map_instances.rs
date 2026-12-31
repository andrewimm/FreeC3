//! GPU instances for what is drawn on the map: tiles, units, cities and paths.

use std::collections::HashMap;

use fc3_core::id::UnitId;
use fc3_core::protocol::{PlayerView, TileSnapshot};
use fc3_core::tile::Visibility;
use fc3_core::types::{PlayerId, TileCoord};

use crate::animation::AnimationState;
use crate::borders::{border_edges, build_border_instances, owners};
use crate::colors::{
    improvement_tint, ownership_tint, player_color, road_tint, terrain_color, vegetation_tint,
};
use crate::features::build_feature_instances;
use crate::instances::{
    CityInstance, JunctionInstance, PathLineInstance, SpriteInstance, TileInstance, UnitInstance,
};
use crate::junctions::{build_junction_instances, known_tiles, MapShape};
use crate::renderer::UnitDrawBatch;
use crate::{terrain_atlas, unit_atlas};

/// Highlights tinting flat-colored tiles.
#[derive(Default, PartialEq)]
pub struct TileOverlays {
    /// Combat flashes with their intensity (0-1).
    pub flash_tiles: Vec<(TileCoord, f32)>,
    pub hovered_tile: Option<TileCoord>,
    pub selected_tile: Option<TileCoord>,
    /// Pulsing alpha for selection highlight (0.0 to 1.0 sine wave).
    pub selection_pulse: f32,
}

/// The map surface as GPU instances, before wrapping: one list per render pass.
pub struct MapInstances {
    pub junctions: Vec<JunctionInstance>,
    pub features: Vec<SpriteInstance>,
    pub tiles: Vec<TileInstance>,
    pub borders: Vec<SpriteInstance>,
}

pub fn build_map_instances(
    view: &PlayerView,
    overlays: Option<&TileOverlays>,
    terrain_atlas: &terrain_atlas::TerrainAtlas,
) -> MapInstances {
    // Without terrain sheets there are no sprites: tiles are flat-colored diamonds
    // and fog is a plain per-tile dim.
    let textured = terrain_atlas.has_terrain();

    let shape = MapShape::of(view);
    let known = known_tiles(view);

    let (junctions, features) = if textured {
        (
            build_junction_instances(shape, &known, terrain_atlas),
            build_feature_instances(view, shape, &known, terrain_atlas),
        )
    } else {
        (Vec::new(), Vec::new())
    };

    // Borders are dashed sprites when the art is there, and otherwise solid lines
    // drawn with the tiles
    let borders = if textured && terrain_atlas.has_borders() {
        Some(build_border_instances(view, shape, &known, terrain_atlas))
    } else {
        None
    };
    let owners = owners(view);

    let mut instances = Vec::with_capacity(view.visible_tiles.len() + view.fringe_tiles.len());

    for tile in &view.visible_tiles {
        let mut color = terrain_color(tile.terrain);
        color = vegetation_tint(color, tile.vegetation);

        if tile.road_level > 0 {
            color = road_tint(color);
        }

        if let Some(imp) = tile.improvement {
            color = improvement_tint(color, imp);
        }

        if let Some(owner) = tile.owner {
            color = ownership_tint(color, owner);
        }

        if let Some(overlays) = overlays {
            color = overlay_tint(color, tile, overlays);
        }

        if !textured && tile.visibility == Visibility::Revealed {
            for c in &mut color {
                *c *= 0.6;
            }
        }

        let border_mask = match (tile.owner, &borders) {
            (Some(owner), None) => {
                solid_border_mask(border_edges(shape, &owners, tile.coord, owner))
            }
            _ => 0,
        };
        let border_color = tile.owner.map(player_color).unwrap_or([0.0; 3]);

        instances.push(TileInstance {
            position: [tile.coord.x as f32, tile.coord.y as f32],
            color,
            border_color,
            border_mask: border_mask as f32,
            base_alpha: if textured { 0.0 } else { 1.0 },
        });
    }

    // Fringe tiles: undiscovered neighbors of discovered tiles. The fog fades to
    // black toward their centers, so their grid lines show through only faintly.
    if textured {
        for fringe in &view.fringe_tiles {
            instances.push(TileInstance {
                position: [fringe.coord.x as f32, fringe.coord.y as f32],
                color: [0.0; 3],
                border_color: [0.0; 3],
                border_mask: 0.0,
                base_alpha: 0.0,
            });
        }
    }

    MapInstances {
        junctions,
        features,
        tiles: instances,
        borders: borders.unwrap_or_default(),
    }
}

fn overlay_tint(mut color: [f32; 3], tile: &TileSnapshot, overlays: &TileOverlays) -> [f32; 3] {
    for (flash_tile, intensity) in &overlays.flash_tiles {
        if tile.coord == *flash_tile {
            let flash_color = [1.0, 0.3, 0.2];
            for i in 0..3 {
                color[i] = color[i] * (1.0 - intensity) + flash_color[i] * intensity;
            }
        }
    }

    // Hover highlight: brighten the tile slightly
    if overlays.hovered_tile == Some(tile.coord) && tile.visibility != Visibility::Unseen {
        for c in &mut color {
            *c = (*c + 0.15).min(1.0);
        }
    }

    // Selection highlight: pulsing yellow-white tint
    if overlays.selected_tile == Some(tile.coord) && tile.visibility != Visibility::Unseen {
        let pulse = overlays.selection_pulse;
        let sel_color = [1.0, 0.95, 0.4];
        for i in 0..3 {
            color[i] = color[i] * (1.0 - pulse * 0.4) + sel_color[i] * pulse * 0.4;
        }
    }

    color
}

pub fn build_unit_instances(
    view: &PlayerView,
    animations: &AnimationState,
    atlas: &unit_atlas::UnitAtlasSet,
    selected_unit: Option<UnitId>,
    tile_stack_index: &HashMap<TileCoord, usize>,
    viewing_player: PlayerId,
    wrap_offsets: &[f32],
) -> (Vec<UnitInstance>, Vec<UnitDrawBatch>) {
    // Group units by tile position
    let mut units_by_tile: HashMap<TileCoord, Vec<usize>> = HashMap::new();
    for (i, unit) in view.known_units.iter().enumerate() {
        units_by_tile.entry(unit.position).or_default().push(i);
    }

    // For each tile, pick one unit to display
    let mut chosen_units: Vec<(usize, usize)> = Vec::new(); // (unit_index, stack_count)
    for (tile, indices) in &units_by_tile {
        let stack_count = indices.len().min(5);

        // If the selected unit is on this tile, always show it
        if let Some(sel_id) = selected_unit {
            if let Some(&idx) = indices.iter().find(|&&i| view.known_units[i].id == sel_id) {
                chosen_units.push((idx, stack_count));
                continue;
            }
        }

        // Check tile_stack_index for cycling (only for friendly units)
        if let Some(&cycle_idx) = tile_stack_index.get(tile) {
            let friendly: Vec<usize> = indices
                .iter()
                .copied()
                .filter(|&i| view.known_units[i].owner == viewing_player)
                .collect();
            if !friendly.is_empty() {
                chosen_units.push((friendly[cycle_idx % friendly.len()], stack_count));
                continue;
            }
        }

        // Default: show the first unit
        chosen_units.push((indices[0], stack_count));
    }

    // Group units by (type_name, anim_name), preserving order within each group
    let mut groups: Vec<((&str, &str), Vec<UnitInstance>)> = Vec::new();

    for &(unit_idx, stack_count) in &chosen_units {
        let unit = &view.known_units[unit_idx];
        let visual_pos = animations.visual_position(unit.id, unit.position);
        let color = player_color(unit.owner);
        let shape = if unit.category == "civilian" {
            1.0
        } else {
            0.0
        };
        let hp_frac = if unit.max_hp > 0 {
            unit.hp as f32 / unit.max_hp as f32
        } else {
            1.0
        };

        // Choose animation priority: RUN > named transition > looping action > FORTIFY idle > DEFAULT
        let is_moving = animations.is_moving(unit.id);
        let named = animations.named_anim_info(unit.id);
        let has_fortify_anim = atlas.has_anim(&unit.unit_type_name, "FORTIFY");
        let action_anim = unit
            .current_action_animation
            .as_deref()
            .filter(|a| atlas.has_anim(&unit.unit_type_name, a));
        let anim_name = if is_moving && atlas.has_anim(&unit.unit_type_name, "RUN") {
            "RUN"
        } else if let Some((name, _)) = named {
            if atlas.has_anim(&unit.unit_type_name, name) {
                name
            } else {
                "DEFAULT"
            }
        } else if let Some(a) = action_anim {
            a
        } else if unit.fortified && has_fortify_anim {
            "FORTIFY"
        } else {
            "DEFAULT"
        };

        let frame = if is_moving {
            // Sync frame to movement progress
            animations
                .run_frame(
                    unit.id,
                    atlas.frames_per_dir(&unit.unit_type_name, anim_name),
                )
                .unwrap_or(0)
        } else if let Some((_, progress)) = named {
            // Sync frame to named animation progress (play once through)
            let frames = atlas.frames_per_dir(&unit.unit_type_name, anim_name);
            if frames <= 1 {
                0
            } else {
                let f = (progress * frames as f32) as u32;
                f.min(frames - 1)
            }
        } else if action_anim.is_some() {
            // Loop action animation using idle clock
            animations.idle_frame(
                unit.id,
                atlas.frames_per_dir(&unit.unit_type_name, anim_name),
            )
        } else if unit.fortified && has_fortify_anim {
            // Show last frame of FORTIFY as static pose
            let frames = atlas.frames_per_dir(&unit.unit_type_name, "FORTIFY");
            frames.saturating_sub(1)
        } else {
            // Idle animation from global clock
            animations.idle_frame(
                unit.id,
                atlas.frames_per_dir(&unit.unit_type_name, "DEFAULT"),
            )
        };
        let direction = animations
            .direction_override(unit.id)
            .unwrap_or(unit.direction);
        let sprite = atlas.sprite_info(
            &unit.unit_type_name,
            anim_name,
            direction.flic_index(),
            frame,
        );

        let instance = UnitInstance {
            position: [visual_pos.x, visual_pos.y],
            color,
            shape,
            hp_frac,
            stack_count: stack_count as f32,
            offset: [0.0, 0.0],
            atlas_rect: sprite.atlas_rect,
            sprite_size: sprite.sprite_size,
        };

        let batch_key = (unit.unit_type_name.as_str(), anim_name);
        match groups.iter_mut().find(|(key, _)| *key == batch_key) {
            Some((_, instances)) => instances.push(instance),
            None => groups.push((batch_key, vec![instance])),
        }
    }

    // Flatten groups into a contiguous instance array with batch descriptors, with
    // every unit duplicated at each wrap offset
    let mut all_instances = Vec::with_capacity(chosen_units.len() * wrap_offsets.len());
    let mut batches = Vec::with_capacity(groups.len());

    for ((unit_type, anim_name), instances) in groups {
        let start = all_instances.len() as u32;
        for offset in wrap_offsets {
            for inst in &instances {
                let mut copy = *inst;
                copy.position[0] += offset;
                all_instances.push(copy);
            }
        }
        batches.push(UnitDrawBatch {
            unit_type: unit_type.to_string(),
            anim_name: anim_name.to_string(),
            start,
            count: all_instances.len() as u32 - start,
        });
    }

    (all_instances, batches)
}

pub fn build_city_instances(view: &PlayerView, city_sprite_rect: [f32; 4]) -> Vec<CityInstance> {
    view.own_cities
        .iter()
        .chain(view.known_cities.iter())
        .map(|city| CityInstance {
            position: [city.position.x as f32, city.position.y as f32],
            color: player_color(city.owner),
            population: city.population as f32,
            atlas_rect: city_sprite_rect,
        })
        .collect()
}

/// Border edges ([NW, NE, SW, SE]) as the bitmask tile.wgsl draws solid borders
/// from: NE = 1, SE = 2, SW = 4, NW = 8.
fn solid_border_mask(edges: [bool; 4]) -> u32 {
    let [nw, ne, sw, se] = edges;
    (ne as u32) | (se as u32) << 1 | (sw as u32) << 2 | (nw as u32) << 3
}

/// Duplicate tile instances at each wrap offset for seamless x-axis wrapping.
pub fn apply_wrap_tile(instances: &[TileInstance], offsets: &[f32]) -> Vec<TileInstance> {
    let mut out = Vec::with_capacity(instances.len() * offsets.len());
    for offset in offsets {
        for inst in instances {
            let mut copy = *inst;
            copy.position[0] += offset;
            out.push(copy);
        }
    }
    out
}

/// Duplicate path line instances at each wrap offset.
pub fn apply_wrap_path_line(
    instances: &[PathLineInstance],
    offsets: &[f32],
) -> Vec<PathLineInstance> {
    let mut out = Vec::with_capacity(instances.len() * offsets.len());
    for offset in offsets {
        for inst in instances {
            let mut copy = *inst;
            copy.start_pos[0] += offset;
            copy.end_pos[0] += offset;
            out.push(copy);
        }
    }
    out
}

/// Duplicate city instances at each wrap offset.
pub fn apply_wrap_city(instances: &[CityInstance], offsets: &[f32]) -> Vec<CityInstance> {
    let mut out = Vec::with_capacity(instances.len() * offsets.len());
    for offset in offsets {
        for inst in instances {
            let mut copy = *inst;
            copy.position[0] += offset;
            out.push(copy);
        }
    }
    out
}
