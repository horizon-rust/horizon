//! Events that got fields after an SDK was published. A mod of that SDK gets the event it knows:
//! [`names::layouts`](super::names::layouts) hashes the call without those fields for the
//! revisions before `since`, and the host neither sends them nor waits for them in the answer.
use super::Method;
use super::ty::{Field, Ty, Types};

/// Name a hook here when its event gets a field, and the fields that were not in it.
pub(super) const GROWN: &[Grown] = &[
    Grown::new("entity_leave_level", 4, &["reason", "stack"]),
    Grown {
        owned: Some("crate::published_events::LivingHealEvent"),
        ..Grown::new("living_heal", 4, &["living"])
    },
    Grown::new("living_jump_power", 4, &["living"]),
    Grown::new("living_speed", 4, &["living"]),
    Grown::new("living_flying_speed", 4, &["living"]),
];

/// What one hook's event got.
pub(super) struct Grown {
    hook: &'static str,
    /// The wire revision that has the `added` fields.
    pub(super) since: u32,
    added: &'static [&'static str],
    /// The event as it was, if it borrowed nothing before: it was hashed as an owned type then.
    pub(super) owned: Option<&'static str>,
}

impl Grown {
    const fn new(hook: &'static str, since: u32, added: &'static [&'static str]) -> Self {
        Self {
            hook,
            since,
            added,
            owned: None,
        }
    }

    /// What the event of hook `m` got, if anything.
    pub(super) fn of(m: &Method) -> Option<&'static Self> {
        GROWN
            .iter()
            .find(|grown| m.owner == "Hooks" && m.name == grown.hook)
    }

    pub(super) fn adds(&self, field: &str) -> bool {
        self.added.contains(&field)
    }

    /// The definition of `m`'s event, and the fields it got.
    pub(super) fn event<'t>(&self, types: &'t Types<'_>, m: &Method) -> (usize, Vec<&'t Field>) {
        let event = m.params.iter().find_map(|(_, ty)| match ty {
            Ty::Ref(inner, _) => match **inner {
                Ty::Named(def) => Some(def),
                _ => None,
            },
            _ => None,
        });
        let event = event.unwrap_or_else(|| panic!("{} has no event", self.hook));
        let fields = types.defs[event].borrowed.fields().unwrap_or_default();
        let added: Vec<_> = fields.iter().filter(|f| self.adds(&f.rust)).collect();
        assert_eq!(
            added.len(),
            self.added.len(),
            "{}'s added fields",
            self.hook
        );
        (event, added)
    }
}
