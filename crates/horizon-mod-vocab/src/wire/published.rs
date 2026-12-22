//! Types that cross as a published SDK declared them though the API has another shape now, and
//! the calls the game serves for them. A mod of any SDK keeps its calls that way; the generated
//! host glue calls these in place of the method (`PUBLISHED_FORMS` in the generator's wire/mod.rs).
use crate::parts::{DefaultCapabilitiesCapabilityProviders, DefaultCapabilitiesRegistrar};

/// [`crate::ModContainer`] with the `facing` the SDK of c666da0ce8 had in it. A block's facing is
/// [`DefaultCapabilitiesRegistrar::block_container_facing`] now, so a mod of today sends none.
#[derive(Clone, Debug, PartialEq, horizon_mod_api_macros::Wire)]
pub struct ModContainer {
    pub slots: usize,
    pub faces: [Vec<usize>; 6],
    pub inputs: Vec<usize>,
    pub outputs: Vec<usize>,
    pub menu: Option<String>,
    #[wire(since = 3, absent = None)]
    pub facing: Option<String>,
}

impl From<&crate::ModContainer> for ModContainer {
    fn from(now: &crate::ModContainer) -> Self {
        let now = now.clone();
        Self {
            slots: now.slots,
            faces: now.faces,
            inputs: now.inputs,
            outputs: now.outputs,
            menu: now.menu,
            facing: None,
        }
    }
}

impl From<ModContainer> for crate::ModContainer {
    fn from(sent: ModContainer) -> Self {
        Self {
            slots: sent.slots,
            faces: sent.faces,
            inputs: sent.inputs,
            outputs: sent.outputs,
            menu: sent.menu,
        }
    }
}

/// [`crate::ModEnergyBuffer`] with the `facing` the SDK of c666da0ce8 had in it, now
/// [`DefaultCapabilitiesRegistrar::block_energy_facing`].
#[derive(Clone, Debug, PartialEq, horizon_mod_api_macros::Wire)]
pub struct ModEnergyBuffer {
    pub capacity: i32,
    pub max_insert: i32,
    pub max_extract: i32,
    pub insert_faces: [bool; 6],
    pub extract_faces: [bool; 6],
    #[wire(since = 3, absent = None)]
    pub facing: Option<String>,
}

impl From<&crate::ModEnergyBuffer> for ModEnergyBuffer {
    fn from(now: &crate::ModEnergyBuffer) -> Self {
        Self {
            capacity: now.capacity,
            max_insert: now.max_insert,
            max_extract: now.max_extract,
            insert_faces: now.insert_faces,
            extract_faces: now.extract_faces,
            facing: None,
        }
    }
}

impl From<ModEnergyBuffer> for crate::ModEnergyBuffer {
    fn from(sent: ModEnergyBuffer) -> Self {
        Self {
            capacity: sent.capacity,
            max_insert: sent.max_insert,
            max_extract: sent.max_extract,
            insert_faces: sent.insert_faces,
            extract_faces: sent.extract_faces,
        }
    }
}

/// `Registrar::block_container` as a wasm mod makes it.
pub fn registrar_block_container(
    registrar: &mut (impl DefaultCapabilitiesRegistrar + ?Sized),
    block: &crate::BlockKey,
    sent: ModContainer,
) {
    let facing = sent.facing.clone();
    registrar.block_container(block, sent.into());
    if let Some(property) = facing {
        registrar.block_container_facing(block, &property);
    }
}

/// `Registrar::block_energy` as a wasm mod makes it.
pub fn registrar_block_energy(
    registrar: &mut (impl DefaultCapabilitiesRegistrar + ?Sized),
    block: &crate::BlockKey,
    sent: ModEnergyBuffer,
) {
    let facing = sent.facing.clone();
    registrar.block_energy(block, sent.into());
    if let Some(property) = facing {
        registrar.block_energy_facing(block, &property);
    }
}

/// `CapabilityProviders::block_container` as a wasm mod asks it.
pub fn capability_providers_block_container(
    providers: &(impl DefaultCapabilitiesCapabilityProviders + ?Sized),
    block: &str,
) -> Option<ModContainer> {
    let mut answer = ModContainer::from(&providers.block_container(block)?);
    answer.facing = providers.block_container_facing(block);
    Some(answer)
}

/// `CapabilityProviders::block_energy` as a wasm mod asks it.
pub fn capability_providers_block_energy(
    providers: &(impl DefaultCapabilitiesCapabilityProviders + ?Sized),
    block: &str,
) -> Option<ModEnergyBuffer> {
    let mut answer = ModEnergyBuffer::from(&providers.block_energy(block)?);
    answer.facing = providers.block_energy_facing(block);
    Some(answer)
}
