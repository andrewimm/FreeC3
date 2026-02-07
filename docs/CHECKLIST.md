# OpenC3 Implementation Checklist

This is a living document. Each task has a checkbox, a short description, acceptance criteria, and dependencies. When you complete a task, check the box and note the commit hash.

**Rules for working with this checklist:**
- Complete tasks in order within each phase. Dependencies are explicit.
- A task is "done" only when ALL acceptance criteria pass.
- If a task requires changing a previous task's code, note it in the task's notes.
- Do not skip ahead to a later phase. Each phase's exit criteria must all pass before starting the next.
- If you discover a task is missing, add it in the appropriate place and mark it `[ADDED]`.

---

## Phase 0: Project Scaffolding

### 0.1 — Create workspace and crate structure
- [x] **Create root `Cargo.toml` with workspace members**
  - Workspace members: `crates/oc3_core`, `crates/oc3_headless`, `crates/oc3_desktop`
  - AC: `cargo check --workspace` succeeds with empty crates
  - Commit: ccd3173

- [x] **Create `oc3_core` crate as a library**
  - `crates/oc3_core/Cargo.toml` with `[lib]`
  - `crates/oc3_core/src/lib.rs` with a placeholder public function
  - AC: `cargo test -p oc3_core` passes (even if no tests yet)
  - Commit: ccd3173

- [x] **Create `oc3_headless` crate as a binary**
  - `crates/oc3_headless/Cargo.toml` depends on `oc3_core`
  - `crates/oc3_headless/src/main.rs` with `fn main()` that prints a message
  - AC: `cargo run -p oc3_headless` prints the message
  - Commit: ccd3173

- [x] **Create `oc3_desktop` crate as a binary (empty shell)**
  - `crates/oc3_desktop/Cargo.toml` depends on `oc3_core`
  - `crates/oc3_desktop/src/main.rs` with `fn main() { todo!("desktop client") }`
  - AC: `cargo check -p oc3_desktop` succeeds (does not need to run)
  - Commit: ccd3173

- [x] **Create `mods/base/` directory with placeholder `mod.lua`**
  - `mods/base/mod.lua` containing: `Mod = { name = "Civ3 Base Rules", version = "0.1.0" }`
  - AC: File exists and is valid Lua (syntax only, no runtime test yet)
  - Commit: ccd3173

### 0.2 — Pin dependencies
- [x] **Add core dependencies to `oc3_core/Cargo.toml`**
  - `mlua = { version = "0.10", features = ["lua54", "serialize"] }`
  - `serde = { version = "1", features = ["derive"] }`
  - `serde_json = "1"`
  - `rand = "0.8"`
  - `rand_chacha = "0.3"`
  - Dev dependency: `insta = "1"`
  - AC: `cargo check -p oc3_core` succeeds with all dependencies resolving
  - Commit: ccd3173

- [x] **Verify no platform-specific dependencies in `oc3_core`**
  - Manually review `Cargo.toml` — no `winit`, `wgpu`, `tokio`, or any I/O crate
  - AC: `oc3_core/Cargo.toml` contains only the dependencies listed above
  - Commit: ccd3173

### 0.3 — CI setup
- [x] **Create GitHub Actions workflow `.github/workflows/ci.yml`**
  - Jobs: `cargo fmt --check`, `cargo clippy --workspace -- -D warnings`, `cargo test --workspace`
  - Runs on: push to `main`, all pull requests
  - AC: Workflow file is valid YAML, runs successfully on push
  - Commit: ccd3173

### 0.4 — Project files
- [x] **Add `LICENSE` file**
  - Choose MIT, Apache-2.0, or GPL-3.0. Place at repo root.
  - AC: File exists
  - Commit: ccd3173

- [x] **Add root `README.md`**
  - Project name, one-paragraph description, license badge, build instructions
  - AC: File exists, `cargo test --workspace` command is documented
  - Commit: ccd3173

- [x] **Add `.gitignore`**
  - Include: `target/`, `*.swp`, `.DS_Store`, `*.log`
  - AC: `cargo build` artifacts are not tracked
  - Commit: ccd3173

### Phase 0 Exit Criteria
- [x] `cargo fmt --check` passes
- [x] `cargo clippy --workspace -- -D warnings` passes
- [x] `cargo test --workspace` passes
- [x] `cargo run -p oc3_headless` produces output
- [x] Directory structure matches the architecture diagram in the implementation plan

---

## Phase 1: Core Data Layer

### 1.1 — Generational index
- [x] **Create `oc3_core/src/id.rs`**
  - Define `GenId` struct with `index: u32` and `generation: u32`
  - Derive: `Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize`
  - Define `GenId::INVALID` const
  - Define type aliases: `pub type UnitId = GenId;` and `pub type CityId = GenId;`
  - Export from `lib.rs`
  - AC: Compiles. Types are public and usable from other modules.
  - Commit: ___

- [x] **Write GenId unit tests**
  - Test: two GenIds with same index but different generation are not equal
  - Test: `GenId::INVALID` is a known sentinel value
  - Test: GenId serializes to JSON and back correctly
  - AC: `cargo test -p oc3_core id` — all pass
  - Commit: ___

### 1.2 — Common types
- [x] **Create `oc3_core/src/types.rs`**
  - `PlayerId` — newtype wrapper around `u8` (max 32 players is plenty)
  - `TileCoord` — struct with `x: u32, y: u32`, derive `Copy, Eq, Hash, Serialize`
  - `UnitTypeId` — newtype wrapper around `u16`
  - `ResourceId`, `ImprovementId` — newtype wrappers around `u16`
  - Export from `lib.rs`
  - AC: All types compile, are `Copy`, and serialize round-trip
  - Commit: ___

### 1.3 — Tile storage
- [x] **Create `oc3_core/src/tile.rs` with `Terrain` enum and `TileStore` struct**
  - `Terrain` enum: `Grassland, Plains, Desert, Tundra, Ocean, Coast, Mountain, Hill, Forest, Jungle`
  - `#[repr(u8)]`, derive `Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize`
  - `TileStore` struct with fields:
    - `width: u32`, `height: u32`, `wrap_x: bool`
    - `terrain: Vec<Terrain>`
    - `river_edges: Vec<u8>` (bitmask)
    - `resource: Vec<Option<ResourceId>>`
    - `improvement: Vec<Option<ImprovementId>>`
    - `road_level: Vec<u8>`
    - `owner: Vec<Option<PlayerId>>`
  - `TileStore::new(width, height, wrap_x, default_terrain) -> Self`
  - `TileStore::idx(x, y) -> usize` with wrap support
  - `TileStore::coords(idx) -> TileCoord` (inverse of idx)
  - `TileStore::in_bounds(x, y) -> bool`
  - AC: Compiles, `new()` creates correctly sized vectors
  - Commit: ___

- [x] **Implement `TileStore::neighbors()`**
  - Returns a `SmallVec<[TileCoord; 8]>` or `ArrayVec` of valid adjacent tiles
  - Respects `wrap_x` for horizontal wrapping
  - Clamps or excludes out-of-bounds y coordinates
  - Support 8-directional adjacency (Civ3 uses square tiles with diagonals)
  - AC: Neighbors of (0,0) on a 10x10 non-wrapping map returns 3 tiles. Corner/edge cases tested.
  - Commit: ___

- [x] **Write TileStore tests**
  - Test: `idx()` and `coords()` are inverses for all valid coordinates
  - Test: `idx()` wraps x correctly when `wrap_x = true`
  - Test: neighbors at corners, edges, and center of map
  - Test: neighbors wrap horizontally on a wrapping map
  - Test: `in_bounds` returns false for out-of-range coords
  - AC: `cargo test -p oc3_core tile` — all pass
  - Commit: ___

### 1.4 — Fog of war storage
- [x] **Add visibility to `TileStore`**
  - `Visibility` enum: `Unseen, Revealed, Visible` — `#[repr(u8)]`, derive Copy
  - Add field `visibility: Vec<Visibility>` — length = `num_players * width * height`
  - `TileStore::vis_idx(player: PlayerId, x, y) -> usize`
  - `TileStore::get_visibility(player, x, y) -> Visibility`
  - `TileStore::set_visibility(player, x, y, vis)`
  - AC: Can set and read visibility per player per tile
  - Commit: ___

- [x] **Write visibility tests**
  - Test: default visibility is `Unseen` for all tiles for all players
  - Test: setting visibility for player 0 does not affect player 1
  - Test: visibility round-trips through serialization
  - AC: All pass
  - Commit: ___

### 1.5 — Dynamic columns
- [x] **Create `oc3_core/src/dynamic.rs`**
  - `AttrValue` enum: `Int(i32), Float(f32), Bool(bool), Str(String)`
  - `ColType` enum: `Int, Float, Bool`
  - `DynamicColumns` struct with:
    - `schema: HashMap<String, ColumnDef>` where `ColumnDef = { col_type, col_index, default }`
    - `int_cols: Vec<Vec<i32>>`
    - `float_cols: Vec<Vec<f32>>`
    - `bool_cols: Vec<Vec<bool>>`
  - Methods:
    - `register(name, col_type, default) -> Result<(), AlreadyExists>`
    - `get(name, entity_idx) -> Option<AttrValue>`
    - `set(name, entity_idx, value) -> Result<(), Error>`
    - `grow(new_len)` — extends all columns to `new_len` using defaults
    - `shrink_swap(remove_idx, last_idx)` — for free-list compaction (optional for now)
  - AC: Compiles, all methods work
  - Commit: ___

- [x] **Write DynamicColumns tests**
  - Test: register an int column, set value, read it back
  - Test: register multiple columns of different types
  - Test: `grow()` fills new entries with defaults
  - Test: registering a duplicate name returns error
  - Test: `get()` on unregistered name returns `None`
  - Test: type mismatch on `set()` returns error
  - AC: All pass
  - Commit: ___

### 1.6 — Unit type registry
- [x] **Create `oc3_core/src/unit_type.rs`**
  - `UnitType` struct: `id: UnitTypeId, name: String, attack: i32, defense: i32, movement: i32, max_hp: i32, cost: i32, category: String, traits: Vec<String>, replaces: Option<UnitTypeId>, requires_civ: Option<String>`
  - Derive `Debug, Clone, Serialize, Deserialize`
  - `UnitTypeRegistry` struct:
    - `types: Vec<UnitType>`
    - `by_name: HashMap<String, UnitTypeId>`
  - Methods: `register(unit_type) -> UnitTypeId`, `get(id) -> Option<&UnitType>`, `get_by_name(name) -> Option<&UnitType>`
  - AC: Register a type, look it up by name and by ID
  - Commit: ___

- [x] **Write UnitTypeRegistry tests**
  - Test: register "warrior", look up by name, verify fields
  - Test: register two types, both are retrievable
  - Test: look up nonexistent name returns None
  - AC: All pass
  - Commit: ___

### 1.7 — Unit storage (SoA)
- [x] **Create `oc3_core/src/unit.rs` with `UnitStore`**
  - Fields:
    - Bookkeeping: `generation: Vec<u32>`, `alive: Vec<bool>`, `free_list: Vec<u32>`, `count: usize`
    - Identity: `unit_type: Vec<UnitTypeId>`, `owner: Vec<PlayerId>`
    - Spatial: `position: Vec<TileCoord>`
    - Turn state: `movement: Vec<i32>`, `max_movement: Vec<i32>`
    - Combat: `hp: Vec<i32>`, `max_hp: Vec<i32>`
    - Status: `fortified: Vec<bool>`, `has_moved: Vec<bool>`
    - Dynamic: `dynamic: DynamicColumns`
  - `UnitStore::new() -> Self` (empty store)
  - AC: Compiles, empty store has count 0
  - Commit: ___

- [x] **Implement `UnitStore::spawn()`**
  - Takes: `unit_type: UnitTypeId, owner: PlayerId, position: TileCoord, template: &UnitType`
  - Reuses a free-list slot if available, otherwise pushes to all vectors
  - Sets generation, alive=true, copies stats from template
  - Returns `UnitId`
  - AC: Spawning a unit increments count, returned ID is valid
  - Commit: ___

- [x] **Implement `UnitStore::destroy()`**
  - Takes `UnitId`, validates generation matches
  - Sets `alive[idx] = false`, increments `generation[idx]`, pushes to free list, decrements count
  - Returns `bool` (true if destroyed, false if stale ID)
  - AC: Destroyed unit is not retrievable. Count decrements.
  - Commit: ___

- [x] **Implement `UnitStore::get()` and `UnitStore::is_alive()`**
  - `get(id) -> Option<usize>` — returns the raw index if ID is valid (generation matches and alive)
  - `is_alive(id) -> bool`
  - AC: Valid ID returns Some, stale/destroyed ID returns None
  - Commit: ___

- [x] **Implement `UnitStore::iter_alive()`**
  - Returns iterator of `(UnitId, usize)` for all living units
  - Skips dead slots
  - AC: After spawning 5 and destroying 2, iterator yields 3
  - Commit: ___

- [x] **Write comprehensive UnitStore tests**
  - Test: spawn 1 unit, verify all fields match template
  - Test: spawn 3, destroy middle one, spawn again — reuses slot
  - Test: stale ID (from destroyed unit) returns None on `get()`
  - Test: `iter_alive()` skips dead slots
  - Test: spawn 100, destroy all even-indexed, verify count and iteration
  - Test: generation increments on reuse — old handles are invalid
  - AC: `cargo test -p oc3_core unit` — all pass
  - Commit: ___

### 1.8 — World struct
- [x] **Create `oc3_core/src/world.rs`**
  - `Player` struct: `id: PlayerId, name: String, alive: bool`
  - `World` struct:
    - `tiles: TileStore`
    - `units: UnitStore`
    - `unit_types: UnitTypeRegistry`
    - `players: Vec<Player>`
    - `turn: u32`
    - `current_player: PlayerId`
    - `rng: ChaCha8Rng`
  - `World::new(config: WorldConfig) -> Self` where `WorldConfig` has `width, height, wrap_x, num_players, seed`
  - AC: `World::new()` returns a valid world with empty units and correct map dimensions
  - Commit: ___

### 1.9 — Serialization round-trip
- [x] **Derive `Serialize, Deserialize` on all store types**
  - `TileStore`, `UnitStore`, `UnitTypeRegistry`, `DynamicColumns`, `Player`, `World`
  - Note: `ChaCha8Rng` does not derive Serialize. Store the seed and current state separately, or use `rand`'s `SeedableRng` to reconstruct. One approach: serialize the seed + number of RNG calls made.
  - AC: All types have the derives
  - Commit: ___

- [x] **Write serialization round-trip test**
  - Create a `World` with some units spawned
  - Serialize to JSON with `serde_json`
  - Deserialize back
  - Assert: tile terrain matches, unit count matches, unit positions match, player data matches
  - AC: Test passes
  - Commit: ___

### Phase 1 Exit Criteria
- [x] `cargo test -p oc3_core` passes with all tests from this phase
- [x] `cargo clippy -p oc3_core -- -D warnings` clean
- [x] Generational IDs, tile storage, unit storage, dynamic columns, and world all work
- [x] Serialization round-trip preserves all game state

---

## Phase 2: Lua Integration

### 2.1 — Script engine skeleton
- [x] **Create `oc3_core/src/scripting/mod.rs`**
  - `ScriptEngine` struct wrapping `mlua::Lua`
  - `ScriptEngine::new() -> LuaResult<Self>` — creates Lua state, sandboxes dangerous globals (`os`, `io`, `loadfile`, `dofile`, `load` with bytecode)
  - Module declared in `lib.rs`
  - AC: `ScriptEngine::new()` succeeds, `os` is nil in the Lua state
  - Commit: f8dfb50

- [x] **Write sandbox test**
  - Attempt to call `os.execute("echo hi")` from Lua — should error
  - Attempt to call `io.open("/etc/passwd")` from Lua — should error
  - AC: Both attempts produce Lua errors, not panics
  - Commit: f8dfb50

### 2.2 — Hook system
- [x] **Create `oc3_core/src/scripting/hooks.lua`**
  - Implement `register_hook(event_name, handler, priority)`:
    - Default priority = 100
    - Stores handlers in `__hooks[event_name]` table, sorted by priority ascending
  - Implement `fire_hook(event_name, context)`:
    - Iterates handlers in priority order
    - Passes context table to each handler
    - If handler returns non-nil, replaces context
    - If `context.__cancelled` is truthy, stops iteration
    - Returns final context
  - AC: File exists, valid Lua syntax
  - Commit: e9dafe1

- [x] **Load hooks.lua in ScriptEngine::new()**
  - Embed with `include_str!("hooks.lua")`
  - Load and exec during `ScriptEngine::new()`
  - AC: `register_hook` and `fire_hook` are available as globals in the Lua state
  - Commit: e9dafe1

- [x] **Write hook system tests (pure Lua, called from Rust)**
  - Test: register one hook, fire event, handler receives context and can modify it
  - Test: register two hooks with different priorities, verify execution order
  - Test: handler sets `context.__cancelled = true`, subsequent handlers don't run
  - Test: fire event with no registered hooks returns context unchanged
  - Test: handler returns nil — context passes through unmodified
  - AC: All pass
  - Commit: e9dafe1

### 2.3 — Lua API: UnitType.define
- [x] **Create `oc3_core/src/scripting/api_unit_type.rs`**
  - Register a `UnitType` table in Lua globals
  - `UnitType.define(table)`:
    - Reads fields from Lua table: `id` (string), `name`, `attack`, `defense`, `movement`, `max_hp`, `cost`, `category`, `traits` (array of strings)
    - Optional: `replaces`, `requires_civ`
    - Registers in `UnitTypeRegistry` (accessed via `Lua::app_data`)
    - Returns the assigned `UnitTypeId` (as integer)
  - AC: Calling `UnitType.define({...})` from Lua adds the type to the registry
  - Depends on: 1.6 (UnitTypeRegistry)
  - Commit: 21d2602

- [x] **Test UnitType.define**
  - Load a Lua chunk that defines a "warrior" type
  - Verify it appears in the Rust `UnitTypeRegistry` with correct fields
  - Define two types, verify both exist
  - Define a type with traits, verify traits list is correct
  - AC: All pass
  - Commit: 21d2602

### 2.4 — Lua API: Unit.get / Unit.set
- [x] **Create `oc3_core/src/scripting/api_unit.rs`**
  - Register a `Unit` table in Lua globals
  - `Unit.get(unit_id, attr_name)`:
    - Fast path for known attributes: "type", "owner", "x", "y", "movement", "max_movement", "hp", "max_hp", "fortified", "has_moved"
    - Fallback to `DynamicColumns` for mod-defined attributes
    - Returns nil for unknown attributes or invalid unit IDs
  - `Unit.set(unit_id, attr_name, value)`:
    - Same fast path + dynamic fallback
    - Returns boolean success
  - Unit IDs passed to Lua as integers encoding both index and generation (e.g., `(generation << 32) | index` as a Lua integer, or as a Lua userdata)
  - AC: Can set and get unit attributes from Lua
  - Depends on: 1.7 (UnitStore)
  - Commit: 79397af

- [x] **Test Unit.get/set**
  - Spawn a unit from Rust, read its movement from Lua, verify correct
  - Set movement from Lua, read from Rust, verify it changed
  - Test with invalid unit ID — returns nil, no panic
  - Test dynamic attribute: register column, set from Lua, read from Lua
  - AC: All pass
  - Commit: 79397af

### 2.5 — Lua API: Tile.get / Tile.set
- [x] **Create `oc3_core/src/scripting/api_tile.rs`**
  - `Tile.get(x, y, attr_name)` — terrain, road_level, owner, resource, etc.
  - `Tile.set(x, y, attr_name, value)` — for mutable fields
  - `Tile.neighbors(x, y)` — returns Lua array of {x, y} tables
  - AC: Can read terrain and neighbors from Lua
  - Depends on: 1.3 (TileStore)
  - Commit: e335ba6

- [x] **Test Tile API**
  - Create map with known terrain, read back from Lua
  - Set road_level from Lua, verify in Rust
  - Call neighbors and verify count/coords
  - AC: All pass
  - Commit: e335ba6

### 2.6 — Lua API: Engine utilities
- [x] **Create `oc3_core/src/scripting/api_engine.rs`**
  - `Engine.log(msg)` — calls `println!` or a Rust logger. Essential for mod debugging.
  - `Engine.random(min, max)` — pulls from the seeded `ChaCha8Rng` in the World
  - `Engine.register_attribute(store_name, attr_name, type, default)` — registers a dynamic column on units/cities/tiles
  - AC: All three functions work from Lua
  - Commit: 20c461e

- [x] **Test Engine utilities**
  - `Engine.log("hello")` doesn't panic
  - `Engine.random(1, 6)` returns values in range across 100 calls
  - `Engine.register_attribute("unit", "cargo", "int", 0)` creates a column; can set/get via `Unit.get/set`
  - AC: All pass
  - Commit: 20c461e

### 2.7 — Mod loader
- [x] **Implement `ScriptEngine::load_mod(path)`**
  - Sets `__mod_dir` global to the mod directory path
  - Registers `require_mod_file(filename)`:
    - Resolves path relative to `__mod_dir`
    - Security: canonicalize and verify still within mod dir (path traversal protection)
    - Loads and executes the file
  - Loads `mod.lua` from the given directory
  - AC: Loading `mods/base/` executes `mod.lua` and any files it requires
  - Commit: cad79e7

- [x] **Test mod loader security**
  - Attempt `require_mod_file("../../etc/passwd")` — should error with path traversal message
  - Attempt `require_mod_file("nonexistent.lua")` — should error with file not found
  - AC: Both produce clean errors, no panics, no file access outside mod dir
  - Commit: cad79e7

### 2.8 — Base mod: unit definitions
- [x] **Write `mods/base/units.lua`**
  - Define at minimum: warrior, settler
  - Warrior: attack=1, defense=1, movement=1, max_hp=3, cost=10, category="melee"
  - Settler: attack=0, defense=0, movement=1, max_hp=1, cost=30, category="civilian", traits={"found_city"}
  - AC: File loads without error when base mod is loaded
  - Commit: f102105

- [x] **Update `mods/base/mod.lua` to require units.lua**
  - AC: Loading base mod registers both unit types in the registry
  - Commit: f102105

### 2.9 — Lua API: UnitType.get_traits
- [x] **Add `UnitType.get_traits(unit_id)` to Lua API**
  - Given a *unit* ID (not unit type ID), looks up the unit's type and returns its traits as a Lua array
  - Also add `UnitType.get(unit_type_name, field)` for looking up type template data
  - AC: `UnitType.get_traits(warrior_id)` returns empty table; settler returns `{"found_city"}`
  - Commit: c373315

### 2.10 — Integration test: full Lua round-trip
- [x] **Write integration test in `oc3_core/tests/lua_integration.rs`**
  - Create a `World` (10x10, 2 players)
  - Create a `ScriptEngine`, init hooks, register all APIs
  - Load the base mod
  - Assert: `UnitTypeRegistry` has "warrior" and "settler"
  - Spawn a warrior via Rust API
  - From Lua: read warrior's attack (should be 1), modify movement to 5
  - From Rust: verify movement is now 5
  - Register a hook `on_test_event` that doubles a value in context
  - Fire the hook from Rust with `{value = 10}`
  - Assert returned context has `value = 20`
  - AC: All assertions pass
  - Commit: 27fc207

### Phase 2 Exit Criteria
- [x] `cargo test -p oc3_core` passes with all Phase 1 + Phase 2 tests
- [x] Lua can define unit types that appear in the Rust registry
- [x] Lua can read/write unit and tile attributes
- [x] Hook system works: register, fire, priority ordering, cancellation
- [x] Base mod loads and defines warrior + settler
- [x] Mod loader prevents path traversal
- [x] `cargo clippy -p oc3_core -- -D warnings` clean

---

## Phase 3: Protocol and Game Loop

### 3.1 — Command and Event types
- [x] **Create `oc3_core/src/protocol.rs`**
  - `Command` enum (derive `Debug, Clone, Serialize, Deserialize`):
    - `MoveUnit { unit_id: UnitId, destination: TileCoord }`
    - `FortifyUnit { unit_id: UnitId }`
    - `FoundCity { settler_id: UnitId, name: String }`
    - `EndTurn`
  - `Event` enum (derive `Debug, Clone, Serialize, Deserialize`):
    - `UnitMoved { unit_id: UnitId, from: TileCoord, to: TileCoord, movement_left: i32 }`
    - `MoveBlocked { unit_id: UnitId, reason: String }`
    - `UnitFortified { unit_id: UnitId }`
    - `TurnStarted { player: PlayerId, turn: u32 }`
    - `CityFounded { city_id: CityId, at: TileCoord, name: String }`
  - `GameError` enum: `NotYourTurn, InvalidUnit, NotEnoughMovement, InvalidTarget, Custom(String)`
  - `CommandResult` struct: `events: Vec<Event>, errors: Vec<GameError>`
  - AC: All types compile, serialize round-trip
  - Commit: c184b7e

### 3.2 — PlayerView
- [x] **Create `PlayerView` struct in `protocol.rs`**
  - `player: PlayerId`
  - `turn: u32`
  - `visible_tiles: Vec<TileSnapshot>` — only tiles with `Visibility::Visible` or `Revealed`
  - `known_units: Vec<UnitSnapshot>` — units on visible tiles (may hide owner for hidden_nationality)
  - `TileSnapshot`: `coord, terrain, improvement, road_level, owner, visibility`
  - `UnitSnapshot`: `id, unit_type_name, owner, position, hp, max_hp, movement, max_movement, fortified`
  - Derive Serialize on all snapshot types
  - AC: Compiles, serializes to JSON
  - Commit: c184b7e

- [x] **Implement `World::build_player_view(player) -> PlayerView`**
  - Iterate all tiles, include those with Revealed or Visible status for this player
  - Iterate alive units, include those on Visible tiles
  - AC: On a 10x10 map with some tiles visible, returns only visible/revealed tiles and units
  - Commit: c184b7e

- [x] **Test PlayerView respects fog of war**
  - Set up: 2 players, player 0 has visibility around (0,0), player 1 has a unit at (9,9)
  - Player 0's view should NOT include player 1's unit
  - Player 0's view should include their own tiles
  - AC: Test passes
  - Commit: c184b7e

### 3.3 — Turn state machine
- [x] **Create `oc3_core/src/turn.rs`**
  - `TurnPhase` enum: `WaitingForPlayer(PlayerId), BetweenTurns`
  - `TurnStateMachine` struct:
    - `phase: TurnPhase`
    - `player_order: Vec<PlayerId>`
    - `current_index: usize`
  - Methods:
    - `current_player() -> PlayerId`
    - `advance_player() -> TurnTransition` — returns `NextPlayer(PlayerId)` or `NewTurn(u32)`
    - `is_player_turn(player) -> bool`
  - AC: Cycles through players correctly, wraps to new turn
  - Commit: c184b7e

- [x] **Test turn state machine**
  - 3 players: cycles 0 → 1 → 2 → 0 (new turn)
  - `is_player_turn` returns true only for current player
  - AC: All pass
  - Commit: c184b7e

### 3.4 — Engine struct and GameSession
- [x] **Create `oc3_core/src/engine.rs`**
  - `Engine` struct:
    - `world: World` (wrapped in `Rc<RefCell<World>>` for Lua sharing)
    - `scripts: ScriptEngine`
    - `turn_state: TurnStateMachine`
    - `event_log: Vec<(u32, PlayerId, Command)>` — for replay
  - `Engine::new_game(config: GameConfig) -> Self`:
    - Create world, create script engine, init hooks, register APIs, load base mod
    - Initialize turn state machine with player order
    - Set turn 1, player 0
  - AC: `Engine::new_game()` returns a functional engine with base mod loaded
  - Commit: c184b7e

- [x] **Implement `Engine::submit_command()`**
  - Validate: is it this player's turn? (return `NotYourTurn` error if not)
  - Dispatch to handler by command variant (implement stubs that return `todo!()` for now, except `EndTurn`)
  - `EndTurn`: advance turn state machine, fire `on_turn_end` and `on_turn_start` hooks, return `TurnStarted` event
  - Log command to event_log
  - AC: Submitting `EndTurn` advances to next player. Submitting command on wrong turn returns error.
  - Commit: c184b7e

- [x] **Implement `Engine::player_view()`**
  - Delegates to `World::build_player_view()`
  - AC: Returns a valid `PlayerView` for the given player
  - Commit: c184b7e

### 3.5 — Movement execution
- [x] **Implement movement command handler in engine**
  - Validate: unit exists, player owns it, unit has movement > 0
  - Validate: destination is adjacent to unit's current position
  - Call Lua hook `on_calculate_movement_cost` with context: `{unit_id, from_x, from_y, to_x, to_y, terrain, road_level}`
  - Default cost (if no hook modifies): 1 for flat, 2 for hills/forest, impassable for ocean/mountain
  - If unit has enough movement: update position, deduct cost, set `has_moved = true`
  - Fire `on_unit_moved` hook
  - Update fog of war: set tiles within sight range to `Visible`
  - Return `UnitMoved` event
  - If not enough movement: return `MoveBlocked` event
  - AC: Unit at (5,5) with 1 movement can move to (5,6) on grassland, cannot move to (5,7)
  - Depends on: 2.2 (hooks), 1.4 (visibility)
  - Commit: 32d767c

- [x] **Write `mods/base/movement.lua`**
  - Register `on_calculate_movement_cost` hook
  - Define costs: grassland=1, plains=1, hill=2, forest=2, desert=1, tundra=1, jungle=2
  - Mountain=impassable (set `ctx.cost = -1` or `ctx.blocked = true`)
  - Ocean=impassable for land units
  - Roads: cost = 1/3 (or 0.33)
  - AC: File loads without error
  - Commit: 32d767c

- [x] **Update `mods/base/mod.lua` to require movement.lua**
  - AC: Movement costs are active after loading base mod
  - Commit: 32d767c

- [x] **Write movement tests**
  - Test: move warrior on grassland, costs 1 movement
  - Test: move warrior onto hill, costs 2 movement
  - Test: attempt move onto mountain, blocked
  - Test: attempt move with 0 movement remaining, blocked
  - Test: move onto road tile, costs reduced
  - Test: moving updates position in UnitStore
  - Test: moving updates fog of war (tiles around new position become Visible)
  - AC: All pass
  - Commit: 32d767c

### 3.6 — Sight range and fog of war update
- [x] **Implement sight range calculation**
  - `World::update_visibility(player: PlayerId)` — recalculates from scratch based on unit positions
  - Default sight range: 1 tile (adjacent tiles visible). Hills give +1 sight range bonus.
  - All tiles currently `Visible` are set to `Revealed` first, then recalculated from unit positions
  - AC: A unit at (5,5) makes tiles (4,4) through (6,6) visible
  - Commit: 32d767c

- [x] **Test fog of war updates**
  - Move a unit, verify new tiles become Visible, old tiles become Revealed (not Unseen)
  - Two units for same player — visibility is the union
  - Destroy a unit — previously visible tiles downgrade to Revealed on next recalc
  - AC: All pass
  - Commit: 32d767c

### 3.7 — Turn lifecycle hooks
- [x] **Wire up turn start/end hooks**
  - On `EndTurn` → fire `on_turn_end` with `{player_id}`
  - On new player's turn starting → fire `on_turn_start` with `{player_id, turn}`
  - On each unit belonging to the new current player → fire `on_turn_start_unit` with `{unit_id, player_id}`
  - AC: Hooks fire in correct order
  - Commit: 32d767c

- [x] **Write `mods/base/turn.lua`**
  - Register `on_turn_start_unit` hook:
    - Reset `movement` to `max_movement`
    - Reset `has_moved` to false
  - AC: After EndTurn cycle, unit's movement is reset
  - Commit: 32d767c

- [x] **Update `mods/base/mod.lua` to require turn.lua**
  - AC: Turn hooks are active
  - Commit: 32d767c

- [x] **Test turn lifecycle**
  - Player 0 moves a warrior (movement goes from 1 to 0)
  - Player 0 ends turn, player 1 ends turn
  - Player 0's warrior now has movement = 1 again
  - AC: Test passes
  - Commit: 32d767c

### 3.8 — Fortify command
- [x] **Implement fortify command handler**
  - Validate: unit exists, player owns it
  - Set `fortified = true` on the unit
  - Fire `on_unit_fortified` hook
  - Return `UnitFortified` event
  - AC: Unit becomes fortified
  - Commit: c184b7e

### 3.9 — Deterministic replay
- [x] **Implement `GameLog` struct**
  - `seed: u64`
  - `game_config: GameConfig`
  - `commands: Vec<(u32, PlayerId, Command)>` — (turn, player, cmd)
  - `GameLog::replay() -> Engine` — recreates engine from config+seed and replays all commands
  - The engine should append to the log on every `submit_command` call
  - AC: Play 10 turns, save log, replay, final world states are identical
  - Commit: b8404cd

- [x] **Test deterministic replay**
  - Play a game with 2 players, ~20 commands (moves, fortify, end turns)
  - Serialize the world state (or a hash of it)
  - Replay from the log
  - Assert world state matches exactly
  - AC: Test passes. States are byte-identical.
  - Commit: b8404cd

### 3.10 — Integration test: programmatic game
- [x] **Write `oc3_core/tests/game_integration.rs`**
  - Create engine with 10x10 grassland map, 2 players
  - Spawn warrior for player 0 at (0,0)
  - Spawn warrior for player 1 at (9,9)
  - Player 0: move to (1,0) — assert UnitMoved, movement reduced
  - Player 0: move to (2,0) — assert MoveBlocked (out of movement if max is 1)
  - Player 0: EndTurn — assert TurnStarted for player 1
  - Player 1: EndTurn — assert TurnStarted for player 0
  - Player 0: verify movement reset to 1
  - Player 0: move to (2,0) — now works
  - AC: All assertions pass. This is the "we have a game engine" test.
  - Commit: b8404cd

### Phase 3 Exit Criteria
- [x] All Phase 0–3 tests pass
- [x] Can play through turns programmatically via `submit_command`
- [x] Movement costs are computed via Lua
- [x] Fog of war updates on movement
- [x] Turn lifecycle resets unit state via Lua hooks
- [x] Deterministic replay produces identical game state
- [x] `cargo clippy --workspace -- -D warnings` clean

---

## Phase 4: Combat

### 4.1 — Combat protocol types
- [x] **Add combat commands and events to `protocol.rs`**
  - `Command::AttackUnit { attacker: UnitId, defender: UnitId }`
  - `Event::CombatStarted { attacker: UnitId, defender: UnitId, tile: TileCoord }`
  - `Event::CombatRound { round: u32, attacker_hp: i32, defender_hp: i32 }`
  - `Event::CombatResolved { winner: UnitId, loser: UnitId, winner_hp: i32 }`
  - `Event::UnitDestroyed { unit_id: UnitId, at: TileCoord }`
  - AC: Types compile and serialize
  - Commit: fbfc772

### 4.2 — Combat execution in engine
- [x] **Implement attack command handler**
  - Validate: attacker exists, player owns it, attacker has movement > 0
  - Validate: defender exists, defender is enemy, defender is adjacent
  - Build combat context table for Lua:
    ```
    { attacker_id, defender_id,
      attacker_strength, defender_strength,
      attacker_hp, attacker_max_hp,
      defender_hp, defender_max_hp,
      defender_terrain, defender_fortified }
    ```
  - `attacker_strength` = unit type's `attack` stat
  - `defender_strength` = unit type's `defense` stat
  - Fire `on_pre_combat` hook — mods can modify strengths (terrain bonus, fortification, etc.)
  - Check for `ctx.__cancelled` — if so, return `MoveBlocked` with reason
  - Fire `on_resolve_combat` hook — base mod runs the combat loop
  - Read back: `ctx.attacker_hp`, `ctx.defender_hp` after resolution
  - Apply results: update HP in UnitStore, destroy units at 0 HP
  - Deduct attacker's movement (set to 0 unless "blitz" trait modifies this)
  - Fire `on_post_combat` hook — mods can apply post-combat effects
  - Return combat events
  - AC: Attacking results in HP changes and possible unit destruction
  - Depends on: 2.2 (hooks), 2.4 (Unit API)
  - Commit: fbfc772

### 4.3 — Base mod: combat resolution
- [x] **Write `mods/base/combat.lua`**
  - Register `on_resolve_combat` hook (priority 50):
    - Implement Civ3-style combat rounds:
      - Each round: attacker has `attacker_strength / (attacker_strength + defender_strength)` chance to deal 1 HP to defender. Otherwise defender deals 1 HP to attacker.
      - Continue until one side reaches 0 HP
      - Use `Engine.random(1, 1000)` for rolls (seeded RNG)
    - Set `ctx.attacker_hp` and `ctx.defender_hp` to final values
  - AC: File loads, combat resolves to one side winning
  - Commit: fbfc772

### 4.4 — Base mod: terrain defense bonus
- [x] **Write terrain defense modifiers in `mods/base/combat.lua` (or a new `mods/base/terrain_combat.lua`)**
  - Register `on_pre_combat` hook (priority 40, before resolution):
    - Read defender's terrain via `Tile.get(x, y, "terrain")`
    - Apply bonuses: hill +50%, forest +25%, jungle +25%
    - Multiply `ctx.defender_strength` by `(1 + bonus)`
  - AC: Defending on a hill increases effective defense
  - Commit: fbfc772

### 4.5 — Base mod: fortification bonus
- [x] **Add fortification defense bonus**
  - In the same `on_pre_combat` hook (or a separate one at priority 45):
    - If `Unit.get(defender_id, "fortified")` is true, multiply defender_strength by 1.25
  - AC: Fortified unit on grassland has 1.25x defense
  - Commit: fbfc772

- [x] **Update `mods/base/mod.lua` to require combat files**
  - AC: Combat hooks are active
  - Commit: fbfc772

### 4.6 — Combat tests
- [x] **Test basic combat resolution**
  - Set up: warrior (1 atk, 1 def, 3 HP) attacks warrior (1 atk, 1 def, 3 HP) on grassland
  - With a fixed seed: verify one wins and the other is destroyed
  - Verify winner has < max HP (took some damage)
  - Verify `UnitDestroyed` event is emitted for loser
  - Verify attacker's movement is set to 0 after combat
  - AC: Test passes deterministically with a fixed seed
  - Commit: fbfc772

- [x] **Test terrain defense bonus**
  - Attacker on grassland vs defender on hill
  - With known seed: verify the defender wins more often (run 100 combats, defender should win significantly more than 50%)
  - Or: with a specific seed, verify the expected outcome given the modified strengths
  - AC: Test passes
  - Commit: fbfc772

- [x] **Test fortification bonus**
  - Attacker vs fortified defender on grassland
  - Verify effective defense is higher than unfortified
  - AC: Test passes
  - Commit: fbfc772

- [x] **Test combat with unequal units**
  - Define a "swordsman" in a test mod: attack=3, defense=2, movement=1, max_hp=3
  - Swordsman attacks warrior: swordsman should win most of the time
  - AC: Test passes
  - Commit: fbfc772

- [x] **Test invalid combat commands**
  - Attack own unit: error
  - Attack unit that isn't adjacent: error
  - Attack with 0 movement: error
  - Attack with dead/invalid unit ID: error
  - AC: All return appropriate GameError, no panics
  - Commit: fbfc772

### 4.7 — Unit destruction cleanup
- [x] **Verify unit destruction is clean**
  - After combat, destroyed unit is:
    - Removed from UnitStore (alive=false)
    - Not present in any PlayerView
    - Stale UnitId returns None on all API calls
    - Fog of war recalculated (tiles only visible to destroyed unit downgrade)
  - AC: Test that creates, kills, and inspects all the above
  - Commit: fbfc772

### 4.8 — Attacker movement after combat
- [x] **Implement movement deduction after combat**
  - Default: attacker movement set to 0 after combat
  - Fire `on_post_combat` hook with `{attacker_movement_cost}` — mods can reduce cost for "blitz" etc.
  - If attacker won and defender's tile is now empty, optionally move attacker to that tile (Civ3 behavior)
  - AC: After winning combat, attacker occupies defender's former tile with 0 movement remaining
  - Commit: fbfc772

### 4.9 — Combat replay test
- [x] **Test combat through deterministic replay**
  - Play a game with several combats
  - Replay from log
  - Assert: same units alive/dead, same HP values, same positions
  - AC: Test passes — combat is fully deterministic
  - Commit: fbfc772

### Phase 4 Exit Criteria
- [x] All Phase 0–4 tests pass
- [x] Units can attack and destroy each other
- [x] Combat resolution is entirely in Lua (base mod)
- [x] Terrain and fortification bonuses work
- [x] Attacker moves to defender's tile on victory
- [x] Combat is deterministic across replays
- [x] Invalid combat commands return clean errors
- [x] `cargo clippy --workspace -- -D warnings` clean
- [x] At this point, `oc3_headless` can run a simple scripted game: spawn units, move, fight, end turns

---

## Phase 5: Headless AI Runner

**Goal:** A runnable binary that plays a complete game — two AI players moving, exploring, and fighting on a generated map. No panics across a large number of randomized games.

### 5.1 — Game configuration and setup

- [x] **Extend `GameConfig` with full game setup parameters**
  - Added `units_per_player: Vec<String>` and `max_turns: Option<u32>` to existing `GameConfig`
  - AC: `GameConfig` compiles with all fields, serializes round-trip
  - Commit: 33fac79

- [x] **Implement `Engine::new_game(config)` full setup flow**
  - Generates map, computes starting positions, spawns units, inits fog, fires on_game_start
  - AC: `Engine::new_game()` returns an engine with units spawned and fog initialized
  - Commit: 33fac79

- [x] **Test game setup**
  - Tests for unit counts, valid positions, fog initialization
  - AC: Test passes
  - Commit: 33fac79

### 5.2 — Noise dependency and terrain utilities

- [x] **Add `noise` crate to `oc3_core/Cargo.toml`**
  - `noise = "0.9"` for Perlin noise-based terrain generation
  - AC: `cargo check -p oc3_core` succeeds
  - Commit: 33fac79

- [x] **Create `oc3_core/src/mapgen.rs` module**
  - Module with `generate_map()` and `compute_starting_positions()`
  - AC: Module exists, compiles
  - Commit: 33fac79

### 5.3 — Map generation: terrain

- [x] **Implement elevation-based terrain assignment**
  - Perlin noise for elevation with continent shapes, latitude biomes, forest/jungle overlay
  - AC: Generated map has a mix of terrain types
  - Commit: 041b839

- [x] **Write map generation tests**
  - Tests for dimensions, determinism, ocean/land ratios, terrain variety, mountains
  - AC: All pass
  - Commit: 041b839

### 5.4 — Starting position placement

- [x] **Implement `compute_starting_positions()`**
  - Distance constraints with relaxation, prefers grassland/plains, Chebyshev distance with wrap
  - AC: Returns valid spread-out positions on land
  - Commit: 33fac79

- [x] **Test starting positions**
  - Tests for land tiles, separation, mostly-ocean maps, determinism
  - AC: All pass
  - Commit: 041b839

### 5.5 — Available commands query

- [x] **Implement `Engine::available_commands(player) -> Vec<AvailableCommand>`**
  - Move, Attack, Fortify, EndTurn variants with proper filtering
  - AC: Returns sensible commands
  - Commit: 888449c

- [x] **Test available commands**
  - Tests for no movement, ocean surrounded, adjacent enemy, already fortified, other player
  - AC: All pass
  - Commit: 888449c

### 5.6 — Player elimination and game end

- [x] **Add PlayerEliminated and GameOver events, implement elimination check**
  - check_elimination() after unit destruction, skip eliminated in turn cycle
  - AC: Elimination and game over work correctly
  - Commit: 272aac4

- [x] **Test elimination**
  - Tests for last unit killed, multiple units, skipped turns
  - AC: All pass
  - Commit: 272aac4

### 5.7 — Turn limit as a game-over condition

- [x] **Add `max_turns: Option<u32>` to Engine**
  - player_with_most_units() as tiebreaker
  - AC: Games reach max turns and end cleanly
  - Commit: c690d13

- [x] **Test turn limit**
  - AC: Test passes
  - Commit: c690d13

### 5.8 — AI agent module

- [x] **Create `oc3_core/src/ai/mod.rs` with Agent trait and SimpleAgent**
  - Exploration, combat (attack weakest), and self-preservation (flee/fortify when wounded)
  - AC: Module compiles, trait is public
  - Commit: 0c02aa5

- [x] **Test AI produces valid commands, explores, and attacks**
  - AC: All pass
  - Commit: 0c02aa5

### 5.9 — ASCII map renderer

- [x] **Create `oc3_core/src/display.rs` with `render_ascii()`**
  - Terrain symbols, ANSI colors, unit overlay, unit legend
  - AC: Function returns a multi-line string representing the map
  - Commit: 26e222f

- [x] **Test ASCII renderer**
  - Tests for header, terrain, unit legend, dimensions
  - AC: All pass
  - Commit: 26e222f

### 5.10 — Event logger

- [x] **Create `format_event()` in `display.rs`**
  - Human-readable one-line descriptions for all Event variants
  - AC: All event variants produce readable output
  - Commit: 26e222f

- [x] **Test event formatting**
  - Tests for each event variant
  - AC: All pass
  - Commit: 26e222f

### 5.11 — Headless runner binary

- [x] **Add CLI argument parsing to `oc3_headless` with clap**
  - Arguments: --seed, --width, --height, --players, --max-turns, -v, -q, --batch, --save-log, --replay
  - AC: `--help` prints usage
  - Commit: 1824d3a

- [x] **Implement the main game loop with AI agents**
  - SimpleAgent per player, inner loop per turn, safety cap at 500 commands
  - AC: `cargo run -p oc3_headless` runs a complete game
  - Commit: 1824d3a

- [x] **Add verbose output, game summary, batch mode, save/replay**
  - Verbose shows ASCII map and events; summary shows winner, turns, combats, seed
  - Batch mode with catch_unwind; save-log and replay flags
  - AC: All modes work correctly
  - Commit: 1824d3a

### 5.12 — Stress testing infrastructure

- [x] **Create `oc3_core/tests/stress.rs`**
  - `stress_100_games()` — 100 games with seeds 0–99, 30x20 map, max 200 turns
  - `stress_1000_games()` — 1000 games with seeds 0–999
  - Both marked `#[ignore]`
  - AC: All games complete without panic
  - Commit: 8490661

- [x] **No panics found** — 100-game and 1000-game stress tests pass cleanly
  - Commit: 8490661

### 5.13 — Headless batch runner for mass stress testing

- [x] **Batch mode with catch_unwind implemented in 5.11**
  - `--batch <count>` runs games sequentially with per-game results and aggregate stats
  - Panics caught and failed seeds reported
  - AC: `cargo run -p oc3_headless -- --batch 100 --seed 0` runs and prints summary
  - Commit: 1824d3a

- [x] **Run 10,000 games**
  - `cargo run --release -p oc3_headless -- --batch 10000 --seed 0 --max-turns 200`
  - AC: 10,000 games with 0 panics
  - Commit: 8490661

### 5.14 — Deterministic replay validation

- [x] **Save-log and replay implemented in 5.11**
  - `--save-log <path>` and `--replay <path>` flags
  - AC: Save and replay work correctly
  - Commit: 1824d3a

- [x] **Test replay determinism in stress test**
  - `stress_replay_determinism()` — 10 games with save/replay/compare
  - AC: All 10 replay checks pass
  - Commit: 8490661

### Phase 5 Exit Criteria

- [x] `cargo test --workspace` passes with all Phase 0–5 tests
- [x] `cargo test --ignored -p oc3_core stress` passes (100+ games, 0 panics)
- [x] `cargo run -p oc3_headless -- --seed 42` runs a complete game with AI players and prints a result
- [x] `cargo run -p oc3_headless -- --batch 10000 --seed 0` completes with 0 panics
- [x] Maps are generated with varied terrain (ocean, land, mountains, forests)
- [x] AI players explore, fight, and the game ends via elimination or turn limit
- [x] Verbose mode shows readable ASCII map and event log
- [x] Replay produces identical results to the original game
- [x] `cargo clippy --workspace -- -D warnings` clean

---

## Phase 6: Cities and Production

**Phase goal:** Settlers found cities. Cities work tiles for food/shields/commerce. Cities grow in population. Cities produce units. The base mod defines all production and growth rules in Lua. The AI founds cities and builds units.

### 6.1 — City storage (SoA)
- [x] **Create `oc3_core/src/city.rs` with `CityStore`**
  - Fields:
    - Bookkeeping: `generation: Vec<u32>`, `alive: Vec<bool>`, `free_list: Vec<u32>`, `count: usize`
    - Identity: `name: Vec<String>`, `owner: Vec<PlayerId>`
    - Spatial: `position: Vec<TileCoord>`
    - Population: `population: Vec<i32>` (starts at 1)
    - Food: `food_stockpile: Vec<i32>`, `food_per_turn: Vec<i32>` (cached, recalculated on changes)
    - Production: `shield_stockpile: Vec<i32>`, `shields_per_turn: Vec<i32>` (cached)
    - Commerce: `commerce_per_turn: Vec<i32>` (cached)
    - Build queue: `producing: Vec<Option<ProductionItem>>`, `production_cost: Vec<i32>`
    - Dynamic: `dynamic: DynamicColumns`
  - `CityStore::new() -> Self`
  - `CityStore::spawn(name, owner, position) -> CityId` — same generational pattern as UnitStore
  - `CityStore::destroy(id) -> bool`
  - `CityStore::get(id) -> Option<usize>`
  - `CityStore::is_alive(id) -> bool`
  - `CityStore::iter_alive()` — same pattern as UnitStore
  - AC: Spawn, destroy, get, iterate all work. Stale handles return None.
  - Commit: fffc85b

- [x] **Define `ProductionItem` enum**
  - `ProductionItem::Unit { unit_type_id: UnitTypeId }`
  - Future variants (not yet implemented): `Building { building_id: BuildingId }`, `Wonder { wonder_id: WonderId }`
  - Derive `Debug, Clone, Serialize, Deserialize`
  - AC: Compiles, serializes
  - Commit: fffc85b

- [x] **Write CityStore tests**
  - Test: spawn a city, verify fields (name, owner, position, population=1)
  - Test: spawn 3, destroy middle, spawn new — reuses slot
  - Test: stale CityId returns None
  - Test: `iter_alive()` skips destroyed cities
  - AC: `cargo test -p oc3_core city` — all pass
  - Commit: fffc85b

### 6.2 — Add CityStore to World
- [x] **Add `cities: CityStore` field to `World` struct**
  - Initialize as empty in `World::new()`
  - AC: World compiles, serialization round-trip still works
  - Commit: fffc85b

- [x] **Add city data to `PlayerView`**
  - `CitySnapshot` struct: `id: CityId, name: String, owner: PlayerId, position: TileCoord, population: i32`
  - For the owning player, include extra detail: `food_stockpile, food_per_turn, shield_stockpile, shields_per_turn, commerce_per_turn, producing: Option<String>` (production item name)
  - Add to `PlayerView`: `own_cities: Vec<CitySnapshot>`, `known_cities: Vec<CitySnapshot>` (enemy cities on visible tiles, with limited info)
  - AC: `PlayerView` includes city data. Own cities have full detail, enemy cities have only name/owner/position/population.
  - Commit: fffc85b

### 6.3 — Found city command
- [x] **Add `Command::FoundCity` and related events to protocol**
  - `Command::FoundCity { settler_id: UnitId, name: String }`
  - `Event::CityFounded { city_id: CityId, position: TileCoord, name: String, owner: PlayerId }`
  - `Event::UnitConsumed { unit_id: UnitId, reason: String }` — generic event for units consumed by actions
  - AC: Types compile and serialize
  - Commit: de8e7bd

- [x] **Implement found city command handler in engine**
  - Validate: settler exists, player owns it, unit has the `found_city` trait
  - Validate: no existing city on this tile
  - Validate: not on ocean/mountain (fire `on_can_found_city` hook — base mod defines valid terrain)
  - Create city in CityStore at settler's position
  - Destroy the settler unit (consumed)
  - Set tile ownership: tiles within city radius belong to the founding player
  - Fire `on_city_founded` hook with `{city_id, player_id, x, y}`
  - Recalculate fog of war (city provides visibility)
  - Return `CityFounded` + `UnitConsumed` events
  - AC: Settler founds a city, settler is consumed, city appears in CityStore and PlayerView
  - Depends on: 6.1, 6.2
  - Commit: de8e7bd

- [x] **Write `mods/base/city.lua` — city founding rules**
  - Register `on_can_found_city` hook:
    - Block founding on ocean, coast, mountain
    - Block founding adjacent to existing city (within 2 tiles — Civ3 minimum city spacing)
    - Set `ctx.blocked = true` and `ctx.reason = "..."` if invalid
  - AC: File loads, hook prevents founding on ocean and too close to other cities
  - Commit: de8e7bd

- [x] **Update `mods/base/mod.lua` to require city.lua**
  - AC: City hooks are active
  - Commit: de8e7bd

- [x] **Test city founding**
  - Test: settler on grassland founds city successfully. Settler is consumed. City exists with population 1.
  - Test: attempt to found on ocean — blocked
  - Test: attempt to found on mountain — blocked
  - Test: attempt to found adjacent to existing city (within 2 tiles) — blocked
  - Test: non-settler unit (warrior) cannot found city — error (no `found_city` trait)
  - Test: founding city sets tile ownership in radius
  - Test: city appears in owning player's `PlayerView.own_cities`
  - Test: city appears in enemy player's `PlayerView.known_cities` if on visible tile
  - AC: All pass
  - Commit: de8e7bd

### 6.4 — City radius and worked tiles
- [x] **Implement city radius calculation**
  - `World::city_radius(city_pos: TileCoord) -> Vec<TileCoord>` — returns all tiles within the city's workable radius
  - Civ3 uses a 21-tile "fat cross" radius for a size-1+ city. Simplify initially: use all tiles within Chebyshev distance 2 (5×5 minus corners = 21 tiles). This can be refined later. Leave a `TODO` comment about this.
  - AC: City at (5,5) returns 21 tiles. City at (0,0) on a non-wrapping map returns fewer (clipped to bounds). City on a wrapping map wraps correctly.
  - Commit: de8e7bd

- [x] **Test city radius**
  - Test: center of map returns 21 tiles
  - Test: corner of non-wrapping map returns correct reduced set
  - Test: edge of wrapping map wraps x-coordinate correctly
  - AC: All pass
  - Commit: de8e7bd

### 6.5 — Tile yields
- [x] **Write `mods/base/yields.lua`**
  - Define a `TILE_YIELDS` table mapping terrain to `{food, shields, commerce}`:
    - Grassland: {2, 1, 0}
    - Plains: {1, 1, 1}
    - Desert: {0, 1, 0}
    - Tundra: {1, 0, 0}
    - Hill: {1, 2, 0}
    - Forest: {1, 2, 0}
    - Jungle: {1, 0, 0}
    - Coast: {1, 0, 2}
    - Ocean: {1, 0, 2}
    - Mountain: {0, 1, 0} (not normally workable, but define for completeness)
  - Bonus for improvements (placeholder, improvements not yet implemented):
    - Road adds +1 commerce
  - Register `on_calculate_tile_yield` hook:
    - Reads terrain from `Tile.get(x, y, "terrain")`
    - Returns `{food, shields, commerce}` from the table
    - Applies road bonus if `Tile.get(x, y, "road_level") > 0`
  - AC: File loads, hook returns correct yields for each terrain type
  - Commit: 6284e0e

- [x] **Update `mods/base/mod.lua` to require yields.lua**
  - AC: Yield hooks are active
  - Commit: 6284e0e

- [x] **Expose yield calculation to engine**
  - `Engine::calculate_tile_yield(x, y) -> (i32, i32, i32)` — fires `on_calculate_tile_yield` hook, returns (food, shields, commerce)
  - This is called by the city processing logic to compute what each worked tile produces
  - AC: Grassland returns (2, 1, 0). Plains returns (1, 1, 1). Hill returns (1, 2, 0).
  - Commit: 6284e0e

- [x] **Test tile yields**
  - Test: each terrain type returns expected base yields
  - Test: road adds +1 commerce
  - Test: mod can override yield (register a higher-priority hook that changes a value)
  - AC: All pass
  - Commit: 6284e0e

### 6.6 — City tile assignment (simple model)
- [x] **Implement automatic tile assignment for cities**
  - For now, use a simple model: a city of population N works N tiles plus the city center tile (which always produces a minimum yield of {2, 1, 0} or terrain yield, whichever is better).
  - Tile selection: greedily pick the highest-yield tiles within the city radius, prioritizing food, then shields, then commerce. Tiles already worked by another city cannot be double-worked.
  - Store which tiles each city works: add `worked_tiles: Vec<Vec<TileCoord>>` to CityStore (one Vec per city)
  - `Engine::reassign_city_tiles(city_id)` — recalculates optimal tile assignment
  - Fire `on_assign_city_tiles` hook so mods can customize the assignment logic
  - AC: A population-1 city works the city center + 1 best tile. A population-3 city works center + 3 tiles.
  - Depends on: 6.4, 6.5
  - Commit: 6284e0e

- [x] **Implement city yield totals**
  - After tile assignment, sum up yields across all worked tiles:
    - `food_per_turn[idx]` = sum of food from worked tiles
    - `shields_per_turn[idx]` = sum of shields from worked tiles
    - `commerce_per_turn[idx]` = sum of commerce from worked tiles
  - Fire `on_calculate_city_yields` hook with the totals — mods can apply building bonuses, government modifiers, etc.
  - AC: City on grassland with pop 1 produces at least {2+2, 1+1, 0+0} = {4, 2, 0} food/shields/commerce (center + one grassland tile)
  - Commit: 6284e0e

- [x] **Track tile-to-city assignment globally**
  - Add `worked_by: Vec<Option<CityId>>` to `TileStore` — which city (if any) is working each tile
  - Prevents double-working: tile assignment skips tiles with `worked_by != None` for a different city
  - AC: Two adjacent cities don't double-count overlapping tiles
  - Commit: 6284e0e

- [x] **Test city tile assignment**
  - Test: pop-1 city on grassland works center + 1 best tile
  - Test: pop-3 city works center + 3 tiles
  - Test: two cities with overlapping radius don't double-work tiles
  - Test: city on plains/hill mix picks tiles with correct priority
  - AC: All pass
  - Commit: 6284e0e

### 6.7 — Food and city growth
- [x] **Write `mods/base/growth.lua`**
  - Define food consumption: 2 food per population per turn (Civ3 standard)
  - Define growth threshold: `food_needed = 10 + 2 * population` (simplified Civ3 formula; actual Civ3 varies by difficulty — this is a reasonable base. Leave a `TODO` comment to refine this later.)
  - Register `on_city_process_food` hook:
    - `net_food = food_per_turn - (population * 2)`
    - `food_stockpile += net_food`
    - If `food_stockpile >= food_needed`: grow (population += 1, food_stockpile -= food_needed)
    - If `food_stockpile < 0` and `population > 1`: starve (population -= 1, food_stockpile = 0)
  - AC: File loads without error
  - Commit: 69546df

- [x] **Update `mods/base/mod.lua` to require growth.lua**
  - AC: Growth hook is active
  - Commit: 69546df

- [x] **Add food processing events to protocol**
  - `Event::CityGrew { city_id: CityId, new_population: i32 }`
  - `Event::CityStarved { city_id: CityId, new_population: i32 }`
  - ~~`Event::CityFoodUpdate { city_id: CityId, food_stockpile: i32, net_food: i32 }` (informational, for UI)~~ [REVISED] Omitted — CityGrew/CityStarved events are sufficient for now; UI can read city state directly
  - AC: Types compile and serialize
  - Commit: 69546df

- [x] **Wire food processing into turn lifecycle**
  - During `on_turn_start` processing (after unit hooks), iterate all cities for the current player
  - For each city: fire `on_city_process_food` hook
  - Read back population changes from the Lua context
  - If population changed: emit `CityGrew` or `CityStarved` event, recalculate tile assignment (city works more/fewer tiles), recalculate yields
  - AC: City on high-food terrain gains population over multiple turns
  - Depends on: 6.6
  - Commit: 69546df

- [x] **Test city growth**
  - Test: city with net food > 0 accumulates food each turn
  - Test: city reaches growth threshold, population increases by 1, food stockpile reduced
  - Test: after growth, city works one more tile
  - Test: city with net food < 0 (e.g., desert with high population) eventually starves
  - Test: population cannot drop below 1 from starvation
  - Test: growth is deterministic across replay
  - AC: All pass
  - Commit: 69546df

### 6.8 — Production: building units
- [x] **Add production commands and events to protocol**
  - `Command::SetProduction { city_id: CityId, item: ProductionItem }`
  - `Event::ProductionSet { city_id: CityId, item_name: String, cost: i32 }`
  - `Event::ProductionComplete { city_id: CityId, item: ProductionItem }`
  - `Event::UnitProduced { city_id: CityId, unit_id: UnitId, unit_type: String, at: TileCoord }`
  - AC: Types compile and serialize
  - Commit: 69546df

- [x] **Implement set production command handler**
  - Validate: city exists, player owns it
  - Validate: production item is valid (unit type exists, fire `on_can_produce` hook for mod-level checks)
  - Set `producing[idx]` and `production_cost[idx]` (looked up from UnitType cost)
  - Do NOT reset `shield_stockpile` (Civ3 preserves partial production, but caps overflow — implement the cap later)
  - Return `ProductionSet` event
  - AC: City's production is set. Subsequent turns accumulate shields toward it.
  - Commit: 69546df

- [x] **Write `mods/base/production.lua`**
  - Register `on_can_produce` hook:
    - Check if the city's owner has the required tech (placeholder: always allow for now, since tech isn't implemented)
    - Check civ-specific units: `requires_civ` field on UnitType
    - Set `ctx.blocked = true` with reason if not allowed
  - Register `on_city_process_production` hook:
    - `shield_stockpile += shields_per_turn`
    - If `shield_stockpile >= production_cost`:
      - Set `ctx.production_complete = true`
      - Set `ctx.overflow = shield_stockpile - production_cost` (for next item)
  - AC: File loads without error
  - Commit: 69546df

- [x] **Update `mods/base/mod.lua` to require production.lua**
  - AC: Production hooks are active
  - Commit: 69546df

- [x] **Wire production processing into turn lifecycle**
  - After food processing, for each city: fire `on_city_process_production` hook
  - If `ctx.production_complete` is true:
    - If producing a unit: spawn the unit at the city's tile, emit `UnitProduced` event
    - Set `shield_stockpile` to overflow amount
    - Clear `producing` (city needs a new production order)
    - Fire `on_production_complete` hook (mods can auto-select next production, etc.)
    - Emit `ProductionComplete` event
  - AC: City accumulates shields and eventually produces a unit
  - Depends on: 6.7 (turn lifecycle ordering)
  - Commit: 69546df

- [x] **Test unit production**
  - Test: city set to produce warriors (cost 10). With 2 shields/turn, warrior appears after 5 turns.
  - Test: produced unit appears at city's tile with full HP and movement
  - Test: shield stockpile resets (with overflow) after completion
  - Test: city with no production set accumulates no shields (or stockpiles — decide and document)
  - Test: producing a unit type with `requires_civ` set to a different civ is blocked
  - AC: All pass
  - Commit: 69546df

- [x] **Test production + growth interaction**
  - Test: city grows AND produces in the same turn (food processed before production)
  - Test: growing city reassigns tiles, potentially increasing shields_per_turn, which is reflected in subsequent turns
  - AC: All pass
  - Commit: 69546df

### 6.9 — City visibility
- [x] **Cities provide visibility**
  - A city provides sight range to its owner (sight range 2, like a unit on a hill)
  - When a city is founded, recalculate visibility for the owner
  - Cities are always visible — they don't need to "move" to update fog of war, but they do need to be included in the visibility source list
  - AC: Founding a city reveals tiles around it
  - Commit: 06474ee

- [x] **Refactor visibility calculation to support multiple source types**
  - Currently visibility is computed from unit positions. Generalize:
    - Visibility sources: units (sight range from unit type or default) + cities (sight range 2)
    - `World::recalculate_visibility(player)` iterates all sources for that player
  - AC: Visibility is the union of all unit sight ranges and all city sight ranges. Existing unit visibility tests still pass.
  - Commit: 06474ee

- [x] **Test city visibility**
  - Test: founding a city makes tiles within range 2 visible
  - Test: destroying all units near a city — city still provides visibility
  - Test: city visibility combines with unit visibility correctly
  - AC: All pass
  - Commit: 06474ee

### 6.10 — City in combat (basic)
- [x] **Cities as defensive positions**
  - Units in a city tile get a defense bonus. Register `on_pre_combat` hook in base mod:
    - If defender is on a city tile, apply +50% defense bonus (Civ3 standard for a city without walls)
  - Fire `on_city_tile_defense` hook so mods can add building-based bonuses later (walls, etc.)
  - AC: Defending in a city gives +50% defense
  - Commit: fd92eb1

- [x] **City capture**
  - When all defending units on a city tile are destroyed and an enemy unit moves in:
    - Fire `on_city_captured` hook with `{city_id, old_owner, new_owner, capturing_unit}`
    - Default behavior (base mod): transfer city ownership, population reduced by 1 (minimum 1)
    - Alternative (base mod hook, lower priority): if capturing unit has no units left, city is razed (destroyed)
  - Emit `Event::CityCaptured { city_id, old_owner, new_owner }` or `Event::CityRazed { city_id, position }`
  - Recalculate tile ownership, fog of war for both players
  - AC: Attacking into undefended city transfers ownership. Population drops by 1.
  - Commit: fd92eb1

- [x] **Test city defense and capture**
  - Test: warrior defending in city has higher effective defense than on open grassland
  - Test: enemy warrior defeats city defender and captures city — city changes owner, population reduced
  - Test: capturing player can see tiles in city radius
  - Test: old owner loses visibility from that city
  - Test: city capture events are correct and include both old and new owner
  - AC: All pass
  - Commit: fd92eb1

### 6.11 — City names
- [x] **Write `mods/base/city_names.lua`**
  - Define per-civilization city name lists (at minimum for a "default" civ):
    ```lua
    CITY_NAMES = {
        default = {"Alexandria", "Byzantium", "Carthage", "Damascus", "Eridu", "Florence", "Gao", "Heliopolis", "Isin", "Jerusalem", "Lagos", "Memphis", "Nara", "Olympia", "Persepolis", "Qarth", "Rome", "Susa", "Thebes", "Uruk", "Venice", "Waset", "Xian", "Yerevan", "Zara"},
    }
    ```
  - Register a helper function `CityNames.next(civ_name)` that returns the next unused name for that civilization
  - Track which names have been used in a Lua-side table
  - AC: File loads. Calling `CityNames.next("default")` returns sequential names.
  - Commit: ___

- [x] **Update `mods/base/mod.lua` to require city_names.lua**
  - AC: City names are available
  - Commit: ___

### 6.12 — Lua API: City access
- [x] **Create `oc3_core/src/scripting/api_city.rs`**
  - `City.get(city_id, attr)` — read: name, owner, x, y, population, food_stockpile, shields_per_turn, producing, etc.
  - `City.set(city_id, attr, value)` — write mutable fields
  - `City.get_worked_tiles(city_id)` — returns array of {x, y} tables
  - `City.cities_for_player(player_id)` — returns array of city IDs for a player
  - Register in Lua globals as `City` table
  - AC: Can read and write city attributes from Lua
  - Depends on: 6.1
  - Commit: ___

- [x] **Test City Lua API**
  - Found a city from Rust, read its population from Lua — returns 1
  - Set population from Lua to 5, verify from Rust
  - `City.cities_for_player` returns correct cities
  - Invalid city ID returns nil
  - AC: All pass
  - Commit: ___

### 6.13 — Update headless AI
- [x] **Teach AI to found cities**
  - If the AI controls a settler and there's no city within 4 tiles, found a city
  - If no settlers exist and a city has no production set, produce a warrior (or settler if the AI has fewer than 3 cities)
  - AC: AI founds cities and produces units in headless games
  - Commit: ___

- [x] **Teach AI to set production**
  - On `ProductionComplete` or when a city has no production set: choose what to build
  - Simple heuristic: if fewer than 3 military units, build warriors. If fewer than 3 cities, build settlers. Otherwise, build warriors.
  - AC: AI cities produce units continuously
  - Commit: ___

- [x] **Test AI plays a full game with cities**
  - Run a headless game for 200 turns with 2 AI players
  - Assert: at least 1 city was founded by each player
  - Assert: at least 1 unit was produced by a city
  - Assert: no panics, no infinite loops
  - AC: Test passes
  - Commit: ___

### 6.14 — ASCII display update
- [x] **Update ASCII map printer to show cities**
  - Cities displayed as `^` on the map with the player's color
  - All tiles within a city's radius get a background color indicating ownership (the lighter ANSI version of the player's color, eg bright red, bright blue). This also requires player colors to be restricted to the normal colors for now.
  - City info line shows: name, owner, population, producing
  - Example: Alexandria (P0, pop 3, building Warrior 7/10)
  - AC: Headless output clearly shows cities with relevant info
  - Commit: ___

### 6.15 — Deterministic replay with cities
- [x] **Verify replay determinism with cities**
  - Play a game with city founding, growth, and production for 50 turns
  - Replay from command log
  - Assert: all city populations, food stockpiles, shield stockpiles, and unit positions match
  - AC: Test passes — city processing is fully deterministic
  - Commit: ___

### 6.16 — Serialization with cities
- [ ] **Verify save/load round-trip with cities**
  - Create a game with cities at various growth stages and production states
  - Serialize the full World (including CityStore, worked tiles, tile ownership)
  - Deserialize and verify all city state matches
  - Also verify: `worked_by` in TileStore, `owner` in TileStore are preserved
  - AC: Test passes
  - Commit: ___

### Phase 6 Exit Criteria
- [ ] All Phase 0–6 tests pass
- [ ] Settlers found cities. The settler is consumed.
- [ ] Cities work tiles based on population. Tile yields are defined in Lua.
- [ ] Cities grow from food surplus. Growth thresholds defined in Lua.
- [ ] Cities produce units from shield accumulation. Production rules in Lua.
- [ ] City defense bonus works (+50% for units in city)
- [ ] City capture transfers ownership and reduces population
- [ ] Cities provide visibility (fog of war)
- [ ] Two adjacent cities don't double-work overlapping tiles
- [ ] AI founds cities, sets production, and builds units
- [ ] Headless game runs 200+ turns with city mechanics, no panics
- [ ] Deterministic replay preserves city state exactly
- [ ] Save/load round-trip preserves all city and tile ownership data
- [ ] `cargo clippy --workspace -- -D warnings` clean
- [ ] At this point, the game has two major pillars: military (movement + combat) and economy (cities + production). It feels like a real (minimal) Civ game.

## Notes for Future Phases

After Phase 6, the next priorities are:
- **Phase 7**: Multi-tile pathfinding (A*)
- **Phase 8**: Desktop rendering with wgpu

These phases will be planned in the same checklist format once Phases 0–5 are complete and lessons are incorporated.

---

## Checklist Maintenance Rules

1. **When you complete a task**: Check the box, write the short commit hash next to "Commit: ___"
2. **When you discover a missing task**: Add it with `[ADDED]` tag, place it in logical order
3. **When a task needs to change**: Don't delete — strike it out and add the replacement with `[REVISED]` tag
4. **When a task is blocked**: Add a note with `[BLOCKED: reason]`
5. **Phase exit criteria**: ALL must be checked before starting the next phase. No exceptions.
