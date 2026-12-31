use serde::{Deserialize, Serialize};

/// A form of government that a mod has defined. The engine keeps who is under
/// which and what each is called; everything a government does is a rule, read
/// by the mod from its own definition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GovernmentDef {
    pub id: String,
    pub name: String,
}

/// The governments, in the order they were defined.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GovernmentRegistry {
    governments: Vec<GovernmentDef>,
}

impl GovernmentRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a government, in place of one with the same id if there is one.
    pub fn register(&mut self, government: GovernmentDef) {
        match self.governments.iter_mut().find(|g| g.id == government.id) {
            Some(known) => *known = government,
            None => self.governments.push(government),
        }
    }

    pub fn get(&self, id: &str) -> Option<&GovernmentDef> {
        self.governments.iter().find(|g| g.id == id)
    }

    pub fn all(&self) -> &[GovernmentDef] {
        &self.governments
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn government(id: &str, name: &str) -> GovernmentDef {
        GovernmentDef {
            id: id.to_string(),
            name: name.to_string(),
        }
    }

    #[test]
    fn test_governments_are_kept_in_the_order_they_were_defined() {
        let mut registry = GovernmentRegistry::new();
        registry.register(government("despotism", "Despotism"));
        registry.register(government("monarchy", "Monarchy"));

        let ids: Vec<&str> = registry.all().iter().map(|g| g.id.as_str()).collect();
        assert_eq!(ids, ["despotism", "monarchy"]);
        assert_eq!(registry.get("monarchy").unwrap().name, "Monarchy");
        assert!(registry.get("republic").is_none());
    }

    #[test]
    fn test_defining_a_government_again_replaces_it_in_place() {
        let mut registry = GovernmentRegistry::new();
        registry.register(government("despotism", "Despotism"));
        registry.register(government("monarchy", "Monarchy"));
        registry.register(government("despotism", "Tyranny"));

        assert_eq!(registry.all().len(), 2);
        assert_eq!(registry.all()[0].name, "Tyranny");
    }
}
