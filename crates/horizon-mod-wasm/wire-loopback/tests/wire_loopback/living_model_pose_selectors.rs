//! Startup selector import through the real generated guest/host service, followed by the
//! unchanged pose event through the real generated callback proxy.
use super::*;
use mod_api::{
    FrameModelPoseEdit, LivingModelPosedEvent, PartPose, Registrar, RegistrationContext,
};

const POSE: Option<mod_api::HookId> = Some(mod_api::HookId::LivingModelPosed);

pub(super) struct LivingPoseHooks;
impl LivingPoseHooks {
    pub(super) fn living_model_posed(
        &self,
        _: &dyn LoopContext,
        event: &mut mod_api::LivingModelPosedEvent<'_>,
    ) {
        let mut pose = event.model.pose_by_name("right_arm").unwrap();
        pose.x_rot += 10.0;
        assert!(event.model.set_pose_by_name("right_arm", pose));
    }
}

struct ScopedGuest(WasmMod);
impl Hooks for ScopedGuest {
    fn subscribed(&self) -> &'static [Option<mod_api::HookId>] {
        &[POSE]
    }
    fn listeners(&self) -> &'static [mod_api::Listener] {
        &[mod_api::Listener {
            hook: POSE,
            priority: 20,
            receive_cancelled: false,
        }]
    }
    fn register(&self, registrar: &mut dyn Registrar, _: &RegistrationContext) {
        // The three entity routes needed by the Dungeons Mobs client listener. All their
        // layers are needed, including equipment; the ordinary zombie must not pay the hook.
        let mut frame = boundary::Frame::default();
        frame.set_registrar_mut(registrar);
        let mut cx = Box::new(boundary::Cx::default());
        cx.frames.push(frame);
        cx.module = &self.0;
        let pointer = &mut *cx as *mut boundary::Cx;
        // SAFETY: the transport and resource scope are destroyed before this frame/context.
        let _resources = unsafe { boundary::resource_scope(pointer, true) };
        let transport = unsafe { super::host_dispatch::transport(pointer) };
        let previous =
            super::LOOPBACK_TRANSPORT.with(|active| active.borrow_mut().replace(transport.clone()));
        let _restore = super::TransportScope(previous);
        guest::set_transport(Some(transport));
        let r: &mut dyn Registrar = &mut guest::Guest;
        for entity in [
            "minecraft:spider",
            "minecraft:zombified_piglin",
            "minecraft:drowned",
        ] {
            r.living_model_pose_for(entity, None);
        }
        r.living_model_pose_for("minecraft:spider", None); // a duplicate is harmless
    }
    fn living_model_posed(&self, cx: &dyn LoopContext, event: &mut LivingModelPosedEvent<'_>) {
        self.0.living_model_posed(cx, event);
    }
}

struct LayerOnly;
#[mod_api::__subscriptions]
impl Hooks for LayerOnly {
    fn register(&self, r: &mut dyn Registrar, _: &RegistrationContext) {
        r.living_model_pose_for("test:spider", Some("minecraft:spider#main"));
    }
    #[listener(priority = 30)]
    fn living_model_posed(&self, _: &dyn LoopContext, event: &mut LivingModelPosedEvent<'_>) {
        let mut pose = event.model.pose_by_name("right_arm").unwrap();
        pose.x_rot = 5.0;
        assert!(event.model.set_pose_by_name("right_arm", pose));
    }
}
struct LegacyNative;
#[mod_api::__subscriptions]
impl Hooks for LegacyNative {
    fn living_model_posed(&self, _: &dyn LoopContext, event: &mut LivingModelPosedEvent<'_>) {
        let mut pose = event.model.pose_by_name("right_arm").unwrap();
        pose.x_rot *= 2.0;
        assert!(event.model.set_pose_by_name("right_arm", pose));
    }
}

// The common loopback guest also includes registration callbacks for unrelated fixtures.
// This old pose-only mod has no registration at all; forward just its unchanged wire callback.
struct LegacyGuest(WasmMod);
impl Hooks for LegacyGuest {
    fn subscribed(&self) -> &'static [Option<mod_api::HookId>] {
        self.0.subscribed()
    }
    fn listeners(&self) -> &'static [mod_api::Listener] {
        self.0.listeners()
    }
    fn living_model_posed(&self, cx: &dyn LoopContext, event: &mut LivingModelPosedEvent<'_>) {
        self.0.living_model_posed(cx, event);
    }
}
fn legacy_guest() -> WasmMod {
    WasmMod {
        subscribed: &[POSE],
        listeners: &[mod_api::Listener {
            hook: POSE,
            priority: -5,
            receive_cancelled: false,
        }],
        ..Default::default()
    }
}

fn dispatch(layer: &str) -> f32 {
    let entity: mod_api::EntityRenderState = mod_api::__private::built::EntityRenderState {
        id: 7,
        partial: 0.25,
        age: 12.25,
        yaw: 90.0,
        pitch: -10.0,
        living: None,
        item: None,
        values: Default::default(),
    }
    .into();
    let mut edit = FrameModelPoseEdit::new(vec![(
        "right_arm".into(),
        PartPose::rotation(1.0, 0.0, 0.0),
        PartPose::ZERO,
    )]);
    mod_api::dispatch_living_model_posed(&Context, &entity, layer, &mut edit);
    edit.pose_by_name("right_arm").unwrap().x_rot
}
fn draw(kind: &str, layer: &str) -> Option<f32> {
    mod_api::__private::with_living_model_pose_listeners(kind, layer, || dispatch(layer))
}

#[test]
fn scoped_living_pose_wasm_and_legacy_native_and_wasm_dispatch_in_order() {
    let mods: mod_api::Mods = vec![
        mod_api::ModEntry::wasm("scoped", Box::new(ScopedGuest(legacy_guest()))),
        mod_api::ModEntry::new("exact_layer", Box::new(LayerOnly)),
        mod_api::ModEntry::new("legacy_native", Box::new(LegacyNative)),
        mod_api::ModEntry::wasm("legacy_guest", Box::new(LegacyGuest(legacy_guest()))),
    ]
    .into();
    mod_api::testing::with_mods(mods.clone(), || {
        mod_api::__private::part_tests::install_parts_fixture(&mods).unwrap();
        let gate = mod_api::__private::living_model_pose_listened;
        let enable = mod_api::__private::set_mod_enabled;
        // A direct legacy native target call supplies no type. Only old, global listeners
        // can safely receive it; the new filtered owner must not be guessed from the layer.
        assert_eq!(dispatch("minecraft:spider#main"), 12.0);
        // The earlier scoped guest adds ten, legacy native doubles, and legacy guest adds ten.
        assert_eq!(
            draw("minecraft:zombie", "minecraft:zombie#main"),
            Some(12.0)
        );
        for entity in [
            "minecraft:spider",
            "minecraft:zombified_piglin",
            "minecraft:drowned",
        ] {
            assert!(gate(entity));
            for layer in ["minecraft:spider#main", "minecraft:drowned#chestplate"] {
                assert_eq!(draw(entity, layer), Some(32.0));
            }
        }
        assert_eq!(draw("test:spider", "minecraft:spider#main"), Some(20.0));
        assert_eq!(draw("test:spider", "minecraft:spider#coat"), Some(12.0));
        assert!(enable("legacy_native", false));
        assert!(enable("legacy_guest", false));
        assert!(!gate("minecraft:zombie"));
        assert_eq!(draw("minecraft:zombie", "minecraft:zombie#main"), None);
        assert_eq!(
            draw("minecraft:drowned", "minecraft:drowned#chestplate"),
            Some(11.0)
        );
        assert_eq!(draw("test:spider", "minecraft:spider#main"), Some(5.0));
        assert_eq!(draw("test:spider", "minecraft:spider#coat"), None);
        assert!(enable("scoped", false));
        assert!(!gate("minecraft:drowned"));
        assert_eq!(draw("minecraft:drowned", "minecraft:drowned#main"), None);
        assert!(enable("scoped", true));
        assert_eq!(
            draw("minecraft:drowned", "minecraft:drowned#main"),
            Some(11.0)
        );
        // A nested draw uses its own selected owners, restores the outer selection, and
        // restores it also when the inner drawing panics.
        assert_eq!(
            mod_api::__private::with_living_model_pose_listeners(
                "test:spider",
                "minecraft:spider#main",
                || {
                    assert_eq!(
                        draw("minecraft:drowned", "minecraft:drowned#main"),
                        Some(11.0)
                    );
                    assert!(
                        std::panic::catch_unwind(|| {
                            let _: Option<()> =
                                mod_api::__private::with_living_model_pose_listeners(
                                    "minecraft:drowned",
                                    "minecraft:drowned#main",
                                    || panic!("nested test"),
                                );
                        })
                        .is_err()
                    );
                    dispatch("minecraft:spider#main")
                }
            ),
            Some(5.0)
        );
        // A patch of the native target, even with every trait listener filtered out, must
        // still keep that target's gate open without invoking those unrelated listeners.
        mod_api::__private::note_patched(&[
            "horizon_client_lib::mobs::render::native_living_model_posed",
        ]);
        assert!(gate("minecraft:zombie"));
        assert_eq!(draw("minecraft:zombie", "minecraft:zombie#main"), Some(1.0));
    });
}

#[test]
fn living_pose_legacy_only_still_dispatches_to_every_type_and_layer() {
    let mods: mod_api::Mods = vec![
        mod_api::ModEntry::new("legacy_native", Box::new(LegacyNative)),
        mod_api::ModEntry::wasm("legacy_guest", Box::new(LegacyGuest(legacy_guest()))),
    ]
    .into();
    mod_api::testing::with_mods(mods.clone(), || {
        mod_api::__private::part_tests::install_parts_fixture(&mods).unwrap();
        assert_eq!(
            draw("minecraft:zombie", "minecraft:zombie#main"),
            Some(12.0)
        );
        assert_eq!(
            draw("minecraft:player", "minecraft:player#cape"),
            Some(12.0)
        );
        assert_eq!(draw("content:custom", "minecraft:spider#coat"), Some(12.0));
    });
}

#[test]
fn living_pose_patched_native_target_stays_open_without_any_trait_listener_or_selector() {
    mod_api::testing::with_mods(std::sync::Arc::from([]), || {
        mod_api::__private::part_tests::install_parts_fixture(&[]).unwrap();
        let gate = mod_api::__private::living_model_pose_listened;
        assert!(!gate("minecraft:zombie"));
        assert_eq!(draw("minecraft:zombie", "minecraft:zombie#main"), None);
        mod_api::__private::note_patched(&[
            "horizon_client_lib::mobs::render::native_living_model_posed",
        ]);
        // The engine must enter the original native hook target, even though there are
        // no trait listeners or selector rows. The mixin supplies the native body.
        assert!(gate("minecraft:zombie"));
        assert_eq!(draw("minecraft:zombie", "minecraft:zombie#main"), Some(1.0));
    });
}
