use serde::{Deserialize, Serialize};

use crate::dynamic::DynamicColumns;
use crate::id::{GenId, UnitId};
use crate::types::{Direction, PlayerId, TileCoord, UnitTypeId};
use crate::unit_type::UnitType;

/// Movement values are stored as integer-thirds internally.
/// 1 movement point in game terms = 3 internal units.
/// This avoids floating point entirely while supporting fractional costs:
/// - Road cost = 1 (1/3 movement point)
/// - Grassland/Plains/etc = 3 (1 movement point)
/// - Hill/Forest/Jungle = 6 (2 movement points)
pub const MOVEMENT_SCALE: i32 = 3;

/// Structure-of-Arrays storage for all units in the game.
///
/// Uses generational indices for safe handle reuse. Dead slots are tracked
/// in a free list and recycled on the next `spawn()`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UnitStore {
    // Bookkeeping
    pub generation: Vec<u32>,
    pub alive: Vec<bool>,
    pub(crate) free_list: Vec<u32>,
    pub(crate) count: usize,
    /// Counts the units that have come and gone, for whoever keeps something
    /// that is worked out from the units there are
    #[serde(skip)]
    pub(crate) revision: u64,

    // Identity
    pub unit_type: Vec<UnitTypeId>,
    pub owner: Vec<PlayerId>,

    // Spatial
    pub position: Vec<TileCoord>,

    // Turn state
    pub movement: Vec<i32>,
    pub max_movement: Vec<i32>,

    // Combat
    pub hp: Vec<i32>,
    pub max_hp: Vec<i32>,
    /// The unit's level of experience: its place among the levels that the mod
    /// has defined, the lowest at 0
    pub experience: Vec<u8>,

    // Status
    pub fortified: Vec<bool>,
    pub has_moved: Vec<bool>,
    pub skipped: Vec<bool>,

    // Action tracking
    pub current_action: Vec<Option<String>>,
    pub action_turns_left: Vec<i32>,

    // Navigation
    pub destination: Vec<Option<TileCoord>>,

    // Visual
    pub direction: Vec<Direction>,

    // Mod-defined attributes
    pub dynamic: DynamicColumns,
}

impl UnitStore {
    /// Creates a new empty unit store.
    pub fn new() -> Self {
        UnitStore {
            generation: Vec::new(),
            alive: Vec::new(),
            free_list: Vec::new(),
            count: 0,
            revision: 0,
            unit_type: Vec::new(),
            owner: Vec::new(),
            position: Vec::new(),
            movement: Vec::new(),
            max_movement: Vec::new(),
            hp: Vec::new(),
            max_hp: Vec::new(),
            experience: Vec::new(),
            fortified: Vec::new(),
            has_moved: Vec::new(),
            skipped: Vec::new(),
            current_action: Vec::new(),
            action_turns_left: Vec::new(),
            destination: Vec::new(),
            direction: Vec::new(),
            dynamic: DynamicColumns::new(),
        }
    }

    /// Returns the number of living units.
    pub fn count(&self) -> usize {
        self.count
    }

    /// A number that changes whenever a unit is spawned or destroyed.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Adds a slot that holds no unit, and returns its index.
    fn push_slot(&mut self) -> usize {
        let i = self.generation.len();
        self.generation.push(0);
        self.alive.push(false);
        self.unit_type.push(UnitTypeId::default());
        self.owner.push(PlayerId(0));
        self.position.push(TileCoord { x: 0, y: 0 });
        self.movement.push(0);
        self.max_movement.push(0);
        self.hp.push(0);
        self.max_hp.push(0);
        self.experience.push(0);
        self.fortified.push(false);
        self.has_moved.push(false);
        self.skipped.push(false);
        self.current_action.push(None);
        self.action_turns_left.push(0);
        self.destination.push(None);
        self.direction.push(Direction::default());
        self.dynamic.grow(i + 1);
        i
    }

    /// Puts a new unit into a slot that holds none, with the stats of the
    /// `template` unit type and nothing left of the unit that was there before.
    /// It has no experience yet, and so only the hit points that are the type's
    /// own: `World::spawn_unit` gives it a level and what comes with it.
    fn occupy(
        &mut self,
        i: usize,
        unit_type_id: UnitTypeId,
        owner: PlayerId,
        position: TileCoord,
        template: &UnitType,
    ) -> UnitId {
        let scaled_movement = template.movement * MOVEMENT_SCALE;
        self.alive[i] = true;
        self.unit_type[i] = unit_type_id;
        self.owner[i] = owner;
        self.position[i] = position;
        self.movement[i] = scaled_movement;
        self.max_movement[i] = scaled_movement;
        self.hp[i] = template.hp_bonus;
        self.max_hp[i] = template.hp_bonus;
        self.experience[i] = 0;
        self.fortified[i] = false;
        self.has_moved[i] = false;
        self.skipped[i] = false;
        self.current_action[i] = None;
        self.action_turns_left[i] = 0;
        self.destination[i] = None;
        self.direction[i] = Direction::default();
        self.dynamic.reset(i);
        self.count += 1;
        self.revision += 1;
        GenId {
            index: i as u32,
            generation: self.generation[i],
        }
    }

    /// Spawns a new unit, reusing a free-list slot if available.
    /// Copies stats from the `template` unit type. A unit of the game is put on
    /// the map with `World::spawn_unit`, which has this done and then gives the
    /// unit its level of experience.
    pub(crate) fn spawn(
        &mut self,
        unit_type_id: UnitTypeId,
        owner: PlayerId,
        position: TileCoord,
        template: &UnitType,
    ) -> UnitId {
        let i = match self.free_list.pop() {
            Some(free) => free as usize,
            None => self.push_slot(),
        };
        self.occupy(i, unit_type_id, owner, position, template)
    }

    /// Spawns a unit under a handle of the caller's choosing, as a saved game
    /// does to give every unit the handle it had. The slots below it that do not
    /// exist yet are made, and hold nothing until `set_free_slots` says in which
    /// order they are to be filled. Returns false, and spawns nothing, if the slot
    /// holds a unit.
    pub fn spawn_at(
        &mut self,
        id: UnitId,
        unit_type_id: UnitTypeId,
        owner: PlayerId,
        position: TileCoord,
        template: &UnitType,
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
        self.occupy(i, unit_type_id, owner, position, template);
        true
    }

    /// The slots that hold no unit, each with the generation that the next unit
    /// in it gets. `spawn` fills the last of them first.
    pub fn free_slots(&self) -> Vec<UnitId> {
        let slot = |&index: &u32| GenId {
            index,
            generation: self.generation[index as usize],
        };
        self.free_list.iter().map(slot).collect()
    }

    /// Says which slots are free, with what generations and in what order: the
    /// counterpart of `free_slots`. Empty slots that the list leaves out are
    /// filled after those it names. Returns false, and changes nothing, if the
    /// list names a slot twice or one that holds a unit.
    pub fn set_free_slots(&mut self, slots: &[UnitId]) -> bool {
        let named = |index: u32| slots.iter().filter(|slot| slot.index == index).count();
        let taken = |slot: &UnitId| self.alive.get(slot.index as usize) == Some(&true);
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

    /// Destroys a unit by its handle. Returns `true` if the unit was alive
    /// and successfully destroyed, `false` if the handle was stale.
    pub fn destroy(&mut self, id: UnitId) -> bool {
        let Some(idx) = self.get(id) else {
            return false;
        };
        self.alive[idx] = false;
        self.generation[idx] += 1;
        self.free_list.push(id.index);
        self.count -= 1;
        self.revision += 1;
        true
    }

    /// Returns the raw array index if the given handle is valid (generation
    /// matches and slot is alive).
    pub fn get(&self, id: UnitId) -> Option<usize> {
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

    /// Returns true if the handle refers to a living unit.
    pub fn is_alive(&self, id: UnitId) -> bool {
        self.get(id).is_some()
    }

    /// Iterates over all living units, yielding `(UnitId, raw_index)`.
    pub fn iter_alive(&self) -> impl Iterator<Item = (UnitId, usize)> + '_ {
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

impl Default for UnitStore {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dynamic::{AttrValue, ColType};

    fn make_warrior_type() -> UnitType {
        UnitType {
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
        }
    }

    #[test]
    fn test_empty_store() {
        let store = UnitStore::new();
        assert_eq!(store.count(), 0);
    }

    #[test]
    fn test_spawn_one_unit_fields_match() {
        let mut store = UnitStore::new();
        let template = make_warrior_type();
        let pos = TileCoord { x: 5, y: 5 };
        let id = store.spawn(UnitTypeId(0), PlayerId(0), pos, &template);

        assert_eq!(store.count(), 1);
        let idx = store.get(id).unwrap();
        assert_eq!(store.unit_type[idx], UnitTypeId(0));
        assert_eq!(store.owner[idx], PlayerId(0));
        assert_eq!(store.position[idx], pos);
        // Movement is scaled by MOVEMENT_SCALE (3): template.movement=1 → runtime=3
        assert_eq!(store.movement[idx], 1 * MOVEMENT_SCALE);
        assert_eq!(store.max_movement[idx], 1 * MOVEMENT_SCALE);
        assert_eq!(store.hp[idx], 3);
        assert_eq!(store.max_hp[idx], 3);
        assert!(!store.fortified[idx]);
        assert!(!store.has_moved[idx]);
    }

    #[test]
    fn test_spawn_at_puts_a_unit_under_the_handle_asked_for() {
        let mut store = UnitStore::new();
        let template = make_warrior_type();
        let pos = TileCoord { x: 2, y: 3 };
        let id = GenId {
            index: 3,
            generation: 7,
        };

        assert!(store.spawn_at(id, UnitTypeId(0), PlayerId(1), pos, &template));
        assert_eq!(store.count(), 1);
        let idx = store.get(id).unwrap();
        assert_eq!((store.owner[idx], store.position[idx]), (PlayerId(1), pos));
        // A handle of the same slot from another time is not this unit's
        let earlier = GenId {
            index: 3,
            generation: 6,
        };
        assert!(!store.is_alive(earlier));
        // The slot is taken now
        assert!(!store.spawn_at(id, UnitTypeId(0), PlayerId(0), pos, &template));
        assert_eq!(store.count(), 1);

        // The slots before it are free once that is said, the nearest to the
        // front first
        assert!(store.set_free_slots(&[]));
        let next: Vec<u32> = (0..4)
            .map(|_| {
                store
                    .spawn(UnitTypeId(0), PlayerId(0), pos, &template)
                    .index
            })
            .collect();
        assert_eq!(next, [0, 1, 2, 4]);
    }

    #[test]
    fn test_free_slots_set_on_another_store_are_handed_out_alike() {
        let template = make_warrior_type();
        let pos = TileCoord { x: 0, y: 0 };
        let spawn = |store: &mut UnitStore| store.spawn(UnitTypeId(0), PlayerId(0), pos, &template);

        let mut store = UnitStore::new();
        let ids: Vec<UnitId> = (0..5).map(|_| spawn(&mut store)).collect();
        for gone in [ids[3], ids[0], ids[2]] {
            store.destroy(gone);
        }
        let free = store.free_slots();
        assert_eq!(free.len(), 3);

        // The same units in another store, under the same handles
        let mut copy = UnitStore::new();
        for id in [ids[1], ids[4]] {
            assert!(copy.spawn_at(id, UnitTypeId(0), PlayerId(0), pos, &template));
        }
        assert!(copy.set_free_slots(&free));
        assert_eq!(copy.free_slots(), free);
        for _ in 0..5 {
            assert_eq!(spawn(&mut copy), spawn(&mut store));
        }
        assert!(!copy.is_alive(ids[0]), "an old handle stays dead");
    }

    #[test]
    fn test_free_slots_that_cannot_be_are_turned_down() {
        let mut store = UnitStore::new();
        let template = make_warrior_type();
        let pos = TileCoord { x: 0, y: 0 };
        let alive = store.spawn(UnitTypeId(0), PlayerId(0), pos, &template);
        let slot = |index, generation| GenId { index, generation };

        assert!(
            !store.set_free_slots(&[slot(alive.index, 4)]),
            "a unit is there"
        );
        assert!(
            !store.set_free_slots(&[slot(2, 0), slot(2, 1)]),
            "named twice"
        );
        assert!(store.free_slots().is_empty(), "and nothing has changed");
        assert!(store.is_alive(alive));
    }

    #[test]
    fn test_a_unit_in_a_reused_slot_has_the_default_attributes() {
        let mut store = UnitStore::new();
        let template = make_warrior_type();
        let pos = TileCoord { x: 0, y: 0 };
        store
            .dynamic
            .register("xp", ColType::Int, AttrValue::Int(0))
            .unwrap();

        let first = store.spawn(UnitTypeId(0), PlayerId(0), pos, &template);
        let idx = store.get(first).unwrap();
        store.dynamic.set("xp", idx, AttrValue::Int(9)).unwrap();
        store.destroy(first);

        let second = store.spawn(UnitTypeId(0), PlayerId(0), pos, &template);
        assert_eq!(second.index, first.index);
        assert_eq!(store.dynamic.get("xp", idx), Some(AttrValue::Int(0)));
    }

    #[test]
    fn test_spawn_destroy_reuse_slot() {
        let mut store = UnitStore::new();
        let template = make_warrior_type();
        let pos = TileCoord { x: 0, y: 0 };

        let id0 = store.spawn(UnitTypeId(0), PlayerId(0), pos, &template);
        let id1 = store.spawn(UnitTypeId(0), PlayerId(0), pos, &template);
        let _id2 = store.spawn(UnitTypeId(0), PlayerId(0), pos, &template);

        assert_eq!(store.count(), 3);

        // Destroy the middle one
        assert!(store.destroy(id1));
        assert_eq!(store.count(), 2);

        // Spawn again — should reuse slot 1
        let id3 = store.spawn(
            UnitTypeId(0),
            PlayerId(1),
            TileCoord { x: 9, y: 9 },
            &template,
        );
        assert_eq!(id3.index, id1.index);
        assert_ne!(id3.generation, id1.generation);
        assert_eq!(store.count(), 3);

        // Old handle is stale
        assert!(!store.is_alive(id1));
        assert!(store.is_alive(id0));
        assert!(store.is_alive(id3));
    }

    #[test]
    fn test_stale_id_returns_none() {
        let mut store = UnitStore::new();
        let template = make_warrior_type();
        let id = store.spawn(
            UnitTypeId(0),
            PlayerId(0),
            TileCoord { x: 0, y: 0 },
            &template,
        );
        store.destroy(id);
        assert!(store.get(id).is_none());
        assert!(!store.is_alive(id));
    }

    #[test]
    fn test_iter_alive_skips_dead() {
        let mut store = UnitStore::new();
        let template = make_warrior_type();
        let pos = TileCoord { x: 0, y: 0 };

        let _id0 = store.spawn(UnitTypeId(0), PlayerId(0), pos, &template);
        let id1 = store.spawn(UnitTypeId(0), PlayerId(0), pos, &template);
        let _id2 = store.spawn(UnitTypeId(0), PlayerId(0), pos, &template);
        let id3 = store.spawn(UnitTypeId(0), PlayerId(0), pos, &template);
        let _id4 = store.spawn(UnitTypeId(0), PlayerId(0), pos, &template);

        store.destroy(id1);
        store.destroy(id3);

        let alive: Vec<_> = store.iter_alive().collect();
        assert_eq!(alive.len(), 3);
    }

    #[test]
    fn test_spawn_100_destroy_even_indexed() {
        let mut store = UnitStore::new();
        let template = make_warrior_type();
        let pos = TileCoord { x: 0, y: 0 };

        let ids: Vec<_> = (0..100)
            .map(|_| store.spawn(UnitTypeId(0), PlayerId(0), pos, &template))
            .collect();
        assert_eq!(store.count(), 100);

        for (i, id) in ids.iter().enumerate() {
            if i % 2 == 0 {
                store.destroy(*id);
            }
        }
        assert_eq!(store.count(), 50);

        let alive: Vec<_> = store.iter_alive().collect();
        assert_eq!(alive.len(), 50);
    }

    #[test]
    fn test_generation_increments_on_reuse() {
        let mut store = UnitStore::new();
        let template = make_warrior_type();
        let pos = TileCoord { x: 0, y: 0 };

        let id1 = store.spawn(UnitTypeId(0), PlayerId(0), pos, &template);
        assert_eq!(id1.generation, 0);

        store.destroy(id1);
        let id2 = store.spawn(UnitTypeId(0), PlayerId(0), pos, &template);
        assert_eq!(id2.index, id1.index);
        assert_eq!(id2.generation, 1);

        // The old handle is invalid
        assert!(store.get(id1).is_none());
        assert!(store.get(id2).is_some());
    }
}
