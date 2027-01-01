use std::sync::Arc;

use serde::{Deserialize, Serialize};

/// A level of experience that a mod has defined. The engine keeps which unit is
/// at which, what each is called and how many hit points it gives a unit;
/// everything else a level does is a rule, read by the mod from its own
/// definition.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExperienceLevel {
    pub id: String,
    pub name: String,
    pub hit_points: i32,
}

/// The levels of experience, from the lowest to the highest: the order they were
/// defined in. A unit holds its level as its place in that order.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ExperienceRegistry {
    levels: Vec<Arc<ExperienceLevel>>,
    initial: usize,
}

impl ExperienceRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a level, in place of one with the same id if there is one and
    /// above the others if not. A level that is `initial` is the one new units
    /// have from then on; until one is, they have the lowest.
    pub fn register(&mut self, level: ExperienceLevel, initial: bool) {
        let place = match self.place(&level.id) {
            Some(place) => {
                self.levels[place] = Arc::new(level);
                place
            }
            None => {
                self.levels.push(Arc::new(level));
                self.levels.len() - 1
            }
        };
        if initial {
            self.initial = place;
        }
    }

    /// Where a level stands among the levels, the lowest at 0.
    pub fn place(&self, id: &str) -> Option<usize> {
        self.levels.iter().position(|level| level.id == id)
    }

    /// The level at a place, for keeping.
    pub fn get(&self, place: usize) -> Option<&Arc<ExperienceLevel>> {
        self.levels.get(place)
    }

    pub fn all(&self) -> &[Arc<ExperienceLevel>] {
        &self.levels
    }

    /// The place of the level that new units have.
    pub fn initial(&self) -> usize {
        self.initial
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn level(id: &str, hit_points: i32) -> ExperienceLevel {
        ExperienceLevel {
            id: id.to_string(),
            name: id.to_string(),
            hit_points,
        }
    }

    #[test]
    fn test_levels_stand_in_the_order_they_were_defined() {
        let mut registry = ExperienceRegistry::new();
        registry.register(level("conscript", 2), false);
        registry.register(level("regular", 3), true);
        registry.register(level("veteran", 4), false);

        assert_eq!(registry.place("conscript"), Some(0));
        assert_eq!(registry.place("veteran"), Some(2));
        assert_eq!(registry.place("elite"), None);
        assert_eq!(registry.get(1).unwrap().hit_points, 3);
        assert_eq!(registry.initial(), 1);
    }

    #[test]
    fn test_new_units_have_the_lowest_level_until_one_is_named() {
        let mut registry = ExperienceRegistry::new();
        registry.register(level("conscript", 2), false);
        registry.register(level("regular", 3), false);

        assert_eq!(registry.initial(), 0);
    }

    #[test]
    fn test_defining_a_level_again_replaces_it_in_place() {
        let mut registry = ExperienceRegistry::new();
        registry.register(level("conscript", 2), false);
        registry.register(level("regular", 3), true);
        registry.register(level("conscript", 1), false);

        assert_eq!(registry.all().len(), 2);
        assert_eq!(registry.get(0).unwrap().hit_points, 1);
        assert_eq!(registry.initial(), 1);
    }
}
