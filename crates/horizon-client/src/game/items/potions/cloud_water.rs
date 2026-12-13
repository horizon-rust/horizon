//! Fluid interaction and live `/data get` field serialization for potion
//! `AreaEffectCloud`s (`Entity.baseTick` -> `updateFluidInteraction`).
use super::super::{Game, dragon::Breath};
use horizon_core::{
    geometry::{Aabb, Vec3},
    nbt::Tag,
};

impl Game<'_> {
    /// `Entity.baseTick` -> `updateFluidInteraction`: a cloud whose box
    /// (`radius * 2` wide, 0.5 high) is in fluid receives current push
    /// (`isPushedByFluid` is true) and resets any loaded fall distance in water.
    pub(super) fn tick_potion_cloud_fluids(&mut self, c: &mut Breath) {
        if c.potion.is_none() {
            return;
        }
        let r = f64::from(c.radius);
        let pos = Vec3::new(c.at[0], c.at[1], c.at[2]);
        let bounds = Aabb::new(
            Vec3::new(c.at[0] - r, c.at[1], c.at[2] - r),
            Vec3::new(c.at[0] + r, c.at[1] + 0.5, c.at[2] + r),
        );
        let mut velocity = Vec3::new(c.motion[0], c.motion[1], c.motion[2]);
        let (water_height, _, _) = horizon_client::entities::update_entity_fluids(
            bounds,
            pos,
            c.at[1] + f64::from(0.5_f32 * 0.85_f32),
            &mut velocity,
            &self.world,
            &self.res.motion().fluids,
            &self.loop_context,
        );
        c.motion = [velocity.x, velocity.y, velocity.z];
        if water_height > 0.0
            && let Some(Tag::Compound(raw)) = self.persist.raw.get_mut(&c.id)
            && raw.contains_key(&"fall_distance".into())
        {
            raw.insert("fall_distance".into(), Tag::Double(0.0_f64.to_bits()));
        }
    }
}

/// Overlay a live cloud's `Motion`, lifetime, radius and potion settings onto a
/// `/data get entity` compound.
pub(in crate::game) fn write_cloud_data_fields(tag: &mut Tag, c: &Breath) {
    let Tag::Compound(map) = tag else {
        return;
    };
    map.insert(
        "Motion".into(),
        Tag::List(
            c.motion
                .into_iter()
                .map(|v| Tag::Double(v.to_bits()))
                .collect(),
        ),
    );
    map.insert("Age".into(), Tag::Int(c.age));
    map.insert("Duration".into(), Tag::Int(c.duration));
    map.insert("Radius".into(), Tag::Float(c.radius.to_bits()));
    let wait = c.potion.as_ref().map_or(20, |p| p.settings.wait_time);
    map.insert("WaitTime".into(), Tag::Int(wait));
    if let Some(p) = &c.potion {
        map.insert(
            "ReapplicationDelay".into(),
            Tag::Int(p.settings.reapplication_delay),
        );
        map.insert("DurationOnUse".into(), Tag::Int(p.settings.duration_on_use));
        map.insert(
            "RadiusOnUse".into(),
            Tag::Float(p.settings.radius_on_use.to_bits()),
        );
        map.insert(
            "RadiusPerTick".into(),
            Tag::Float(p.radius_per_tick.to_bits()),
        );
        if p.settings.duration_scale != 1.0 {
            map.insert(
                "potion_duration_scale".into(),
                Tag::Float(p.settings.duration_scale.to_bits()),
            );
        } else {
            map.remove(&"potion_duration_scale".into());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{potion_cloud_from_nbt, potion_cloud_to_nbt};

    /// `AreaEffectCloud.tick` -> `Entity.baseTick` -> `updateFluidInteraction`:
    /// a potion cloud in flowing water receives current push into its saved
    /// `Motion` and resets any loaded `fall_distance`.
    #[test]
    #[ignore = "daily"]
    fn an_effect_cloud_in_flowing_water_resets_fall_distance_and_drifts() {
        crate::game::native_entity_refs::tests::with_game(|game| {
            game.breath_clouds.clear();
            assert!(game.run_command("fill 2 79 3 7 79 5 stone"));
            assert!(game.run_command("fill 2 80 3 7 80 3 stone"));
            assert!(game.run_command("fill 2 80 5 7 80 5 stone"));
            assert!(game.run_command("setblock 3 80 4 water"));
            assert!(game.run_command("setblock 4 80 4 water[level=1]"));
            assert!(game.run_command("setblock 5 80 4 water[level=2]"));

            let (tag, _) = horizon_core::nbt::parse_snbt(
                "{Pos:[4.5d,80.0d,4.5d],Motion:[0.0d,0.0d,0.0d],Radius:0.4f,Duration:100,WaitTime:20,fall_distance:5.0d}",
            )
            .unwrap();
            let id = game.load_potion_cloud(&tag).unwrap();
            game.persist.raw.insert(id, tag);

            game.tick_potion_clouds();

            let cloud = game.breath_clouds.iter().find(|c| c.id == id).unwrap();
            assert!(
                (cloud.motion[0] - 0.014).abs() < 1.0e-9,
                "eastward water current pushes x motion by 0.014, got {:?}",
                cloud.motion
            );
            assert!(
                cloud.motion[2].abs() < 1.0e-9,
                "channel flows due east, got {:?}",
                cloud.motion
            );
            assert_eq!(
                horizon_client::save::float(game.persist.raw[&id].get("fall_distance")),
                Some(0.0),
                "water resets loaded fall_distance"
            );

            let saved = potion_cloud_to_nbt(cloud, [1, 2, 3, 4], game.persist.raw.get(&id));
            let (_, reloaded) = potion_cloud_from_nbt(&saved).expect("reloads saved cloud");
            assert_eq!(
                reloaded.motion, cloud.motion,
                "saved cloud preserves motion"
            );
            assert_eq!(
                horizon_client::save::float(saved.get("fall_distance")),
                Some(0.0),
                "saved cloud keeps reset fall_distance"
            );
        });
    }
}
