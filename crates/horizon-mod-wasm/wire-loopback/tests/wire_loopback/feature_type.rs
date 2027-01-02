//! Register through the guest's Registrar and call the resulting worker through the host.
use super::*;
use mod_api::{
    BlockKey, BlockState, BlockUpdateFlags, Compound, DatapackEntry, DatapackField,
    DatapackFieldKind, DatapackValue, FeatureContext, FeatureError, FeatureType, Tag,
    feature::RandomSource,
};

pub(super) struct FeatureTypeHooks;
impl FeatureTypeHooks {
    pub(super) fn register(
        &self,
        registrar: &mut dyn mod_api::Registrar,
        _: &mod_api::RegistrationContext,
    ) {
        let chest = registrar.block_key("minecraft:chest");
        registrar.register_feature_type(
            "cache",
            vec![DatapackField::required("fail", DatapackFieldKind::Bool)],
            Cache(chest),
        );
    }
}

struct Cache(BlockKey);
impl FeatureType for Cache {
    fn place(&self, cx: &mut dyn FeatureContext, mut at: [i32; 3]) -> Result<bool, FeatureError> {
        at[0] += cx.random().next_int_bound(4);
        let chest = cx.state(self.0);
        assert!(cx.set_block(at, chest, BlockUpdateFlags::CLIENTS));
        assert_eq!(cx.block(at), Some(chest));
        let data = Compound::from([("CustomName".into(), Tag::String("Treasure".into()))]);
        let accepted = cx.block_entity(at, data);
        if cx.config().get("fail") == Some(&DatapackValue::Bool(true)) {
            return Err(FeatureError::new(std::io::Error::other("bad cache")));
        }
        Ok(accepted)
    }
}

struct Placement {
    config: DatapackEntry,
    edits: Vec<([i32; 3], BlockState, BlockUpdateFlags)>,
    entity: Option<([i32; 3], Compound)>,
    /// The last state the guest asked for, as the host built it.
    asked: std::cell::Cell<Option<BlockState>>,
}
impl FeatureContext for Placement {
    fn config(&self) -> &DatapackEntry {
        &self.config
    }
    fn random(&mut self) -> &mut dyn RandomSource {
        self
    }
    fn metadata(&self) -> &dyn mod_api::BlockMetadata {
        unreachable!()
    }
    fn min_y(&mut self) -> Option<i32> {
        None
    }
    fn max_y(&mut self) -> Option<i32> {
        None
    }
    fn seed(&mut self) -> Option<i64> {
        None
    }
    fn dimension(&mut self) -> Option<&str> {
        None
    }
    fn state(&self, key: BlockKey) -> BlockState {
        let state: BlockState = mod_api::BlockStateRecord::new(key, 0).into();
        self.asked.set(Some(state));
        state
    }
    fn state_with(&self, _: BlockKey, _: &[(&str, &str)]) -> BlockState {
        unreachable!()
    }
    fn is_air(&self, _: BlockState) -> bool {
        unreachable!()
    }
    fn block(&mut self, pos: [i32; 3]) -> Option<BlockState> {
        self.edits.iter().rev().find(|e| e.0 == pos).map(|e| e.1)
    }
    fn block_in_tag(&mut self, _: [i32; 3], _: mod_api::TagKey) -> Option<bool> {
        None
    }
    fn biome(&mut self, _: [i32; 3]) -> Option<mod_api::BiomeKey> {
        None
    }
    fn ensure_can_write(&mut self, pos: [i32; 3]) -> bool {
        pos[1] == 64
    }
    fn set_block(&mut self, at: [i32; 3], state: BlockState, flags: BlockUpdateFlags) -> bool {
        if !self.ensure_can_write(at) {
            return false;
        }
        self.edits.push((at, state, flags));
        true
    }
    fn height(&mut self, _: mod_api::HeightmapType, _: i32, _: i32) -> Option<i32> {
        None
    }
    fn block_entity(&mut self, at: [i32; 3], data: Compound) -> bool {
        self.entity = Some((at, data));
        true
    }
}
impl RandomSource for Placement {
    fn next_int_bound(&mut self, bound: i32) -> i32 {
        bound - 1
    }
    fn next_int(&mut self) -> i32 {
        unreachable!()
    }
    fn next_long(&mut self) -> i64 {
        unreachable!()
    }
    fn next_boolean(&mut self) -> bool {
        unreachable!()
    }
    fn next_float(&mut self) -> f32 {
        unreachable!()
    }
    fn next_double(&mut self) -> f64 {
        unreachable!()
    }
    fn next_gaussian(&mut self) -> f64 {
        unreachable!()
    }
}

#[test]
fn wire_loopback_feature_worker_returns_a_fault_and_then_a_clean_success() {
    let _phase = enter_world();
    install_counter();
    let cache = mod_api::__private::feature_type_declarations()
        .into_iter()
        .find(|ty| ty.id == "wire_test:cache")
        .unwrap();
    for fail in [true, false] {
        let config = mod_api::__private::decode_feature_config(
            &cache.config,
            &format!(r#"{{"type":"wire_test:cache","fail":{fail}}}"#),
        )
        .unwrap();
        let mut placement = Placement {
            config,
            edits: vec![],
            entity: None,
            asked: std::cell::Cell::new(None),
        };
        let result = cache.feature_type.place(&mut placement, [2, 64, -7]);
        if fail {
            assert_eq!(result.unwrap_err().to_string(), "bad cache");
        } else {
            assert!(result.unwrap());
        }
        let at = [5, 64, -7];
        let chest = placement.asked.get().unwrap();
        assert_eq!(placement.edits, [(at, chest, BlockUpdateFlags::CLIENTS)]);
        assert_eq!(
            placement.entity,
            Some((
                at,
                Compound::from([("CustomName".into(), Tag::String("Treasure".into()))])
            ))
        );
    }
}
