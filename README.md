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

## Running

```bash
cargo run -p oc3_headless
```

## License

GPL-3.0
