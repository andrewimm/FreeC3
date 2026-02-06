/// OpenC3 core engine — headless game logic with no I/O dependencies.
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}
