//! Retain numeric snapshots without retaining another copy of equal imported data.
use super::{BlockRegistry, data::Data};
use std::{
    collections::HashMap,
    sync::{Arc, LazyLock, Mutex, Weak},
};

struct Snapshot {
    data: Arc<Data>,
    installations: HashMap<usize, Weak<BlockRegistry>>,
    anonymous: Vec<Weak<BlockRegistry>>,
}

impl Snapshot {
    fn prune(&mut self) -> bool {
        self.installations
            .retain(|_, registry| registry.strong_count() > 0);
        self.anonymous
            .retain(|registry| registry.strong_count() > 0);
        !self.installations.is_empty() || !self.anonymous.is_empty()
    }
}

// Mod-list identities are never recycled: the owning installation is process-lived.
// Separate mod lists never share a payload, even when their numeric rows happen to match.
static SNAPSHOTS: LazyLock<Mutex<HashMap<usize, Vec<Snapshot>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

impl BlockRegistry {
    /// Retain a registry for an immutable host installation.
    ///
    /// This is host plumbing, not a mod API. `mods` identifies the retained mod list;
    /// `parts` identifies its immutable Parts installation. Without a Parts identity,
    /// a future metadata owner is unknown, so only imported data may be shared.
    /// Worker resources and saved-state caches remain attached to each registry wrapper.
    #[doc(hidden)]
    pub fn intern(self, (mods, parts): (usize, Option<usize>)) -> Arc<Self> {
        let mut snapshots = SNAPSHOTS.lock().unwrap_or_else(|error| error.into_inner());
        // A wrapper no owner retains is dead: evict it and any snapshot it
        // was the last owner of, so a later game starts from clean tables.
        snapshots.retain(|_, snapshots| {
            snapshots.retain_mut(Snapshot::prune);
            !snapshots.is_empty()
        });
        let snapshots = snapshots.entry(mods).or_default();
        let snapshot = if let Some(index) = snapshots
            .iter()
            .position(|snapshot| *snapshot.data == *self.data)
        {
            index
        } else {
            snapshots.push(Snapshot {
                data: self.data.clone(),
                installations: HashMap::new(),
                anonymous: Vec::new(),
            });
            snapshots.len() - 1
        };
        let snapshot = &mut snapshots[snapshot];
        if let Some(parts) = parts
            && let Some(registry) = snapshot.installations.get(&parts).and_then(Weak::upgrade)
        {
            return registry;
        }
        let mut registry = self;
        registry.data = snapshot.data.clone();
        let registry = Arc::new(registry);
        match parts {
            Some(parts) => {
                snapshot
                    .installations
                    .insert(parts, Arc::downgrade(&registry));
            }
            None => snapshot.anonymous.push(Arc::downgrade(&registry)),
        }
        registry
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::BlockStateId;

    fn registry(default: u32, reversed: bool) -> BlockRegistry {
        let states = if reversed {
            r#"[["",false,false,"",{"id":"test:lamp","properties":{"lit":"true"}}],["",false,false,"",{"id":"test:lamp","properties":{"lit":"false"}}]]"#
        } else {
            r#"[["",false,false,"",{"id":"test:lamp","properties":{"lit":"false"}}],["",false,false,"",{"id":"test:lamp","properties":{"lit":"true"}}]]"#
        };
        BlockRegistry::from_facts_json(
            format!(r#"{{"defaults":{{"test:lamp":{default}}},"states":{states}}}"#).as_bytes(),
        )
        .unwrap()
    }

    #[test]
    fn same_installation_reuses_wrapper_but_new_epoch_only_shares_data() {
        let first = registry(0, false).intern((101, Some(1)));
        assert!(first.mod_worker_resource.set(Arc::new(42_u32)).is_ok());
        let same = registry(0, false).intern((101, Some(1)));
        assert!(Arc::ptr_eq(&first, &same));
        assert_eq!(
            same.mod_worker_resource
                .get()
                .unwrap()
                .downcast_ref::<u32>(),
            Some(&42)
        );
        let next = registry(0, false).intern((101, Some(2)));
        assert!(!Arc::ptr_eq(&first, &next));
        assert!(Arc::ptr_eq(&first.data, &next.data));
        assert!(next.mod_worker_resource.get().is_none());
    }

    #[test]
    fn dropped_wrapper_and_dead_snapshot_are_released_on_next_intern() {
        let first = registry(0, false).intern((105, Some(1)));
        let wrapper = Arc::downgrade(&first);
        let data = Arc::downgrade(&first.data);
        drop(first);
        let next = registry(0, false).intern((105, Some(1)));
        assert!(wrapper.upgrade().is_none());
        assert!(data.upgrade().is_none());
        assert_eq!(next.default_state("test:lamp"), Some(BlockStateId(0)));
    }

    #[test]
    fn different_mods_order_and_defaults_keep_distinct_payloads() {
        let first = registry(0, false).intern((102, Some(1)));
        let other_mods = registry(0, false).intern((103, Some(1)));
        let reordered = registry(1, true).intern((102, Some(1)));
        let defaults = registry(1, false).intern((102, Some(1)));
        for other in [&other_mods, &reordered, &defaults] {
            assert!(!Arc::ptr_eq(&first, other));
            assert!(!Arc::ptr_eq(&first.data, &other.data));
        }
        assert_eq!(first.default_state("test:lamp"), Some(BlockStateId(0)));
        assert_eq!(defaults.default_state("test:lamp"), Some(BlockStateId(1)));
        assert_eq!(
            first
                .state(BlockStateId(0))
                .unwrap()
                .properties
                .get("lit")
                .unwrap(),
            "false"
        );
        assert_eq!(
            reordered
                .state(BlockStateId(0))
                .unwrap()
                .properties
                .get("lit")
                .unwrap(),
            "true"
        );
    }

    #[test]
    fn unknown_installations_never_share_worker_owners() {
        let first = registry(0, false).intern((104, None));
        let next = registry(0, false).intern((104, None));
        assert!(!Arc::ptr_eq(&first, &next));
        assert!(Arc::ptr_eq(&first.data, &next.data));
        let first_wrapper = Arc::downgrade(&first);
        let first_data = Arc::downgrade(&first.data);
        drop(first);
        drop(next);
        let fresh = registry(0, false).intern((104, None));
        assert!(first_wrapper.upgrade().is_none());
        assert!(first_data.upgrade().is_none());
        assert_eq!(fresh.default_state("test:lamp"), Some(BlockStateId(0)));
    }
}
