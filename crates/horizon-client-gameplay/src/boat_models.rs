//! The models a boat is drawn with, one part per wood.
use horizon_client::mobs::Part;
use std::collections::HashMap;

pub struct BoatModels {
    pub models: HashMap<String, Part>,
    pub chest_models: HashMap<String, Part>,
    /// `ModelLayers.BOAT_WATER_PATCH`, shared by every boat (not rafts).
    pub water_patch: Option<Part>,
}
impl BoatModels {
    /// Whether a boat of this wood (with or without a chest) can be drawn.
    pub fn has(&self, wood: &str, chest: bool, raft: bool) -> bool {
        self.model(wood, chest, raft).is_some()
    }
    /// The model a boat of this wood is drawn with: the wood's own, or for a mod's
    /// `<namespace>:<wood>` (which has no model layer of its own) vanilla's oak boat, or
    /// bamboo raft when `raft`.
    pub fn model(&self, wood: &str, chest: bool, raft: bool) -> Option<&Part> {
        let models = if chest {
            &self.chest_models
        } else {
            &self.models
        };
        models.get(wood).or_else(|| {
            wood.contains(':')
                .then(|| models.get(if raft { "bamboo" } else { "oak" }))
                .flatten()
        })
    }
    /// The atlas sprite of a boat of this wood: `entity/boat/oak`, or for a mod wood
    /// `<namespace>:entity/boat/<wood>` (`chest_boat` with a chest).
    pub fn sprite(wood: &str, chest: bool, out: &mut String) {
        let folder = if chest {
            "entity/chest_boat/"
        } else {
            "entity/boat/"
        };
        out.clear();
        match wood.split_once(':') {
            Some((namespace, name)) => {
                out.push_str(namespace);
                out.push(':');
                out.push_str(folder);
                out.push_str(name);
            }
            None => {
                out.push_str(folder);
                out.push_str(wood);
            }
        }
    }
    pub fn load(document: Option<&horizon_client::mobs::EntityModelDocument>) -> Self {
        let mut models = HashMap::new();
        let mut chest_models = HashMap::new();
        if let Some(document) = document {
            for key in document.keys() {
                if let Some(wood) = key
                    .strip_prefix("minecraft:boat/")
                    .and_then(|k| k.strip_suffix("#main"))
                    && let Some(part) = document.model(key)
                {
                    models.insert(wood.to_owned(), part);
                }
                if let Some(wood) = key
                    .strip_prefix("minecraft:chest_boat/")
                    .and_then(|k| k.strip_suffix("#main"))
                    && let Some(part) = document.model(key)
                {
                    chest_models.insert(wood.to_owned(), part);
                }
            }
        }
        Self {
            models,
            chest_models,
            water_patch: document.and_then(|d| d.model("minecraft:boat#water_patch")),
        }
    }
}
