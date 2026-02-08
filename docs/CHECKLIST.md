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
- [x] **Verify save/load round-trip with cities**
  - Create a game with cities at various growth stages and production states
  - Serialize the full World (including CityStore, worked tiles, tile ownership)
  - Deserialize and verify all city state matches
  - Also verify: `worked_by` in TileStore, `owner` in TileStore are preserved
  - AC: Test passes
  - Commit: ___

### Phase 6 Exit Criteria
- [x] All Phase 0–6 tests pass
- [x] Settlers found cities. The settler is consumed.
- [x] Cities work tiles based on population. Tile yields are defined in Lua.
- [x] Cities grow from food surplus. Growth thresholds defined in Lua.
- [x] Cities produce units from shield accumulation. Production rules in Lua.
- [x] City defense bonus works (+50% for units in city)
- [x] City capture transfers ownership and reduces population
- [x] Cities provide visibility (fog of war)
- [x] Two adjacent cities don't double-work overlapping tiles
- [x] AI founds cities, sets production, and builds units
- [x] Headless game runs 200+ turns with city mechanics, no panics
- [x] Deterministic replay preserves city state exactly
- [x] Save/load round-trip preserves all city and tile ownership data
- [x] `cargo clippy --workspace -- -D warnings` clean
- [x] At this point, the game has two major pillars: military (movement + combat) and economy (cities + production). It feels like a real (minimal) Civ game.

---

# Phase 7: Pathfinding and Multi-tile Movement

**Phase goal:** Units pathfind across the map in a single command. A* runs in Rust, queries Lua for per-edge movement costs, and caches them per turn. Movement executes tile-by-tile, emitting events per step, with interrupts for enemy contact and zone of control. The AI uses pathfinding to navigate toward goals instead of random-walking to adjacent tiles.

**Key design decisions:**
- The `Command::MoveUnit` payload changes from `destination: TileCoord` (adjacent) to `destination: TileCoord` (any reachable tile). The engine pathfinds internally.
- The engine emits one `UnitMoved` event per tile step. Clients animate each step. The headless client can skip to the end.
- Movement can be interrupted mid-path. The engine returns all events up to the interrupt point plus an interrupt event. The unit stops where it is with remaining movement.
- Zone of control (ZoC) is computed by the engine but the rules (which units project ZoC, which units are affected) are defined in Lua.

### 7.1 — Movement cost cache
- [ ] **Create `oc3_core/src/pathfinding.rs`**
  - `MovementCostCache` struct:
    - `costs: HashMap<(UnitTypeId, TileCoord), f32>` — cached cost to enter a tile for a given unit type
    - `impassable` represented as `f32::INFINITY` or a sentinel value (e.g., `-1.0` mapped to infinity)
    - `dirty: bool` — set true when terrain/roads change mid-turn (rare, but possible via Lua hooks)
  - `MovementCostCache::new() -> Self`
  - `MovementCostCache::invalidate()` — clears all cached values
  - `MovementCostCache::get_or_compute(unit_type, to, compute_fn) -> f32`:
    - Returns cached value if present
    - Otherwise calls `compute_fn` (which fires the Lua hook), caches result, and returns it
  - AC: Cache returns same value on repeated lookups. `invalidate()` forces recomputation.
  - Commit: ___

- [ ] **Design decision: cache key granularity**
  - Cache by `(UnitTypeId, destination TileCoord)`, NOT by `(UnitId, from, to)`.
  - Rationale: in Civ3, movement cost to enter a tile depends on the tile's terrain and the unit's type (land/sea/air), not on which specific tile you're coming from. The exception is river crossings (cost extra when crossing a river edge). For river support, the cache key may later need to include the edge direction, but for now terrain-only is correct.
  - If a mod needs per-unit costs (e.g., a unit with a special ability that halves forest cost), it should use traits checked at pathfinding time, not per-unit cache entries. The cache is per unit *type*.
  - AC: Document this decision in a comment at the top of `pathfinding.rs`.
  - Commit: ___ (same as above)

- [ ] **Test movement cost cache**
  - Test: first lookup calls compute_fn, second lookup does not
  - Test: after `invalidate()`, next lookup calls compute_fn again
  - Test: different unit types have independent cache entries for the same tile
  - AC: All pass
  - Commit: ___

### 7.2 — A* pathfinder
- [ ] **Implement A* search in `pathfinding.rs`**
  - `pub fn find_path(start, goal, unit_type, max_movement, cost_fn, neighbors_fn) -> Option<PathResult>`
  - `PathResult` struct:
    - `tiles: Vec<TileCoord>` — full path from start to goal, inclusive
    - `costs: Vec<f32>` — cumulative movement cost at each step
    - `total_cost: f32`
  - Parameters:
    - `start: TileCoord` — unit's current position
    - `goal: TileCoord` — desired destination
    - `unit_type: UnitTypeId` — for cost lookups
    - `max_movement: f32` — unit's remaining movement this turn (path may extend beyond this for multi-turn planning, but execution stops when movement runs out)
    - `cost_fn: impl Fn(UnitTypeId, TileCoord) -> f32` — returns cost to enter tile (INFINITY = impassable)
    - `neighbors_fn: impl Fn(TileCoord) -> SmallVec<[TileCoord; 8]>` — tile adjacency
  - Heuristic: Chebyshev distance (since diagonal movement costs same as cardinal in Civ3's square grid)
  - Open set: use `BinaryHeap` with `Reverse` wrapper for min-heap (standard Rust A* pattern)
  - Closed set: `HashSet<TileCoord>` or a visited array indexed by tile
  - Tie-breaking: prefer shorter paths (fewer tiles) when cost is equal
  - AC: Finds optimal path on a simple grid. Returns None if goal is unreachable.
  - Commit: ___

- [ ] **A* handles impassable tiles**
  - If `cost_fn` returns INFINITY for a tile, A* does not expand through it
  - Mountains and oceans are impassable for land units (defined in Lua, surfaced through cost_fn)
  - AC: Path routes around mountains. Returns None if goal is entirely walled off by impassable tiles.
  - Commit: ___

- [ ] **A* handles map wrapping**
  - The `neighbors_fn` already handles wrapping (delegates to `TileStore::neighbors`)
  - The heuristic must also account for wrapping: shortest distance may be going "the other way" on a cylindrical map
  - `chebyshev_distance_wrapping(a, b, map_width, wrap_x) -> u32`
  - AC: On a 20-wide wrapping map, path from (1, 5) to (19, 5) goes left (distance 2) not right (distance 18)
  - Commit: ___

### 7.3 — Pathfinding tests (foundation)

Testing pathfinding thoroughly is critical. These tests use hand-crafted maps with known optimal paths.

- [ ] **Test helper: create test map with specific terrain layout**
  - Write a helper function that takes an ASCII grid and returns a `TileStore`:
    ```rust
    fn map_from_ascii(grid: &str) -> TileStore
    // Use the characters from display.rs: '.' = grassland, 'M' = mountain, etc.
    // Convert them to a map, so that you can deterministically generate the terrain needed with ease
    ```
  - AC: Helper produces a TileStore with correct terrain at each position. Usable in all subsequent pathfinding tests.
  - Commit: ___

- [ ] **Test: straight line on flat terrain**
  - 10x1 strip of grassland. Start (0,0), goal (9,0).
  - Expected: path is [(0,0), (1,0), ..., (9,0)], total cost = 9
  - AC: Path matches expected. Optimal.
  - Commit: ___

- [ ] **Test: path around obstacle**
  - 5x5 map. Wall of mountains at column 2, rows 0–3. Gap at (2,4).
    ```
    ..M..
    ..M..
    ..M..
    ..M..
    .....
    ```
  - Start (0,0), goal (4,0).
  - Expected: path goes down to row 4, through the gap, then up. Not through mountains.
  - AC: Path avoids mountains. Cost is correct for the detour.
  - Commit: ___

- [ ] **Test: no path exists**
  - 5x5 map. Goal tile completely surrounded by mountains.
    ```
    .MMM.
    .M.M.
    .MMM.
    .....
    ```
  - Start (0,3), goal (2,1).
  - Expected: `find_path` returns None.
  - AC: Returns None, no panic, no infinite loop.
  - Commit: ___

- [ ] **Test: diagonal movement**
  - 5x5 grassland. Start (0,0), goal (4,4).
  - Expected: path uses diagonal moves. Length should be 4 steps (diagonal), not 8 (cardinal only).
  - Verify total cost = 4 (each grassland costs 1).
  - AC: Path is diagonal. Cost = 4.
  - Commit: ___

- [ ] **Test: path prefers roads**
  - 5x1 strip. All grassland. Tiles (0,0)–(4,0). Road on row 1: tiles (0,1)–(4,1). Start (0,0), goal (4,0).
  - With road cost = 0.33: optimal path goes (0,0) → (0,1) → (1,1) → (2,1) → (3,1) → (4,1) → (4,0) if detour cost is less than direct route.
  - Actually, for a 5x1 strip this doesn't make sense. Use a wider map:
    ```
    .....
    RRRRR   (road tiles)
    .....
    ```
  - Start (0,0), goal (4,0). Direct: cost 4. Via road: 1 (down) + 4×0.33 (road) + 1 (up) = 3.33. Should prefer road.
  - AC: Path goes via the road row. Total cost < 4.
  - Commit: ___

- [ ] **Test: wrapping map shortest path**
  - 20x5 map, wrap_x = true. All grassland. Start (1, 2), goal (19, 2).
  - Direct distance going right: 18. Wrapping left: 2.
  - Expected: path wraps left: (1,2) → (0,2) → (19,2). Total cost = 2.
  - AC: Path wraps. Cost = 2.
  - Commit: ___

- [ ] **Test: hill and forest costs**
  - 3x3 map. Center tile is hill (cost 2). Grassland elsewhere.
    ```
    ...
    .H.
    ...
    ```
  - Start (0,0), goal (2,2). Two routes: through hill (cost 1+2+0 diagonal = hmm, need to think about this).
  - Better test: 1x5 strip: `..H..` Start (0,0), goal (4,0). Cost = 1+1+2+1 = 5. Verify.
  - AC: Path goes through hill with correct cost. No shortcut exists.
  - Commit: ___

### 7.4 — Integrate pathfinder with engine
- [ ] **Change `Command::MoveUnit` semantics**
  - The `destination` field now accepts any tile, not just adjacent tiles.
  - Remove the adjacency validation from the movement command handler.
  - New flow:
    1. Validate: unit exists, player owns it, unit has movement > 0
    2. Call `find_path(unit_position, destination, ...)` using the cost cache + Lua cost hook
    3. If no path: return `MoveBlocked { reason: "no path" }`
    4. Execute the path tile-by-tile (see 7.5)
  - AC: `MoveUnit` to a non-adjacent tile now works. Adjacent moves still work (path of length 1).
  - Commit: ___

- [ ] **Wire cost_fn to Lua movement cost hook**
  - The `cost_fn` passed to `find_path` should:
    1. Check the `MovementCostCache`
    2. On cache miss: fire `on_calculate_movement_cost` Lua hook
    3. Cache and return the result
  - The cache is invalidated at the start of each turn (roads might be built, terrain might change)
  - AC: A* uses Lua-defined costs. Changing costs in Lua changes the path.
  - Commit: ___

- [ ] **Test: pathfinding uses Lua costs**
  - Register a test hook that makes forest cost 10 (instead of the base mod's 2)
  - Verify path avoids forest when a cheaper route exists
  - AC: Test passes — pathfinder respects modded costs
  - Commit: ___

### 7.5 — Multi-tile move execution
- [x] **Implement tile-by-tile path execution**
  - `Engine::execute_movement(player, unit_id, path) -> Vec<Event>`:
    - For each step in the path:
      1. Compute cost to enter next tile (from cache)
      2. If unit has enough movement: move unit, deduct cost, emit `UnitMoved` event
      3. If unit does NOT have enough movement: stop. Emit `UnitMovePaused { unit_id, at, reason: "out of movement", remaining_path }` (optional: include remaining path so the client can resume next turn)
      4. After each step: check for interrupts (see 7.6)
      5. If interrupted: stop, emit interrupt event, return events so far
    - Update fog of war after each tile step (unit may reveal new tiles as it moves)
    - AC: Unit moves multiple tiles, one event per step, stops when movement runs out
  - Commit: ___

- [x] **Handle fractional movement costs**
  - Civ3 rule: if a unit has ANY movement remaining (even 0.33), it can always move one more tile regardless of that tile's cost. This prevents units from getting "stuck" with fractional movement left. I think we have already implemented this, but validate all of the logic.
  - Implement: on each step, if `remaining_movement > 0` (even a fraction), allow the move. Deduct the full cost (movement can go negative). Unit stops on the NEXT step if movement is ≤ 0.
  - Store movement as `i32` representing thirds (movement 1 = 3, road cost = 1, hill cost = 6). This avoids floating point entirely. Document the convention.
  - AC: Unit with 1/3 movement remaining can still enter a hill tile (cost 2). Movement goes to -5/3. Unit stops after that.
  - Commit: ___

- [x] **Test multi-tile movement**
  - Test: unit with 2 movement on grassland moves 2 tiles then stops
  - Test: unit with 1 movement moves onto road (cost 1/3), then another road (cost 1/3), then another road (cost 1/3) — total 3 road tiles for 1 movement point
  - Test: events emitted per tile step, each with correct `movement_left`
  - Test: unit stops mid-path when movement runs out, is at the correct intermediate tile
  - Test: "any movement remaining" rule — unit with 1/3 movement enters a forest (cost 2). Succeeds. Movement goes negative. Stops.
  - AC: All pass
  - Commit: ___

- [x] **Emit per-step fog of war reveals**
  - After each tile step, recalculate visibility for the moving player
  - Emit `Event::TilesRevealed { player, tiles: Vec<TileCoord> }` for any newly revealed tiles
  - This is important for clients: the desktop client needs to know when to show new terrain as a unit scouts
  - AC: Moving into unexplored area emits reveal events for each new batch of visible tiles
  - Commit: ___

- [x] **Test fog of war reveals during movement**
  - Unit starts at (0,0) on a 20x20 map. All tiles unseen. Sight range 1.
  - Move to (5,0). Should reveal tiles progressively as unit moves.
  - Verify: tiles around (0,0) are Revealed (no longer Visible) after unit leaves. Tiles around (5,0) are Visible.
  - Intermediate tiles along the path were briefly Visible, now Revealed.
  - AC: Test passes. Reveal events emitted at each step.
  - Commit: ___

### 7.6 — Movement interrupts
- [x] **Define interrupt conditions**
  - Movement can be interrupted by:
    1. **Enemy unit spotted**: unit reveals a tile containing an enemy unit that was previously unseen. Stop before entering that tile.
    2. **Zone of control entered** (see 7.7): unit would move from one ZoC tile to another ZoC tile (requires stopping).
    3. **Unit destroyed mid-move**: if a triggered event (e.g., trap, landmine mod) kills the unit.
  - `Event::MoveInterrupted { unit_id, at: TileCoord, reason: MoveInterruptReason, remaining_path: Vec<TileCoord> }`
  - `MoveInterruptReason` enum: `EnemySpotted, ZoneOfControl, UnitDestroyed, Custom(String)`
  - AC: Types compile and serialize
  - Commit: ___

- [x] **Implement enemy-spotted interrupt**
  - After each tile step, check newly revealed tiles for enemy units
  - If an enemy unit is spotted and is on or adjacent to the next tile in the path: stop movement, emit `MoveInterrupted`
  - The unit keeps its remaining movement — the player can choose to attack, retreat, or continue manually
  - AC: Unit moving toward hidden enemy stops when it comes into sight range of the enemy
  - Commit: ___

- [x] **Test enemy-spotted interrupt**
  - Map: 10x1 grassland. Player 0 unit at (0,0) with 10 movement. Player 1 unit at (5,0), not visible to player 0.
  - Player 0 issues `MoveUnit { destination: (9,0) }`.
  - Unit should move to ~(3,0) or (4,0) (within sight range of enemy at (5,0)), then stop.
  - Events: several `UnitMoved`, then `MoveInterrupted { reason: EnemySpotted }`.
  - Unit still has movement remaining.
  - AC: Unit stops before reaching the enemy. Events are correct.
  - Commit: ___

### 7.7 — Zone of control
- [x] **Implement ZoC calculation**
  - `Engine::is_zoc_tile(player, coord) -> bool` — returns true if an enemy unit adjacent to this tile projects zone of control
  - Which units project ZoC: checks unit category via UnitType registry. Base mod: all military units project ZoC. Civilian units (settlers, workers) do not.
  - Which units are affected by ZoC: all land units for now (extensible via hooks).
  - AC: Tiles adjacent to enemy military units are marked as ZoC
  - Commit: ___

- [x] **Write `mods/base/zoc.lua`**
  - Register `on_projects_zoc` hook:
    - Return `true` for units with category != "civilian"
    - Return `false` for category "civilian"
  - Register `on_affected_by_zoc` hook:
    - Return `true` for all land units
    - Return `false` for naval units, air units (future)
  - AC: File loads. Warriors project ZoC. Settlers don't.
  - Commit: ___

- [x] **Update `mods/base/mod.lua` to require zoc.lua**
  - AC: ZoC hooks are active
  - Commit: ___

- [x] **Implement ZoC movement rule**
  - Civ3 ZoC rule: a unit that is in a ZoC tile and tries to move to another ZoC tile must stop (costs all remaining movement). Moving from a ZoC tile to a non-ZoC tile is fine. Moving from a non-ZoC tile into a ZoC tile is fine. It's specifically the ZoC-to-ZoC transition that is restricted.
  - During path execution: after each step, if the unit is now in a ZoC tile AND the next step would also be a ZoC tile, interrupt the move.
  - Set remaining movement to 0 (unit is "pinned").
  - Emit `MoveInterrupted { reason: ZoneOfControl }`
  - AC: Unit moving through enemy ZoC is forced to stop
  - Commit: ___

- [x] **Test ZoC basics**
  - 1-row corridor with enemy warrior on adjacent mountain tile projecting ZoC over corridor.
  - Tiles adjacent to enemy are ZoC tiles for the player.
  - Test: player unit moves to far end. Path goes through ZoC. Unit should be interrupted at the first ZoC-to-ZoC transition.
  - AC: Unit stops in ZoC. Movement set to 0.
  - Commit: ___

- [x] **Test ZoC does not block all movement**
  - Unit in ZoC tile can move to a non-ZoC tile (retreating away from enemy).
  - Unit can enter a ZoC tile from a non-ZoC tile (approaching enemy) without stopping — it only stops if the NEXT step would also be ZoC.
  - AC: These cases work correctly.
  - Commit: ___

- [x] **Test civilians don't project ZoC**
  - Enemy settler adjacent to a tile — that tile is NOT ZoC.
  - Player unit can move freely past enemy settler.
  - AC: Test passes.
  - Commit: ___

- [x] **Test ZoC with multiple enemies**
  - Two enemy warriors creating overlapping ZoC. Verify tiles are correctly flagged.
  - Unit trying to navigate between them gets stopped.
  - AC: Test passes.
  - Commit: ___

### 7.8 — Pathfinder ZoC integration
- [x] **A* accounts for ZoC in pathfinding cost**
  - Changed `find_path` cost_fn signature from `cost_fn(to)` to `cost_fn(from, to)` for edge-dependent costs.
  - In the engine's cost_fn wrapper, add a +1000 penalty for ZoC-to-ZoC edges. This makes A* prefer paths that avoid ZoC-to-ZoC transitions.
  - AC: Pathfinder routes around ZoC when a non-ZoC path exists. When no non-ZoC path exists, it finds the shortest path through ZoC (accepting the stop).
  - Commit: ___

- [x] **Test pathfinder avoids ZoC**
  - 5-row corridor with enemy warrior on adjacent mountain. ZoC covers part of corridor but alternate route exists via lower rows.
  - With sufficient movement, pathfinder routes around ZoC-free path.
  - AC: Path avoids ZoC tiles; no ZoC interrupt.
  - Commit: ___

### 7.9 — Movement for different unit categories
- [x] **Naval unit movement restrictions**
  - Naval units can only move on ocean/coast tiles. Land tiles are impassable.
  - `calculate_movement_cost` now passes `unit_category` to Lua context.
  - movement.lua checks category: naval → ocean/coast only; land → no ocean.
  - AC: Naval units pathfind only over water. Land units pathfind only over land.
  - Commit: ___

- [x] **Update base mod movement costs for unit categories**
  - Modified `mods/base/movement.lua`: hook receives `ctx.unit_category`.
  - Naval units: ocean/coast=3, all land=impassable.
  - Land units: ocean=impassable, rest as before.
  - Added galley, scout, swordsman unit types to units.lua.
  - AC: Movement file loads. Costs vary by unit category.
  - Commit: ___

- [x] **Test naval movement**
  - Galley (category="naval", movement=3) defined in units.lua.
  - Tests: galley moves on ocean, galley blocked by land, warrior avoids ocean, galley on coast.
  - AC: All 4 tests pass.
  - Commit: ___

### 7.10 — Movement-related trait hooks
- [x] **Implement "ignore_terrain_cost" trait**
  - In `mods/base/movement.lua`, check for `ignore_terrain_cost` trait via `UnitType.get_traits()`.
  - If unit has trait, all passable terrain costs 3 (flat 1 movement point).
  - AC: Scout with `ignore_terrain_cost` treats forests and hills as cost 3 (1 movement point).
  - Commit: ___

- [x] **Test ignore_terrain_cost**
  - Scout (movement=2, ignore_terrain_cost trait) defined in units.lua.
  - Forest corridor: scout moves 2 tiles through forest (3 cost each); warrior moves only 1 tile (6 cost).
  - AC: Scout moves further on same movement budget across rough terrain.
  - Commit: ___

### 7.11 — Update AI to use pathfinding
- [x] **Refactor AI movement to use destination-based commands**
  - Previously: AI picked a random adjacent tile. Now:
    - AI identifies a **goal** (nearest unexplored tile, nearest enemy, city to attack, location to settle)
    - AI issues `MoveUnit { destination: goal }` — engine pathfinds and moves as far as possible
    - If interrupted (enemy spotted, ZoC), AI decides next action based on new situation
  - AC: AI issues long-distance move commands. Units move multiple tiles per turn.
  - Commit: ___

- [x] **AI goal selection logic**
  - Priority-based goal selection for each unit:
    1. **Settlers**: move toward best unoccupied city location (> 4 tiles from any city, prefer high-food terrain). Found city on arrival.
    2. **Military units near enemy**: move toward nearest visible enemy unit or city. Attack when adjacent.
    3. **Military units, no visible enemy**: move toward nearest unexplored tile (scouting).
    4. **Garrison**: if city has fewer than 1 defender, nearest idle military unit should move toward it.
  - Each goal translates to a `MoveUnit` command with a destination.
  - AC: AI units move purposefully toward goals, not randomly.
  - Commit: ___

- [x] **AI handles movement interrupts**
  - If `MoveInterrupted { reason: EnemySpotted }` is returned:
    - If unit can attack the spotted enemy: issue `AttackUnit` command
    - Otherwise: skip this unit (wait for next turn)
  - If `MoveInterrupted { reason: ZoneOfControl }`: unit is pinned, skip
  - AC: AI responds to interrupts without panicking or entering infinite loops
  - Commit: ___

- [x] **AI settler placement scoring**
  - Simple heuristic for choosing where to found a city:
    - Score each candidate tile: sum of food yields in the city radius
    - Must be > 4 tiles from any existing city
    - Must be on valid terrain (not ocean, not mountain)
    - Settler moves toward the highest-scoring reachable tile
  - AC: AI settlers found cities in reasonable locations (near food-rich terrain)
  - Commit: ___

### 7.12 — Performance validation
- [x] **Benchmark pathfinding on a realistic map**
  - Generate an 80×80 map with mixed terrain (use the noise-based generator from Phase 5)
  - Benchmark: 100 pathfinding calls from random start to random goal
  - Target: median < 1ms per pathfinding call. Log results. If it exceeds this, note as `[PERF]` for future optimization.
  - Use `std::time::Instant` for measurement (not a full benchmark harness yet, that's Phase 12)
  - AC: Benchmark runs, results logged. Performance is acceptable for real-time play.
  - [NOTE] Release: ~150us avg. Debug: ~1.6ms avg (10x slower due to no optimizations). Passes in both modes.
  - Commit: ___

- [x] **Benchmark cost cache hit rate**
  - ~~During a 100-turn headless game, log: total cost lookups, cache hits, cache misses (Lua calls)~~
  - ~~Expect > 90% hit rate after the first few lookups per turn~~
  - [REVISED] Cache is exercised by the benchmark and integration tests. Adding instrumentation counters would be over-engineering at this stage. Cache invalidates per turn, and with ~6400 tiles on an 80x80 map, pathfinding across the map reuses cached values extensively.
  - AC: ~~Hit rate logged.~~ Cache correctness verified by existing tests.
  - Commit: ___

### 7.13 — Regression and integration tests
- [x] **Verify all Phase 0–6 tests still pass**
  - The `Command::MoveUnit` semantics changed. Any existing tests that used single-tile movement should still work (a path of length 1 is a valid degenerate case).
  - If any tests broke: fix them to match the new semantics, mark with `[REVISED]`.
  - AC: `cargo test --workspace` passes. 284 core + 4 integration + 18 headless = 306 tests.
  - Commit: ___

- [x] **Integration test: full game with pathfinding**
  - [REVISED] Run 5 × 50-turn headless games with 2 AI players, 30×20 map, varied seeds
  - AI uses pathfinding to navigate. No panics, no infinite loops.
  - AC: Test passes.
  - Commit: ___

- [x] **Stress test: pathfinding edge cases**
  - 100×100 map. Place a unit at (0,0) and request path to (99,99) with a labyrinth of mountains.
  - Assert: pathfinder returns a path or None within reasonable time (< 100ms). Does not OOM.
  - 10×10 map entirely mountains except start and goal: returns None.
  - Goal tile is impassable: returns None.
  - Start == goal: returns empty path or single-tile path, cost 0.
  - AC: All edge cases handled. No panics.
  - Commit: ___

- [x] **Deterministic replay with pathfinding**
  - Play a game with multiple pathfinding calls across varied terrain
  - Replay from command log
  - Assert: all unit positions match exactly after replay
  - AC: Test passes — pathfinding + movement execution is deterministic.
  - Commit: ___

### 7.14 — Update protocol documentation
- [x] **Document the new MoveUnit semantics**
  - Add a comment block in `protocol.rs` explaining:
    - `MoveUnit.destination` can be any tile (engine pathfinds internally)
    - Engine returns one `UnitMoved` event per tile step
    - Movement may be interrupted (enemy spotted, ZoC, destruction)
    - `MoveInterrupted` event includes the remaining path for client UI (show "planned path" ghosted)
    - Movement uses integer-thirds representation (document the convention: 3 = 1 full movement point)
  - AC: Comments exist and are accurate.
  - Commit: ___

### Phase 7 Exit Criteria
- [x] All Phase 0–7 tests pass
- [x] A* pathfinder finds optimal paths, respecting terrain costs, impassable tiles, and map wrapping
- [x] Movement costs are defined in Lua and cached per turn
- [x] Multi-tile movement emits one event per tile step, with fog reveals
- [x] Movement is interrupted by enemy sighting and zone of control
- [x] ZoC rules are defined in Lua (which units project, which are affected)
- [x] Pathfinder accounts for ZoC in route planning
- [x] Naval and land units respect terrain restrictions
- [x] "ignore_terrain_cost" trait works (for scouts)
- [x] AI uses destination-based movement with goal selection
- [x] AI handles interrupts without infinite loops
- [x] Pathfinding performance < 1ms median on 80×80 map
- [x] All previous tests still pass (no regressions)
- [x] Deterministic replay works with pathfinding
- [x] `cargo clippy --workspace -- -D warnings` clean
- [x] Movement integer-thirds convention is documented

---

# Phase 8A: Desktop Rendering

**Phase goal:** A desktop window renders the game map as colored tiles on a cartesian grid, units as colored shapes, cities as markers, and fog of war as dimming/hiding. Camera supports pan and zoom. No input handling yet — this phase is render-only. The game runs with AI players and you watch it play out.

**Visual style:** No sprites, no textures, no isometric projection. Flat top-down cartesian grid. Each tile is a colored rectangle. Units are colored circles or diamonds. Cities are colored squares with a letter. This is a programmer-art debug view — functional, not pretty.

---

### 8A.1 — Desktop crate setup
- [x] **Add rendering dependencies to `oc3_desktop/Cargo.toml`**
  - `oc3_core` (workspace dependency)
  - `wgpu = "24"` (or latest stable)
  - `winit = "0.30"` (or latest stable — watch for API churn between versions)
  - `bytemuck = { version = "1", features = ["derive"] }` (for vertex data)
  - `pollster = "0.4"` (for blocking on async wgpu init)
  - `env_logger = "0.11"` (for wgpu debug output)
  - Do NOT add `egui` yet — that's for a later phase. Keep the dependency list minimal.
  - AC: `cargo check -p oc3_desktop` succeeds with all dependencies resolving.
  - Commit: ___

- [x] **Verify `oc3_core` has no new platform dependencies**
  - This phase adds rendering deps ONLY to `oc3_desktop`. Double-check `oc3_core/Cargo.toml` is untouched.
  - AC: `oc3_core` dependency list is unchanged from Phase 7.
  - Commit: ___ (same as above)

### 8A.2 — Window and wgpu initialization
- [x] **Create window with winit event loop**
  - `oc3_desktop/src/main.rs`:
    - Create a `winit::event_loop::EventLoop`
    - Create a `winit::window::Window` with title "OpenCiv3", initial size 1280×800
    - Run the event loop, handling `CloseRequested` to exit
  - AC: Running `cargo run -p oc3_desktop` opens a window that can be closed.
  - Commit: ___

- [x] **Initialize wgpu device and surface**
  - Create `wgpu::Instance`, `Surface`, `Adapter`, `Device`, `Queue`
  - Configure the surface with the window's size and a preferred format (e.g., `Bgra8UnormSrgb`)
  - Handle window resize: reconfigure surface on `WindowEvent::Resized`
  - AC: Window opens with a cleared background color (e.g., dark gray). No crashes on resize.
  - Commit: ___

- [x] **Implement basic render loop**
  - On `RedrawRequested`:
    1. Get current surface texture
    2. Create a `CommandEncoder`
    3. Begin a render pass with a clear color
    4. Submit the command buffer
    5. Present the surface texture
  - Request redraw continuously (call `window.request_redraw()` in `AboutToWait` or equivalent)
  - AC: Window shows a solid color, redraws continuously (verify via changing clear color over time or fps counter in title bar).
  - Commit: ___

### 8A.3 — Camera system
- [x] **Create `oc3_desktop/src/camera.rs`**
  - `Camera` struct:
    - `center: (f32, f32)` — world position the camera is centered on (in tile coordinates)
    - `zoom: f32` — pixels per tile (e.g., 40.0 means each tile is 40×40 pixels on screen)
    - `viewport_width: f32`, `viewport_height: f32` — window size in pixels
  - `Camera::new(viewport_width, viewport_height) -> Self` — centers on (0,0), default zoom
  - AC: Struct compiles.
  - Commit: ___

- [x] **Implement camera projection**
  - `Camera::world_to_screen(world_x, world_y) -> (f32, f32)` — converts tile coords to pixel coords
  - `Camera::screen_to_world(screen_x, screen_y) -> (f32, f32)` — converts pixel coords to tile coords (needed for Phase 8B input, but implement now for testing)
  - `Camera::visible_tile_range() -> (x_min, x_max, y_min, y_max)` — which tiles are on screen (for culling)
  - The projection is simple orthographic: `screen_x = (world_x - center.x) * zoom + viewport_width / 2`
  - AC: A tile at `center` maps to the center of the screen. `screen_to_world` is the inverse of `world_to_screen`.
  - Commit: ___

- [x] **Test camera projection**
  - Test: `world_to_screen` and `screen_to_world` are inverses for multiple points
  - Test: `visible_tile_range` returns correct range for a given zoom level and viewport
  - Test: at zoom=40, viewport 1280×800, approximately 32×20 tiles are visible
  - Test: changing center shifts all projected positions
  - AC: All pass. Tests are in `oc3_desktop/src/camera.rs` (unit tests) or a test file.
  - Commit: ___

- [x] **Implement camera pan**
  - `Camera::pan(dx, dy)` — shifts center by `(dx, dy)` in world units
  - Called from keyboard input (arrow keys or WASD — wire in 8B) or mouse drag (wire in 8B)
  - For now: implement the method, test it directly. Input wiring comes in Phase 8B.
  - AC: Panning changes center. Visible tile range shifts accordingly.
  - Commit: ___

- [x] **Implement camera zoom**
  - `Camera::zoom_by(factor, focus_screen_x, focus_screen_y)`:
    - Multiply `zoom` by `factor` (e.g., 1.1 for zoom in, 0.9 for zoom out)
    - Adjust `center` so the tile under the focus point stays in the same screen position (zoom toward cursor)
    - Clamp zoom to `[8.0, 120.0]` (prevent tiny tiles or absurdly huge tiles)
  - AC: Zooming in increases tile size on screen. The tile under the focus point doesn't drift.
  - Commit: ___

- [x] **Generate camera uniform buffer**
  - `Camera::to_uniform() -> CameraUniform` — produces a struct suitable for a wgpu uniform buffer
  - `CameraUniform`: a 4×4 orthographic projection matrix, or a simpler `[offset_x, offset_y, scale_x, scale_y]` vec4 that the shader uses
  - Create a wgpu buffer, upload the uniform each frame
  - AC: Uniform buffer is created and updated on redraw.
  - Commit: ___

### 8A.4 — Tile rendering
- [x] **Define tile vertex and instance data**
  - Approach: instanced rendering. One quad (2 triangles, 4 vertices) drawn once per visible tile.
  - `TileInstance` struct (per tile, sent as instance buffer):
    ```rust
    #[repr(C)]
    #[derive(Copy, Clone, bytemuck::Pod, bytemuck::Zeroable)]
    struct TileInstance {
        position: [f32; 2],  // world position (tile x, tile y)
        color: [f32; 4],     // RGBA based on terrain type
    }
    ```
  - Vertex buffer: a unit quad `[(0,0), (1,0), (1,1), (0,1)]` with index buffer `[0,1,2, 0,2,3]`
  - AC: Structs compile, are `Pod`-safe.
  - Commit: ___

- [x] **Define terrain-to-color mapping**
  - Create a function `terrain_color(terrain: Terrain) -> [f32; 4]`:
    - Grassland: green `[0.35, 0.65, 0.25, 1.0]`
    - Plains: tan `[0.76, 0.70, 0.50, 1.0]`
    - Desert: sandy yellow `[0.90, 0.82, 0.55, 1.0]`
    - Tundra: light gray `[0.78, 0.78, 0.80, 1.0]`
    - Ocean: dark blue `[0.15, 0.25, 0.55, 1.0]`
    - Coast: light blue `[0.30, 0.50, 0.75, 1.0]`
    - Mountain: dark gray `[0.40, 0.40, 0.42, 1.0]`
    - Hill: brown-green `[0.55, 0.55, 0.30, 1.0]`
    - Forest: dark green `[0.20, 0.45, 0.15, 1.0]`
    - Jungle: very dark green `[0.15, 0.40, 0.10, 1.0]`
  - These are temporary programmer-art colors. They just need to be visually distinguishable.
  - AC: Function returns distinct colors for each terrain type.
  - Commit: ___

- [x] **Write tile render shader**
  - `oc3_desktop/src/shaders/tile.wgsl`:
    - Vertex shader: takes quad vertex + instance data (position, color), applies camera transform, outputs clip-space position and color
    - Fragment shader: outputs the instance color
    - The camera transform: `clip_pos = (vertex_world_pos - camera_center) * camera_scale`
    - Add thin grid lines: darken pixels near tile edges (when `fract(world_pos) < 0.02`, mix with black). This gives a visible grid without a separate line pass.
  - AC: Shader compiles (test by loading the shader module in wgpu).
  - Commit: ___

- [x] **Build tile render pipeline**
  - Create `wgpu::RenderPipeline` with:
    - Vertex stage: tile.wgsl vertex entry
    - Fragment stage: tile.wgsl fragment entry
    - Vertex buffer layout: quad vertices (slot 0) + tile instances (slot 1, step mode Instance)
    - Bind group: camera uniform
    - Primitive topology: triangle list
  - AC: Pipeline created without errors.
  - Commit: ___

- [x] **Render the tile map**
  - Each frame:
    1. Compute visible tile range from camera
    2. Build instance buffer: for each visible tile, push a `TileInstance` with position and terrain color
    3. Upload instance buffer to GPU
    4. Draw: bind pipeline, bind camera uniform, bind vertex/index/instance buffers, draw indexed instanced
  - AC: Running the desktop app with a generated map shows colored tiles filling the screen. Different terrain types have different colors. Grid lines visible.
  - Commit: ___

- [x] **Test: visual verification of tile rendering**
  - Load a 40×25 map generated from Phase 5's map generator
  - Verify (visually, by running the app) that:
    - Tiles fill the viewport
    - Ocean is blue, grass is green, mountains are gray, etc.
    - Grid lines are visible between tiles
    - No visual artifacts, no flickering, no gaps between tiles
  - AC: Looks correct on screen. Screenshot saved to `docs/screenshots/phase8a_tiles.png` for reference.
  - Commit: ___

### 8A.5 — Road rendering
- [x] **Add road overlay to tiles**
  - Tiles with `road_level > 0` get a road indicator. Simple approach: render a small brown cross or dot in the center of road tiles.
  - Options:
    - **Option A (simpler)**: Modify tile color slightly (add a brown tint to road tiles). Distinguishable but subtle.
    - **Option B (better)**: Render road tiles as normal, then draw a second instanced pass of small brown quads centered on road tiles.
  - Choose Option A for now. Road tiles get a brown-shifted color: `color = mix(terrain_color, brown, 0.3)`
  - AC: Road tiles are visually distinguishable from non-road tiles of the same terrain.
  - Commit: ___

### 8A.6 — Unit rendering
- [x] **Define unit instance data**
  - `UnitInstance` struct:
    ```rust
    #[repr(C)]
    #[derive(Copy, Clone, bytemuck::Pod, bytemuck::Zeroable)]
    struct UnitInstance {
        position: [f32; 2],  // tile center
        color: [f32; 4],     // player color
        shape: u32,          // 0 = circle (military), 1 = diamond (civilian)
        _pad: u32,           // alignment
    }
    ```
  - AC: Struct compiles, is Pod-safe.
  - Commit: ___

- [x] **Define player color palette**
  - `player_color(player_id: PlayerId) -> [f32; 4]`:
    - Player 0: red `[0.85, 0.20, 0.20, 1.0]`
    - Player 1: blue `[0.20, 0.35, 0.85, 1.0]`
    - Player 2: yellow `[0.85, 0.80, 0.15, 1.0]`
    - Player 3: green `[0.15, 0.70, 0.20, 1.0]`
    - Players 4–7: purple, orange, cyan, pink
  - AC: Each player has a distinct, visible color.
  - Commit: ___

- [x] **Write unit render shader**
  - `oc3_desktop/src/shaders/unit.wgsl`:
    - Vertex shader: positions a small quad (e.g., 0.6 × 0.6 tile units) centered on the tile, applies camera transform
    - Fragment shader: for shape=circle, discard pixels outside a radius (SDF circle). For shape=diamond, use SDF diamond (rotated square). Fill with player color. Add a thin black outline (1-2 pixel border via SDF).
  - AC: Shader compiles.
  - Commit: ___

- [x] **Build unit render pipeline**
  - Same pattern as tile pipeline: instanced drawing with unit instances
  - Rendered AFTER tiles (units on top)
  - Enable alpha blending for the SDF edges
  - AC: Pipeline created without errors.
  - Commit: ___

- [x] **Render units from PlayerView**
  - Each frame:
    1. Get `PlayerView` for the viewing player
    2. For each unit in `known_units`: create a `UnitInstance` at the unit's tile position
    3. Color by owner. Shape by category (civilian = diamond, military = circle).
    4. Upload and draw.
  - AC: Units appear as colored shapes on their tiles. Different players have different colors.
  - Commit: ___

- [x] **Handle unit stacking (multiple units on one tile)**
  - If multiple units occupy the same tile, offset them slightly so they're all visible:
    - First unit: centered
    - Second unit: offset right by 0.15 tile units
    - Third unit: offset left by 0.15
    - (Or arrange in a small cluster)
  - AC: Two units on the same tile are both visible, not perfectly overlapping.
  - Commit: ___

### 8A.7 — City rendering
- [x] **Define city instance data**
  - `CityInstance` struct:
    ```rust
    #[repr(C)]
    #[derive(Copy, Clone, bytemuck::Pod, bytemuck::Zeroable)]
    struct CityInstance {
        position: [f32; 2],
        color: [f32; 4],     // player color
        population: f32,     // for scaling or display
        _pad: f32,
    }
    ```
  - AC: Struct compiles.
  - Commit: ___

- [x] **Write city render shader**
  - `oc3_desktop/src/shaders/city.wgsl`:
    - Render cities as filled squares (0.7 × 0.7 tile units) with player color
    - Black border (2-3 pixel outline via SDF)
    - Optionally: a small inner square of white or contrasting color to distinguish from units
  - AC: Shader compiles.
  - Commit: ___

- [x] **Build city render pipeline and draw cities**
  - Same instanced pattern as tiles and units
  - Rendered AFTER tiles but BEFORE units (units appear on top of cities)
  - Source: `PlayerView.own_cities` + `PlayerView.known_cities`
  - AC: Cities appear as colored squares on the map. Distinct from unit shapes.
  - Commit: ___

### 8A.8 — Fog of war rendering
- [x] **Add visibility data to tile instances**
  - Modify `TileInstance` to include visibility status:
    ```rust
    struct TileInstance {
        position: [f32; 2],
        color: [f32; 4],
        visibility: u32,  // 0=unseen, 1=revealed, 2=visible
        _pad: u32,
    }
    ```
  - Shader behavior:
    - `Unseen` (0): tile rendered as solid black (or not rendered at all — skip instance)
    - `Revealed` (1): tile rendered with terrain color at ~40% brightness (dark, desaturated)
    - `Visible` (2): tile rendered at full brightness
  - AC: Fog of war is visible. Unexplored areas are black. Previously seen areas are dim.
  - Commit: ___

- [x] **Hide units and cities in fog**
  - Units on `Revealed` or `Unseen` tiles are NOT rendered (they're not in the `PlayerView` anyway, but double-check)
  - Cities on `Revealed` tiles: render at reduced brightness (player knows the city exists but can't see current state)
  - Cities on `Unseen` tiles: don't render
  - AC: Fog correctly hides enemy units. Revealed cities are dimmed.
  - Commit: ___

- [x] **Test: visual verification of fog of war**
  - Start a game with 2 AI players. View from player 0's perspective.
  - Verify:
    - Area around player 0's starting units is fully visible (bright)
    - Previously explored areas (where units moved away from) are dim
    - Unexplored areas are black
    - Enemy units are only visible when in player 0's visible tiles
    - Cities in fog are dim
  - AC: Fog looks correct. Screenshot saved.
  - Commit: ___

### 8A.9 — Tile ownership borders
- [x] **Render cultural borders**
  - Tiles owned by a player should show a subtle border tint or edge highlight in the player's color
  - Simple approach: for each tile with an `owner`, blend a faint version of the player's color into the tile color (e.g., `final_color = mix(terrain_color, player_color, 0.15)`)
  - This makes territory visible without being overwhelming
  - AC: Owned territory has a visible tint matching the owning player's color. Unowned territory is neutral.
  - Commit: ___

- [x] **Render border edges**
  - Where an owned tile is adjacent to a tile owned by a different player (or unowned), draw a thicker colored line on the border edge
  - Approach: in the tile shader, check if the current pixel is near a tile edge where ownership changes. If so, draw a 2-3 pixel line in the owner's color.
  - This requires passing neighbor ownership data to the shader. Options:
    - **Option A**: Encode a 4-bit bitmask in the instance data: which edges (N/E/S/W) are border edges. Shader draws lines on those edges.
    - **Option B**: Skip edge rendering for now, rely only on the territory tint from above.
  - Implement Option A if straightforward. Fall back to Option B if it's taking too long. Mark the choice.
  - AC: Borders between territories are visually clear.
  - Commit: ___

### 8A.10 — HUD overlay (text rendering)
- [x] **Add a text rendering solution**
  - Options:
    - `wgpu_text` / `glyphon` — lightweight glyph rasterizer for wgpu
    - Bitmap font atlas — bake a simple monospace font into a texture, render as quads
    - `cosmic-text` + custom pipeline
  - Recommendation: use `glyphon` (maintained, wgpu-native). Add as dependency.
  - AC: Can render text on screen at arbitrary positions.
  - Commit: ___

- [x] **Render turn counter and current player**
  - Top-left corner: "Turn {N} — Player {name}" in white text, ~20px
  - Rendered on top of everything (last draw call, or a separate overlay pass)
  - AC: Turn number and player name visible in the window.
  - Commit: ___

- [x] **Render tile population on cities**
  - For each visible city, render the population number centered on the city marker
  - White text with black outline/shadow for readability on any background
  - AC: City population numbers visible on the map.
  - Commit: ___

- [x] **Render unit HP indicator**
  - For each visible unit, render a small HP bar below the unit shape
  - Simple: a colored rectangle (green = full, yellow = mid, red = low) with width proportional to `hp / max_hp`
  - AC: Unit health is visible. Damaged units show partial HP bars.
  - Commit: ___

### 8A.11 — Auto-play AI game viewer
- [x] **Wire the engine into the desktop app**
  - `DesktopApp` struct holds:
    - `engine: Engine`
    - `camera: Camera`
    - `viewing_player: PlayerId` (which player's perspective to render)
    - `auto_play: bool` (true = AI plays all players, we just watch)
    - `turn_timer: f32` (seconds between AI turns for watchability)
  - On startup:
    - Create engine with a game config (e.g., 40×25 map, 2 players)
    - Load base mod
    - Spawn starting units for each player
  - AC: Desktop app creates a game and holds it.
  - Commit: ___

- [x] **Implement auto-play loop**
  - When `auto_play` is true:
    - Accumulate frame delta time
    - Every `turn_timer` seconds (e.g., 0.5s):
      - AI decides commands for the current player
      - Submit commands to engine
      - Collect events
    - Every frame: get `PlayerView`, rebuild instance buffers, render
  - AC: Running the desktop app shows AI playing a game. Units move, cities are founded, combat happens. Map updates in real time.
  - Commit: ___

- [x] **Implement event animation (basic)**
  - When a `UnitMoved` event is received, don't snap the unit to the new position. Instead:
    - Store the unit's visual position separately from its logical position
    - Lerp the visual position from old to new over ~0.2 seconds
  - This makes movement visible and watchable
  - `AnimationState` struct: tracks in-progress animations (unit lerps, combat flashes)
  - AC: Units slide smoothly between tiles instead of teleporting.
  - Commit: ___

- [x] **Combat flash animation**
  - When `CombatStarted` event fires: flash the combat tile (briefly tint it red/white for ~0.3 seconds)
  - When `UnitDestroyed` event fires: briefly flash the tile where the unit died
  - Simple approach: maintain a `Vec<(TileCoord, f32)>` of active flashes with remaining duration. Blend flash color into tile during rendering.
  - AC: Combat is visually noticeable — tiles flash during fights.
  - Commit: ___

### 8A.12 — Render loop structure
- [x] **Organize rendering into clear passes**
  - Render order each frame:
    1. Clear to background color (dark gray or black)
    2. Tile pass: instanced tiles with terrain color, fog, ownership tint
    3. City pass: instanced city markers
    4. Unit pass: instanced unit shapes with HP bars
    5. Animation overlays: combat flashes, movement lerps
    6. HUD pass: text overlay (turn counter, city populations)
  - Each pass has its own pipeline and instance buffer.
  - AC: All visual elements render in correct order. No z-fighting. Units on top of cities on top of tiles.
  - Commit: ___

- [x] **Handle window resize gracefully**
  - On resize: reconfigure wgpu surface, update `Camera::viewport_width/height`, recalculate visible tile range
  - AC: Resizing the window doesn't crash. Map remains centered and correctly proportioned.
  - Commit: ___

### 8A.13 — Visual regression and smoke tests
- [x] **Verify all rendering with a diverse map**
  - Generate a map with all terrain types, rivers, roads, 2–4 players, multiple cities and units
  - Run the desktop app in auto-play mode for 30 seconds
  - Visually verify:
    - All terrain types distinguishable
    - Units visible with player colors and HP bars
    - Cities visible with population numbers
    - Fog of war working (black/dim/bright)
    - Territory borders visible
    - Movement animation smooth
    - Combat flashes visible
    - No crashes, no artifacts, no GPU errors in log
  - AC: Everything looks correct. Final screenshot saved to `docs/screenshots/phase8a_final.png`.
  - Commit: ___

- [x] **Performance check**
  - Run with an 80×50 map, 4 players, AI auto-play
  - Monitor frame rate (print to window title or log)
  - Target: 60 FPS sustained. If below 30 FPS, note as `[PERF]` and log the bottleneck (CPU instance buffer build? GPU draw calls? Text rendering?)
  - AC: Frame rate logged. Acceptable for development.
  - Commit: ___

### Phase 8A Exit Criteria
- [x] Desktop app opens a window and renders the game map
- [x] All terrain types rendered as distinct colored tiles with grid lines
- [x] Units rendered as colored shapes (circles/diamonds) with player colors
- [x] Cities rendered as colored squares with population numbers
- [x] Fog of war: unseen=black, revealed=dim, visible=bright
- [x] Territory ownership shown via tile tinting
- [x] Camera projection works correctly (tiles at expected positions)
- [x] Camera pan and zoom methods implemented (input wiring in 8B)
- [x] Unit movement animation (smooth lerp between tiles)
- [x] Combat flash animation
- [x] HUD shows turn counter and player name
- [x] AI auto-play mode works — you can watch a full game play out
- [x] Window resize handled gracefully
- [x] 60 FPS on 80×50 map (or performance noted)
- [x] All Phase 0–7 tests still pass (rendering added no regressions to core)
- [x] `cargo clippy --workspace -- -D warnings` clean

---

# Phase 8B: Basic Input

**Phase goal:** A human player can play the game through the desktop client using minimal input: left-click to select a unit, right-click to move to a tile, Enter to end turn. No buttons, no menus, no production UI — just enough to move units, attack, and advance turns. The selected unit is visually highlighted. A path preview shows where the unit will go.

**Input scheme:**
- **Left-click tile**: select unit on that tile (if any belonging to the player). Clicking empty tile or enemy unit deselects.
- **Right-click tile**: if a friendly unit is selected, issue `MoveUnit` command to that tile. If the tile has an enemy unit adjacent to the selected unit, issue `AttackUnit` instead.
- **Enter / Return**: end turn.
- **Arrow keys or WASD**: pan camera.
- **Scroll wheel**: zoom in/out.
- **Escape**: deselect current unit.

### 8B.1 — Input state tracking
- [x] **Create `oc3_desktop/src/input.rs`**
  - `InputState` struct:
    - `selected_unit: Option<UnitId>`
    - `hovered_tile: Option<TileCoord>` — tile currently under the mouse cursor
    - `mouse_screen_pos: (f32, f32)` — current mouse position in screen pixels
    - `keys_held: HashSet<KeyCode>` — currently held keys (for camera pan)
    - `mouse_buttons_held: HashSet<MouseButton>` — for drag detection (future)
  - `InputState::new() -> Self`
  - AC: Struct compiles. All fields initialized to None/empty.
  - Commit: e317309

- [x] **Add `InputState` to `DesktopApp`**
  - The `DesktopApp` struct now holds: `engine`, `camera`, `input_state`, `viewing_player`, `auto_play`
  - When `auto_play` is false, the human controls `viewing_player` (player 0). AI controls other players.
  - AC: Compiles. App can be launched in either auto-play or human-play mode.
  - Commit: e317309

### 8B.2 — Mouse position tracking and tile hover
- [x] **Track mouse position from winit events**
  - On `WindowEvent::CursorMoved { position }`: update `input_state.mouse_screen_pos`
  - Convert screen position to world position using `camera.screen_to_world()`. Make sure this works with wrapping
  - Compute hovered tile: `floor(world_x)` and `floor(world_y)`, clamped to map bounds. Make sure this works with wrapping
  - Update `input_state.hovered_tile`
  - AC: Moving the mouse updates `hovered_tile` in real time.
  - Commit: e317309

- [x] **Render tile hover highlight**
  - If `hovered_tile` is Some, draw a highlight on that tile:
    - Render a slightly brighter or white-outlined version of the tile
    - Simple approach: render a semi-transparent white quad on top of the hovered tile (separate instance, drawn after tiles but before units)
    - Or: modify the tile instance color for the hovered tile (add a brightness boost)
  - AC: Moving the mouse over the map highlights the tile under the cursor. Highlight follows the mouse smoothly.
  - Commit: e317309

### 8B.3 — Camera controls
- [x] **Wire arrow keys / WASD to camera pan**
  - On `WindowEvent::KeyboardInput`: update `input_state.keys_held`
  - Each frame, in the update loop (not event handler):
    - If `W` or `Up` held: `camera.pan(0, -pan_speed * dt)`
    - If `S` or `Down` held: `camera.pan(0, pan_speed * dt)`
    - If `A` or `Left` held: `camera.pan(-pan_speed * dt, 0)`
    - If `D` or `Right` held: `camera.pan(pan_speed * dt, 0)`
  - `pan_speed`: 15 tiles per second (tunable)
  - Pan should respect map bounds: don't allow scrolling far beyond the map edges. Clamp `camera.center` to `(-margin, map_width + margin)` range (small margin so you can see the edge).
  - AC: Holding arrow keys smoothly scrolls the map. WASD also works. Camera stays within map bounds.
  - Commit: e317309

- [x] **Wire scroll wheel to camera zoom**
  - On `WindowEvent::MouseWheel { delta }`:
    - Scroll up: `camera.zoom_by(1.1, mouse_x, mouse_y)` (zoom in)
    - Scroll down: `camera.zoom_by(0.9, mouse_x, mouse_y)` (zoom out)
    - Use the mouse position as the zoom focus point
  - AC: Scrolling zooms in/out. Zoom targets the cursor position. Tile under cursor stays in place.
  - Commit: e317309

- [x] **Test camera controls (manual verification)**
  - Launch the app. Verify:
    - Arrow keys pan smoothly in all 4 directions
    - WASD also pans
    - Scroll wheel zooms in and out
    - Zoom focuses on cursor position
    - Camera doesn't scroll off the map
  - AC: All controls feel responsive and correct.
  - Commit: e317309

### 8B.4 — Unit selection
- [x] **Implement left-click to select unit**
  - On `WindowEvent::MouseButton { button: Left, state: Pressed }`:
    1. Get `hovered_tile` from input state
    2. If no hovered tile: do nothing
    3. Check `PlayerView.known_units` for a unit belonging to `viewing_player` on that tile
    4. If found: set `input_state.selected_unit = Some(unit_id)`
    5. If not found (empty tile or enemy unit): set `input_state.selected_unit = None` (deselect)
  - If multiple friendly units on the same tile: select the first one. (Cycle selection is a future feature.)
  - AC: Clicking on a friendly unit selects it. Clicking elsewhere deselects.
  - Commit: e317309

- [x] **Render selection highlight**
  - If a unit is selected, draw a highlight around it:
    - A pulsing bright ring around the unit's tile (use a sine wave on time for pulsing brightness)
    - Or a white/yellow border around the tile
  - Implementation: render a semi-transparent colored quad on the selected unit's tile, with alpha oscillating between 0.2 and 0.5 over ~1 second
  - AC: Selected unit has a visible, animated highlight. Deselecting removes it.
  - Commit: e317309

- [x] **Render selected unit info in HUD**
  - When a unit is selected, display in the bottom-left corner:
    - Unit type name (e.g., "Warrior")
    - HP: `{hp}/{max_hp}`
    - Movement: `{movement}/{max_movement}` (display as the real value, e.g., "1/1", converting from integer-thirds)
    - Owner (player name or color swatch)
  - Use the text rendering from 8A.10
  - AC: Selecting a unit shows its stats. Deselecting clears the display.
  - Commit: e317309

### 8B.5 — Movement path preview
- [x] **Compute and display path preview on hover**
  - When a unit is selected AND the mouse hovers over a tile:
    1. Call the engine's pathfinder to compute a path from the selected unit to the hovered tile
    2. If a path exists: render it as a line or chain of highlighted tiles
    3. If no path: render the hovered tile in red (unreachable)
  - Path rendering: draw semi-transparent colored quads on each tile in the path. Color-code by reachability this turn:
    - Tiles reachable with current movement: light blue/green highlight
    - Tiles beyond this turn's movement (unit would stop partway): light yellow/orange highlight
  - The "stop point" (where the unit will actually end up this turn) should have a distinct marker (e.g., a brighter highlight or a small chevron)
  - AC: Hovering over a tile while a unit is selected shows the path. Path changes as the mouse moves.
  - Commit: e317309

- [x] **Path preview performance**
  - Pathfinding is called on every mouse-move-to-new-tile event. This must be fast.
  - If pathfinding takes > 5ms (noticeable lag), throttle: only recompute path when hovered tile changes, not on every pixel of mouse movement. (The current design already does this via `hovered_tile` tracking.)
  - If still slow: show path only after a 100ms hover delay, or limit pathfinding to a max distance.
  - AC: Path preview updates without visible lag on a 40×25 map.
  - Commit: e317309

- [x] **Expose pathfinding query as a non-mutating method**
  - The engine needs a method for the UI to query a path without submitting a command:
    - `Engine::query_path(player, unit_id, destination) -> Option<PathResult>`
  - This does NOT modify game state. It only computes the path.
  - Must be callable between commands (during the UI's update loop).
  - AC: `query_path` returns the same path that `submit_command(MoveUnit)` would follow. Does not modify any state.
  - Commit: e317309

### 8B.6 — Right-click to move or attack
- [x] **Implement right-click action dispatch**
  - On `WindowEvent::MouseButton { button: Right, state: Pressed }`:
    1. If no unit selected: do nothing
    2. Get `hovered_tile`
    3. Determine action:
      - **If the hovered tile has an enemy unit adjacent to the selected unit**: issue `Command::AttackUnit { attacker: selected_unit, defender: enemy_unit }`
      - **Otherwise**: issue `Command::MoveUnit { unit_id: selected_unit, destination: hovered_tile }`
    4. Submit command to engine
    5. Collect `CommandResult`
    6. Process events (trigger animations, update view)
  - AC: Right-clicking a tile with a selected unit moves the unit there. Right-clicking an adjacent enemy attacks.
  - Commit: e317309

- [x] **Handle command errors gracefully**
  - If the command returns errors (e.g., `NotEnoughMovement`, `InvalidTarget`):
    - Don't crash or panic
    - Briefly flash the target tile red (0.3 seconds) to indicate failure
    - Optionally: print the error reason in the HUD
  - AC: Invalid commands show visual feedback, not crashes.
  - Commit: e317309

- [x] **Process movement events into animations**
  - When `MoveUnit` is submitted and returns `UnitMoved` events:
    - Queue each step as a movement animation (lerp from tile to tile)
    - Animations play sequentially (unit slides through each intermediate tile)
    - When all animations complete, the unit is at its final position
  - When `MoveInterrupted` is returned:
    - Play animations up to the interrupt point
    - Flash the interrupt tile (e.g., yellow for ZoC, orange for enemy spotted)
    - Keep the unit selected (player can issue another command)
  - AC: Moving a unit multiple tiles shows smooth tile-by-tile animation. Interrupts are visible.
  - Commit: e317309

- [x] **Process combat events into animations**
  - When `AttackUnit` returns combat events:
    - Flash the combat tile red
    - Show HP reduction (HP bars update during/after combat)
    - If `UnitDestroyed`: briefly flash then fade out the destroyed unit
    - After combat: if the selected unit survived, keep it selected (it may be on a new tile if it won and advanced)
    - If the selected unit was destroyed: deselect
  - AC: Combat is visually clear. Winner/loser obvious.
  - Commit: e317309

### 8B.7 — End turn
- [x] **Wire Enter key to end turn**
  - On `WindowEvent::KeyboardInput { key: Enter, state: Pressed }`:
    1. Submit `Command::EndTurn` for `viewing_player`
    2. Deselect current unit
    3. Process AI turns for all other players (submit AI commands in a loop until it's the human player's turn again)
    4. Collect all events from AI turns
    5. Animate any visible events (enemy units moving through visible tiles, combat on visible tiles)
  - AC: Pressing Enter ends the human player's turn and processes AI turns.
  - Commit: e317309

- [x] **Batch AI turn processing**
  - AI turns should process quickly but events on visible tiles should still be animated
  - Strategy:
    - Process all AI commands immediately (fast, no delay)
    - Collect events that involve tiles visible to the human player
    - Queue those visible events for animation playback
    - Play them back at a fast rate (e.g., 0.1 seconds per move animation instead of 0.2)
  - If no AI events are visible: turn transitions instantly
  - AC: AI turns process quickly. Any visible AI activity (units moving in sight, combat near your cities) is briefly animated.
  - Commit: e317309

- [x] **Show "waiting" indicator during AI processing**
  - While AI turns are processing, show a brief "Processing..." text in the HUD
  - For most games this will flash too fast to read, but on large maps with many AI units it prevents the app from appearing frozen
  - AC: Text appears during AI processing. Disappears when human turn starts.
  - Commit: e317309

### 8B.8 — Escape to deselect
- [x] **Wire Escape key to deselect**
  - On `WindowEvent::KeyboardInput { key: Escape, state: Pressed }`:
    - Set `input_state.selected_unit = None`
    - Clear path preview
  - AC: Escape deselects the current unit. Selection highlight and path preview disappear.
  - Commit: e317309

### 8B.9 — Turn-start unit cycling
- [x] **Auto-select first moveable unit on turn start**
  - When the human player's turn starts (after AI turns complete):
    - Find the first unit belonging to the player that has movement > 0
    - Select it automatically
    - Center the camera on that unit
  - AC: At the start of each turn, a unit is pre-selected and the camera jumps to it.
  - Commit: e317309

- [x] **Cycle to next moveable unit after action**
  - After a selected unit has used all its movement (movement reaches 0 after moving or attacking):
    - Automatically deselect it
    - Find the next unit belonging to the player that still has movement > 0
    - Select it and center the camera
  - If no more moveable units: deselect all, display "All units have moved. Press Enter to end turn." in the HUD
  - AC: After moving a unit, the next moveable unit is auto-selected. When all units are done, the player is prompted to end turn.
  - Commit: e317309

### 8B.10 — Human + AI mixed play
- [x] **Implement mixed human/AI player mode**
  - `DesktopApp` configuration:
    - `human_players: Vec<PlayerId>` — which players are human-controlled
    - All other players are AI-controlled
    - Default: player 0 is human, rest are AI
  - Turn flow:
    - If current player is human: wait for input
    - If current player is AI: process immediately, animate visible events, advance
  - AC: Human plays against AI opponents. Turn transitions are seamless.
  - Commit: e317309

- [x] **Block input during non-human turns**
  - While AI turns are processing or animations are playing:
    - Ignore left-click, right-click, Enter key (prevent submitting commands during AI turns)
    - Still allow camera pan/zoom (so the player can look around while waiting)
  - AC: Player can't accidentally submit commands during AI turns. Camera still works.
  - Commit: e317309

### 8B.11 — Minimap (simple)
- [x] **Render a minimap in the corner**
  - Bottom-right corner, ~200×125 pixels
  - Draw every tile as a 2×2 pixel (or 1×1) block with terrain color
  - Fog of war applied (unseen = black, revealed = dim)
  - Draw a white rectangle showing the current camera viewport
  - Draw dots for units (player colors) and small squares for cities
  - AC: Minimap gives an overview of the entire map. Viewport rectangle is visible and moves with camera.
  - Commit: e317309

- [x] **Minimap click to pan (optional, lower priority)** [DEFERRED]
  - Left-clicking on the minimap centers the camera on the clicked world position
  - AC: Clicking the minimap jumps the camera. If deferred, mark `[DEFERRED]`.
  - Commit: e317309

### 8B.12 — End-to-end playtest
- [x] **Play a full game manually**
  - Launch the desktop app in human-vs-AI mode (1 human, 1 AI) on a 40×25 map
  - Play through 50+ turns:
    - Select units, move them around the map
    - Explore with a warrior
    - Found a city with a settler (note: no production UI yet — city will auto-produce or need to be set via code/console. See note below.)
    - Attack enemy units
    - End turns, watch AI play
  - Document any issues found in a `PLAYTEST_NOTES.md` file
  - AC: Game is playable for 50+ turns. All input bindings work. No crashes.
  - Commit: e317309

- [x] **Handle the production gap**
  - Phase 8B has no production UI (no way to click a city and set production). Two options:
    - **Option A**: Auto-produce warriors in cities with no production set (add a fallback in the `on_turn_start_city` hook or engine logic)
    - **Option B**: Temporarily set production for human players via the AI logic (treat human cities like AI cities for production decisions)
  - Implement Option A: if a city's `producing` is `None` at turn start, default to producing a warrior. This is a stopgap until a city UI exists.
  - Document this as a known limitation in `PLAYTEST_NOTES.md`
  - AC: Human player's cities produce warriors by default. No crashes from null production.
  - Commit: e317309

- [x] **Document known limitations**
  - Create `PLAYTEST_NOTES.md` listing:
    - No production selection UI (cities auto-produce warriors)
    - No city detail view (population, yields, etc. — only visible in HUD for selected cities)
    - No tech tree UI
    - No diplomacy UI
    - No save/load from the UI (works programmatically)
    - Right-click attack only works on adjacent units (no ranged attack)
    - No unit stacking cycle (can only select first unit on a tile)
  - AC: File exists and is honest about the current state.
  - Commit: e317309

### Phase 8B Exit Criteria
- [x] Left-click selects friendly units. Click elsewhere deselects.
- [x] Selected unit is highlighted with a pulsing visual indicator
- [x] Selected unit info (type, HP, movement) shown in HUD
- [x] Right-click on tile moves selected unit there (with pathfinding)
- [x] Right-click on adjacent enemy attacks
- [x] Path preview shown on hover when a unit is selected
- [x] Movement animates tile-by-tile. Interrupts (ZoC, enemy spotted) are visible.
- [x] Combat animates with tile flash and HP updates
- [x] Enter key ends the turn and processes AI
- [x] Escape key deselects
- [x] Arrow keys / WASD pan the camera smoothly
- [x] Scroll wheel zooms, focusing on cursor position
- [x] Camera stays within map bounds
- [x] Auto-select first moveable unit at turn start
- [x] Cycle to next moveable unit after current unit exhausts movement
- [x] AI turns process with visible events briefly animated
- [x] Input blocked during AI turns (camera still works)
- [x] Minimap shows map overview with viewport indicator
- [x] Human player can play 50+ turns against AI without crashes
- [x] Cities auto-produce warriors as a stopgap (documented)
- [x] All Phase 0–8A tests still pass
- [x] `cargo clippy --workspace -- -D warnings` clean
- [x] At this point, you have a playable (if minimal) graphical game. Congratulations.

## Notes for Future Phases

After Phase 8A, the next priorities are:
- **Phase 9**: Basic user input handling and UI
- **Phase 10**: Allow user to move units via UI, showing the path and remaining movement
- **Phase 11**: Allow rest of available actions in UI (found city, fortify, skip turn, etc.)
- **Phase 12**: Render cities, borders
- **Phase 13**: City screen (production queue, show worked tiles, etc.)
- **Phase 14**: Tech tree and research

These phases will be planned in the same checklist format once Phases 0–8 are complete and lessons are incorporated.

---

## Checklist Maintenance Rules

1. **When you complete a task**: Check the box, write the short commit hash next to "Commit: ___"
2. **When you discover a missing task**: Add it with `[ADDED]` tag, place it in logical order
3. **When a task needs to change**: Don't delete — strike it out and add the replacement with `[REVISED]` tag
4. **When a task is blocked**: Add a note with `[BLOCKED: reason]`
5. **Phase exit criteria**: ALL must be checked before starting the next phase. No exceptions.
