# OpenC3

An open-source, moddable game engine for Civilization 3. The engine provides headless game logic in Rust with Lua scripting for game rules, enabling deterministic replay and full mod support.

[![CI](https://github.com/anthropics/oc3/actions/workflows/ci.yml/badge.svg)](https://github.com/anthropics/oc3/actions/workflows/ci.yml)
[![License: GPL-3.0](https://img.shields.io/badge/License-GPL--3.0-blue.svg)](LICENSE)

## Building

```bash
cargo build --workspace
```

## Testing

```bash
cargo test --workspace
```

## Running the Headless Client

The headless client runs AI-vs-AI games with no GUI. Each player gets a warrior and a settler, founds cities, produces units, and fights.

```bash
cargo run -p oc3_headless
```

### Options

| Flag | Default | Description |
|------|---------|-------------|
| `--seed <N>` | 42 | Random seed for map generation and AI decisions |
| `--width <N>` | 40 | Map width in tiles |
| `--height <N>` | 25 | Map height in tiles |
| `--players <N>` | 2 | Number of AI players |
| `--max-turns <N>` | 500 | Turn limit before the game ends |
| `-v, --verbose` | off | Print the ASCII map and all events every turn |
| `-q, --quiet` | off | Print only the final result line |
| `--batch <N>` | — | Run N games sequentially with incrementing seeds |
| `--save-log <PATH>` | — | Save the command log to a JSON file for replay |
| `--replay <PATH>` | — | Replay a previously saved game log |

### Examples

```bash
# Quick game with default settings
cargo run -p oc3_headless

# Watch a game turn-by-turn with the ASCII map
cargo run -p oc3_headless -- --verbose

# Large map, 4 players, 1000-turn limit
cargo run -p oc3_headless -- --width 80 --height 50 --players 4 --max-turns 1000

# Run 100 games and see aggregate stats
cargo run -p oc3_headless -- --batch 100

# Save a game log for later replay
cargo run -p oc3_headless -- --save-log game.json

# Replay a saved game (with optional --verbose for the final map)
cargo run -p oc3_headless -- --replay game.json --verbose
```

## License

GPL-3.0
