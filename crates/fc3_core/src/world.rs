use rand::SeedableRng;
use rand_chacha::ChaCha8Rng;
use serde::{Deserialize, Serialize};

use crate::action::ActionRegistry;
use crate::building::BuildingRegistry;
use crate::city::{CityStore, ProductionItem};
use crate::civilization::CivRegistry;
use crate::difficulty::DifficultyRegistry;
use crate::experience::ExperienceRegistry;
use crate::government::GovernmentRegistry;
use crate::id::{CityId, UnitId};
use crate::protocol::{
    CitySnapshot, Event, FringeTile, PlayerView, TileSnapshot, UnitSnapshot, UnitSupport,
};
use crate::tech::TechRegistry;
use crate::tile::{Terrain, TileStore, Visibility};
use crate::types::{PlayerId, TileCoord, UnitTypeId};
use crate::unit::UnitStore;
use crate::unit_type::UnitTypeRegistry;

/// Configuration for creating a new game world.
///
/// **Dimension constraint**: When both `wrap_x` and `wrap_y` are true (torus topology),
/// `width` must be a multiple of `height`. The isometric display maps tiles to vertical
/// bands based on their diagonal `(x + y) % height`. If `width % height != 0`, tiles
/// that are logically adjacent across the x-boundary land on different diagonal bands,
/// creating a visible vertical gap at the seam that cannot be fixed in the renderer.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorldConfig {
    pub width: u32,
    pub height: u32,
    pub wrap_x: bool,
    #[serde(default)]
    pub wrap_y: bool,
    pub num_players: u8,
    pub seed: u64,
}

/// A player in the game.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Player {
    pub id: PlayerId,
    pub name: String,
    pub alive: bool,
    pub gold: i32,
    pub science: i32,
    pub culture: i32,
    pub researching: Option<String>,
    pub researched_techs: Vec<String>,
    pub civilization: Option<String>,
    /// The id of the government the player is under
    #[serde(default)]
    pub government: Option<String>,
    /// What the player's units cost to keep, as the rules last worked it out
    /// (`Engine::refresh_unit_support`)
    #[serde(default)]
    pub unit_support: UnitSupport,
    /// Whether a person plays this player, and not the computer. The rules may
    /// treat the two differently: a level of difficulty has constants for each.
    #[serde(default)]
    pub human: bool,
}

/// All game state in one struct. `Engine::save_game` writes it out as a
/// `SavedGame`, and `Engine::load_game` builds it again from one.
#[derive(Debug, Clone)]
pub struct World {
    pub tiles: TileStore,
    pub units: UnitStore,
    pub cities: CityStore,
    pub unit_types: UnitTypeRegistry,
    pub action_registry: ActionRegistry,
    pub tech_registry: TechRegistry,
    pub building_registry: BuildingRegistry,
    pub civilization_registry: CivRegistry,
    pub government_registry: GovernmentRegistry,
    pub difficulty_registry: DifficultyRegistry,
    pub experience_levels: ExperienceRegistry,
    /// The id of the level of difficulty the game is played at
    pub difficulty: Option<String>,
    pub players: Vec<Player>,
    pub turn: u32,
    /// The year that the turn is and how players are shown it ("4000 BC"), as
    /// the rules worked them out from the turn (`Engine::settle_date`)
    pub year: i32,
    pub date: String,
    pub current_player: PlayerId,
    pub rng: ChaCha8Rng,
    /// The seed that the RNG was made from. With how far the RNG has run, it
    /// says all there is to say about the RNG.
    pub rng_seed: u64,
    /// Pending events queued by Lua API functions during action on_complete.
    pub pending_events: Vec<Event>,
    /// Pending city IDs that need post-processing (reassign tiles, hooks).
    pub pending_city_ids: Vec<CityId>,
    /// Set when something changed that the support of units may hang on, and
    /// cleared when the engine has asked the rules again
    pub unit_support_stale: bool,
    /// Set when something changed that the borders may hang on (a city founded,
    /// taken, or with other culture), and cleared when the engine has asked the
    /// rules again whose land each tile is
    pub borders_stale: bool,
    /// Set when the rules have put a unit on the map, and cleared when the
    /// engine has worked out again what every player sees
    pub sight_stale: bool,
    /// Tiles of which the rules have changed anything, and cities they have changed, since the engine last brought what it
    /// derives from them up to date (`Engine::settle_changes`).
    pub changed_tiles: Vec<TileCoord>,
    pub changed_cities: Vec<CityId>,
}

impl World {
    /// How far the RNG has run since it was seeded, in the words it has given
    /// out. A saved game holds this beside the seed.
    pub fn rng_position(&self) -> u64 {
        self.rng.get_word_pos() as u64
    }

    /// Puts the RNG where it was after `position` words from `seed`.
    pub fn restore_rng(&mut self, seed: u64, position: u64) {
        self.rng_seed = seed;
        self.rng = ChaCha8Rng::seed_from_u64(seed);
        self.rng.set_word_pos(position.into());
    }

    /// Puts a new unit of a type on the map, at the level of experience that new
    /// units have and with all the hit points of the level. None for a type that
    /// is not defined.
    pub fn spawn_unit(
        &mut self,
        unit_type: UnitTypeId,
        owner: PlayerId,
        at: TileCoord,
    ) -> Option<UnitId> {
        let template = self.unit_types.get(unit_type)?;
        let id = self.units.spawn(unit_type, owner, at, template);
        let idx = id.index as usize;
        if self.set_unit_experience(idx, self.experience_levels.initial()) {
            self.units.hp[idx] = self.units.max_hp[idx];
        }
        Some(id)
    }

    /// Puts the unit in a slot at the level of experience at a place among the
    /// levels. It can have the hit points of the level and those of its type, and
    /// keeps those it has as far as that goes. False, and nothing changes, for a
    /// level that is not defined.
    pub fn set_unit_experience(&mut self, idx: usize, place: usize) -> bool {
        let (Some(level), Ok(stored)) = (self.experience_levels.get(place), u8::try_from(place))
        else {
            return false;
        };
        let unit_type = self.unit_types.get(self.units.unit_type[idx]);
        let max_hp = level.hit_points + unit_type.map_or(0, |unit_type| unit_type.hp_bonus);
        self.units.experience[idx] = stored;
        self.units.max_hp[idx] = max_hp;
        self.units.hp[idx] = self.units.hp[idx].min(max_hp);
        true
    }

    fn tile_snapshot(&self, idx: usize, visibility: Visibility) -> TileSnapshot {
        TileSnapshot {
            coord: self.tiles.coords(idx),
            terrain: self.tiles.terrain[idx],
            vegetation: self.tiles.vegetation[idx],
            improvement: self.tiles.improvement[idx],
            road_level: self.tiles.road_level[idx],
            river_edges: self.tiles.river_edges[idx],
            owner: self.tiles.owner[idx],
            visibility,
        }
    }

    fn unit_snapshot(&self, id: UnitId, idx: usize) -> UnitSnapshot {
        // Every unit has a type that is defined: an empty one stands in otherwise
        let unit_type = self.unit_types.shared(self.units.unit_type[idx]);
        let experience = self
            .experience_levels
            .get(self.units.experience[idx].into());
        let current_action = self.units.current_action[idx].clone();
        let current_action_animation = current_action
            .as_ref()
            .and_then(|aid| self.action_registry.get(aid))
            .and_then(|def| def.animation_name.clone());
        UnitSnapshot {
            id,
            unit_type: unit_type.cloned().unwrap_or_default(),
            owner: self.units.owner[idx],
            position: self.units.position[idx],
            hp: self.units.hp[idx],
            max_hp: self.units.max_hp[idx],
            experience: experience.cloned().unwrap_or_default(),
            movement: self.units.movement[idx],
            max_movement: self.units.max_movement[idx],
            fortified: self.units.fortified[idx],
            skipped: self.units.skipped[idx],
            current_action,
            current_action_animation,
            destination: self.units.destination[idx],
            direction: self.units.direction[idx],
        }
    }

    /// Returns the name of a production item, empty if its type is unknown.
    pub fn production_item_name(&self, item: &ProductionItem) -> String {
        match item {
            ProductionItem::Unit { unit_type_id } => self
                .unit_types
                .get(*unit_type_id)
                .map(|ut| ut.name.clone())
                .unwrap_or_default(),
            ProductionItem::Building { building_id } => self
                .building_registry
                .get(building_id)
                .map(|b| b.name.clone())
                .unwrap_or_default(),
            ProductionItem::Wealth => "wealth".to_string(),
        }
    }

    /// What a city's owner knows about it.
    fn own_city_snapshot(&self, id: CityId, idx: usize) -> CitySnapshot {
        let producing = self.cities.producing[idx].as_ref();
        CitySnapshot {
            food_stockpile: Some(self.cities.food_stockpile[idx]),
            food_per_turn: Some(self.cities.food_per_turn[idx]),
            shield_stockpile: Some(self.cities.shield_stockpile[idx]),
            shields_per_turn: Some(self.cities.shields_per_turn[idx]),
            commerce_per_turn: Some(self.cities.commerce_per_turn[idx]),
            producing: producing.map(|item| self.production_item_name(item)),
            worked_tiles: Some(self.cities.worked_tiles[idx].clone()),
            idle_citizens: Some(self.cities.idle_citizens[idx]),
            production_cost: producing.map(|_| self.cities.production_cost[idx]),
            food_growth_threshold: Some(self.cities.growth_threshold[idx]),
            buildings: Some(self.cities.buildings[idx].clone()),
            culture: Some(self.cities.culture[idx]),
            culture_per_turn: Some(self.cities.culture_per_turn[idx]),
            ..self.foreign_city_snapshot(id, idx)
        }
    }

    /// What other players can know about a city.
    fn foreign_city_snapshot(&self, id: CityId, idx: usize) -> CitySnapshot {
        CitySnapshot {
            id,
            name: self.cities.name[idx].clone(),
            owner: self.cities.owner[idx],
            position: self.cities.position[idx],
            population: self.cities.population[idx],
            food_stockpile: None,
            food_per_turn: None,
            shield_stockpile: None,
            shields_per_turn: None,
            commerce_per_turn: None,
            producing: None,
            worked_tiles: None,
            idle_citizens: None,
            production_cost: None,
            food_growth_threshold: None,
            buildings: None,
            culture: None,
            culture_per_turn: None,
        }
    }

    /// Returns the commerce per turn of a player's cities and the maintenance of
    /// their buildings.
    pub fn commerce_and_maintenance(&self, player: PlayerId) -> (i32, i32) {
        let mut commerce = 0;
        let mut maintenance = 0;
        for (_, idx) in self.cities.iter_alive() {
            if self.cities.owner[idx] == player {
                commerce += self.cities.commerce_per_turn[idx];
                for bid in &self.cities.buildings[idx] {
                    if let Some(def) = self.building_registry.get(bid) {
                        maintenance += def.maintenance;
                    }
                }
            }
        }
        (commerce, maintenance)
    }

    /// Builds the view of the world visible to the given player.
    /// Only tiles with `Revealed` or `Visible` status are included.
    /// Only units on `Visible` tiles are included.
    pub fn build_player_view(&self, player: PlayerId) -> PlayerView {
        let visibility = self.tiles.player_visibility(player);

        let visible_tiles: Vec<TileSnapshot> = visibility
            .iter()
            .enumerate()
            .filter(|(_, vis)| **vis != Visibility::Unseen)
            .map(|(idx, vis)| self.tile_snapshot(idx, *vis))
            .collect();

        // Collect fringe tiles: unseen neighbors of discovered tiles (terrain only)
        let mut fringe_tiles = Vec::new();
        let mut in_fringe = vec![false; visibility.len()];
        for snap in &visible_tiles {
            for idx in self.tiles.neighbor_indices(snap.coord.x, snap.coord.y) {
                if visibility[idx] == Visibility::Unseen && !in_fringe[idx] {
                    in_fringe[idx] = true;
                    fringe_tiles.push(FringeTile {
                        coord: self.tiles.coords(idx),
                        terrain: self.tiles.terrain[idx],
                        vegetation: self.tiles.vegetation[idx],
                    });
                }
            }
        }

        let mut known_units = Vec::new();
        for (uid, idx) in self.units.iter_alive() {
            let pos = self.units.position[idx];
            if self.tiles.get_visibility(player, pos.x, pos.y) == Visibility::Visible {
                let mut unit = self.unit_snapshot(uid, idx);
                if unit.owner != player {
                    // Where an enemy unit is headed is not for the player to know
                    unit.destination = None;
                }
                known_units.push(unit);
            }
        }

        let mut own_cities = Vec::new();
        let mut known_cities = Vec::new();
        for (cid, idx) in self.cities.iter_alive() {
            let pos = self.cities.position[idx];
            if self.cities.owner[idx] == player {
                own_cities.push(self.own_city_snapshot(cid, idx));
            } else if self.tiles.get_visibility(player, pos.x, pos.y) != Visibility::Unseen {
                known_cities.push(self.foreign_city_snapshot(cid, idx));
            }
        }

        let me = self.players.get(player.0 as usize);
        let (gold, science, culture, researching, researched_techs, civilization) = me
            .map(|p| {
                (
                    p.gold,
                    p.science,
                    p.culture,
                    p.researching.clone(),
                    p.researched_techs.clone(),
                    p.civilization.clone(),
                )
            })
            .unwrap_or_default();
        let government = me.and_then(|p| p.government.clone());
        let government_name = government
            .as_ref()
            .and_then(|id| self.government_registry.get(id))
            .map(|def| def.name.clone());
        let unit_support = me.map(|p| p.unit_support).unwrap_or_default();

        let civ_def = civilization
            .as_ref()
            .and_then(|cid| self.civilization_registry.get(cid));
        let tech_def = researching
            .as_ref()
            .and_then(|tid| self.tech_registry.get(tid));

        // Science per turn is all of the commerce
        let (science_per_turn, maintenance) = self.commerce_and_maintenance(player);
        let gold_per_turn = science_per_turn - maintenance - unit_support.cost;

        let research_turns_left = tech_def.map(|tdef| {
            let remaining = tdef.cost - science;
            if science_per_turn > 0 {
                (remaining + science_per_turn - 1) / science_per_turn // ceil division
            } else if remaining <= 0 {
                0
            } else {
                -1 // infinite
            }
        });

        PlayerView {
            player,
            turn: self.turn,
            year: self.year,
            date: self.date.clone(),
            gold,
            science,
            culture,
            researching_name: tech_def.map(|def| def.name.clone()),
            researched_techs,
            science_per_turn,
            gold_per_turn,
            unit_support,
            research_turns_left,
            government,
            government_name,
            civ_adjective: civ_def.map(|def| def.adjective.clone()),
            civ_name: civ_def.map(|def| def.name.clone()),
            civ_noun: civ_def.map(|def| def.noun.clone()),
            researching,
            civilization,
            map_width: self.tiles.width,
            map_height: self.tiles.height,
            wrap_x: self.tiles.wrap_x,
            wrap_y: self.tiles.wrap_y,
            visible_tiles,
            fringe_tiles,
            known_units,
            own_cities,
            known_cities,
        }
    }

    /// Builds a debug view with all tiles as Visible, all units shown, and all cities shown.
    /// Uses the given player for economy/research data.
    pub fn build_debug_view(&self, player: PlayerId) -> PlayerView {
        PlayerView {
            visible_tiles: (0..self.tiles.terrain.len())
                .map(|idx| self.tile_snapshot(idx, Visibility::Visible))
                .collect(),
            fringe_tiles: Vec::new(), // No fringe when all tiles visible
            known_units: self
                .units
                .iter_alive()
                .map(|(uid, idx)| self.unit_snapshot(uid, idx))
                .collect(),
            known_cities: self
                .cities
                .iter_alive()
                .filter(|&(_, idx)| self.cities.owner[idx] != player)
                .map(|(cid, idx)| self.foreign_city_snapshot(cid, idx))
                .collect(),
            ..self.build_player_view(player)
        }
    }

    /// Creates a new world with noise-based terrain from the given configuration.
    pub fn new_with_terrain(config: &WorldConfig) -> Self {
        let tiles = crate::mapgen::generate_map(
            config.width,
            config.height,
            config.wrap_x,
            config.wrap_y,
            config.num_players,
            config.seed,
        );
        Self::with_tiles(config, tiles)
    }

    /// Creates a new world with flat grassland from the given configuration.
    ///
    /// # Panics
    ///
    /// Panics if both `wrap_x` and `wrap_y` are true and `width % height != 0`.
    pub fn new(config: &WorldConfig) -> Self {
        assert!(
            !(config.wrap_x && config.wrap_y) || config.width.is_multiple_of(config.height),
            "Torus maps (wrap_x + wrap_y) require width ({}) to be a multiple of height ({})",
            config.width,
            config.height,
        );
        Self::blank(config)
    }

    /// A world of flat grassland, whatever its size: what a saved game is
    /// loaded into. A game may have been played on a map that `new` turns down,
    /// since generated maps are not held to the same rule.
    pub(crate) fn blank(config: &WorldConfig) -> Self {
        let tiles = TileStore::new(
            config.width,
            config.height,
            config.wrap_x,
            config.wrap_y,
            Terrain::Grassland,
            config.num_players,
        );
        Self::with_tiles(config, tiles)
    }

    /// Creates a new world on the given map, with nothing on it yet.
    fn with_tiles(config: &WorldConfig, tiles: TileStore) -> Self {
        let players: Vec<Player> = (0..config.num_players)
            .map(|i| Player {
                id: PlayerId(i),
                name: format!("Player {}", i),
                alive: true,
                gold: 0,
                science: 0,
                culture: 0,
                researching: None,
                researched_techs: Vec::new(),
                civilization: None,
                government: None,
                unit_support: UnitSupport::default(),
                human: false,
            })
            .collect();

        World {
            tiles,
            units: UnitStore::new(),
            cities: CityStore::new(),
            unit_types: UnitTypeRegistry::new(),
            action_registry: ActionRegistry::new(),
            tech_registry: TechRegistry::new(),
            building_registry: BuildingRegistry::new(),
            civilization_registry: CivRegistry::new(),
            government_registry: GovernmentRegistry::new(),
            difficulty_registry: DifficultyRegistry::new(),
            experience_levels: ExperienceRegistry::new(),
            difficulty: None,
            players,
            turn: 1,
            year: 1,
            date: String::new(),
            current_player: PlayerId(0),
            rng: ChaCha8Rng::seed_from_u64(config.seed),
            rng_seed: config.seed,
            pending_events: Vec::new(),
            pending_city_ids: Vec::new(),
            unit_support_stale: false,
            borders_stale: false,
            sight_stale: false,
            changed_tiles: Vec::new(),
            changed_cities: Vec::new(),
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
            wrap_y: false,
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
    fn test_rng_goes_on_from_a_restored_position() {
        use rand::Rng;

        let mut world = World::new(&test_config());
        for _ in 0..5 {
            world.rng.gen_range(0..1000);
        }
        let (seed, position) = (world.rng_seed, world.rng_position());
        let expected: Vec<u32> = (0..8).map(|_| world.rng.gen_range(0..1000)).collect();

        let mut other = World::new(&WorldConfig {
            seed: 7,
            ..test_config()
        });
        other.restore_rng(seed, position);
        let drawn: Vec<u32> = (0..8).map(|_| other.rng.gen_range(0..1000)).collect();
        assert_eq!(drawn, expected);
    }

    #[test]
    fn test_player_view_respects_fog_of_war() {
        use crate::types::{TileCoord, UnitTypeId};
        use crate::unit_type::UnitType;

        let mut world = World::new(&test_config());

        let warrior = UnitType {
            id: UnitTypeId(0),
            name: "warrior".to_string(),
            attack: 1,
            defense: 1,
            movement: 1,
            hp_bonus: 3,
            cost: 10,
            class: "land".to_string(),
            traits: vec![],
            actions: vec![],
            replaces: None,
            requires_civ: None,
            art_ini: None,
            icon: None,
        };
        let wid = world.unit_types.register(warrior.clone());

        // Player 0 has visibility around (0,0)
        world
            .tiles
            .set_visibility(PlayerId(0), 0, 0, Visibility::Visible);
        world
            .tiles
            .set_visibility(PlayerId(0), 1, 0, Visibility::Visible);
        world
            .tiles
            .set_visibility(PlayerId(0), 0, 1, Visibility::Visible);

        // Player 1's unit at (9,9) — not visible to player 0
        let _p1_unit = world
            .units
            .spawn(wid, PlayerId(1), TileCoord { x: 9, y: 9 }, &warrior);

        // Player 0's unit at (0,0) — visible to player 0
        let _p0_unit = world
            .units
            .spawn(wid, PlayerId(0), TileCoord { x: 0, y: 0 }, &warrior);

        let view = world.build_player_view(PlayerId(0));

        // Should include only visible/revealed tiles
        assert_eq!(view.visible_tiles.len(), 3);
        assert_eq!(view.player, PlayerId(0));
        assert_eq!(view.turn, 1);

        // Should only include player 0's unit (on visible tile)
        // Player 1's unit at (9,9) is on an Unseen tile — not included
        assert_eq!(view.known_units.len(), 1);
        assert_eq!(view.known_units[0].owner, PlayerId(0));
        assert_eq!(view.known_units[0].position, TileCoord { x: 0, y: 0 });
    }

    #[test]
    fn test_player_view_includes_enemy_units_on_visible_tiles() {
        use crate::types::{TileCoord, UnitTypeId};
        use crate::unit_type::UnitType;

        let mut world = World::new(&test_config());

        let warrior = UnitType {
            id: UnitTypeId(0),
            name: "warrior".to_string(),
            attack: 1,
            defense: 1,
            movement: 1,
            hp_bonus: 3,
            cost: 10,
            class: "land".to_string(),
            traits: vec![],
            actions: vec![],
            replaces: None,
            requires_civ: None,
            art_ini: None,
            icon: None,
        };
        let wid = world.unit_types.register(warrior.clone());

        // Player 0 can see tile (5,5)
        world
            .tiles
            .set_visibility(PlayerId(0), 5, 5, Visibility::Visible);

        // Player 1's unit at (5,5) — visible to player 0
        let _p1_unit = world
            .units
            .spawn(wid, PlayerId(1), TileCoord { x: 5, y: 5 }, &warrior);

        let view = world.build_player_view(PlayerId(0));
        assert_eq!(view.known_units.len(), 1);
        assert_eq!(view.known_units[0].owner, PlayerId(1));
    }

    #[test]
    fn test_player_view_revealed_tiles_no_units() {
        use crate::types::{TileCoord, UnitTypeId};
        use crate::unit_type::UnitType;

        let mut world = World::new(&test_config());

        let warrior = UnitType {
            id: UnitTypeId(0),
            name: "warrior".to_string(),
            attack: 1,
            defense: 1,
            movement: 1,
            hp_bonus: 3,
            cost: 10,
            class: "land".to_string(),
            traits: vec![],
            actions: vec![],
            replaces: None,
            requires_civ: None,
            art_ini: None,
            icon: None,
        };
        let wid = world.unit_types.register(warrior.clone());

        // Tile (3,3) is Revealed (previously seen, no longer in sight)
        world
            .tiles
            .set_visibility(PlayerId(0), 3, 3, Visibility::Revealed);

        // Enemy unit on the Revealed tile — should NOT appear in view
        let _p1_unit = world
            .units
            .spawn(wid, PlayerId(1), TileCoord { x: 3, y: 3 }, &warrior);

        let view = world.build_player_view(PlayerId(0));

        // Tile should be included (it's Revealed)
        assert_eq!(view.visible_tiles.len(), 1);
        assert_eq!(view.visible_tiles[0].visibility, Visibility::Revealed);

        // But no units (not Visible, just Revealed)
        assert_eq!(view.known_units.len(), 0);
    }

    #[test]
    fn test_player_view_serializes() {
        let world = World::new(&test_config());
        let view = world.build_player_view(PlayerId(0));
        let json = serde_json::to_string(&view).unwrap();
        let _back: crate::protocol::PlayerView = serde_json::from_str(&json).unwrap();
    }
}
