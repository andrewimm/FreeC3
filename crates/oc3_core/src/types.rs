use serde::{Deserialize, Serialize};

/// Identifies a player. Supports up to 255 players (u8::MAX is reserved as a sentinel).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct PlayerId(pub u8);

/// A tile coordinate on the map grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TileCoord {
    pub x: u32,
    pub y: u32,
}

/// Identifies a unit type in the `UnitTypeRegistry`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct UnitTypeId(pub u16);

/// Identifies a resource type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ResourceId(pub u16);

/// Identifies an improvement type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ImprovementId(pub u16);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_player_id_copy_and_roundtrip() {
        let p = PlayerId(3);
        let p2 = p;
        assert_eq!(p, p2);
        let json = serde_json::to_string(&p).unwrap();
        let back: PlayerId = serde_json::from_str(&json).unwrap();
        assert_eq!(p, back);
    }

    #[test]
    fn test_tile_coord_copy_and_roundtrip() {
        let c = TileCoord { x: 10, y: 20 };
        let c2 = c;
        assert_eq!(c, c2);
        let json = serde_json::to_string(&c).unwrap();
        let back: TileCoord = serde_json::from_str(&json).unwrap();
        assert_eq!(c, back);
    }

    #[test]
    fn test_unit_type_id_roundtrip() {
        let id = UnitTypeId(42);
        let json = serde_json::to_string(&id).unwrap();
        let back: UnitTypeId = serde_json::from_str(&json).unwrap();
        assert_eq!(id, back);
    }

    #[test]
    fn test_resource_id_roundtrip() {
        let id = ResourceId(7);
        let json = serde_json::to_string(&id).unwrap();
        let back: ResourceId = serde_json::from_str(&json).unwrap();
        assert_eq!(id, back);
    }

    #[test]
    fn test_improvement_id_roundtrip() {
        let id = ImprovementId(99);
        let json = serde_json::to_string(&id).unwrap();
        let back: ImprovementId = serde_json::from_str(&json).unwrap();
        assert_eq!(id, back);
    }
}
