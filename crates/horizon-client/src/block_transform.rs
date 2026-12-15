//! The `minecraft:block_transformer` registry (axe, hoe, shovel) that
//! `BlockTransformer.transformBlock` reads: each transform's rule based state
//! provider is evaluated against the clicked block and the block above.
//! `tools/test_block_transformer_parity.py` compares every block state with
//! vanilla.
use crate::{Result, items::Items};
use horizon_client_core::identifier::parse_identifier;
use horizon_world::{chunk::BlockState, registry::BlockRegistry};
use serde_json::Value;
use std::{collections::HashMap, path::Path};

enum Predicate {
    Blocks(Vec<String>, [i32; 3]),
    Not(Box<Predicate>),
    Tag { tag: String, offset: [i32; 3] },
    AllOf(Vec<Predicate>),
    AnyOf(Vec<Predicate>),
}

enum Provider {
    Rules(Vec<(Predicate, Provider)>, Option<Box<Provider>>),
    State(BlockState),
    /// `CopyPropertiesProvider`: the source with the clicked block's properties.
    Copy(Box<Provider>),
}

/// One `BlockTransformData`.
pub struct Transform {
    provider: Provider,
    pub disallowed_faces: Vec<String>,
    pub sound: String,
    pub particle: String,
    pub loot: Option<String>,
    pub drop_strategy: String,
    pub update_from_neighbors: bool,
    pub transform_type: String,
    pub consume_on_use: bool,
    pub damage: u32,
}

pub struct Transformers {
    transformers: HashMap<String, Vec<Transform>>,
}

/// What the transformer reads of the world: the block state at an offset from
/// the clicked position.
pub trait Around {
    fn state(&self, offset: [i32; 3]) -> BlockState;
}

fn state_of(value: &Value, registry: &BlockRegistry) -> Option<BlockState> {
    let name = parse_identifier(value["id"].as_str()?)?;
    let default = registry.default_state(&name)?;
    if value.get("properties").is_some_and(|p| !p.is_object()) {
        return None;
    }
    let mut state = registry.state(default)?.clone();
    for (k, v) in value["properties"].as_object().into_iter().flatten() {
        state.properties.insert(k.clone(), v.as_str()?.to_owned());
    }
    registry.resolve(&state).ok()?;
    Some(state)
}

fn predicate(value: &Value, registry: &BlockRegistry) -> Option<Predicate> {
    let mut offset = [0; 3];
    if let Some(raw) = value.get("offset") {
        let coords = raw.as_array()?;
        if coords.len() != 3 {
            return None;
        }
        for (out, x) in offset.iter_mut().zip(coords) {
            *out = i32::try_from(x.as_i64()?)
                .ok()
                .filter(|v| (-16..=16).contains(v))?;
        }
    }
    let kind = parse_identifier(value["type"].as_str()?)?;
    Some(match kind.as_str() {
        "minecraft:matching_blocks" => {
            if let Some(tag) = value["blocks"].as_str().and_then(|id| id.strip_prefix('#')) {
                return Some(Predicate::Tag {
                    tag: parse_identifier(tag)?,
                    offset,
                });
            }
            let block = |v: &Value| {
                let name = parse_identifier(v.as_str()?)?;
                registry.default_state(&name)?;
                Some(name)
            };
            let names = match &value["blocks"] {
                Value::Array(a) => a.iter().map(block).collect::<Option<_>>()?,
                b => vec![block(b)?],
            };
            Predicate::Blocks(names, offset)
        }
        "minecraft:matching_block_tag" => Predicate::Tag {
            tag: parse_identifier(value["tag"].as_str()?)?,
            offset,
        },
        "minecraft:all_of" | "minecraft:any_of" => {
            let children = value["predicates"]
                .as_array()?
                .iter()
                .map(|child| predicate(child, registry))
                .collect::<Option<_>>()?;
            if kind == "minecraft:all_of" {
                Predicate::AllOf(children)
            } else {
                Predicate::AnyOf(children)
            }
        }
        "minecraft:true" => Predicate::AllOf(Vec::new()),
        "minecraft:not" => Predicate::Not(Box::new(predicate(&value["predicate"], registry)?)),
        _ => return None,
    })
}

fn provider(
    value: &Value,
    registry: &BlockRegistry,
    named: &HashMap<&str, &Value>,
    budget: &mut usize,
    depth: usize,
) -> Option<Provider> {
    if depth > 128 || *budget == 0 {
        return None;
    }
    *budget -= 1;
    let mut nested = |v: &Value| provider(v, registry, named, budget, depth + 1);
    if let Some(key) = value.as_str() {
        return nested(named.get(parse_identifier(key)?.as_str())?);
    }
    let Some(kind) = value.get("type") else {
        return state_of(value, registry).map(Provider::State);
    };
    // BlockStateProvider.DIRECT_CODEC is an xor with BlockState.FULL_CODEC.
    if value.get("id").is_some() && state_of(value, registry).is_some() {
        return None;
    }
    match parse_identifier(kind.as_str()?)?.as_str() {
        // SimpleStateProvider uses BlockState.CODEC, which also accepts a
        // bare block id for its default state (not another provider holder).
        "minecraft:simple" => {
            let state = &value["state"];
            if let Some(id) = state.as_str() {
                let default = registry.default_state(&parse_identifier(id)?)?;
                Some(Provider::State(registry.state(default)?.clone()))
            } else {
                state_of(state, registry).map(Provider::State)
            }
        }
        "minecraft:rule_based" => {
            let mut rules = Vec::new();
            for rule in value["rules"].as_array()? {
                rules.push((
                    predicate(&rule["if_true"], registry)?,
                    nested(&rule["then"])?,
                ));
            }
            let fallback = match value.get("fallback") {
                Some(v) => Some(Box::new(nested(v)?)),
                None => None,
            };
            Some(Provider::Rules(rules, fallback))
        }
        "minecraft:copy_properties" => Some(Provider::Copy(Box::new(nested(&value["source"])?))),
        _ => None,
    }
}

/// `BlockTransformer.DIRECT_CODEC` and the non-holder fields of `BlockTransformData.CODEC`.
pub(crate) fn validate(value: &Value) -> std::result::Result<(), String> {
    let list = value
        .as_array()
        .filter(|a| (1..=200).contains(&a.len()))
        .ok_or("expected 1..=200 transforms")?;
    for t in list {
        if !(t["block_state_provider"].is_object()
            || t["block_state_provider"]
                .as_str()
                .and_then(parse_identifier)
                .is_some())
        {
            return Err("invalid block_state_provider".into());
        }
        for (key, choices) in [
            ("drop_strategy", &["from_middle", "clicked_face"][..]),
            ("particle", &["none", "wax_off", "wax_on", "scrape"][..]),
            ("transform_type", &["single_block", "copper_chest"][..]),
        ] {
            if t.get(key)
                .is_some_and(|v| !v.as_str().is_some_and(|s| choices.contains(&s)))
            {
                return Err(format!("invalid {key}"));
            }
        }
        if t.get("disallowed_faces").is_some_and(|v| {
            !v.as_array().is_some_and(|a| {
                a.iter().all(|face| {
                    matches!(
                        face.as_str(),
                        Some("up" | "down" | "north" | "south" | "east" | "west")
                    )
                })
            })
        }) {
            return Err("invalid disallowed_faces".into());
        }
        for key in ["consume_on_use", "update_from_neighbors"] {
            if t.get(key).is_some_and(|v| !v.is_boolean()) {
                return Err(format!("invalid {key}"));
            }
        }
        if t.get("item_damage_per_use")
            .is_some_and(|n| !n.as_u64().is_some_and(|n| n <= i32::MAX as u64))
        {
            return Err("invalid item_damage_per_use".into());
        }
        if t.get("loot")
            .is_some_and(|v| v.as_str().and_then(parse_identifier).is_none())
        {
            return Err("invalid loot".into());
        }
        if let Some(sound) = t.get("sound") {
            sound_id(sound).ok_or("invalid sound")?;
        }
    }
    Ok(())
}

pub(crate) fn sound_id(sound: &Value) -> Option<String> {
    if sound.get("range").is_some_and(|v| !v.is_number()) {
        return None;
    }
    parse_identifier(sound.as_str().or_else(|| sound["sound_id"].as_str())?)
}

/// `BlockState.withPropertiesOf`: the properties both blocks have.
fn with_properties_of(
    registry: &BlockRegistry,
    mut state: BlockState,
    old: &BlockState,
) -> Option<BlockState> {
    let defaults = registry
        .default_state(&state.name)
        .and_then(|id| registry.state(id))?;
    for (k, v) in &old.properties {
        if defaults.properties.contains_key(k) {
            let mut candidate = state.clone();
            candidate.properties.insert(k.clone(), v.clone());
            if registry.resolve(&candidate).is_ok() {
                state = candidate;
            }
        }
    }
    Some(state)
}

impl Predicate {
    fn test(&self, items: &Items, around: &dyn Around) -> bool {
        match self {
            Self::Not(predicate) => !predicate.test(items, around),
            Self::Blocks(names, offset) => {
                let state = around.state(*offset);
                names.contains(&state.name)
            }
            Self::Tag { tag, offset } => {
                let state = around.state(*offset);
                items
                    .block_tags
                    .get(tag)
                    .is_some_and(|members| members.contains(&state.name))
            }
            Self::AllOf(all) => all.iter().all(|p| p.test(items, around)),
            Self::AnyOf(any) => any.iter().any(|p| p.test(items, around)),
        }
    }
}

impl Provider {
    fn state(
        &self,
        items: &Items,
        registry: &BlockRegistry,
        around: &dyn Around,
    ) -> Option<BlockState> {
        match self {
            Self::Rules(rules, fallback) => rules
                .iter()
                .filter(|(p, _)| p.test(items, around))
                .find_map(|(_, then)| then.state(items, registry, around))
                .or_else(|| fallback.as_ref()?.state(items, registry, around)),
            Self::State(state) => Some(state.clone()),
            Self::Copy(source) => {
                let state = source.state(items, registry, around)?;
                with_properties_of(registry, state, &around.state([0, 0, 0]))
            }
        }
    }
}

impl Transformers {
    /// The prepared registry for standalone probes and pre-world resources.
    pub fn load(root: &Path, registry: &BlockRegistry) -> Result<Self> {
        use crate::lan::data::world::read;
        let overlay = &horizon_world::loot::PackOverlay::NONE;
        let transforms = read(root, overlay, "block_transformer")?;
        let providers = read(root, overlay, "worldgen/block_state_provider")?;
        Self::from_entries(
            registry,
            transforms.iter().map(|(id, v, _)| (id.as_str(), v)),
            providers.iter().map(|(id, v, _)| (id.as_str(), v)),
        )
    }

    /// Resolve every branch before publishing the transform table. A missing
    /// provider must not silently shorten the list and shift its indices.
    pub fn from_entries<'a>(
        registry: &BlockRegistry,
        entries: impl Iterator<Item = (&'a str, &'a Value)>,
        providers: impl Iterator<Item = (&'a str, &'a Value)>,
    ) -> Result<Self> {
        let named = providers.collect();
        let mut transformers = HashMap::new();
        for (id, list) in entries {
            validate(list).map_err(|why| format!("block_transformer {id}: {why}"))?;
            let mut transforms = Vec::new();
            for (i, t) in list.as_array().unwrap().iter().enumerate() {
                let text = |k: &str, d: &str| t[k].as_str().unwrap_or(d).to_owned();
                let provider =
                    provider(&t["block_state_provider"], registry, &named, &mut 65536, 0)
                        .ok_or_else(|| {
                            format!("block_transformer {id}[{i}]: invalid block_state_provider")
                        })?;
                transforms.push(Transform {
                    provider,
                    disallowed_faces: t["disallowed_faces"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|f| f.as_str().unwrap().to_owned())
                        .collect(),
                    sound: sound_id(&t["sound"]).unwrap_or_else(|| "minecraft:empty".into()),
                    particle: text("particle", "none"),
                    loot: t["loot"].as_str().and_then(parse_identifier),
                    drop_strategy: text("drop_strategy", "from_middle"),
                    update_from_neighbors: t["update_from_neighbors"].as_bool().unwrap_or(true),
                    transform_type: text("transform_type", "single_block"),
                    consume_on_use: t["consume_on_use"].as_bool().unwrap_or(true),
                    damage: t["item_damage_per_use"].as_u64().unwrap_or(0) as u32,
                });
            }
            transformers.insert(id.to_owned(), transforms);
        }
        Ok(Self { transformers })
    }

    /// `BlockTransformer.transformBlock` without the world writes: the first
    /// transform that allows the clicked face and provides a state, with its
    /// index.
    pub fn apply<'a>(
        &'a self,
        items: &Items,
        registry: &BlockRegistry,
        id: &str,
        face: &str,
        around: &dyn Around,
    ) -> Option<(usize, &'a Transform, BlockState)> {
        self.transformers
            .get(id)?
            .iter()
            .enumerate()
            .filter(|(_, t)| !t.disallowed_faces.iter().any(|f| f == face))
            .find_map(|(i, t)| Some((i, t, t.provider.state(items, registry, around)?)))
    }

    /// `HoneycombItem.getWaxed`: the waxed twin of a copper block, found from
    /// the axe's wax-off transforms (`WAX_OFF_BY_BLOCK` is the inverse of
    /// `WAXABLES`).
    pub fn waxed(&self, registry: &BlockRegistry, old: &BlockState) -> Option<BlockState> {
        for transform in self.transformers.get("minecraft:axe")? {
            if transform.particle != "wax_off" {
                continue;
            }
            let Provider::Rules(rules, _) = &transform.provider else {
                continue;
            };
            for (predicate, then) in rules {
                if let (Predicate::Blocks(names, _), Provider::Copy(source)) = (predicate, then)
                    && let Provider::State(unwaxed) = &**source
                    && unwaxed.name == old.name
                    && let Some(waxed) = names.first()
                {
                    let target = registry
                        .default_state(waxed)
                        .and_then(|id| registry.state(id))?
                        .clone();
                    return with_properties_of(registry, target, old);
                }
            }
        }
        None
    }
}
