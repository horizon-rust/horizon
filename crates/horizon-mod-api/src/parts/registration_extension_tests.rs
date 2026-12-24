//! Registering providers of an `#[mod_api::extension]` capability (horizon-rust/horizon#27537):
//! a trait's copies are one handler type, by identity; another version, or a key made with
//! `new` under the same name, is another, refused as for any two handler types.
#[cfg(test)]
mod tests {
    use crate::{BlockSide, CapabilityKey, Registrar, ServerHost};

    mod library {
        use crate::ServerHost;
        #[crate::extension(crate = crate)]
        pub trait Heat: Send + Sync {
            fn temperature(&self, host: &mut dyn ServerHost) -> f64;
            fn add(&self, host: &mut dyn ServerHost, joules: f64, from: Option<&str>);
        }
        pub const HEAT: crate::CapabilityKey<dyn Heat> =
            crate::CapabilityKey::extension("test:heat");
    }
    mod add_on {
        use crate::ServerHost;
        #[crate::extension(crate = crate)]
        pub trait Heat: Send + Sync {
            fn temperature(&self, host: &mut dyn ServerHost) -> f64;
            fn add(&self, host: &mut dyn ServerHost, joules: f64, from: Option<&str>);
        }
        pub const HEAT: crate::CapabilityKey<dyn Heat> =
            crate::CapabilityKey::extension("test:heat");
        /// Built against an older version: `add` had no source.
        pub mod older {
            use crate::ServerHost;
            #[crate::extension(crate = crate)]
            pub trait Heat: Send + Sync {
                fn temperature(&self, host: &mut dyn ServerHost) -> f64;
                fn add(&self, host: &mut dyn ServerHost, joules: f64);
            }
            pub const HEAT: crate::CapabilityKey<dyn Heat> =
                crate::CapabilityKey::extension("test:heat");
        }
    }

    struct Hot;
    impl library::Heat for Hot {
        fn temperature(&self, _: &mut dyn ServerHost) -> f64 {
            300.0
        }
        fn add(&self, _: &mut dyn ServerHost, _: f64, _: Option<&str>) {}
    }
    impl add_on::Heat for Hot {
        fn temperature(&self, _: &mut dyn ServerHost) -> f64 {
            300.0
        }
        fn add(&self, _: &mut dyn ServerHost, _: f64, _: Option<&str>) {}
    }
    impl add_on::older::Heat for Hot {
        fn temperature(&self, _: &mut dyn ServerHost) -> f64 {
            300.0
        }
        fn add(&self, _: &mut dyn ServerHost, _: f64) {}
    }

    #[test]
    fn copies_of_an_extension_trait_are_one_handler_type_and_other_versions_are_refused() {
        let mut r = crate::parts::PartRegistrar::new("library");
        let furnace = (&mut r as &mut dyn Registrar).block_entity_type_key("test:furnace");
        (&mut r as &mut dyn Registrar).block_entity_capability(
            &library::HEAT,
            &furnace,
            |_: &mut dyn ServerHost, _: BlockSide| Some(Box::new(Hot) as Box<dyn library::Heat>),
        );
        r.mod_id = "add_on";
        r.mod_index = 1;
        let boiler = (&mut r as &mut dyn Registrar).block_entity_type_key("test:boiler");
        (&mut r as &mut dyn Registrar).block_entity_capability(
            &add_on::HEAT,
            &boiler,
            |_: &mut dyn ServerHost, _: BlockSide| Some(Box::new(Hot) as Box<dyn add_on::Heat>),
        );
        assert!(r.refused.is_empty(), "{:?}", r.refused);
        r.mod_id = "stale";
        r.mod_index = 2;
        (&mut r as &mut dyn Registrar).block_entity_capability(
            &add_on::older::HEAT,
            &boiler,
            |_: &mut dyn ServerHost, _: BlockSide| {
                Some(Box::new(Hot) as Box<dyn add_on::older::Heat>)
            },
        );
        r.mod_id = "plain";
        r.mod_index = 3;
        const PLAIN: CapabilityKey<dyn library::Heat> = CapabilityKey::new("test:heat");
        (&mut r as &mut dyn Registrar).block_entity_capability(
            &PLAIN,
            &boiler,
            |_: &mut dyn ServerHost, _: BlockSide| Some(Box::new(Hot) as Box<dyn library::Heat>),
        );
        assert_eq!(r.refused.len(), 2, "{:?}", r.refused);
        for (refusal, by) in r.refused.iter().zip(["stale", "plain"]) {
            assert!(
                refusal.starts_with("capability test:heat is answered with two handler types"),
                "{refusal}"
            );
            assert!(refusal.contains("extension Heat#"), "{refusal}");
            assert!(refusal.contains(&format!("by {by}")), "{refusal}");
        }
    }
}
