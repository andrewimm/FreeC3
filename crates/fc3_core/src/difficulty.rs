use serde::{Deserialize, Serialize};

/// A level of difficulty that a mod has defined. The engine keeps which one a
/// game is played at and what each is called; everything a level does is a
/// rule, read by the mod from its own definition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DifficultyDef {
    pub id: String,
    pub name: String,
}

/// The levels of difficulty, in the order they were defined: the easiest
/// first, if the mod defines them so.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DifficultyRegistry {
    levels: Vec<DifficultyDef>,
}

impl DifficultyRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a level, in place of one with the same id if there is one.
    pub fn register(&mut self, level: DifficultyDef) {
        match self.levels.iter_mut().find(|known| known.id == level.id) {
            Some(known) => *known = level,
            None => self.levels.push(level),
        }
    }

    pub fn get(&self, id: &str) -> Option<&DifficultyDef> {
        self.levels.iter().find(|level| level.id == id)
    }

    pub fn all(&self) -> &[DifficultyDef] {
        &self.levels
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn level(id: &str, name: &str) -> DifficultyDef {
        DifficultyDef {
            id: id.to_string(),
            name: name.to_string(),
        }
    }

    #[test]
    fn test_levels_are_kept_in_the_order_they_were_defined() {
        let mut registry = DifficultyRegistry::new();
        registry.register(level("easy", "Easy"));
        registry.register(level("hard", "Hard"));

        let ids: Vec<&str> = registry.all().iter().map(|l| l.id.as_str()).collect();
        assert_eq!(ids, ["easy", "hard"]);
        assert_eq!(registry.get("hard").unwrap().name, "Hard");
        assert!(registry.get("harder").is_none());
    }

    #[test]
    fn test_defining_a_level_again_replaces_it_in_place() {
        let mut registry = DifficultyRegistry::new();
        registry.register(level("easy", "Easy"));
        registry.register(level("hard", "Hard"));
        registry.register(level("easy", "Gentle"));

        assert_eq!(registry.all().len(), 2);
        assert_eq!(registry.all()[0].name, "Gentle");
    }
}
