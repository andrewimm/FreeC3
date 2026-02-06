use rand::SeedableRng;
use rand_chacha::ChaCha8Rng;
use serde::{Deserialize, Serialize};

use crate::tile::{Terrain, TileStore};
use crate::types::PlayerId;
use crate::unit::UnitStore;
use crate::unit_type::UnitTypeRegistry;

/// Configuration for creating a new game world.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorldConfig {
    pub width: u32,
    pub height: u32,
    pub wrap_x: bool,
    pub num_players: u8,
    pub seed: u64,
}

/// A player in the game.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Player {
    pub id: PlayerId,
    pub name: String,
    pub alive: bool,
}

/// All game state in one struct.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct World {
    pub tiles: TileStore,
    pub units: UnitStore,
    pub unit_types: UnitTypeRegistry,
    pub players: Vec<Player>,
    pub turn: u32,
    pub current_player: PlayerId,
    #[serde(skip, default = "default_rng")]
    pub rng: ChaCha8Rng,
    /// The seed used to create this world's RNG, stored for serialization.
    pub rng_seed: u64,
    /// Number of RNG calls made, for deterministic reconstruction.
    pub rng_calls: u64,
}

fn default_rng() -> ChaCha8Rng {
    ChaCha8Rng::seed_from_u64(0)
}

impl World {
    /// Reconstructs the RNG from the stored seed and replays `rng_calls`
    /// draws to restore the exact RNG state. Must be called after
    /// deserialization.
    pub fn restore_rng(&mut self) {
        use rand::RngCore;
        self.rng = ChaCha8Rng::seed_from_u64(self.rng_seed);
        for _ in 0..self.rng_calls {
            self.rng.next_u64();
        }
    }

    /// Creates a new world from the given configuration.
    pub fn new(config: &WorldConfig) -> Self {
        let players: Vec<Player> = (0..config.num_players)
            .map(|i| Player {
                id: PlayerId(i),
                name: format!("Player {}", i),
                alive: true,
            })
            .collect();

        World {
            tiles: TileStore::new(
                config.width,
                config.height,
                config.wrap_x,
                Terrain::Grassland,
                config.num_players,
            ),
            units: UnitStore::new(),
            unit_types: UnitTypeRegistry::new(),
            players,
            turn: 1,
            current_player: PlayerId(0),
            rng: ChaCha8Rng::seed_from_u64(config.seed),
            rng_seed: config.seed,
            rng_calls: 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_config() -> WorldConfig {
        WorldConfig {
            width: 10,
            height: 10,
            wrap_x: true,
            num_players: 2,
            seed: 42,
        }
    }

    #[test]
    fn test_world_new() {
        let world = World::new(&test_config());
        assert_eq!(world.tiles.width, 10);
        assert_eq!(world.tiles.height, 10);
        assert!(world.tiles.wrap_x);
        assert_eq!(world.units.count(), 0);
        assert_eq!(world.players.len(), 2);
        assert_eq!(world.turn, 1);
        assert_eq!(world.current_player, PlayerId(0));
        assert!(world.players[0].alive);
        assert!(world.players[1].alive);
    }

    #[test]
    fn test_world_serialization_roundtrip() {
        use crate::tile::Terrain;
        use crate::types::{TileCoord, UnitTypeId};
        use crate::unit_type::UnitType;

        let mut world = World::new(&test_config());

        // Set some terrain
        let idx = world.tiles.idx(3, 3);
        world.tiles.terrain[idx] = Terrain::Mountain;

        // Register a unit type and spawn a unit
        let warrior = UnitType {
            id: UnitTypeId(0),
            name: "warrior".to_string(),
            attack: 1,
            defense: 1,
            movement: 1,
            max_hp: 3,
            cost: 10,
            category: "melee".to_string(),
            traits: vec![],
            replaces: None,
            requires_civ: None,
        };
        let wid = world.unit_types.register(warrior.clone());
        let uid = world
            .units
            .spawn(wid, PlayerId(0), TileCoord { x: 5, y: 5 }, &warrior);

        // Serialize
        let json = serde_json::to_string(&world).unwrap();
        let mut back: World = serde_json::from_str(&json).unwrap();
        back.restore_rng();

        // Verify
        let back_idx = back.tiles.idx(3, 3);
        assert_eq!(back.tiles.terrain[back_idx], Terrain::Mountain);
        assert_eq!(back.units.count(), 1);
        let unit_idx = back.units.get(uid).unwrap();
        assert_eq!(back.units.position[unit_idx], TileCoord { x: 5, y: 5 });
        assert_eq!(back.players.len(), 2);
        assert_eq!(back.players[0].name, "Player 0");
        assert_eq!(back.unit_types.get_by_name("warrior").unwrap().attack, 1);
    }
}
