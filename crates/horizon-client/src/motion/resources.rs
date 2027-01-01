use super::*;

/// The block-facts-independent half of [`MotionResources`] (`attributes.json`,
/// `movement-properties.nbt`, `block-tags.json`, landing definitions, and
/// health/damage resources), so startup can load it concurrently with
/// `BlockFacts`.
pub struct PreFactsMotion {
    attributes: Arc<Catalog>,
    blocks: BoundMovementProperties,
    climbable: BTreeSet<String>,
    can_glide_through: BTreeSet<String>,
    causes_suffocation: BTreeSet<String>,
    soul_speed_blocks: BTreeSet<String>,
    fall_reset: BTreeSet<String>,
    inside_step_sound: BTreeSet<String>,
    combination_step_sound: BTreeSet<String>,
    crystal_sound: BTreeSet<String>,
    landing: BlockLandingRegistry,
    health: crate::health::HealthResources,
}

impl MotionResources {
    /// [`Self::load_with_facts`] with the block facts decoded here.
    pub fn load(root: &Path, assets: &Assets) -> Result<Self> {
        Self::load_with_facts(
            root,
            assets,
            &crate::blocks::BlockFacts::load(root, &assets.registry)?,
        )
    }
    /// The motion tables, with the block facts the game already decoded
    /// (decoding `gameplay-facts.json` again costs a second or more and, with
    /// a big modpack, hundreds of megabytes while it runs).
    pub fn load_with_facts(
        root: &Path,
        assets: &Assets,
        facts: &crate::blocks::BlockFacts,
    ) -> Result<Self> {
        Self::load_with_conditions(
            root,
            assets,
            facts,
            &horizon_world::conditions::LoadConditions::vanilla(),
        )
    }
    /// Load all motion inputs that do not depend on `BlockFacts`.
    pub fn load_pre_facts(
        root: &Path,
        assets: &Assets,
        conditions: &horizon_world::conditions::LoadConditions,
    ) -> Result<PreFactsMotion> {
        let attributes = Arc::new(Catalog::from_json(&horizon_world::json_file::read(
            &root.join("attributes.json"),
        )?)?);
        let file = BlockTableFile::open(&root.join("movement-properties.nbt"), &assets.registry)?;
        let properties = MovementProperties::from_table(file.table("movement")?)?;
        let bundle: BTreeMap<String, String> =
            horizon_world::json_file::read(&root.join("block-tags.json"))?;
        let mut definitions = TagDefinitions::default();
        for (name, text) in bundle {
            definitions.apply_json(&name, "vanilla", &text)?;
        }
        let built = definitions
            .build(|name, _| assets.registry.default_state(name).map(|_| name.to_owned()))?;
        if !built.missing.is_empty() {
            return Err("unresolved motion block tags".into());
        }
        let tag = |name: &str| -> Result<BTreeSet<String>> {
            Ok(built
                .tags
                .get(name)
                .ok_or_else(|| format!("missing motion tag {name}"))?
                .iter()
                .cloned()
                .collect())
        };
        let landing = crate::landing::load(root, &properties)?;
        let health = crate::health::HealthResources::load_with_conditions(root, conditions)?;
        let blocks = properties.bind(&MovementTags {
            fences: tag("minecraft:fences")?,
            walls: tag("minecraft:walls")?,
            suppresses_bounce: tag("minecraft:suppresses_bounce")?,
        })?;
        Ok(PreFactsMotion {
            attributes,
            blocks,
            climbable: tag("minecraft:climbable")?,
            can_glide_through: tag("minecraft:can_glide_through")?,
            causes_suffocation: tag("minecraft:causes_suffocation")?,
            soul_speed_blocks: tag("minecraft:soul_speed_blocks")?,
            fall_reset: tag("minecraft:fall_damage_resetting")?,
            inside_step_sound: tag("minecraft:inside_step_sound_blocks")?,
            combination_step_sound: tag("minecraft:combination_step_sound_blocks")?,
            crystal_sound: tag("minecraft:crystal_sound_blocks")?,
            landing,
            health,
        })
    }
    /// Complete [`MotionResources`] once `BlockFacts` is ready.
    pub fn finish_with_facts(
        pre: PreFactsMotion,
        assets: &Assets,
        facts: &crate::blocks::BlockFacts,
    ) -> Result<Self> {
        let climbing = ClimbingRegistry::new(
            &assets.registry,
            &trapdoor_blocks(facts),
            &pre.climbable,
            &pre.can_glide_through,
        )?;
        Ok(Self {
            landing: pre.landing,
            health: pre.health,
            fluids: FluidResources::new(assets, facts)?,
            attributes: pre.attributes,
            blocks: pre.blocks,
            climbable: pre.climbable,
            causes_suffocation: pre.causes_suffocation,
            soul_speed_blocks: pre.soul_speed_blocks,
            climbing,
            fall_reset: pre.fall_reset,
            inside_step_sound: pre.inside_step_sound,
            combination_step_sound: pre.combination_step_sound,
            crystal_sound: pre.crystal_sound,
        })
    }
    /// Motion's damage definitions use the owning startup load's inventory.
    pub fn load_with_conditions(
        root: &Path,
        assets: &Assets,
        facts: &crate::blocks::BlockFacts,
        conditions: &horizon_world::conditions::LoadConditions,
    ) -> Result<Self> {
        let pre = Self::load_pre_facts(root, assets, conditions)?;
        Self::finish_with_facts(pre, assets, facts)
    }
}

impl SpawnProtection {
    pub fn contains(&self, position: BlockPos) -> bool {
        self.radius > 0
            && position
                .x
                .abs_diff(self.spawn[0])
                .max(position.z.abs_diff(self.spawn[2]))
                <= self.radius as u32
    }
}
