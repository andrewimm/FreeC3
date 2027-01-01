//! GPU instances for what is drawn on the map: tiles, units, cities and paths.

use std::collections::HashMap;

use fc3_core::id::UnitId;
use fc3_core::protocol::PlayerView;
use fc3_core::tile::Visibility;
use fc3_core::types::{PlayerId, TileCoord};

use crate::animation::AnimationState;
use crate::borders::{border_edges, build_border_instances, owners};
use crate::colors::{
    improvement_tint, ownership_tint, player_color, road_tint, terrain_color, vegetation_tint, Srgb,
};
use crate::features::{build_feature_instances, screen_row};
use crate::health_bar::UnitCondition;
use crate::instances::{
    CityInstance, JunctionInstance, PathLineInstance, SpriteInstance, TileInstance, UnitInstance,
};
use crate::junctions::{build_junction_instances, junctions, known_tiles, MapShape};
use crate::renderer::UnitDrawBatch;
use crate::{terrain_atlas, unit_atlas};

/// Highlights tinting tiles of the map.
pub struct TileOverlays {
    /// Combat flashes with their intensity (0-1).
    pub flash_tiles: Vec<(TileCoord, f32)>,
    pub hovered_tile: Option<TileCoord>,
    pub selected_tile: Option<TileCoord>,
    /// Pulsing alpha for selection highlight (0.0 to 1.0 sine wave).
    pub selection_pulse: f32,
}

const HOVER_ALPHA: f32 = 0.15;

/// The map surface as GPU instances, before wrapping: one list per render pass.
pub struct MapInstances {
    pub junctions: Vec<JunctionInstance>,
    pub features: Vec<SpriteInstance>,
    pub tiles: Vec<TileInstance>,
    pub borders: Vec<SpriteInstance>,
}

pub fn build_map_instances(
    view: &PlayerView,
    terrain_atlas: &terrain_atlas::TerrainAtlas,
) -> MapInstances {
    // Without terrain sheets there are no sprites: tiles are flat-colored diamonds
    // and fog is a plain per-tile dim.
    let textured = terrain_atlas.has_terrain();

    let shape = MapShape::of(view);
    let known = known_tiles(view);

    let (junctions, features) = if textured {
        let junctions = junctions(shape, &known);
        (
            build_junction_instances(&junctions, terrain_atlas),
            build_feature_instances(view, shape, &known, &junctions, terrain_atlas),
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
    // Rivers are sprites of the terrain layer when the art is there, and otherwise
    // lines drawn with the tiles
    let river_lines = !(textured && terrain_atlas.has_rivers());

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

        if !textured && tile.visibility == Visibility::Revealed {
            color = color.darken(0.6);
        }

        let border_mask = match (tile.owner, &borders) {
            (Some(owner), None) => {
                solid_border_mask(border_edges(shape, &owners, tile.coord, owner))
            }
            _ => 0,
        };
        let river_mask = if river_lines {
            river_line_mask(tile.river_edges)
        } else {
            0
        };
        let border_color = tile
            .owner
            .map_or([0.0; 3], |owner| player_color(owner).to_linear());

        instances.push(TileInstance {
            position: [tile.coord.x as f32, tile.coord.y as f32],
            color: color.to_linear(),
            border_color,
            border_mask: (border_mask | river_mask) as f32,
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

/// Build translucent diamonds over the highlighted tiles, in drawing order. They tint
/// whatever the tile is drawn with: terrain art or a flat color.
pub fn build_highlight_instances(view: &PlayerView, overlays: &TileOverlays) -> Vec<TileInstance> {
    let flashes = overlays
        .flash_tiles
        .iter()
        .map(|&(tile, intensity)| (tile, Srgb([1.0, 0.3, 0.2]), intensity));
    let hover = overlays
        .hovered_tile
        .map(|tile| (tile, Srgb::WHITE, HOVER_ALPHA));
    // Pulsing yellow-white tint
    let selection = overlays
        .selected_tile
        .map(|tile| (tile, Srgb([1.0, 0.95, 0.4]), overlays.selection_pulse * 0.4));

    // Tiles the player knows nothing about stay black
    let is_known = |coord: TileCoord| {
        view.visible_tiles
            .iter()
            .any(|t| t.coord == coord && t.visibility != Visibility::Unseen)
    };
    flashes
        .chain(hover)
        .chain(selection)
        .filter(|&(tile, _, _)| is_known(tile))
        .map(|(tile, color, alpha)| TileInstance {
            position: [tile.x as f32, tile.y as f32],
            color: color.to_linear(),
            border_color: [0.0; 3],
            border_mask: 0.0,
            base_alpha: alpha,
        })
        .collect()
}

pub fn build_unit_instances(
    view: &PlayerView,
    animations: &AnimationState,
    atlas: &unit_atlas::UnitAtlasSet,
    selected_unit: Option<UnitId>,
    tile_stack_index: &HashMap<TileCoord, usize>,
    viewing_player: PlayerId,
    wrap_offsets: &[f32],
) -> UnitDrawing {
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

    // The map above has no order of its own: go by unit id, which decides between units at
    // the same place on screen
    chosen_units.sort_by_key(|&(i, _)| {
        let id = view.known_units[i].id;
        (id.index, id.generation)
    });

    let mut sprites: Vec<UnitSprite> = Vec::with_capacity(chosen_units.len());
    let mut bars: Vec<SpriteInstance> = Vec::new();

    for &(unit_idx, stack_count) in &chosen_units {
        let unit = &view.known_units[unit_idx];
        let visual_pos = animations.visual_position(unit.id, unit.position);
        let color = player_color(unit.owner).to_linear();
        // Units that cannot fight are drawn as diamonds
        let shape = if unit.unit_type.attack == 0 && unit.unit_type.defense == 0 {
            1.0
        } else {
            0.0
        };
        // The bar that tells how it is goes where the unit is drawn
        if let Some(condition) = UnitCondition::of(unit, stack_count, viewing_player) {
            condition.instances([visual_pos.x, visual_pos.y], &mut bars);
        }

        // Choose animation priority: RUN > named transition > looping action > FORTIFY idle > DEFAULT
        let is_moving = animations.is_moving(unit.id);
        let named = animations.named_anim_info(unit.id);
        let has_fortify_anim = atlas.has_anim(&unit.unit_type.name, "FORTIFY");
        let action_anim = unit
            .current_action_animation
            .as_deref()
            .filter(|a| atlas.has_anim(&unit.unit_type.name, a));
        let anim_name = if is_moving && atlas.has_anim(&unit.unit_type.name, "RUN") {
            "RUN"
        } else if let Some((name, _)) = named {
            if atlas.has_anim(&unit.unit_type.name, name) {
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
                    atlas.frames_per_dir(&unit.unit_type.name, anim_name),
                )
                .unwrap_or(0)
        } else if let Some((_, progress)) = named {
            // Sync frame to named animation progress (play once through)
            let frames = atlas.frames_per_dir(&unit.unit_type.name, anim_name);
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
                atlas.frames_per_dir(&unit.unit_type.name, anim_name),
            )
        } else if unit.fortified && has_fortify_anim {
            // Show last frame of FORTIFY as static pose
            let frames = atlas.frames_per_dir(&unit.unit_type.name, "FORTIFY");
            frames.saturating_sub(1)
        } else {
            // Idle animation from global clock
            animations.idle_frame(
                unit.id,
                atlas.frames_per_dir(&unit.unit_type.name, "DEFAULT"),
            )
        };
        let direction = animations
            .direction_override(unit.id)
            .unwrap_or(unit.direction);
        let sprite = atlas.sprite_info(
            &unit.unit_type.name,
            anim_name,
            direction.flic_index(),
            frame,
        );

        let instance = UnitInstance {
            position: [visual_pos.x, visual_pos.y],
            color,
            shape,
            offset: [0.0, 0.0],
            atlas_rect: sprite.atlas_rect,
            sprite_size: sprite.sprite_size,
            palette: atlas.palette_row(unit.owner),
        };

        sprites.push(UnitSprite {
            unit_type: &unit.unit_type.name,
            anim_name,
            instance,
        });
    }

    let (instances, batches) =
        batch_back_to_front(&sprites, wrap_offsets, view.map_height, view.wrap_y);
    let mut wrapped = Vec::with_capacity(bars.len() * wrap_offsets.len());
    for offset in wrap_offsets {
        wrapped.extend(bars.iter().map(|bar| SpriteInstance {
            position: [bar.position[0] + offset, bar.position[1]],
            ..*bar
        }));
    }
    UnitDrawing {
        instances,
        batches,
        bars: wrapped,
    }
}

/// The units of a view as they are drawn: their sprites back to front, in batches by
/// sprite sheet, and over all of them the bars that tell how each unit is.
pub struct UnitDrawing {
    pub instances: Vec<UnitInstance>,
    pub batches: Vec<UnitDrawBatch>,
    pub bars: Vec<SpriteInstance>,
}

/// A unit to draw, with the names of the sprite sheet it is on.
#[derive(Clone, Copy)]
struct UnitSprite<'a> {
    unit_type: &'a str,
    anim_name: &'a str,
    instance: UnitInstance,
}

/// Copy units to each x-wrap offset and order them back to front, like the terrain
/// features; those in one row go from left to right. Neighbors in that order that are on
/// the same sprite sheet share a batch.
fn batch_back_to_front(
    sprites: &[UnitSprite],
    wrap_offsets: &[f32],
    map_height: u32,
    wrap_y: bool,
) -> (Vec<UnitInstance>, Vec<UnitDrawBatch>) {
    let mut copies = Vec::with_capacity(sprites.len() * wrap_offsets.len());
    for offset in wrap_offsets {
        for sprite in sprites {
            let mut copy = *sprite;
            copy.instance.position[0] += offset;
            copies.push(copy);
        }
    }
    let row = |sprite: &UnitSprite| screen_row(sprite.instance.position, map_height, wrap_y);
    copies.sort_by(|a, b| {
        let [ax, bx] = [a, b].map(|sprite| sprite.instance.position[0]);
        row(a).total_cmp(&row(b)).then(ax.total_cmp(&bx))
    });

    let mut batches: Vec<UnitDrawBatch> = Vec::new();
    for (i, sprite) in copies.iter().enumerate() {
        match batches.last_mut() {
            Some(batch)
                if batch.unit_type == sprite.unit_type && batch.anim_name == sprite.anim_name =>
            {
                batch.count += 1;
            }
            _ => batches.push(UnitDrawBatch {
                unit_type: sprite.unit_type.to_string(),
                anim_name: sprite.anim_name.to_string(),
                start: i as u32,
                count: 1,
            }),
        }
    }
    let instances = copies.into_iter().map(|sprite| sprite.instance).collect();
    (instances, batches)
}

pub fn build_city_instances(view: &PlayerView, city_sprite_rect: [f32; 4]) -> Vec<CityInstance> {
    view.own_cities
        .iter()
        .chain(view.known_cities.iter())
        .map(|city| CityInstance {
            position: [city.position.x as f32, city.position.y as f32],
            color: player_color(city.owner).to_linear(),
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

/// A tile's river edges as the bits tile.wgsl draws river lines from: the bits of its
/// border mask, sixteen times over. `Edge` counts its bits in the same order.
fn river_line_mask(river_edges: u8) -> u32 {
    (river_edges as u32 & 0xF) << 4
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::GameState;

    fn sprite(unit_type: &str, x: f32, y: f32) -> UnitSprite<'_> {
        UnitSprite {
            unit_type,
            anim_name: "DEFAULT",
            instance: UnitInstance {
                position: [x, y],
                color: [0.0; 3],
                shape: 0.0,
                offset: [0.0; 2],
                atlas_rect: [0.0; 4],
                sprite_size: [0.0; 2],
                palette: 0.0,
            },
        }
    }

    fn positions(instances: &[UnitInstance]) -> Vec<[f32; 2]> {
        instances.iter().map(|i| i.position).collect()
    }

    #[test]
    fn test_units_are_drawn_back_to_front_whatever_order_they_come_in() {
        let mut units = [
            sprite("warrior", 5.0, 5.0),
            sprite("settler", 4.0, 5.0),
            sprite("warrior", 5.0, 4.0),
            sprite("warrior", 4.5, 5.0), // walking from one row to the next
        ];
        let expected = [[4.0, 5.0], [5.0, 4.0], [4.5, 5.0], [5.0, 5.0]];
        for _ in 0..units.len() {
            units.rotate_left(1);
            let (instances, batches) = batch_back_to_front(&units, &[0.0], 20, false);
            assert_eq!(positions(&instances), expected);

            let batches: Vec<_> = batches
                .iter()
                .map(|b| (b.unit_type.as_str(), b.start, b.count))
                .collect();
            assert_eq!(batches, [("settler", 0, 1), ("warrior", 1, 3)]);
        }
    }

    #[test]
    fn test_unit_rows_wrap_like_the_map_does() {
        // On a map 20 tiles high the diagonal 20 is the top row again
        let units = [sprite("warrior", 10.0, 9.0), sprite("warrior", 10.0, 10.0)];
        let (wrapped, _) = batch_back_to_front(&units, &[0.0], 20, true);
        assert_eq!(positions(&wrapped), [[10.0, 10.0], [10.0, 9.0]]);
        let (flat, _) = batch_back_to_front(&units, &[0.0], 20, false);
        assert_eq!(positions(&flat), [[10.0, 9.0], [10.0, 10.0]]);
    }

    #[test]
    fn test_wrapped_copies_are_ordered_together() {
        let units = [sprite("warrior", 1.0, 1.0), sprite("settler", 1.0, 2.0)];
        let (instances, _) = batch_back_to_front(&units, &[0.0, 20.0], 20, true);
        assert_eq!(
            positions(&instances),
            [[1.0, 1.0], [21.0, 1.0], [1.0, 2.0], [21.0, 2.0]]
        );
    }

    #[test]
    fn test_highlights_tint_known_tiles_only() {
        let mut game = GameState::new(false);
        let view = game.view();
        let known = view.visible_tiles[0].coord;
        let unknown = (0..view.map_width)
            .map(|x| TileCoord { x, y: known.y })
            .find(|coord| view.visible_tiles.iter().all(|t| t.coord != *coord))
            .expect("most of the map is unknown at the start");

        let overlays = TileOverlays {
            flash_tiles: vec![(known, 0.75), (unknown, 0.75)],
            hovered_tile: Some(unknown),
            selected_tile: Some(known),
            selection_pulse: 0.5,
        };
        let highlights = build_highlight_instances(&view, &overlays);
        let alphas: Vec<f32> = highlights.iter().map(|h| h.base_alpha).collect();
        assert_eq!(alphas, [0.75, 0.2]);
        for highlight in &highlights {
            assert_eq!(highlight.position, [known.x as f32, known.y as f32]);
        }
    }
}
