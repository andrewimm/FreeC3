use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::dynamic::DynamicColumns;
use crate::id::{CityId, GenId};
use crate::types::{PlayerId, TileCoord, UnitTypeId};

/// What a city is currently producing.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum ProductionItem {
    Unit { unit_type_id: UnitTypeId },
    Building { building_id: String },
    Wealth,
}

/// Structure-of-Arrays storage for all cities in the game.
///
/// Uses generational indices for safe handle reuse, same pattern as UnitStore.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CityStore {
    // Bookkeeping
    pub generation: Vec<u32>,
    pub alive: Vec<bool>,
    pub(crate) free_list: Vec<u32>,
    pub(crate) count: usize,

    // Identity
    pub name: Vec<String>,
    pub owner: Vec<PlayerId>,

    // Spatial
    pub position: Vec<TileCoord>,

    // Population
    pub population: Vec<i32>,

    // Food
    pub food_stockpile: Vec<i32>,
    pub food_per_turn: Vec<i32>,
    /// Food the city needs in store to grow, as the rules last gave it
    pub growth_threshold: Vec<i32>,

    // Production
    pub shield_stockpile: Vec<i32>,
    pub shields_per_turn: Vec<i32>,

    // Commerce
    pub commerce_per_turn: Vec<i32>,

    // Build queue
    pub producing: Vec<Option<ProductionItem>>,
    pub production_cost: Vec<i32>,

    // Worked tiles per city: its center, then the tile of each citizen that has one
    pub worked_tiles: Vec<Vec<TileCoord>>,
    /// Citizens that work no tile
    pub idle_citizens: Vec<i32>,

    // Buildings constructed in each city
    pub buildings: Vec<Vec<String>>,
    /// The turn in which each of a city's buildings was built, under the
    /// building's id. The rules tell a building's age by it.
    pub building_turns: Vec<BTreeMap<String, u32>>,

    /// The culture the city has gathered, and what a turn adds to it as the rules
    /// last gave it
    pub culture: Vec<i32>,
    pub culture_per_turn: Vec<i32>,
    /// The turn the city was founded in: of two cities, the older has the lower
    pub founded: Vec<u32>,

    // Mod-defined attributes
    pub dynamic: DynamicColumns,
}

impl CityStore {
    /// Creates a new empty city store.
    pub fn new() -> Self {
        CityStore {
            generation: Vec::new(),
            alive: Vec::new(),
            free_list: Vec::new(),
            count: 0,
            name: Vec::new(),
            owner: Vec::new(),
            position: Vec::new(),
            population: Vec::new(),
            food_stockpile: Vec::new(),
            food_per_turn: Vec::new(),
            growth_threshold: Vec::new(),
            shield_stockpile: Vec::new(),
            shields_per_turn: Vec::new(),
            commerce_per_turn: Vec::new(),
            producing: Vec::new(),
            production_cost: Vec::new(),
            worked_tiles: Vec::new(),
            idle_citizens: Vec::new(),
            buildings: Vec::new(),
            building_turns: Vec::new(),
            culture: Vec::new(),
            culture_per_turn: Vec::new(),
            founded: Vec::new(),
            dynamic: DynamicColumns::new(),
        }
    }

    /// Puts a building in the city at an index, built in the turn given. False
    /// if one like it stands there already.
    pub fn add_building(&mut self, idx: usize, building: &str, turn: u32) -> bool {
        if self.buildings[idx].iter().any(|b| b == building) {
            return false;
        }
        self.buildings[idx].push(building.to_string());
        self.building_turns[idx].insert(building.to_string(), turn);
        true
    }

    /// Takes a building from the city at an index. False if none like it
    /// stands there.
    pub fn remove_building(&mut self, idx: usize, building: &str) -> bool {
        let Some(at) = self.buildings[idx].iter().position(|b| b == building) else {
            return false;
        };
        self.buildings[idx].remove(at);
        self.building_turns[idx].remove(building);
        true
    }

    /// Returns the number of living cities.
    pub fn count(&self) -> usize {
        self.count
    }

    /// Adds a slot that holds no city, and returns its index.
    fn push_slot(&mut self) -> usize {
        let i = self.generation.len();
        self.generation.push(0);
        self.alive.push(false);
        self.name.push(String::new());
        self.owner.push(PlayerId(0));
        self.position.push(TileCoord { x: 0, y: 0 });
        self.population.push(0);
        self.food_stockpile.push(0);
        self.food_per_turn.push(0);
        self.growth_threshold.push(0);
        self.shield_stockpile.push(0);
        self.shields_per_turn.push(0);
        self.commerce_per_turn.push(0);
        self.producing.push(None);
        self.production_cost.push(0);
        self.worked_tiles.push(Vec::new());
        self.idle_citizens.push(0);
        self.buildings.push(Vec::new());
        self.building_turns.push(BTreeMap::new());
        self.culture.push(0);
        self.culture_per_turn.push(0);
        self.founded.push(0);
        self.dynamic.grow(i + 1);
        i
    }

    /// Puts a new city of one citizen into a slot that holds none, with nothing
    /// left of the city that was there before.
    fn occupy(&mut self, i: usize, name: String, owner: PlayerId, position: TileCoord) -> CityId {
        self.alive[i] = true;
        self.name[i] = name;
        self.owner[i] = owner;
        self.position[i] = position;
        self.population[i] = 1;
        self.food_stockpile[i] = 0;
        self.food_per_turn[i] = 0;
        self.growth_threshold[i] = 0;
        self.shield_stockpile[i] = 0;
        self.shields_per_turn[i] = 0;
        self.commerce_per_turn[i] = 0;
        self.producing[i] = None;
        self.production_cost[i] = 0;
        self.worked_tiles[i] = Vec::new();
        self.idle_citizens[i] = 0;
        self.buildings[i] = Vec::new();
        self.building_turns[i] = BTreeMap::new();
        self.culture[i] = 0;
        self.culture_per_turn[i] = 0;
        self.founded[i] = 0;
        self.dynamic.reset(i);
        self.count += 1;
        GenId {
            index: i as u32,
            generation: self.generation[i],
        }
    }

    /// Spawns a new city, reusing a free-list slot if available.
    pub fn spawn(&mut self, name: String, owner: PlayerId, position: TileCoord) -> CityId {
        let i = match self.free_list.pop() {
            Some(free) => free as usize,
            None => self.push_slot(),
        };
        self.occupy(i, name, owner, position)
    }

    /// Spawns a city under a handle of the caller's choosing, as a saved game
    /// does to give every city the handle it had. The slots below it that do not
    /// exist yet are made, and hold nothing until `set_free_slots` says in which
    /// order they are to be filled. Returns false, and spawns nothing, if the slot
    /// holds a city.
    pub fn spawn_at(
        &mut self,
        id: CityId,
        name: String,
        owner: PlayerId,
        position: TileCoord,
    ) -> bool {
        let i = id.index as usize;
        while self.generation.len() <= i {
            self.push_slot();
        }
        if self.alive[i] {
            return false;
        }
        self.free_list.retain(|&free| free != id.index);
        self.generation[i] = id.generation;
        self.occupy(i, name, owner, position);
        true
    }

    /// The slots that hold no city, each with the generation that the next city
    /// in it gets. `spawn` fills the last of them first.
    pub fn free_slots(&self) -> Vec<CityId> {
        let slot = |&index: &u32| GenId {
            index,
            generation: self.generation[index as usize],
        };
        self.free_list.iter().map(slot).collect()
    }

    /// Says which slots are free, with what generations and in what order: the
    /// counterpart of `free_slots`. Empty slots that the list leaves out are
    /// filled after those it names. Returns false, and changes nothing, if the
    /// list names a slot twice or one that holds a city.
    pub fn set_free_slots(&mut self, slots: &[CityId]) -> bool {
        let named = |index: u32| slots.iter().filter(|slot| slot.index == index).count();
        let taken = |slot: &CityId| self.alive.get(slot.index as usize) == Some(&true);
        if slots
            .iter()
            .any(|slot| named(slot.index) > 1 || taken(slot))
        {
            return false;
        }
        for slot in slots {
            while self.generation.len() <= slot.index as usize {
                self.push_slot();
            }
            self.generation[slot.index as usize] = slot.generation;
        }
        let unnamed = (0..self.alive.len() as u32)
            .filter(|&index| !self.alive[index as usize] && named(index) == 0);
        self.free_list = unnamed.rev().collect();
        self.free_list.extend(slots.iter().map(|slot| slot.index));
        true
    }

    /// Destroys a city by its handle. Returns `true` if the city was alive
    /// and successfully destroyed, `false` if the handle was stale.
    pub fn destroy(&mut self, id: CityId) -> bool {
        let Some(idx) = self.get(id) else {
            return false;
        };
        self.alive[idx] = false;
        self.generation[idx] += 1;
        self.free_list.push(id.index);
        self.count -= 1;
        true
    }

    /// Returns the raw array index if the given handle is valid.
    pub fn get(&self, id: CityId) -> Option<usize> {
        let idx = id.index as usize;
        if idx >= self.generation.len() {
            return None;
        }
        if self.generation[idx] == id.generation && self.alive[idx] {
            Some(idx)
        } else {
            None
        }
    }

    /// Returns true if the handle refers to a living city.
    pub fn is_alive(&self, id: CityId) -> bool {
        self.get(id).is_some()
    }

    /// Iterates over all living cities, yielding `(CityId, raw_index)`.
    pub fn iter_alive(&self) -> impl Iterator<Item = (CityId, usize)> + '_ {
        self.alive
            .iter()
            .enumerate()
            .filter(|(_, alive)| **alive)
            .map(|(i, _)| {
                let id = GenId {
                    index: i as u32,
                    generation: self.generation[i],
                };
                (id, i)
            })
    }
}

impl Default for CityStore {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_empty_store() {
        let store = CityStore::new();
        assert_eq!(store.count(), 0);
    }

    #[test]
    fn test_spawn_city_fields() {
        let mut store = CityStore::new();
        let pos = TileCoord { x: 5, y: 5 };
        let id = store.spawn("Alexandria".to_string(), PlayerId(0), pos);

        assert_eq!(store.count(), 1);
        let idx = store.get(id).unwrap();
        assert_eq!(store.name[idx], "Alexandria");
        assert_eq!(store.owner[idx], PlayerId(0));
        assert_eq!(store.position[idx], pos);
        assert_eq!(store.population[idx], 1);
        assert_eq!(store.food_stockpile[idx], 0);
        assert_eq!(store.shield_stockpile[idx], 0);
        assert!(store.producing[idx].is_none());
    }

    #[test]
    fn test_spawn_at_puts_a_city_under_the_handle_asked_for() {
        let mut store = CityStore::new();
        let pos = TileCoord { x: 4, y: 1 };
        let id = GenId {
            index: 2,
            generation: 5,
        };

        assert!(store.spawn_at(id, "Rome".to_string(), PlayerId(1), pos));
        let idx = store.get(id).unwrap();
        assert_eq!(store.name[idx], "Rome");
        assert_eq!((store.owner[idx], store.position[idx]), (PlayerId(1), pos));
        assert!(!store.spawn_at(id, "Veii".to_string(), PlayerId(0), pos));
        assert_eq!(store.count(), 1);

        // The slots before it are free once that is said, the nearest to the
        // front first
        assert!(store.set_free_slots(&[]));
        let next = |store: &mut CityStore| store.spawn("X".to_string(), PlayerId(0), pos).index;
        assert_eq!(
            [next(&mut store), next(&mut store), next(&mut store)],
            [0, 1, 3]
        );
    }

    #[test]
    fn test_free_slots_set_on_another_store_are_handed_out_alike() {
        let pos = TileCoord { x: 0, y: 0 };
        let spawn = |store: &mut CityStore| store.spawn("X".to_string(), PlayerId(0), pos);

        let mut store = CityStore::new();
        let ids: Vec<CityId> = (0..4).map(|_| spawn(&mut store)).collect();
        for gone in [ids[2], ids[0]] {
            store.destroy(gone);
        }
        let free = store.free_slots();

        let mut copy = CityStore::new();
        for id in [ids[1], ids[3]] {
            assert!(copy.spawn_at(id, "X".to_string(), PlayerId(0), pos));
        }
        assert!(copy.set_free_slots(&free));
        for _ in 0..4 {
            assert_eq!(spawn(&mut copy), spawn(&mut store));
        }

        // A slot that holds a city, or one named twice, is turned down
        assert!(!copy.set_free_slots(&[ids[1]]));
        assert!(!copy.set_free_slots(&[free[0], free[0]]));
    }

    #[test]
    fn test_spawn_destroy_reuse_slot() {
        let mut store = CityStore::new();
        let pos = TileCoord { x: 0, y: 0 };

        let id0 = store.spawn("A".to_string(), PlayerId(0), pos);
        let id1 = store.spawn("B".to_string(), PlayerId(0), pos);
        let _id2 = store.spawn("C".to_string(), PlayerId(0), pos);
        assert_eq!(store.count(), 3);

        assert!(store.destroy(id1));
        assert_eq!(store.count(), 2);

        let id3 = store.spawn("D".to_string(), PlayerId(1), TileCoord { x: 9, y: 9 });
        assert_eq!(id3.index, id1.index);
        assert_ne!(id3.generation, id1.generation);
        assert_eq!(store.count(), 3);

        assert!(!store.is_alive(id1));
        assert!(store.is_alive(id0));
        assert!(store.is_alive(id3));
    }

    #[test]
    fn test_stale_city_id_returns_none() {
        let mut store = CityStore::new();
        let id = store.spawn("Rome".to_string(), PlayerId(0), TileCoord { x: 0, y: 0 });
        store.destroy(id);
        assert!(store.get(id).is_none());
        assert!(!store.is_alive(id));
    }

    #[test]
    fn test_iter_alive_skips_destroyed() {
        let mut store = CityStore::new();
        let pos = TileCoord { x: 0, y: 0 };

        let _id0 = store.spawn("A".to_string(), PlayerId(0), pos);
        let id1 = store.spawn("B".to_string(), PlayerId(0), pos);
        let _id2 = store.spawn("C".to_string(), PlayerId(0), pos);
        let id3 = store.spawn("D".to_string(), PlayerId(0), pos);
        let _id4 = store.spawn("E".to_string(), PlayerId(0), pos);

        store.destroy(id1);
        store.destroy(id3);

        let alive: Vec<_> = store.iter_alive().collect();
        assert_eq!(alive.len(), 3);
    }

    #[test]
    fn test_production_item_serialization() {
        let item = ProductionItem::Unit {
            unit_type_id: UnitTypeId(5),
        };
        let json = serde_json::to_string(&item).unwrap();
        let back: ProductionItem = serde_json::from_str(&json).unwrap();
        assert_eq!(item, back);
    }
}
