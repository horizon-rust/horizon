use super::*;

/// Resolve a native bucket after reading appearance files but before validating item ids.
pub fn native_world_bucket(
    mods: &[ContentMod],
    fluid: &FluidLook,
) -> Result<Option<horizon_mod_package::content::Item>> {
    let Some(mut bucket) = fluid.world_bucket() else {
        return Ok(None);
    };
    if fluid.bucket_item.is_none()
        && let Some(id) = mods
            .iter()
            .flat_map(|m| &m.content.fluids)
            .find(|look| look.id == fluid.id)
            .and_then(|look| look.bucket_item.as_ref())
    {
        if id.split_once(':').map(|p| p.0) != fluid.id.split_once(':').map(|p| p.0) {
            return Err(format!(
                "{}: bucket_item {id} must be in the fluid namespace",
                fluid.id
            )
            .into());
        }
        bucket.id.clone_from(id);
    }
    Ok(Some(bucket))
}

/// The code mods' declared fluid reactions as the simulation takes them, keyed by canonical
/// ids. Rules of the owners `enabled` refuses are left out.
pub fn code_fluid_interactions(
    enabled: impl Fn(&str) -> bool,
) -> Vec<horizon_world::fluid_interactions::FluidInteraction> {
    use horizon_world::fluid_interactions::{FluidContact, FluidInteraction, FluidNeighbour};
    use mod_api::__private::{block_key_id, declared_fluid_interactions, fluid_id};
    use mod_api::{FluidNeighbour as Neighbour, FluidProduct};

    let mut rules = Vec::new();
    for &(owner, source, rule) in declared_fluid_interactions().iter() {
        if !enabled(owner) {
            continue;
        }
        let product = |value| match value {
            FluidProduct::Fluid(key) => fluid_id(key),
            FluidProduct::Block(key) => block_key_id(key),
            _ => None,
        };
        let neighbour = match rule.neighbour {
            Neighbour::Fluid(key) => fluid_id(key).map(|id| FluidNeighbour::Fluid(id.to_owned())),
            Neighbour::Block(key) => {
                block_key_id(key).map(|id| FluidNeighbour::Block(id.to_owned()))
            }
            _ => None,
        };
        let (Some(source), Some(with), Some(result), Some(flowing)) = (
            fluid_id(source),
            neighbour,
            product(rule.becomes.source),
            product(rule.becomes.flowing),
        ) else {
            log::warn!("Horizon: mod {owner}: a fluid interaction key did not resolve");
            continue;
        };
        rules.push(FluidInteraction {
            source: source.to_owned(),
            contact: if rule.below {
                FluidContact::Down
            } else {
                FluidContact::Side
            },
            with,
            result: result.to_owned(),
            flowing_result: Some(flowing.to_owned()),
        });
    }
    rules
}

/// Hands the mods' fluid reactions, already checked, to the simulation: the content mods'
/// files and the code mods' registrations `code` holds.
pub(super) fn set_fluid_interactions(
    mods: &[ContentMod],
    code: Vec<horizon_world::fluid_interactions::FluidInteraction>,
) {
    use horizon_mod_package::content::FluidContact as Contact;
    use horizon_world::fluid_interactions::{
        FluidContact, FluidInteraction, FluidNeighbour, set_fluid_interactions,
    };
    let declared = mods.iter().flat_map(|m| &m.content.fluid_interactions);
    set_fluid_interactions(
        declared
            .filter_map(|rule| {
                let fluid = rule.fluid.clone().map(FluidNeighbour::Fluid);
                Some(FluidInteraction {
                    source: rule.source.clone(),
                    contact: match rule.contact {
                        Contact::Side => FluidContact::Side,
                        Contact::Down => FluidContact::Down,
                    },
                    with: fluid.or_else(|| rule.block.clone().map(FluidNeighbour::Block))?,
                    result: rule.result.clone(),
                    flowing_result: rule.flowing_result.clone(),
                })
            })
            .chain(code)
            .collect(),
    );
}

/// Joins the world fluids native mods declare in code to the content mods of their namespaces:
/// a fluid's file, if it has one, keeps saying how it looks.
pub fn accept_world_fluids(mods: &mut [ContentMod], fluids: &[FluidLook]) {
    for fluid in fluids {
        let namespace = fluid.id.split_once(':').map_or("", |(ns, _)| ns);
        let Some(owner) = mods
            .iter_mut()
            .find(|m| m.content.namespaces.iter().any(|owned| owned == namespace))
        else {
            continue;
        };
        match owner.content.fluids.iter_mut().find(|f| f.id == fluid.id) {
            Some(look) => {
                look.world = fluid.world.clone();
                if fluid.bucket_item.is_some() {
                    look.bucket_item = fluid.bucket_item.clone();
                }
            }
            None => owner.content.fluids.push(fluid.clone()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_bucket_uses_the_file_id_only_when_generation_can_own_it() {
        let mut content = Content::declared("oily");
        let mut fluid = FluidLook {
            id: "oily:xp_still".into(),
            sprite: None,
            tint: None,
            bucket_item: Some("oily:xp_bucket".into()),
            light_level: 12,
            world: None,
        };
        content.fluids.push(fluid.clone());
        let mut mods = [ContentMod {
            id: "oily".into(),
            content,
            jars: Vec::new(),
        }];
        fluid.world = Some(Default::default());
        fluid.bucket_item = None;
        let bucket = native_world_bucket(&mods, &fluid).unwrap().unwrap();
        assert_eq!(bucket.id, "oily:xp_bucket");
        accept_world_fluids(&mut mods, std::slice::from_ref(&fluid));
        assert_eq!(mods[0].content.fluids[0].bucket_id(), Some(bucket.id));
        mods[0].content.fluids[0].bucket_item = Some("minecraft:stone".into());
        assert!(native_world_bucket(&mods, &fluid).is_err());
        fluid.world.as_mut().unwrap().bucket = false;
        assert!(native_world_bucket(&mods, &fluid).unwrap().is_none());
    }
}
