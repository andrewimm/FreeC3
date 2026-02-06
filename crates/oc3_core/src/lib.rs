pub mod dynamic;
pub mod id;
pub mod scripting;
pub mod tile;
pub mod types;
pub mod unit;
pub mod unit_type;
pub mod world;

pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}
