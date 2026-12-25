//! Render caches and presentation state. Each cache is retained across frames.

use super::*;

#[derive(Default)]
pub(super) struct EntityFrame {
    /// CPU geometry storage retained across frames, including empty/title frames.
    pub(super) vertices: Vec<Vertex>,
    pub(super) draw: entity_draw::Scratch,
    /// Horizon Extras' dynamic lights this frame (`dynamic_lights.rs`).
    pub(super) dynamic_lights: Vec<[f32; 4]>,
    /// Name tags drawn over everything (`RenderPipelines.TEXT_SEE_THROUGH`).
    pub(super) see_through_vertices: Vec<Vertex>,
    /// The first-person player's model, which only a native pack's shadow pass draws.
    pub(super) shadow_only_vertices: std::cell::RefCell<Vec<Vertex>>,
    /// Runs of `vertices` by entity, for a shader pack's per-entity draws; recorded only
    /// while `pack_ids` is set (game/interface/shader_packs.rs).
    pub(super) spans: std::cell::RefCell<Vec<horizon_client::gfx::pack_draw::EntitySpan>>,
    /// Which entity this frame's entity vertices belong to (`Frame::entity_motion`).
    pub(super) motion: std::cell::RefCell<Vec<(u32, u64)>>,
    /// The GPU-posed vertex count at each of `motion`'s marks (`Frame::entity_motion_posed`).
    pub(super) motion_posed: std::cell::RefCell<Vec<u32>>,
    /// Mob models posed on the GPU (`Frame::skin`, `mobs::skin`): the models stored there,
    /// and this frame's draws.
    pub(super) skin_models: std::cell::RefCell<horizon_client::mobs::skin::SkinModels>,
    pub(super) skin_frame: std::cell::RefCell<horizon_client::gfx::entity_skin::SkinFrame>,
    /// Item frames drawn without their items (Simple Distant Decorations).
    pub(super) distant_entities:
        std::cell::RefCell<horizon_client::distant_decorations::DistantDecorations<u32>>,
    /// Armor stands' posed draws by entity id, kept while nothing they are
    /// drawn from changes.
    pub(super) stand_draws:
        std::cell::RefCell<horizon_client::fast_hash::FxHashMap<u32, armor_stands::StandDraw>>,
    /// The glowing entities' silhouettes this frame (game/entities/glowing.rs).
    pub(super) glowing_vertices: std::cell::RefCell<Vec<Vertex>>,
    /// The shader pack's entity and block entity ids, while one draws entities.
    pub(super) pack_ids: Option<shader_packs::PackIds>,
}

#[derive(Default)]
pub(super) struct SceneCache {
    pub(super) instance_groups: std::cell::RefCell<native_instance_groups::InstanceGroupStorage>,
    pub(super) prepared_world_texts:
        std::cell::RefCell<native_prepared_world_text::PreparedWorldTextStorage>,
    /// Mod block entities' kept geometry (game/modding/native_block_entity_draw.rs).
    pub(super) kept_block_entities: std::cell::RefCell<native_block_entity_draw::KeptGeometry>,
    /// Mod screens' living scenes, per mod and clock id (game/modding/native_scene_live.rs).
    pub(super) live_scenes: std::cell::RefCell<native_scene_live::LiveScenes>,
    /// Cached vanilla block-entity world for the most recently drawn scene.
    pub(super) world: std::cell::RefCell<native_scene::SceneWorldCache>,
    /// Glyphs from `native_draw_text` (`&self`): uploaded to the font atlas with the frame.
    pub(super) text_patches: std::cell::RefCell<Vec<horizon_client::font::Patch>>,
    /// Prepared block-entity copies for this frame, in entity-stream order.
    pub(super) prepared_model_draws:
        std::cell::RefCell<Vec<horizon_client::gfx::PreparedModelDraw>>,
    /// The frame's falling blocks drawn as instances (`falling_drawer`).
    pub(super) block_instances: std::cell::RefCell<horizon_client::gfx::BlockInstances>,
    /// This frame's particle quads as records, when the renderer expands them
    /// (`Renderer::expands_particles`); empty otherwise.
    pub(super) particle_quads: horizon_client::gfx::ParticleQuads,
}

pub(super) struct HudRender {
    /// Next undrawn mod layer in HUD `gui_layers::order`; `None` while hidden or outside its pass.
    pub(super) next_layer: Option<usize>,
    /// What drew in this HUD pass, for the elements that show with a parent.
    pub(super) pass: horizon_client::gui_layers::HudPass,
    /// Where each HUD layer drew this frame and the last (`hud_layer_bounds`).
    pub(super) layers_drawn: horizon_client::gui_layers::LayerBounds,
    /// Reusable per-frame HUD geometry batch; reset each frame to retain buffer capacity.
    pub(super) batch: HudBatch,
    /// When `batch` was built, and whether this frame may reuse it (game/interface/hud_throttle.rs).
    pub(super) throttle: hud_throttle::HudThrottle,
    /// The hotbar's items as the last HUD build drew them (game/interface/hotbar_memo.rs).
    pub(super) hotbar_items: hotbar_memo::HotbarItems,
    /// Reusable per-frame HUD layout draw list shared across crosshair/hotbar/health/xp passes.
    pub(super) draws: Vec<hud_layout::GuiDraw>,
    /// Reusable per-frame glyph scratch buffer shared across HUD text draws.
    pub(super) glyph_scratch: HudGlyphScratch,
    /// Slot decorations also render outside the main HUD pass and from mod draw callbacks.
    pub(super) item_decoration_scratch: RefCell<hud_overlays::ItemDecorationScratch>,
}

impl Default for HudRender {
    fn default() -> Self {
        Self {
            next_layer: None,
            pass: Default::default(),
            layers_drawn: Default::default(),
            batch: HudBatch::scratch([1, 1]),
            throttle: Default::default(),
            hotbar_items: Default::default(),
            draws: Vec::new(),
            glyph_scratch: HudGlyphScratch::new(),
            item_decoration_scratch: RefCell::default(),
        }
    }
}

#[derive(Default)]
pub(super) struct SoundLoops {
    /// The sound engine was told the game paused (pauseAllExcept).
    pub(super) paused: bool,
    /// A client mod asked to pause every sound (`set_sounds_paused`), applied on the next audio tick.
    pub(super) mods_paused: bool,
    /// Minecarts whose `MinecartSoundInstance` is playing.
    pub(super) carts: HashSet<u32>,
    /// The minecart the riding sounds were started for (`LocalPlayer.startRiding`).
    pub(super) riding_cart: Option<u32>,
    /// The happy ghast its riding sound was started for (`LocalPlayer.startRiding`).
    pub(super) riding: Option<u32>,
    /// `LocalPlayer.wasFallFlying` for the elytra's flying sound.
    pub(super) was_fall_flying: bool,
    /// Bees whose buzz is playing, and whether it is the aggressive one.
    pub(super) bees: HashMap<u32, bool>,
    /// Guardians whose attack hum is playing.
    pub(super) guardians: HashSet<u32>,
    /// Remote guardian eye targets reused between ticks.
    pub(super) guardian_look_scratch: Vec<(usize, [f64; 3])>,
    /// Songs playing from jukeboxes (tracked sound handles).
    pub(super) jukeboxes: HashMap<(i32, i32, i32), jukebox::PlayingSong>,
}

#[derive(Default)]
pub(super) struct HandRender {
    /// The first-person equip heights and the items the hands show (with
    /// the slot each came from).
    pub(super) heights: horizon_client::first_person::HandHeights,
    /// The hands' lag behind the view (`LocalPlayer.xBob`, `yBob`); a new
    /// LocalPlayer (joining, respawning, changing dimension) starts at 0.
    pub(super) sway: horizon_client::first_person::HandSway,
    pub(super) visible: [(usize, Option<ItemStack>); 2],
    /// Whether the main and off hand's slots were set to a new stack that
    /// the hand doesn't show yet (`Game::hand_stack_replaced`).
    pub(super) replaced: [bool; 2],
    pub(super) strength: horizon_client::attack_strength::AttackStrength,
}

#[derive(Default)]
pub(super) struct Toasts {
    pub(super) tutorial: Vec<tutorial::HintToast>,
    /// The `SystemToastId.NARRATOR_TOGGLE` toast, wherever the player is.
    pub(super) narrator: Option<horizon_client::toasts::SystemToast>,
    /// Per-mod holds that defer newly queued toasts until the last holder releases.
    pub(super) holds: native_hooks::ToastHolds,
    /// The toasts mods added (`ToastsClientHost::add_toast`).
    pub(super) mods: native_hooks::ModToasts,
}

pub(super) struct WorldModels {
    pub(super) frame: frames::FrameModel,
    pub(super) glow_frame: frames::FrameModel,
    /// The `map=true` frame variants.
    pub(super) map_frame: frames::FrameModel,
    pub(super) glow_map_frame: frames::FrameModel,
    pub(super) armor_stand: armor_stands::ArmorStandAssets,
    pub(super) boats: boats::BoatModels,
    /// EndCrystalModel's baked layer.
    pub(super) crystal: Option<horizon_client::mobs::Part>,
    /// CushionModel's baked layer.
    pub(super) cushion: Option<horizon_client::mobs::Part>,
    /// Models drawn only once such an entity shows up (lead knots, wind charges...).
    pub(super) entities: EntityModels,
    pub(super) dragon: Option<horizon_client::mobs::Part>,
    pub(super) carts: minecarts::CartModels,
    pub(super) trident: Option<horizon_client::mobs::Part>,
    pub(super) arrow: Option<horizon_client::mobs::Part>,
    pub(super) bee_stinger: Option<horizon_client::mobs::Part>,
}

#[derive(Default)]
pub(super) struct CameraPose {
    pub(super) native: Option<mod_api::Camera>,
    /// The yaw and pitch a native mod's camera drew the last frame from (`native_camera_pose`),
    /// none when it drew from vanilla's.
    pub(super) rotation: Option<(f32, f32)>,
    /// The roll, in degrees, a native mod's camera drew the last frame with (`native_camera_roll`),
    /// 0 when none rolled it.
    pub(super) roll: f32,
    /// Roll already resolved by `render_sequence_frame` for the next `render_frame` call so
    /// sequence validation and rendering share one `camera_roll` dispatch.
    pub(super) sequence_roll: Option<f32>,
    /// Set by `render_sequence_frame` for its `sequence_scene` call: the frame about to be
    /// drawn, and whether mods are asked for its roll.
    pub(super) sequence_asks: Option<bool>,
}

#[derive(Default)]
pub(super) struct PostEffects {
    /// `LocalPlayer.postEffects`: the chains the server has the screen run
    /// (`ClientboundPostEffectsPacket`), in order.
    pub(super) effects: Vec<String>,
    /// The game time (ticks and partial) of the last frame, for `PolyDeltaTime`.
    pub(super) polytone_ticks: f64,
    /// `GameRenderer.spectatedEntityPostEffect` (`checkEntityPostEffect`).
    pub(super) spectated: Option<&'static str>,
    /// `GameRenderer.spectatedEntityEffectActive`: on when an effect is set, off when it is
    /// cleared, flipped by `key.toggleSpectatorShaderEffects` (F4).
    pub(super) spectated_active: bool,
    /// `Minecraft.cameraEntity` keeps the entity it was given after the level
    /// drops it: the last spectated camera resolved, by id, served while no
    /// list holds that id any more (`spectated_camera_snapshot`).
    pub(super) last_camera: std::cell::Cell<Option<(u32, horizon_client::camera::CameraEntity)>>,
}

pub(super) struct PlayerSkins {
    /// This frame's `resolve_player_skin` override on `player_model`, while it is active
    /// between its resolution and the restore after hand extraction.
    pub(super) local_override: Option<native_hooks::ActiveLocalPlayerSkin>,
    /// Player skin downloads, and which skin each atlas skin slot holds
    /// (least recently shown first).
    pub(super) downloads: RefCell<horizon_client::skins::Downloader>,
    /// `ProfileResolver.Cached`: `Dynamic` profiles (name- or id-only heads
    /// and mannequins) resolve through the services in the background.
    pub(super) profiles: RefCell<horizon_client::skins::Resolver>,
    pub(super) preview_account: RefCell<gui_entity::PlayerPreviewAccount>,
    pub(super) slots: horizon_client::skins::SkinSlots,
    /// 3D skin layers: each player's outer layer as one slab per painted
    /// texel, built once per (skin, slim) (`mobs::skin_layers`).
    pub(super) three_d: RefCell<skin_models::SkinModels>,
}

#[derive(Default)]
pub(super) struct VisibilityState {
    /// This frame's view frustum, for culling entities and block entities.
    pub(super) frustum: Option<horizon_client::gfx::JoinedFrusta>,
    pub(super) occlusion: entity_culling::EntityOcclusion,
    pub(super) particle_culler: RefCell<particle_culling::ParticleAsyncState>,
    /// The overworld's last `sky_darken` and its inputs (time, rain, thunder).
    pub(super) sky_darken_memo: std::cell::Cell<Option<((Dim, i64, u32, u32), i32)>>,
    /// The last water plane `water_plane` found, kept while none is in reach.
    pub(super) water_plane_memo: std::cell::Cell<Option<f32>>,
    /// The camera's block and the second `water_plane` last scanned at.
    pub(super) water_plane_scan: std::cell::Cell<Option<([i32; 3], i64)>>,
}

pub(super) struct DebugOverlay {
    /// `DebugEntryChunkGeneration`'s `lastPos` and `result`: F3's `Density` line is sampled
    /// again only when the feet block (or the dimension) changes.
    pub(super) density: RefCell<debug_keys::DensityCache>,
    /// `DebugRenderer.renderers`: the ids `debug_renderer_draw` is asked about.
    pub(super) renderers: Vec<String>,
    /// `DebugRenderer.lastDebugEntriesVersion`: none before the first view of a world.
    pub(super) renderers_version: Option<u64>,
    /// Reused storage for the frame-local native debug hitbox projection.
    pub(super) hitboxes: Vec<mod_api::DebugEntityHitbox>,
    /// KeyboardHandler's debug key state (game/interface/debug_keys.rs), the physical
    /// keys held, and the debug renderers F3+B and F3+G switch on.
    pub(super) keys: horizon_client::debug_keys::DebugKeys,
    /// The F3 overlay's charts (F3+2, F3+3).
    pub(super) charts: horizon_client::debug_chart::DebugCharts,
    /// `ClientPacketListener.debugSubscriber`: the remote debug
    /// subscriptions' values (game/network/remote/apply_packet.rs).
    pub(super) subscriber: horizon_client::debug_subscriber::DebugSubscriber,
    /// `Minecraft.debugEntries`: what the overlay and the debug renderers
    /// show (`debug-profile.json`, F3+F6).
    pub(super) entries: horizon_client::debug_entries::DebugEntries,
    /// `DebugOptionsScreen` while it is open (game/interface/debug_options.rs).
    pub(super) options: Option<debug_options::DebugOptionsUi>,
    /// `DebugEntryMemory`'s readings (game/interface/debug_lines.rs).
    pub(super) memory_meter: std::cell::RefCell<horizon_client::debug_overlay::MemoryMeter>,
    /// Where the F3 screen's groups were last drawn (`DebugColumn.previousGroups`).
    pub(super) columns: RefCell<horizon_client::debug_layout::Columns>,
    /// The F3 overlay's vertices between rebuilds (`draw_debug_overlay_under`).
    pub(super) paint: RefCell<horizon_client::debug_overlay::PaintCache>,
    /// The F3 overlay's last reading of the refresh rate, and when it was taken.
    pub(super) refresh: std::cell::Cell<Option<(Instant, Option<u32>)>>,
}

impl Default for DebugOverlay {
    fn default() -> Self {
        Self {
            keys: Default::default(),
            charts: Default::default(),
            subscriber: Default::default(),
            entries: horizon_client::debug_entries::DebugEntries::load(
                &std::env::current_dir().unwrap_or_default(),
            ),
            options: None,
            memory_meter: Default::default(),
            columns: Default::default(),
            paint: Default::default(),
            refresh: Default::default(),
            density: RefCell::default(),
            renderers: Vec::new(),
            renderers_version: None,
            hitboxes: Vec::new(),
        }
    }
}
