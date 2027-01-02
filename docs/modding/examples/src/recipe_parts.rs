//! An index of a large recipe list, read a part each tick. Shared by native and wasm mods.
use mod_api::*;
use std::{collections::HashMap, sync::Mutex};

// ANCHOR: index
/// The ids of the crafting recipes that take each item.
#[derive(Default)]
pub struct Uses(Mutex<Reading>);

#[derive(Default)]
struct Reading {
    /// Where the next part starts, `None` once the list is complete.
    next: Option<u32>,
    revision: Option<u64>,
    by_item: HashMap<String, Vec<String>>,
}

impl Uses {
    fn begin(&self) {
        *self.0.lock().unwrap() = Reading {
            next: Some(0),
            ..Reading::default()
        };
    }

    fn read_part(&self, host: &dyn Host) {
        let mut reading = self.0.lock().unwrap();
        let Some(start) = reading.next else { return };
        let part = host.recipes_of_type_part("minecraft:crafting", start, 64);
        // The recipes were loaded again since the first part: begin again next tick.
        if *reading.revision.get_or_insert(part.revision) != part.revision {
            *reading = Reading {
                next: Some(0),
                ..Reading::default()
            };
            return;
        }
        for recipe in part.recipes {
            for item in recipe.ingredients.into_iter().flat_map(|input| input.order) {
                let ids = reading.by_item.entry(item).or_default();
                if ids.last() != Some(&recipe.id) {
                    ids.push(recipe.id.clone());
                }
            }
        }
        reading.next = part.next;
    }
}
// ANCHOR_END: index

// ANCHOR: hooks
#[mod_api::horizon_mod]
impl Hooks for Uses {
    fn tags_updated(&self, host: HostSide<'_>, _: &mut TagsUpdatedEvent) {
        if let HostSide::Server(_) = host {
            self.begin();
        }
    }

    fn server_tick(&self, host: &mut dyn ServerHost, _: &mut ServerTickEvent<'_>) {
        self.read_part(host);
    }
}
// ANCHOR_END: hooks
