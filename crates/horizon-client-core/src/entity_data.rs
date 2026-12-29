//! Opaque custom data belonging to one entity read, transfer or save.
//! Only the small subset of entities carrying this field need a snapshot.
//! UUIDs reconnect the payload to its owner if a queued edit moves a rider
//! or changes the surrounding list. A changed value cannot inherit a stale
//! payload, including one from a different incarnation of the same UUID.
use horizon_core::nbt::{SavedOrder, SavedTag, Tag};
use std::{collections::HashMap, sync::Arc};

type Uuid = [i32; 4];

#[derive(Default, Clone, Debug)]
pub struct EntityData(Option<Arc<Payloads>>);

#[derive(Default, Clone, Debug)]
struct Payloads {
    by_id: HashMap<Uuid, Arc<SavedTag>>,
    // A summon or legacy file can omit UUIDs. Ordered by tree traversal.
    unnamed: Vec<Arc<SavedTag>>,
}

pub const CUSTOM_DATA_NAME: &[u16] = &[b'd' as u16, b'a' as u16, b't' as u16, b'a' as u16];

impl EntityData {
    pub fn is_empty(&self) -> bool {
        self.0.is_none()
    }
    pub fn insert(&mut self, id: Option<Uuid>, value: Arc<SavedTag>) {
        let data = Arc::make_mut(self.0.get_or_insert_with(Default::default));
        if let Some(id) = id {
            data.by_id.insert(id, value);
        } else {
            data.unnamed.push(value);
        }
    }

    pub fn extend(&mut self, other: &Self) {
        let Some(other) = &other.0 else { return };
        if let Some(this) = &mut self.0 {
            if Arc::ptr_eq(this, other) {
                return;
            }
            let this = Arc::make_mut(this);
            this.by_id
                .extend(other.by_id.iter().map(|(key, value)| (*key, value.clone())));
            this.unnamed.extend(other.unnamed.iter().cloned());
        } else {
            self.0 = Some(other.clone());
        }
    }

    /// Walk anonymous owners in tree order. Equal compounds belonging to
    /// separate actors can have different collision chains.
    pub fn matching(
        &self,
        id: Option<Uuid>,
        data: Option<&Tag>,
        cursor: &mut usize,
    ) -> Option<&Arc<SavedTag>> {
        let payloads = self.0.as_ref()?;
        let data = data?;
        match id {
            Some(id) => payloads.by_id.get(&id).filter(|tag| tag.value() == data),
            None => {
                let rest = payloads.unnamed.get(*cursor..)?;
                let position = rest.iter().position(|tag| tag.value() == data)?;
                *cursor += position + 1;
                rest.get(position)
            }
        }
    }
    /// The UUIDs of newly created entities need not exist in the source.
    /// Consume equal anonymous payloads in the loader's depth-first order.
    pub fn take_loaded(&mut self, id: Option<Uuid>, data: &Tag) -> Option<SavedTag> {
        if id.is_some()
            && let Some(value) = self.matching(id, Some(data), &mut 0)
        {
            return Some((**value).clone().through_codec());
        }
        let position = self
            .0
            .as_ref()?
            .unnamed
            .iter()
            .position(|v| v.value() == data)?;
        let value = Arc::make_mut(self.0.as_mut()?).unnamed.remove(position);
        Some(Arc::unwrap_or_clone(value).through_codec())
    }

    /// CompoundTag.copy rebuilds the nested maps, including those of riders.
    /// Keep a queued record or template unchanged when copying its payloads.
    pub fn copy_payloads(mut self) -> Self {
        if let Some(payloads) = &mut self.0 {
            let payloads = Arc::make_mut(payloads);
            for value in payloads.by_id.values_mut().chain(&mut payloads.unnamed) {
                *value = Arc::new(value.copied());
            }
        }
        self
    }

    pub fn capture(record: &Tag, order: &SavedOrder) -> Self {
        let mut data = Self::default();
        if !order.is_empty()
            && let Some(Tag::List(entities)) = record.get("Entities")
        {
            let entities_order = order.child(&"Entities".into());
            for (i, tree) in entities.iter().enumerate() {
                data.capture_tree(tree, entities_order.item(i));
            }
        }
        data
    }

    pub fn capture_tree(&mut self, tree: &Tag, order: &SavedOrder) {
        if order.is_empty() {
            return;
        }
        if let Some(value @ Tag::Compound(fields)) = tree.get("data")
            && !fields.is_empty()
        {
            let child = order.child(&"data".into());
            // A repeated saved UUID cannot take over the first resident's
            // payload, even when both compounds compare equal.
            let id = Self::id(tree);
            if !child.is_empty()
                && !id.is_some_and(|id| {
                    self.0
                        .as_ref()
                        .is_some_and(|values| values.by_id.contains_key(&id))
                })
            {
                self.insert(id, Arc::new(child.capture(value)));
            }
        }
        if let Some(Tag::List(riders)) = tree.get("Passengers") {
            let list = order.child(&"Passengers".into());
            for (i, rider) in riders.iter().enumerate() {
                self.capture_tree(rider, list.item(i));
            }
        }
    }

    fn id(tree: &Tag) -> Option<Uuid> {
        match tree.get("UUID")? {
            Tag::IntArray(id) => id.as_slice().try_into().ok(),
            Tag::String(id) => crate::uuid::uuid_from_text(&id.to_string_lossy()),
            _ => None,
        }
    }

    /// The common UUID-only case can share the chunk's immutable snapshot.
    /// Split anonymous inputs before loaders allocate new UUIDs for them.
    pub fn for_pending(&self, tree: &Tag, cursor: &mut usize) -> Self {
        if self.0.as_ref().is_none_or(|d| d.unnamed.is_empty()) {
            return self.clone();
        }
        let mut data = Self::default();
        data.retain_from(self, std::slice::from_ref(tree), cursor);
        data
    }

    /// Keep a queued snapshot local to its chunk and release unrelated owners.
    pub fn subset(&self, trees: &[Tag]) -> Self {
        let mut data = Self::default();
        if !self.is_empty() {
            data.retain_from(self, trees, &mut 0);
        }
        data
    }

    fn retain_from(&mut self, all: &Self, trees: &[Tag], cursor: &mut usize) {
        for tree in trees {
            let id = Self::id(tree);
            if let Some(payload) = all.matching(id, tree.get("data"), cursor) {
                self.insert(id, payload.clone());
            }
            if let Some(Tag::List(riders)) = tree.get("Passengers") {
                self.retain_from(all, riders, cursor);
            }
        }
    }
}
