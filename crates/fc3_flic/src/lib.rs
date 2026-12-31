pub mod error;
pub mod flic;

pub use flic::{
    read_flic, read_flic_opaque, read_flic_team, FlicAnimation, TEAM_ALPHA, TEAM_COLORS,
};
