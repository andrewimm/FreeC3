# FreeC3

An open-source, moddable engine for Civilization 3: a headless Rust core, thin clients, and game rules in Lua.

- `crates/fc3_core/` — the engine library. Owns all game state, exposes the Command/Event protocol, embeds Lua.
- `crates/fc3_desktop/` — wgpu + winit client. `crates/fc3_headless/` — CLI runner for AI-vs-AI games.
- `crates/fc3_pcx/`, `crates/fc3_flic/` — loaders for Civ3's image and animation formats.
- `mods/base/` — vanilla Civ3 rules in Lua.

## Commands

```bash
cargo test --workspace                    # everything; -p fc3_core for the fast loop
cargo fmt --check
cargo clippy --workspace -- -D warnings
cargo run -p fc3_headless -- --verbose    # AI-vs-AI in the terminal
cargo run -p fc3_desktop -- --resource-dir <Civ3 install>
cargo run -p fc3_headless -- --load game.json --save later.json   # play on from a saved game
cargo run -p fc3_headless -- --difficulty deity   # also on fc3_desktop; default regent
tools/replay_check.sh record              # then `check` after a refactor: fixed-seed games must not change
```

CI runs the fmt, clippy and test commands; run all three before committing.

The desktop client takes its sprites from a Civilization III install (the directory containing `Art/`), given with `--resource-dir` or `RESOURCE_DIR`. Without one it draws flat-colored tiles. `AUTOPLAY=1` runs AI-vs-AI spectator mode. `--load <file>` starts from a saved game. The window opens at 1280x720, or at the `--window-size 1600x900` it is given; it opens as a window of that one size, which a tiling window manager leaves floating, and can be resized once it is up (its `app_id` is `freec3`, for a window manager's own rules). In game, backquote opens a debug console: `reveal` toggles fog of war, and `save [file]` writes the game out.

## Architecture invariants

If a task seems to require breaking one of these, stop and raise it.

1. **`fc3_core` has no I/O.** No file system access (outside tests), networking, rendering, async runtime or platform crates. The one exception is loading Lua from mod paths the binary passes in.
2. **Game rules live in Lua, not Rust.** The engine provides storage, hooks and execution; it does not know what a warrior is. A new rule gets its Lua hook from the start, even when the hook is trivial.
3. **Commands in, events out.** Clients change state only through `submit_command()`. The protocol types are the contract between engine and client.
4. **Fog of war is authoritative.** `PlayerView` never carries information the player should not have.
5. **Deterministic execution.** The same seed, config and command sequence give identical results: seeded RNG only (`ChaCha8Rng`), no system time, no `HashMap` iteration in game logic (use `Vec` or `BTreeMap`), integer math rather than floats, hooks fired in a defined order.
6. **Generational handles.** Public APIs take `UnitId` / `CityId`, never raw indices.
7. **Mods are sandboxed.** Lua gets no file system, network or process access. `require_mod_file` is the only loader, and it is path-restricted.

## Difficulty

A game is played at one level (`mods/base/difficulty.lua`), and a level holds two sets of the same constants: `human` for the players that people play, `ai` for those the computer plays. A rule that a level changes reads its number with `difficulty_constants(player)`, never from a global, and a new such number gets a standard value there and its value at each level. Levels are defined with `define_difficulty_level`, which fills in the standard value of whatever a level does not mention; a mod can add a level or define one again with it. The engine only knows which level the game has and which players are human (`GameConfig.difficulty`, `GameConfig.human_players`).

## Combat

A unit attacks a tile beside it (`Command::Attack`), and the rules in `mods/base/combat.lua` decide the rest in hooks, fired in this order:

- `on_can_attack`: whether the unit may attack that tile. Also asked when the available commands are listed.
- `on_calculate_combat_strength`: what each side fights with. It is fired for every unit that might answer the attack, so a handler changes the context and nothing else.
- `on_can_defend`: which of the enemy units on the tile fight at all. The others are captured by the unit that reaches them, once nobody is left to fight for them or when nobody was (`on_capture_unit` says what becomes of each).
- `on_choose_defender`: which of those that fight answers.
- `on_pre_combat` (may cancel the fight, and says what the attack costs in movement), `on_resolve_combat` (the rounds) and `on_post_combat`.
- `on_combat_experience`: once the result stands, for each unit that is still alive. See Experience.

Bonuses are percentages of a unit's strength and add up. A handler gives one with `add_defense_bonus(ctx, percent)` or `add_attack_bonus`, and never multiplies a strength itself. A fight can end with both units standing (`ctx.retreated`, `Event::UnitRetreated`).

A unit type's `class` says where it lives: "land", "sea" or "air". Whether a unit can fight is read from its strengths, not from its class, and whether it is captured from the trait "capturable" of its type: a unit without strength that lacks the trait is destroyed by an attack.

A tile that enemy units hold is never walked onto with a move. The way onto it is to attack it.

## Movement

What a step costs, the rules say in `on_calculate_movement_cost` (`mods/base/movement.lua`), in thirds of a movement point: the land a unit enters costs the points of its terrain or of what grows on it, whichever is more (`TERRAIN_MOVEMENT`, `VEGETATION_MOVEMENT`; a mountain three), and no land unit is kept off a mountain but one with the trait "wheeled", which needs a road there. A unit with any movement left makes its next step whatever it costs, and has none left after a step it could not pay for.

A road is of use only along it: the step costs a third of a point when both of its ends have a road, and a city's tile counts as one. So the cost of a step depends on where it starts, and the engine caches costs by unit type, destination and the direction of the step (`MovementCostCache`); the cache is emptied when a turn begins and when the rules change a tile or found a city.

## Experience

A unit is at one of the levels that `mods/base/experience.lua` defines with `Experience.define`, from the lowest to the highest: conscript, regular, veteran, elite. Its hit points are those of its level plus the `hp_bonus` of its type. The engine keeps the level and the hit points it allows; everything else a level does, the rules read from its definition, as they do `retreat_chance` and `promotion_odds`.

Units are put on the map with `World::spawn_unit`, which gives them the level that is `initial`, not with `UnitStore::spawn`. The rules change a unit's level with `set_unit_experience`, which leaves its wounds as they are, or `promote_unit`.

In `on_combat_experience` the rules promote a unit that has won its fight, by chance, and the engine tells the players of any unit whose level has risen (`Event::UnitPromoted`). A rule that makes promotion likelier or less likely changes `ctx.promotion_odds` in a handler that runs before the priority `PROMOTION_DECIDED`.

`TRAINING_BUILDING` names the building that trains each class of unit: a city that has it builds veterans of the class, and heals them in one turn of rest.

## Culture and borders

A building has the `culture` its definition gives it, and adds twice that once it has stood a thousand years by the calendar: a city keeps the turn each of its buildings was built in (`City.buildingTurn`, `"built"` in a save), and a city that is taken has its buildings count as new, with its gathered culture gone. Each turn a city gathers what its buildings add (`on_calculate_city_culture`, then `on_city_process_culture`), and its gain is added to its owner's count, which therefore never falls. The engine keeps a city's culture, what a turn adds and the turn it was founded; `mods/base/culture.lua` and `borders.lua` decide the rest.

A city claims the tiles around it ring by ring (`border_ring`): one ring at first, and one more for each of the `BORDER_THRESHOLDS` that its culture has reached (`border_reach`). Of two players' cities that claim a tile, the one with the tile in the nearer ring has it; culture decides only between rings that are as near, and age after that. `BORDER_TERRAIN_REACH` names the terrains that a border does not cross freely: it reaches two rings into the ocean and no further.

The engine does not know any of that. When a city is founded or taken, when its culture is set, or when a handler of `on_city_process_culture` sets `ctx.border_expanded`, it marks the borders stale (`World.borders_stale`) and, before the players next see the world, asks the rules whose every tile is: `on_claim_territory` fills `ctx.owners` with a player under each tile's place in the map, and a tile left out is nobody's. So a rule that changes who owns land changes that table in a later handler, never a tile's owner directly. `Tile.around` lists the tiles within reach of a tile with their offsets and places.

A city works its owner's land and no other (`on_can_work_tile`): a new city has the eight tiles around it, and the rest of its radius once a border has grown over it. When a border gives a player land in a city's radius, the city's idle citizens are put to work on it.

A player sees their land and as far past its border as `on_calculate_territory_sight` says, one tile in the base rules; a city has no sight of its own. So the fog lifts as a border grows and falls on land that is lost.

## Calendar

Which year a turn is, the rules say: `mods/base/calendar.lua` has the year the game starts in and the spans it goes through, each so many turns of so many years, from 50 years a turn down to one. The engine asks in `on_calculate_date` when a turn begins and keeps the year and the text that players are shown (`World.year`, `World.date`, `PlayerView`); rules read them with `Engine.year()` or work out any turn's year with `year_of_turn`. Neither is saved: a loaded game asks again.

## Saved games

`Engine::save_game()` and `Engine::load_game()` turn a game into a `SavedGame` (`save.rs`) and back; the binaries read and write it as JSON. The one format serves whole games and scenarios written by hand. Nearly every field has a default, so a test states only what it is about:

```rust
let engine = Engine::load_json(r#"{
    "map": {"width": 8, "height": 6},
    "players": [{}, {}],
    "units": [{"type": "warrior", "owner": 0, "at": [2, 2]}],
    "cities": [{"name": "Athens", "owner": 1, "at": [5, 2], "population": 3}]
}"#)?;
```

Things are named, not numbered: unit types, buildings, techs. What the engine derives from the world (yields, sight, unit support) is not saved but worked out on loading. Whose the land is is saved as the rules last drew it; a scenario that names no owner of any tile has its borders drawn on loading, and one that does keeps them until the borders next move.

New game state cannot be left out by accident. `engine/save.rs` names every field of `World`, `Player` and the stores where it writes them, and every field of the save where it restores them, so a new field does not compile until it is saved and restored, or ignored there with the reason. Give a new field of the save a default, so that older saves and short scenarios still load. The tests in `engine/tests/save_tests.rs` hold the result to it: a loaded game has the world of the game it was saved from, and plays on like it. They can only tell for state that their games reach, so a new mechanic needs a game or a scenario there that uses it.

What a mod keeps in Lua variables is out of the compiler's reach. Keep rule state in the engine where possible (unit attributes, `Player.set`); what must live in Lua is handed over in the `on_game_save` and `on_game_load` hooks.

## Conventions

- No `unwrap()` in `fc3_core` outside tests; return `Result` or `Option`. The `app_data_ref` lookup in Lua API functions is the accepted exception.
- Never hold a `World` borrow across a Lua call or hook fire: the `RefCell` panics when the script borrows it again. Borrow, read or write, drop the borrow, then call Lua.
- Lua API names are `PascalCase.camelCase`: `Unit.get()`, `UnitType.define()`.
- Unit and tile stores are struct-of-arrays. Read core attributes by direct index; the dynamic columns are for mod-defined attributes.
- Tests: unit tests in the same file, cross-module and Lua tests in `crates/fc3_core/tests/`. Seed every RNG. Name tests for the behavior, as in `test_warrior_movement_blocked_by_mountain`.
- Never commit copyrighted material. That means no Civ3 assets (art, sounds, text, data files) and nothing derived from them, such as screenshots of the client or converted sprites. Assets are read from the user's own install at run time. Code is written from scratch too: do not copy code from other projects, and do not name other projects in comments or commit messages.
- Commits: `<tag>: <short description>`, with the tag one of `feat`, `fix`, `refactor`, `docs`, `test`. Subject under 72 characters, and a body when the change is not obvious. One logical change per commit, with its tests. Work on `main`; use a `feature/` or `fix/` branch for risky changes and squash-merge it.

## Desktop rendering

Civ3's terrain sheets and `FogOfWar.pcx` hold junction sprites: the corners of each diamond are the centers of four tiles, so they are drawn half a tile off the game grid and chosen by the four tiles at their corners (`junctions.rs`). Everything else sits on the game grid. Hills, mountains, forests, ice and territory borders are atlas sprites placed on a tile (`features.rs`, `borders.rs`); they can be taller than the tile, so they stand on the diamond's bottom corner and are drawn back to front. Rivers (`mtnRivers.pcx`, and `deltaRivers.pcx` where one meets the water) are junction sprites too, chosen by which of the four tile edges meeting at the corner carry a river. They are drawn with the features all the same, over the hills around the corner and under the trees of the tile in front, because a hill sprite covers its whole tile. Before writing lookup code for a sprite sheet, look at the sheet.

The reticle under the selected unit is not on a sheet: it is the animation `Art/Animations/Cursor/Cursor.flc` (`reticle.rs`), and without art a plain circle stands in. It is drawn as light: a pixel painted grey is white that is only as solid as the grey is bright, so its markers fade where the file paints them dark. In Civ3's animations the palette indices 224–239 have no color of their own: they are white haze, more solid as the index rises, used for smoke and soft edges. `read_flic` applies that and the shadow and see-through indices; `read_flic_opaque` is for animations that fill their frame, such as the leader portraits, where every index is a color.

A unit's animation is drawn for a stand-in owner: the first 64 entries of its palette are that owner's colors, 16 shades and then 24 pairs of a color mixed with the owner's and the same color plain. `read_flic_team` marks those pixels instead of coloring them, and `unit.wgsl` looks them up in the owner's row of the team palettes (`team_colors.rs`), which come from `Art/Units/Palettes/ntpNN.pcx`. The unit atlases are therefore raw textures, not sRGB ones: the shader converts their colors itself.

The bar beside a unit (`health_bar.rs`) is not on a sheet either, and not in any file: it is drawn as map sprites of one color, a block for each hit point the unit can have, so that its length tells the unit's experience. A unit that neither attacks nor defends has no bar. Only the light on top of it is art, `Art/interface/MovementLED.pcx`, and it tells how much movement the unit has left, not its health: it is shown on the player's own units that are not fortified.

The city screen (`city_screen.rs`) is `Art/city screen/background.pcx` stretched over the window, with the map around the city showing through the hole in it and the tiles out of the city's reach in shade. The icons of `CityIcons.pcx`, the heads of `Art/SmallHeads/popHeads.pcx` and the buttons stand on it at their own size. What the city makes is on a button of `ProdButton.pcx`, which holds its three states side by side: as it is, under the pointer, and while its list is open. The list is drawn on `ProductionQueueBox.pcx`, cut to the height its lines need, in a pass after the screen's own text so that it covers it. A unit type and a building say which picture is theirs with the `icon` of their definition: a unit's place on `Art/Units/units_32.pcx`, a building's row on `buildings-small.pcx` and `buildings-large.pcx`. The list has the small picture on each line; the button has a building's large one, and a unit stands on it itself, drawn from its animation by the unit pass, which for that runs after the screen's sheet. Without art the screen is flat tiles and lines of text. Both find the tile under a click with `CityMapLayout`.

Check rendering changes by looking at the running client. The default map (`SEED` in `main.rs`) has no mountains near the start; seed 56 starts beside a large range of them, and seed 544 beside snow-capped ones. On Wayland it runs inside a headless compositor (`WLR_BACKENDS=headless sway`) and can be captured there with `grim`; `tools/wlinput.py` sends it keyboard and mouse input.
