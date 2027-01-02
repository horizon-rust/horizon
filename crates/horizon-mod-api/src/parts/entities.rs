//! Concrete authoring extracted verbatim from the vocabulary layer.
use super::*;

/// Fixtures that tests of other crates use to install Parts.
#[cfg(any(test, feature = "testing"))]
pub mod tests {
    use crate::parts::tests::*;
    use crate::*;

    #[test]
    pub(crate) fn entity_parts_refuse_unnamespaced_ids_and_doubles() {
        struct Once;
        #[mod_api::horizon_part]
        impl super::EntityPart for Once {
            fn register_goals(&self, goals: &mut crate::GoalRegistrar<'_>) {
                let _ = goals;
            }
        }
        struct Twice;
        #[mod_api::horizon_part]
        impl super::EntityPart for Twice {
            fn register_goals(&self, goals: &mut crate::GoalRegistrar<'_>) {
                let _ = goals;
            }
        }
        struct Invalid;
        #[mod_api::__subscriptions]
        impl crate::Hooks for Invalid {
            fn register(&self, r: &mut dyn Registrar, _: &crate::RegistrationContext) {
                r.entity_part("zombie", Twice);
                r.entity_part("minecraft:zombie", Once);
                r.entity_part("minecraft:zombie", Once);
            }
        }
        let errors = crate::parts::install_parts(
            &[ModEntry::new("test", Box::new(Invalid))],
            &crate::parts::tests::rule_schema(),
            |_| false,
        )
        .unwrap_err();
        assert_eq!(errors.len(), 2, "{errors:?}");
        assert!(
            errors[0].contains("to \"zombie\", which is not a namespaced id"),
            "{errors:?}"
        );
        assert!(
            errors[1].contains("attached to minecraft:zombie twice"),
            "{errors:?}"
        );
    }

    pub(crate) struct EntityBattery(pub(crate) EntityRef);
    impl EnergyHandler for EntityBattery {
        fn amount(&self, host: &mut dyn ServerHost) -> u32 {
            ROBOT_ENERGY
                .get_existing(host, Holder::Entity(self.0.id()))
                .unwrap()
                .unwrap_or(0)
        }
        fn capacity(&self, _: &mut dyn ServerHost) -> u32 {
            1000
        }
        fn insert(&self, host: &mut dyn ServerHost, _: &Transaction, amount: u32) -> u32 {
            let held = self.amount(host);
            let moved = amount.min(1000 - held);
            ROBOT_ENERGY
                .set(host, Holder::Entity(self.0.id()), held + moved)
                .unwrap();
            moved
        }
        fn extract(&self, host: &mut dyn ServerHost, _: &Transaction, amount: u32) -> u32 {
            let held = self.amount(host);
            let moved = amount.min(held);
            ROBOT_ENERGY
                .set(host, Holder::Entity(self.0.id()), held - moved)
                .unwrap();
            moved
        }
    }

    pub(crate) struct EntityTank(pub(crate) EntityRef);
    impl ResourceHandler<FluidResource> for EntityTank {
        fn size(&self, _: &mut dyn ServerHost) -> usize {
            1
        }
        fn resource(&self, host: &mut dyn ServerHost, _: usize) -> Option<FluidResource> {
            (self.amount(host, 0) > 0).then(|| {
                FluidResource::of(&FluidStack::new(
                    mod_vocab::__private::fluid_key("minecraft:water").unwrap(),
                    1,
                ))
            })
        }
        fn amount(&self, host: &mut dyn ServerHost, _: usize) -> u32 {
            ROBOT_FLUID
                .get_existing(host, Holder::Entity(self.0.id()))
                .unwrap()
                .unwrap_or(0)
        }
        fn capacity(&self, _: &mut dyn ServerHost, index: usize, resource: &FluidResource) -> u32 {
            if index == 0
                && resource
                    == &FluidResource::of(&FluidStack::new(
                        mod_vocab::__private::fluid_key("minecraft:water").unwrap(),
                        1,
                    ))
            {
                1000
            } else {
                0
            }
        }
        fn insert(
            &self,
            host: &mut dyn ServerHost,
            _: &Transaction,
            index: usize,
            resource: &FluidResource,
            amount: u32,
        ) -> u32 {
            let held = self.amount(host, index);
            let moved = amount.min(self.capacity(host, index, resource).saturating_sub(held));
            ROBOT_FLUID
                .set(host, Holder::Entity(self.0.id()), held + moved)
                .unwrap();
            moved
        }
        fn extract(
            &self,
            host: &mut dyn ServerHost,
            _: &Transaction,
            index: usize,
            resource: &FluidResource,
            amount: u32,
        ) -> u32 {
            let held = self.amount(host, index);
            let moved = if self.capacity(host, index, resource) > 0 {
                amount.min(held)
            } else {
                0
            };
            ROBOT_FLUID
                .set(host, Holder::Entity(self.0.id()), held - moved)
                .unwrap();
            moved
        }
    }
}

impl EntitiesRegistrar for PartRegistrar {
    #[cfg(not(target_arch = "wasm32"))]
    fn attach_entity_part(&mut self, entity: &str, kind: &'static str, part: Arc<dyn EntityPart>) {
        self.attach(|p| &mut p.entities, kind, entity, part);
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn declare_entity_part_state(
        &mut self,
        entity: &str,
        part: &'static str,
        declaration: crate::PartStateDeclaration,
    ) -> Result<(), crate::EntityPartStateError> {
        // 🤖 Agent: one leaked id per declaration, once at startup, so a refusal can name the
        // type in the `Copy` refusal it shares with block entities.
        let kind: &'static str = Box::leak(entity.into());
        match self.check_part_state(declaration) {
            Ok(()) => {
                self.entity_part_states.push(
                    mod_vocab::__private::EntityPartStateDeclaration::new(
                        self.mod_id.to_owned(),
                        part,
                        kind,
                        declaration,
                    ),
                );
                Ok(())
            }
            Err(reason) => {
                let error = declaration.refused_on_entity(part, kind, reason);
                self.refused.push(format!("{}: {error}", self.mod_id));
                Err(error)
            }
        }
    }

    fn provide_entity_capability(
        &mut self,
        name: &'static str,
        kind: &str,
        before_game: bool,
        provider: EntityProviderOf,
    ) {
        let me = self.mod_id;
        if !namespaced(name) {
            self.refused.push(format!(
                "{me} answered capability {name:?}, which is not a namespaced name"
            ));
            return;
        }
        let family = crate::EntityCapabilityFamily::from_id(kind);
        if family.is_none() && !namespaced(kind) {
            self.refused.push(format!(
                "{me} answered {name} for {kind:?}, which is not a namespaced id"
            ));
            return;
        }
        let handler = mod_vocab::__private::parts_installation::entity_provider_handler(&provider);
        let existing_mismatch = |parts: Option<&CapabilityPart<EntityProviderOf>>| {
            let other = parts?;
            (other.type_name != handler).then(|| format!("{} by {}", other.type_name, other.mod_id))
        };
        let other = existing_mismatch(
            self.parts
                .entity_capabilities
                .get(name)
                .and_then(|by_kind| by_kind.values().flatten().next()),
        )
        .or_else(|| {
            existing_mismatch(
                self.parts
                    .entity_living_capabilities
                    .get(name)
                    .and_then(|list| list.first()),
            )
        })
        .or_else(|| {
            existing_mismatch(
                self.parts
                    .entity_all_capabilities
                    .get(name)
                    .and_then(|list| list.first()),
            )
        });
        if let Some(other) = other {
            self.refused.push(format!(
                "capability {name} is answered with two handler types, {other} and {handler} by {me}",
            ));
            return;
        }
        let providers = match family {
            Some(crate::EntityCapabilityFamily::Living) => self
                .parts
                .entity_living_capabilities
                .entry(name)
                .or_default(),
            Some(crate::EntityCapabilityFamily::All) => {
                self.parts.entity_all_capabilities.entry(name).or_default()
            }
            None => self
                .parts
                .entity_capabilities
                .entry(name)
                .or_default()
                .entry(kind.into())
                .or_default(),
        };
        self.registered += 1;
        let order = self.registered;
        let at = if before_game {
            providers.partition_point(|part| part.before_game)
        } else {
            providers.len()
        };
        providers.insert(
            at,
            CapabilityPart {
                mod_id: me,
                mod_index: self.mod_index,
                type_name: handler,
                before_game,
                order,
                disabled: Arc::new(std::sync::atomic::AtomicBool::new(false)),
                discovery: None,
                provider,
            },
        );
    }

    fn request_living_model_pose(&mut self, entity: &str, layer: Option<String>) {
        fn valid_id(id: &str) -> bool {
            id.len() <= 256 && horizon_core::identifier::Identifier::parse_namespaced(id).is_some()
        }
        let valid_layer = layer.as_deref().is_none_or(|layer| {
            layer.len() <= 256
                && layer.split_once('#').is_some_and(|(model, part)| {
                    valid_id(model)
                        && !part.is_empty()
                        && part.bytes().all(|b| {
                            b.is_ascii_lowercase()
                                || b.is_ascii_digit()
                                || matches!(b, b'_' | b'-' | b'.' | b'/')
                        })
                })
        });
        if !valid_id(entity) || !valid_layer {
            self.refused.push(format!(
                "{} registered invalid living model pose selector {entity:?}, {layer:?}",
                self.mod_id
            ));
            return;
        }
        let layer = layer.as_deref().unwrap_or("");
        let own = self
            .living_pose_selectors
            .iter()
            .filter(|(owner, _, _)| *owner == self.mod_id);
        if own
            .clone()
            .any(|(_, kind, model)| &**kind == entity && &**model == layer)
        {
            return;
        }
        if own.count() >= 4096 {
            self.refused.push(format!(
                "{} registered too many living model pose selectors",
                self.mod_id
            ));
            return;
        }
        self.living_pose_selectors
            .push((self.mod_id, entity.into(), layer.into()));
    }

    fn request_entity_tick_each(&mut self, entity: &str) {
        self.entity_tick_each.push(Some(entity.into()));
    }

    fn request_entity_tick_each_entity(&mut self) {
        self.entity_tick_each.push(None);
    }
}

#[cfg(test)]
mod living_model_pose_tests {
    use super::*;

    struct Invalid;
    #[mod_api::__subscriptions]
    impl crate::Hooks for Invalid {
        fn register(&self, r: &mut dyn Registrar, _: &crate::RegistrationContext) {
            r.living_model_pose_for("", None);
            r.living_model_pose_for("minecraft:zombie", Some(""));
            r.living_model_pose_for("minecraft:zombie", Some("zombie#main"));
            r.living_model_pose_for("minecraft:zombie", Some("minecraft:zombie#"));
            r.living_model_pose_for("minecraft:zombie", Some("minecraft:zombie#main#extra"));
        }
    }
    #[test]
    fn living_pose_rejects_empty_and_invalid_ids() {
        let mods: crate::Mods = vec![ModEntry::new("invalid", Box::new(Invalid))].into();
        crate::testing::with_mods(mods.clone(), || {
            let errors = crate::__private::part_tests::install_parts_fixture(&mods).unwrap_err();
            assert_eq!(errors.len(), 5, "{errors:?}");
            assert!(
                errors
                    .iter()
                    .all(|err| err.contains("invalid living model pose selector"))
            );
        });
    }
    #[test]
    fn living_pose_registration_checkpoint_rolls_back_only_new_owner_rows() {
        let mut r = PartRegistrar::new("first");
        r.request_living_model_pose("minecraft:spider", None);
        let rollback = r.registration_checkpoint();
        r.mod_id = "refused";
        r.request_living_model_pose("minecraft:zombie", None);
        r.request_living_model_pose("minecraft:spider", Some("minecraft:spider#main".into()));
        rollback(&mut r);
        assert_eq!(
            r.living_pose_selectors,
            vec![(
                "first",
                Box::<str>::from("minecraft:spider"),
                Box::<str>::from("")
            )]
        );
    }
}
