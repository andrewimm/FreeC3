use mlua::{Lua, Result as LuaResult, Table, Value};

use crate::engine::{terrain_to_str, vegetation_to_str};
use crate::scripting::api_engine::{assign, shared_world};
use crate::tile::{Edge, Terrain, Vegetation};
use crate::types::{ImprovementId, PlayerId, TileCoord};

fn str_to_terrain(s: &str) -> Option<Terrain> {
    match s {
        "grassland" => Some(Terrain::Grassland),
        "plains" => Some(Terrain::Plains),
        "desert" => Some(Terrain::Desert),
        "tundra" => Some(Terrain::Tundra),
        "ocean" => Some(Terrain::Ocean),
        "coast" => Some(Terrain::Coast),
        "sea" => Some(Terrain::Sea),
        "mountain" => Some(Terrain::Mountain),
        "hill" => Some(Terrain::Hill),
        "ice" => Some(Terrain::Ice),
        _ => None,
    }
}

fn str_to_vegetation(s: &str) -> Option<Vegetation> {
    match s {
        "none" => Some(Vegetation::None),
        "forest" => Some(Vegetation::Forest),
        "jungle" => Some(Vegetation::Jungle),
        _ => None,
    }
}

/// The most steps from a tile that `Tile.around` looks: more than any border
/// reaches, and few enough that a mistaken number does not list the whole map.
const MAX_REACH: i32 = 32;

/// A `{x, y}` table, the form in which the API returns tile coordinates.
pub(super) fn coord_table(lua: &Lua, coord: TileCoord) -> LuaResult<Table> {
    let table = lua.create_table_with_capacity(0, 2)?;
    table.set("x", coord.x)?;
    table.set("y", coord.y)?;
    Ok(table)
}

/// Register the `Tile` Lua global table with get/set/neighbors functions.
pub fn register(lua: &Lua) -> LuaResult<()> {
    let tile_table = lua.create_table()?;

    // Tile.get(x, y, attr_name) -> value | nil
    tile_table.set(
        "get",
        lua.create_function(|lua, (x, y, attr): (u32, u32, String)| {
            let world = shared_world(lua)?;
            let world = world.borrow();

            if !world.tiles.in_bounds(x, y) {
                return Ok(Value::Nil);
            }
            let idx = world.tiles.idx(x, y);

            let val: Value = match attr.as_str() {
                "terrain" => {
                    Value::String(lua.create_string(terrain_to_str(world.tiles.terrain[idx]))?)
                }
                "vegetation" => Value::String(
                    lua.create_string(vegetation_to_str(world.tiles.vegetation[idx]))?,
                ),
                "road_level" => Value::Integer(world.tiles.road_level[idx] as i64),
                "river_edges" => Value::Integer(world.tiles.river_edges[idx] as i64),
                "owner" => {
                    world.tiles.owner[idx].map_or(Value::Nil, |id| Value::Integer(id.0.into()))
                }
                "resource" => {
                    world.tiles.resource[idx].map_or(Value::Nil, |id| Value::Integer(id.0.into()))
                }
                "improvement" => world.tiles.improvement[idx]
                    .map_or(Value::Nil, |id| Value::Integer(id.0.into())),
                _ => Value::Nil,
            };
            Ok(val)
        })?,
    )?;

    // Tile.set(x, y, attr_name, value) -> bool
    tile_table.set(
        "set",
        lua.create_function(|lua, (x, y, attr, value): (u32, u32, String, Value)| {
            let world = shared_world(lua)?;
            let mut world = world.borrow_mut();

            if !world.tiles.in_bounds(x, y) {
                return Ok(false);
            }
            let idx = world.tiles.idx(x, y);

            let text = value.as_string().and_then(|s| s.to_str().ok());
            let int = value.as_integer();
            // For the attributes that nil clears
            let int_or_nil = match value {
                Value::Nil => Some(None),
                _ => int.map(Some),
            };

            let tiles = &mut world.tiles;
            let stored = match attr.as_str() {
                "terrain" => assign(
                    &mut tiles.terrain[idx],
                    text.and_then(|s| str_to_terrain(&s)),
                ),
                "vegetation" => assign(
                    &mut tiles.vegetation[idx],
                    text.and_then(|s| str_to_vegetation(&s)),
                ),
                "road_level" => assign(&mut tiles.road_level[idx], int.map(|v| v as u8)),
                "river_edges" => assign(&mut tiles.river_edges[idx], int.map(|v| v as u8)),
                "owner" => assign(
                    &mut tiles.owner[idx],
                    int_or_nil.map(|id| id.map(|v| PlayerId(v as u8))),
                ),
                "improvement" => assign(
                    &mut tiles.improvement[idx],
                    int_or_nil.map(|id| id.map(|v| ImprovementId(v as u16))),
                ),
                _ => false,
            };
            if stored {
                world.changed_tiles.push(TileCoord { x, y });
                // Whose a tile is may hang on what it is: a border stops at the ocean
                world.borders_stale |= attr == "terrain";
            }
            Ok(stored)
        })?,
    )?;

    // Tile.neighbors(x, y) -> array of {x, y} tables
    tile_table.set(
        "neighbors",
        lua.create_function(|lua, (x, y): (u32, u32)| {
            let world = shared_world(lua)?;
            let world = world.borrow();

            let neighbors = world.tiles.neighbors(x, y);
            let result = lua.create_table()?;
            for (i, coord) in neighbors.into_iter().enumerate() {
                result.set(i + 1, coord_table(lua, coord)?)?;
            }
            Ok(result)
        })?,
    )?;

    // Tile.around(x, y, reach) -> array of {x, y, dx, dy, index}: the tiles up to
    // `reach` steps from a tile in x and in y, itself among them, each with its
    // offset from that tile and its place in the map (y * width + x). Where the
    // map wraps, the offsets go around it.
    tile_table.set(
        "around",
        lua.create_function(|lua, (x, y, reach): (u32, u32, i32)| {
            let world = shared_world(lua)?;
            let world = world.borrow();

            let result = lua.create_table()?;
            if !world.tiles.in_bounds(x, y) {
                return Ok(result);
            }
            let reach = reach.clamp(0, MAX_REACH);
            for dy in -reach..=reach {
                for dx in -reach..=reach {
                    let Some(at) = world.tiles.offset(x, y, dx, dy) else {
                        continue;
                    };
                    let tile = coord_table(lua, at)?;
                    tile.set("dx", dx)?;
                    tile.set("dy", dy)?;
                    tile.set("index", world.tiles.idx(at.x, at.y))?;
                    result.push(tile)?;
                }
            }
            Ok(result)
        })?,
    )?;

    // Tile.step(index, dx, dy) -> index | nil: the place in the map of the tile
    // that lies dx and dy from the tile at the place `index`, or nil off the map
    tile_table.set(
        "step",
        lua.create_function(|lua, (index, dx, dy): (usize, i32, i32)| {
            let world = shared_world(lua)?;
            let world = world.borrow();
            let tiles = &world.tiles;
            if index >= tiles.owner.len() {
                return Ok(None);
            }
            let from = tiles.coords(index);
            let to = tiles.offset(from.x, from.y, dx, dy);
            Ok(to.map(|to| tiles.idx(to.x, to.y)))
        })?,
    )?;

    // Tile.rivers(x, y) -> array of {edge, x, y}: the edges of the tile that a river
    // runs along, each with the tile across it (no x and y at the rim of the map)
    tile_table.set(
        "rivers",
        lua.create_function(|lua, (x, y): (u32, u32)| {
            let world = shared_world(lua)?;
            let world = world.borrow();

            let result = lua.create_table()?;
            if !world.tiles.in_bounds(x, y) {
                return Ok(result);
            }
            let rivers = Edge::ALL
                .into_iter()
                .filter(|&edge| world.tiles.has_river(x, y, edge));
            for edge in rivers {
                let (dx, dy) = edge.step();
                let river = match world.tiles.offset(x, y, dx, dy) {
                    Some(across) => coord_table(lua, across)?,
                    None => lua.create_table()?,
                };
                river.set("edge", edge.name())?;
                result.push(river)?;
            }
            Ok(result)
        })?,
    )?;

    // Tile.setRiver(x, y, edge, river) -> bool: put a river along an edge of the
    // tile ("north_east", "south_east", "south_west" or "north_west"), or take it
    // away. The tile across the edge has the same river.
    tile_table.set(
        "setRiver",
        lua.create_function(|lua, (x, y, edge, river): (u32, u32, String, bool)| {
            let world = shared_world(lua)?;
            let mut world = world.borrow_mut();

            let Some(edge) = Edge::from_name(&edge).filter(|_| world.tiles.in_bounds(x, y)) else {
                return Ok(false);
            };
            let across = world.tiles.set_river(x, y, edge, river);
            world.changed_tiles.push(TileCoord { x, y });
            world.changed_tiles.extend(across);
            Ok(true)
        })?,
    )?;

    lua.globals().set("Tile", tile_table)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scripting::ScriptEngine;
    use crate::world::World;
    use crate::world::WorldConfig;
    use std::cell::RefCell;
    use std::rc::Rc;

    fn setup() -> ScriptEngine {
        setup_on(false)
    }

    /// A map of 10 by 10 that goes around in x or does not, and never in y.
    fn setup_on(wrap_x: bool) -> ScriptEngine {
        let engine = ScriptEngine::new().unwrap();
        let mut world = World::new(&WorldConfig {
            width: 10,
            height: 10,
            wrap_x,
            wrap_y: false,
            num_players: 2,
            seed: 42,
        });
        // Set some known terrain
        let idx = world.tiles.idx(3, 3);
        world.tiles.terrain[idx] = Terrain::Mountain;

        let world = Rc::new(RefCell::new(world));
        engine.lua.set_app_data(world);
        register(&engine.lua).unwrap();
        engine
    }

    #[test]
    fn test_tile_get_terrain() {
        let engine = setup();
        let terrain: String = engine
            .lua
            .load("return Tile.get(0, 0, 'terrain')")
            .eval()
            .unwrap();
        assert_eq!(terrain, "grassland");

        let mountain: String = engine
            .lua
            .load("return Tile.get(3, 3, 'terrain')")
            .eval()
            .unwrap();
        assert_eq!(mountain, "mountain");
    }

    #[test]
    fn test_tile_set_road_level() {
        let engine = setup();
        engine
            .lua
            .load("Tile.set(5, 5, 'road_level', 2)")
            .exec()
            .unwrap();

        let world = engine
            .lua
            .app_data_ref::<Rc<RefCell<World>>>()
            .unwrap()
            .clone();
        let world = world.borrow();
        let idx = world.tiles.idx(5, 5);
        assert_eq!(world.tiles.road_level[idx], 2);
    }

    #[test]
    fn test_tile_set_road_level_read_from_lua() {
        let engine = setup();
        engine
            .lua
            .load("Tile.set(5, 5, 'road_level', 3)")
            .exec()
            .unwrap();
        let val: i64 = engine
            .lua
            .load("return Tile.get(5, 5, 'road_level')")
            .eval()
            .unwrap();
        assert_eq!(val, 3);
    }

    #[test]
    fn test_tile_set_river_is_seen_from_both_sides() {
        let engine = setup();
        let seen: String = engine
            .lua
            .load(
                r#"
                assert(Tile.setRiver(5, 5, "south_east", true))
                assert(Tile.setRiver(5, 5, "north_east", true))
                local seen = {}
                for _, river in ipairs(Tile.rivers(5, 5)) do
                    seen[#seen + 1] = river.edge .. " " .. river.x .. "," .. river.y
                end
                for _, river in ipairs(Tile.rivers(6, 5)) do
                    seen[#seen + 1] = river.edge .. " " .. river.x .. "," .. river.y
                end
                return table.concat(seen, "; ")
                "#,
            )
            .eval()
            .unwrap();
        assert_eq!(seen, "north_east 5,4; south_east 6,5; north_west 5,5");

        let world = engine
            .lua
            .app_data_ref::<Rc<RefCell<World>>>()
            .unwrap()
            .clone();
        let changed = world.borrow().changed_tiles.clone();
        assert!(changed.contains(&TileCoord { x: 5, y: 5 }));
        assert!(changed.contains(&TileCoord { x: 6, y: 5 }));
        assert!(changed.contains(&TileCoord { x: 5, y: 4 }));
    }

    #[test]
    fn test_tile_rivers_at_the_rim_and_off_the_map() {
        let engine = setup();
        let (rivers, across, none, bad): (i64, bool, i64, bool) = engine
            .lua
            .load(
                r#"
                Tile.setRiver(0, 0, "north_west", true)
                local rivers = Tile.rivers(0, 0)
                return #rivers, rivers[1].x ~= nil, #Tile.rivers(50, 50),
                    Tile.setRiver(0, 0, "north", true)
                "#,
            )
            .eval()
            .unwrap();
        assert_eq!((rivers, across, none, bad), (1, false, 0, false));
    }

    #[test]
    fn test_tile_neighbors_count() {
        let engine = setup();
        // Corner (0,0) on non-wrapping map -> 3 neighbors
        let count: i64 = engine
            .lua
            .load("return #Tile.neighbors(0, 0)")
            .eval()
            .unwrap();
        assert_eq!(count, 3);

        // Center (5,5) -> 8 neighbors
        let count: i64 = engine
            .lua
            .load("return #Tile.neighbors(5, 5)")
            .eval()
            .unwrap();
        assert_eq!(count, 8);
    }

    #[test]
    fn test_tile_neighbors_coords() {
        let engine = setup();
        let result: bool = engine
            .lua
            .load(
                r#"
                local n = Tile.neighbors(5, 5)
                for _, coord in ipairs(n) do
                    if coord.x == 4 and coord.y == 4 then
                        return true
                    end
                end
                return false
                "#,
            )
            .eval()
            .unwrap();
        assert!(result, "(4,4) should be a neighbor of (5,5)");
    }

    #[test]
    fn test_tiles_around_a_tile_come_with_their_offsets_and_places() {
        let engine = setup();
        let around: Vec<(u32, u32, i32, i32, usize)> = engine
            .lua
            .load(
                r#"
                local listed = {}
                for _, tile in ipairs(Tile.around(5, 5, 1)) do
                    listed[#listed + 1] = { tile.x, tile.y, tile.dx, tile.dy, tile.index }
                end
                return listed
                "#,
            )
            .eval::<Vec<Vec<i64>>>()
            .unwrap()
            .into_iter()
            .map(|t| {
                (
                    t[0] as u32,
                    t[1] as u32,
                    t[2] as i32,
                    t[3] as i32,
                    t[4] as usize,
                )
            })
            .collect();
        assert_eq!(around.len(), 9);
        assert_eq!(around[0], (4, 4, -1, -1, 44));
        assert_eq!(around[4], (5, 5, 0, 0, 55));
        assert_eq!(around[8], (6, 6, 1, 1, 66));
    }

    #[test]
    fn test_tiles_around_a_tile_go_around_the_map_where_it_wraps_and_no_further() {
        let engine = setup_on(true);
        // The map wraps in x and not in y: three columns, two rows
        let around: Vec<Vec<i64>> = engine
            .lua
            .load(
                r#"
                local listed = {}
                for _, tile in ipairs(Tile.around(0, 0, 1)) do
                    listed[#listed + 1] = { tile.x, tile.y, tile.dx, tile.dy }
                end
                return listed
                "#,
            )
            .eval()
            .unwrap();
        assert_eq!(
            around,
            [
                [9, 0, -1, 0],
                [0, 0, 0, 0],
                [1, 0, 1, 0],
                [9, 1, -1, 1],
                [0, 1, 0, 1],
                [1, 1, 1, 1]
            ]
        );
    }

    #[test]
    fn test_tiles_around_a_tile_are_the_tile_alone_or_none_off_the_map() {
        let engine = setup();
        let counts: Vec<i64> = engine
            .lua
            .load("return { #Tile.around(5, 5, 0), #Tile.around(5, 5, -3), #Tile.around(5, 50, 1), #Tile.around(5, 5, 2) }")
            .eval()
            .unwrap();
        assert_eq!(counts, [1, 1, 0, 25]);
    }

    #[test]
    fn test_a_step_from_a_place_in_the_map_leads_to_the_place_beside_it() {
        let engine = setup_on(true);
        let steps: Vec<Option<i64>> = engine
            .lua
            .load(
                r#"
                local function step(...) return Tile.step(...) or -1 end
                return { step(55, 1, 0), step(55, 0, -1), step(50, -1, 0), step(5, 0, -1),
                    step(95, 0, 1), step(100, 0, 0) }
                "#,
            )
            .eval::<Vec<i64>>()
            .unwrap()
            .into_iter()
            .map(|place| (place >= 0).then_some(place))
            .collect();
        // Around the map in x, and off it in y and past its last tile
        assert_eq!(steps, [Some(56), Some(45), Some(59), None, None, None]);
    }

    #[test]
    fn test_tile_get_out_of_bounds_returns_nil() {
        let engine = setup();
        let is_nil: bool = engine
            .lua
            .load("return Tile.get(100, 100, 'terrain') == nil")
            .eval()
            .unwrap();
        assert!(is_nil, "out of bounds should return nil");
    }
}
