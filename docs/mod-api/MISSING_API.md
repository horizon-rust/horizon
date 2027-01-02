# Missing Horizon APIs and integration workarounds

Local engineering notes for **Sodium Options for Horizon 2.0.1**, covering the custom-client prototype, 1.0–1.3.4 and ongoing standalone work. Last reviewed 2027-01-01. The working target is desktop Horizon 26.4.1, revision `66610a21ef0f07dd79a9c333f58d96a10c3b4186`, Mod API 0.2, mixin processor `4b21053b491513f3991272cca1898e39889de06c`. This document is independent of the release channel and makes no claims about newer revisions.

## Find a limitation

| Area | Where to start |
| --- | --- |
| [Loader and versioning](#host-loader-and-versioning) | H01–H04 cover SDK changes, native versus sandboxed hosts and the warning after a failed build. |
| [Protocol translation](#protocol-and-server-boundaries) | P01–P04 cover protocol translation, voice service, replay fidelity and export. |
| [Entity models and packs](#entity-rendering-and-resource-packs) | E01–E06 cover EMF and ETF. E07–E08 cover skin geometry and animated moving blocks. E09–E14 cover pack loading and terrain materials. E15 covers capes. E16 covers Fusion composite geometry. |
| [HUD and input](#player-hud-inventory-and-input) | G01–G10 cover riding, the hotbar, dragging, transfers, tooltips, movement, key reset, AppleSkin, armor and cameras. |
| [Screens and text](#screens-layout-and-text) | U01–U12 cover menus, shaders, LOD controls, animation, chat, diagnostics, notices and recipes. |
| [Maps and worlds](#maps-data-and-world-lifetime) | W01–W09 cover maps, world actions, data packs, saving, statistics, advancements and remote chunk caching. |
| [Rendering](#remaining-visual-integrations-and-earlier-native-only-work) | R01–R06 cover fire, particles, item models, light selection and earlier client-only work. |
| [Open questions](#suspected-gaps-and-outstanding-verification) and [resolved investigations](#resolved-investigations) | S01–S04 track corroboration and remaining uncertainty. |
| [Native target index](#native-target-index) | Exact method selectors and the mod helper implementing each workaround. |

## How to read this report

- **Confirmed** means the pinned source, target manifests, a compiler diagnostic or a reproducible in-game check establishes the specific gap. A missing typed Mod API event may still have a working native mixin. A missing prebuilt target means that named function cannot be patched through this SDK.
- **Suspected** means a symptom or fragile workaround was observed, but the absence of an equivalent supported route has not been established. The entry says what to check next.
- **Historical** records an older incompatibility, even when the pinned build already resolves it. Unsupported combinations, missing tests and decisions made for the port are not automatically engine defects.
- Paths are relative to the pinned Horizon repository unless marked **mod**. `client/` means `crates/horizon-client/src/`, `game/` means `crates/horizon-client/src/game/`, `vocab/` means `crates/horizon-mod-vocab/src/` and `optifine/` means `crates/horizon-optifine/src/`. The target index at the end maps local mixins to exact upstream files, symbols, lines and selectors. Native support modules live in the mod's `src/` and are staged by the launcher.
- The desktop SDK's `functions.json` lists 20,379 patchable functions and 2,649 refused entries. Check the exact key in `functions` and `refused`, then the signature and selected source expression. A type or member in `internals.json` does not make its functions patchable. The vocab declarations in `vocab/hooks/` and `vocab/client/` describe the higher-level API. These are separate compatibility surfaces.

## Versions checked

| Local evidence | Native targets | What changed |
| --- | ---: | --- |
| Custom-client prototype | separate tree | Direct renderer access was available in this prototype. See R05 and R06 for limits of moving those changes into an independent package. |
| 1.0.0, local commit `c41a086` | 5 | Initial overlay for `ee172b7`. Its HUD selector later disappeared. |
| 1.0.1, compatibility builds | revision-specific | Separate December 29 and 30 builds. Treat the target inventory as a property of each SDK. |
| 1.1.1, `a4c69fd` | 24 | December 30 baseline, including inventory and HUD work. A later Alt check superseded an earlier fixture. |
| 1.2.0, `4abbb2f` | 53 | Expanded screen, input and world hooks. |
| 1.3.0, `c8ff3f1` and archived package | 61 | Individual integration controls and HUD changes. |
| 1.3.1, `1c3feb8` | 61 | The inventory drag fix changed behavior within an existing hook. Hook counts alone cannot identify compatibility. |
| 1.3.2 and 1.3.3, archived personal packages | 76 each | Atlas, mount layout, moving models and pack adapters. |
| 1.3.4, backed-up package | 78 | Two additional targets expose entity rule evaluation and the integrated mob flag. Texture preparation reuses an existing injection. |
| 2.0.0, private desktop build | 103 | The single mod now includes 23 native modules plus one bridge. All targets refer to the pinned launcher SDK. |

Counts refer to entries in the corresponding `horizon-mod.toml`. Old labels describe the evidence available here. They do not imply that later fixes or private packages were published. The numbers in the appendix are for the working revision only.

## Host, loader and versioning

### H01 · Revision-specific native hooks — confirmed, historical and current

**Affected.** All native integrations, particularly Shulker Box Tooltip, AppleSkin, visibility controls and Fancy World Animations. The source archive relies on the exact `[native]` game, Horizon and mixin revisions in **mod** `horizon-mod.toml`.

**Evidence.** Compare the December 24 `ee172b7`, December 29 `fbf1ec3` and December 30 `66610a2` SDK target lists. The first lacks `horizon_client::game::stations::tooltip::Game::draw_item_tooltip` (`game/blocks/stations/tooltip.rs`). Both earlier lists lack `Game::start_scene_occlusion` (`client/game.rs`). Both have a different signature hash for `Game::flush_immediate_meshes` (`game/world/world_update.rs`). A concrete historical example comes from local 1.0.0 commit `c41a086`. Its `menu_overlay` used `MODIFY_ARG` at `self.frame_graph.draw` in `game/interface/hud.rs::hud_into`. The method is still listed in December 30 but its body has zero such call sites. The replacement surrounds `render_frame` instead. Those are target comparisons against today's manifest, not a claim that a single missing function caused every earlier failure.

**Workaround and risk.** Build against a matching SDK and keep the previous version selectable. Checking a function name alone misses argument changes, renamed locals, selector order and moved files. A successful standalone Rust library build does not validate the injected code. Do not suppress the launcher's missing-mod warning or open a dependent save with the mod absent.

**Request.** Publish versioned stable hook IDs and capabilities, a package preflight that checks method shape and selector hit count, and a report distinguishing an unavailable host, incompatible SDK, stale selection and optional functionality. Test the same archive against all three target lists without booting a world.

### H02 · Native injection granularity — confirmed

**Affected.** Texture rules, animation staging, controls, menus, render layers and any call-site mixin. See `docs/modding/src/concepts/native-route/2-mixins.md`, `4-bridges.md`, `5-support-modules.md` in that directory and `launcher/src/native_mods/culprit.rs::find` for attribution after build failures.

**Evidence.** In `game/interface/random_textures.rs::tick_random_textures` the initializer of `seen` includes a closure. A STORE injection returned `E_UNSUPPORTED_CONTROL_FLOW`. Capturing the loop binding `i` returned `E_UNSUPPORTED_LOCAL` because it was not a plain let binding. Raw borrowed local expressions are restricted. An implementation detail visible in the source is not necessarily a legal mixin capture.

**Workaround and risk.** The current mod intercepts the result of `m.random_textures.due(&textures, id)`, captures plain `id` and a reference to `textures`, then uses `game.mob_index.find`. Reordering the loop or renaming either local can prevent compilation. Call-site interception also needs to preserve the original call exactly once.

**Request.** Prefer typed, composable before/after events over widening arbitrary captures. Expose a per-entity choice context with immutable facts and a result sink. Until then, support read-only loop indices and diagnose the exact unsupported expression in preflight.

### H03 · Different loader capabilities — confirmed for the inspected hosts

**Affected.** Desktop native menus, rendering, world lifecycle and input integrations. For the pinned desktop loaders compare `launcher/src/native_mods.rs::{build,build_installed}` with `crates/horizon-mod-wasm/src/runtime.rs::instantiate_using`. These paths are from the current checkout. The old numbered release is a separate compatibility observation.

**Evidence.** The earlier numbered desktop target v0.2.97 uses the sandboxed WebAssembly route. It cannot load this native patch library. The inspected mobile Horizon 0.4.7 ABI 4 loader uses different entry points and callbacks. The historical mobile port's **mod** `android/abi/lib.rs::{Host,ModTable,entry}` and `android/lib.rs` implement the `horizon_mod_entry` route from the Android fork's [pinned native ABI source](https://github.com/Rayan-XOO/horizon/blob/4bd82ed45b724f919f1c91c6fa8508906d85d981/crates/horizon-native-abi/src/lib.rs). ABI 4 also describes `horizon_sdk_entry`. These entry points alone cannot supply the desktop mixin staging or game module bindings. The separate mobile SDK route was not validated for the full set of hooks. A direct offscreen start of the installed executable was rejected before mod loading because there was no launcher-held run lease. See `horizon-mod-package/src/holder.rs::unregistered` and `src/runtime_leases.rs::lease_units` in that crate. The launcher accepted and selected the exact same native version. This is an intentional installation guard. Whether a future launcher will provide a separate disposable Play mode remains unverified.

**Workaround and risk.** Desktop uses the recommended native revision. The historical mobile build had only its supported HUD and culling controls. Linux and macOS library compilation in 1.3.1 did not verify launcher-injected hooks or gameplay. Do not install the desktop archive as a mobile binary or infer current cross-platform support from those earlier checks. The functional harness used disposable profiles and the isolated launcher build. After installation, the client executable, mod and patch libraries, source files and manifest were checked against that build. This does not exercise interactive sign-in and Play. Start an installed version from Horizon Launcher.

**Request.** Provide machine-readable capabilities per platform, a portable set of screen/input/entity/pack hooks and a host-side validation command. Keep explicit trust for native code and reject unsupported binaries before loading. Expose a launcher-managed smoke launch that retains the lease, selects the installed native version, uses disposable settings and saves and returns a structured result without changing the selected instance.

### H04 · A third-party client-side code mod can trigger a world-content warning — confirmed, loss for a specific save unverified

**Affected.** A UI-only mod as well as a mixed package such as this one. The installed manifest says `side = "client"`. After an earlier update failed to compile the mod, the launcher warned about permanently losing blocks and their contents.

**Evidence.** In `crates/horizon-mod-host/src/loading.rs::unrecorded_code_mod_ids` the exclusion requires **both** a built-in package and client side. `client/save/level_mods.rs::{set_unrecorded,recorded_code_mods,write}` write the remaining code IDs into `fml.LoadingModList`. The save also has distinct content and registry records. `launcher/src/worlds.rs::{scan_mods,saved_with}` merge the mod lists and intersect IDs. `launcher/src/native_mods.rs::guard_worlds` uses that intersection when a build fails. `launcher/src/native_mods/fit.rs::{worlds_at_stake_unbuilt,worlds_body}` generates the warning. A match proves the ID was recorded. It does not establish that any placed block, inventory or registry entry in that world depends on it. The in-client check in `client/title/missing_mods.rs::{loses_content,ask_missing_mods}` is a separate decision.

**Workaround and risk.** Keep the matching package and previous native version available, check selection and leave a warned save closed. The personal save was never used as a test. This mod also has data-related behavior, including **mod** `src/soul.rs`. Forcing a built-in flag, editing level records or dismissing an unverified warning could hide real data loss.

**Request.** Record distinct capabilities for presentation, reloadable data and persistent content. Check them against the host's registration ledger. Explain the matched namespace, registry and fallback in the launcher, retaining conservative behavior on unknown or old data. Compare disposable saves with a third-party HUD-only mod, a content mod with a real stored item and a mod using `without_mod` replacements. Trigger an incompatible update for each without opening a real player's save.

## Protocol and server boundaries

### P01 · ViaFabricPlus — confirmed blocker

**Affected.** Manual per-server version choice, protocol translation, compatibility fixes across login, configuration and play. No ViaFabricPlus entry is shipped.

**Evidence.** `client/net/server_version.rs` implements `Lookup::start`. `crates/horizon-protocol/src/adapter.rs` defines `ServerVersion::from_protocol`, `clientbound_id`, `serverbound_id` and the built-in adapter set. `adapter/session.rs` owns `Session::new` and per-state translation. `packets/handshake.rs` defines the initial intention. No prebuilt replacement target exists for client version lookup, these translators or the packet codec. `vocab/hooks/player_handshake.rs` and `game/modding/native_player_handshake.rs::answer_handshakes` expose an **incoming server** handshake. The received protocol and port are read-only. `vocab/hooks/client_packet_body.rs` and `client_packet_send_body.rs` expose the body after the packet ID in **play**, for observation. The send hook explicitly discards body edits. Interception of a packet at the play layer comes too late for the initial version decision. A host-string edit cannot install a bidirectional client translator.

**Workaround and risk.** Keep Horizon's automatic server support. Advertising another number without matching packet IDs, registry layouts, metadata and state transitions could disconnect the player or misinterpret data. The port never alters authentication, network framing or protocol negotiation.

**Request.** Expose a client connection policy before version selection with server address, detected protocol, user preference and a list of available adapters. Add an explicit versioned adapter registration interface for both directions and each protocol state, with registry mapping, bounded payloads, transfer/reconnect resets and a clean unsupported-version error. Test a supported server, an unsupported version and a reconnect to a different server.

### P02 · Simple Voice Chat transport and device lifetime — confirmed native dependency

**Affected.** Simple Voice Chat handshakes, microphone and output device selection, positional playback and shutdown on disconnect.

**Evidence.** `vocab/hooks/client_packet.rs` delivers game packets. The play payload transports the initial voice negotiation, while the actual service uses a separate UDP connection and audio streams. Horizon's entity and world sound APIs don't expose microphone frames, a PCM sink or a voice session. `game/modding/native_disconnect.rs`, `vocab/hooks/client_disconnecting.rs` and `client_stopping.rs` define different points in the lifetime of a connection and process. A connection can end without another in-world tick. Singleplayer supplies no remote voice address.

**Workaround and risk.** **Mod** `src/voice/mod.rs::{custom_payload,send,Mod::voice,Mod::stop_session}` tracks the joined server and listener. `src/engine/src/{net,audio,mix,opus}.rs` handle UDP, CPAL streams, spatial mixing and a packaged Rust codec. Stop the session on disable, disconnect and shutdown. This requires trusted native code, server support, network access, suitable devices and separate OS microphone permission. Default off. Local packet exchange, synthetic audio and a vanilla server's unavailable state were checked. Device negotiation against a live voice server remains unverified.

**Voice UI in 2.0.1.** The local 2.6.28 Java screens use a 195 × 76 menu, a 248 × 219 settings area and 236-pixel-wide list panels. `src/engine/src/ui.rs` computes these positions in scaled GUI pixels. `src/voice/mod.rs::render` paints them through `DrawContext::{sprite,gui_nine_slice,gui_paint,gui_tooltip}`. Click, key, drag and release handlers live in that module. `ClientInputClientHost::set_keybind` is deferred until the tick has a mutable host. Group membership comes from the existing voice service. The UI disables entry without an active session that permits groups.

**Device workaround.** `src/engine/src/audio.rs::{names,device,Preview}` uses CPAL. A selected device is remembered by name, which can be ambiguous when two devices share a label. A missing named microphone reports an error and requires selecting another input. An explicit test uses an isolated sample queue and playback mixer. When testing ends, the live connection can reopen the regular devices. The mod never sends test audio to the voice server. Stereo width is adjusted at playback. This approximates the Java Reduced mode without an OpenAL spatial backend.

**Integration limits.** The bundled engine has no RNNoise suppression or classifier, automatic gain controller, or recording backend. The Java panel's unavailable states are used for suppression and automatic detection. The manual threshold works independently. The conditional recording button is absent. These are capabilities of the bundled engine, independent of the missing Horizon device API. A future capture API should support device IDs, hot-unplug, local monitor routing isolated from transmission, and per-stream levels.

**Request.** Expose opt-in microphone and playback streams with permission status, device changes and explicit shutdown. Offer a per-connection channel lifecycle for a negotiated server endpoint. Test leaving while a device is opening, server switching and denied device permission.

### P03 · Replay capture and playback fidelity — confirmed profile omission, sky cause unconfirmed

**Affected.** Replay Studio recordings opened via the mod API. Reproduced in the native player using the same file.

**Evidence.** `game/runtime/replay.rs` configures the recorder with `with_own_player` and serializes the recorder's tab entry only. Other players can move in the timeline while displaying a default skin. `game/modding/native_replay.rs::{replay_open,replay_open_refused}` also rejects an active remote session. `vocab/host/{recording,recordings,replay}.rs` controls the recorder and camera but cannot restore excluded profile entries. A local two-player recording of a sunny plains scene showed a black sky behind lit terrain and clouds in both viewers. The recording includes configuration packets. Whether the problem is the sky state, registry application or replay clock is unconfirmed. Inspect `apply_replay_registries`, `replay_dynamic_registries` and `session_snapshot_state`. `game/modding/native_recording.rs::{recording_start,recording_status,recording_stop}` manages a single recording. Its stop operation is global. There is no ownership-scoped stop or recording-finalized callback for an open browser.

**Workaround and risk.** **Mod** `src/replay/{mod,editor,view}.rs` delegates playback to the native driver. Disconnect before opening a multiplayer recording. Do not collect other players' identities or substitute profiles, alter the clock or inject a different sky. A Horizon `.mcpr` recording has no guarantee of Java ReplayMod interchange or matching camera-project formats. Store the ID returned to this integration. On disable, stop only the matching recording. Re-read the browser when state changes, including short recordings begun and ended between ticks. Verified both editor and command starts, and that a session started externally with Horizon’s studio command survives the same toggle. The status and stop calls are separate.

**Request.** Add an optional privacy-preserving appearance snapshot with consent and playback diagnostics for missing skins, sky state and recording compatibility. Compare a fresh join, seek and reopen in a fixed daytime overworld, with and without a custom dimension. Return an ownership token with conditional stop and a notification after the archive has closed.

### P04 · Replay frame export — confirmed context restriction and zero-frame completion, cause suspected

**Affected.** Replay Studio camera paths, native export and video rendering from a desktop session.

**Evidence.** `vocab/host/export.rs::ExportClientHost::start_export` accepts the request defined in `vocab/client/export.rs`. `game/modding/native_export.rs::check_mod_export_start` requires playing, offscreen rendering, a compatible frame source and no split pacing. `game/runtime/export.rs::start_queued_export` selects automatic advance and settling. On a local 40.75-second recording, a normal eight-frame PNG export at 640×360 and 24 fps finished with zero frames in both the combined and stock clients. Holding with normal settling also yielded zero in the combined client. An exhausted timeline during scene preparation is plausible. Check `export_ready`, `settle_export_replay` and `pre_roll_export` before assigning the cause. The stock playhead was not synchronized with the editor.

**Workaround and risk.** **Mod** `src/replay/{mod,editor,view}.rs` keeps the editor and the host recorder. Detached playback now suppresses the player model when the camera is inside the head. In the isolated client, seeking to 8.6 seconds with a locked path and using the host controller with `--hold --no-settle` wrote all 16 requested PNG files. Stepping one frame, allowing the scene to load, then stepping 15 showed a usable scene and camera motion after an incomplete first frame. Disabling settling can expose unfinished chunks. This test does not establish reliable video export, desktop capture or audio muxing.

**Request.** Provide an explicitly authorized desktop export job with preflight, isolated scene warm-up, a restorable playhead, fixed camera sampling and an error for zero frames. Return actual versus requested frames, a reason for early completion and an event when output closes.

## Entity rendering and resource packs

### E01 · Extended random entity and model predicates — confirmed, working adapter

**Affected.** Entity Texture Features (ETF) and Entity Model Features (EMF). The Java rule set contains conditions for distance, motion, equipment, light, camera/player context, world state and more.

**Evidence.** `optifine/random.rs::Rule::parse` rejects unknown numbered conditions. `client/mobs/random_textures.rs::Choice::due` and `choose` keep the first `Seen` for spawn conditions. `game/interface/random_textures.rs::Game::tick_random_textures` supplies it only once. The prebuilt SDK publishes this game loop and `seen_at`, but no target for `Choice` or `choose`. The Java `TextureRuleIndexProperty` and `TextureSuffixProperty` consult per-UUID state. `client/mobs/random_textures.rs::choose` selects model layers before the body texture. `Choice` keeps texture picks and the primary suffix private, without the matched body rule number. `Choice::model` returns a model number, which may differ. There is no supported callback on each variant pick in this revision.

**Workaround and risk.** **Mod** `src/entity_packs.rs`, `src/entity_rules.rs` and `src/mixins/entity_rule_matches.rs` translate supported extra tests to private markers inside a copy of the selector's block facts. Existing positive block lists use a veto so that both tests must pass. No world blocks are created. A change re-runs the native chooser with its seed and worn gear. Original spawn facts are kept per entity while that cache is live. In 2.0 ETF's `variant` matcher uses type paths when a loaded vanilla type matches, retaining legacy NBT coat handling otherwise. A name or pattern that means both may be ambiguous. Non-solid selectors start at the mob's feet, as do the solid selectors. The spawner sentinel only identifies Java-style preview UUIDs when supplied. Normal world mobs do not represent the local player. `game/interface/random_textures.rs::Game::seen_at` uses the timer booleans. A five-creeper test kept matching rain after /weather clear. The adapter now uses `weather.levels(1.0)` and `Game::can_have_weather`, following the client sound and sky code. Verified clear → thunder → clear → rain → reload → clear and changing a block under the entity. This does not add player-skin randomization. The adapter depends on parser semantics and the native recheck interval, normally 20 ticks. It bounds the number of distinct groups. Unknown restrictions must keep a rule from accidentally becoming unconditional. There is no reliable fallback for a model that reads the body texture’s selected rule or suffix in that same selection. Predicting it from the model number would pick incorrect weighted variants.

**Request.** Register typed predicates with explicit spawn, reload, equipment, movement and periodic invalidation. Pass the render entity ID, stable UUID when known, environment, equipment and player context. Keep original conditions immutable. Give model and texture selection the same extension point, scoped to a pack generation and client window. Publish the primary texture rule number and suffix as a read-only selection result, with explicit order, invalidation and cycle handling for dependent layers.

**Reproduction.** In a disposable world place a normal and a charged mob on stone. Set distinct rules for charged, near, far and low light. Approach, retreat, switch to midnight, return to noon and reload. The control must keep its own texture. The 1.3.4 development check observed the expected changes.

### E02 · Animation expressions cannot inspect arbitrary entity tags — confirmed, bounded workaround

**Affected.** EMF `nbt(path, test)`, including nested paths and model animations.

**Evidence.** In `optifine/cem/expr.rs` the parser recognizes the call but produces zero. `client/mobs/cem_anim.rs::Animation::run` and `params` bind a fixed variable layout. `client/mobs/cem.rs::rule_index` and `nbt_matches` handle only limited facts. The richer `crates/horizon-client-render/src/cit.rs::entity_nbt_test` is used by the native random entity selector, not the expression evaluator.

**Workaround and risk.** **Mod** `src/entity_packs.rs` lowers certain flags to native parameters. For other tests it prepares private numbered models and delegates to the existing NBT selector. In 1.3.4 the adapter takes conditional animations from shared JPM parts only when the parent has no local animation override. It subdivides authored model choices in memory with original order and weights, specializes `rule_index` where the simple evaluator cannot express the author’s conditions, and reserves unused indices. It leaves source files untouched. There are at most three distinct NBT tests, 16 generated models, 64 authored groups and 4 MiB of generated geometry descriptions per family. Unrepresentable combinations retain native selection. A pack with several tests can multiply model geometry, and updates follow selection cadence. A model switching layers may restart animation-local state.

**Request.** Expose a read-only predicate slot in the compiled expression layout. Compile the path and value once, memoize a bounded snapshot per entity and evaluate against synchronized client facts. Preserve statement order and state across changes. Distinguish missing data from a false match. Test the four combinations of `powered` and `CustomName` on the same model and include an author-supplied variant file.

### E03 · Client receives an incomplete tag view — confirmed for the integrated Silent case

**Affected.** Both EMF and ETF predicates.

**Evidence.** `game/network/lan/mod.rs::mob_meta_sync` emits the optional name and visibility fields and no-gravity field 5, but skips silent field 4. `game/network/remote_mob_data.rs` understands field 4. `client/entity_nbt/mob_fields.rs::write_living` emits `Silent` only for a silent client mob. `client/mobs/random_textures.rs::choose` reads a client reconstruction through `client/entity_nbt.rs::mob_to_nbt`, not the server save.

**Reproduction.** Summon cows with all combinations of `Silent:1b` and a custom name. Compare the server's `data get entity` output with the model's `nbt(Silent,exists:true)` and `nbt(CustomName,exists:true)` results. The two silent server entities initially rendered as non-silent. The same test with charged creepers and names produced four distinct results.

**Workaround and risk.** **Mod** `src/mixins/local_entity_flags.rs` observes `game/network/lan/mob_states.rs::Later::state` on integrated worlds only. `src/entity_rules.rs::observe_local` maintains a bounded visual cache when a rule needs `Silent`, with entity ID, kind, world name, dimension and tick checks. The four cows and on/off changes passed in a disposable world. Name reuse or a change to sync cadence can invalidate these assumptions. `game/modding/native_entity_data.rs::entity_nbt` serves server-side logic. It does not supply remote client secrets. Unsynchronized remote flags stay unknown.

**Request.** Include the normal silent flag and its reset-to-default in the integrated metadata path. Offer an explicit read-only set of client-visible model facts with availability flags. Do not expose unrestricted server NBT. Check field changes in both directions and entity ID reuse after disconnect.

### E04 · Expression inputs and render outputs — confirmed for the listed inputs

**Affected.** EMF context-sensitive animation and render variables. See `client/mobs/cem_anim.rs::Layout::slot`, `params` and `Animation::run`, plus `optifine/cem/expr.rs`.

**Evidence.** The layout can assign local and global variables and allocate render slots. `HeightAboveGround` and `FluidDepthUp` resolve to zero. `Wet` reads water immersion without testing rainfall. A render variable resolving in the layout does not guarantee that a downstream pass applies it. There is no prebuilt target for the animation parameter loop or its per-part output. The exact unsupported output set is still open.

**Workaround and risk.** The pack adapter keeps assignment order, repairs known spellings and delegates expression evaluation to Horizon. It does not fabricate height, weather or material values. Packs may parse successfully but lose part of their motion or rendering. The 2.0 adapter recognizes bare `is_wet` tokens, retains the native water test in dry conditions, and selects an extra JEM variant when `game/world/weather.rs::Game::raining_at` reaches either the mob’s feet or its upper bounding box. This follows `client/mobs/ai.rs::in_rain` and EMF’s `MixinEntity.emf$isWet`. A test model responded to rain, shelter removal, clear weather, a water block and the mod switch across reloading. The normal selection interval can delay transitions. Large rule combinations keep the original limited behavior when E02’s expansion bounds apply. Block entities are outside this mob path.

**Request.** Populate a render snapshot at extraction with a sampled ground distance, surface depth, exposure to precipitation and context flags. Document supported per-part transform, visibility, material and tint outputs. Offer typed query and write slots so a plug-in can supply a missing value without replacing the evaluator.

### E05 · CEM file discovery, part paths and sprite baking — confirmed

**Affected.** EMF nested and legacy folders, referenced JPM parts, conditional families, custom UVs and transparent sprites. See `client/mobs/cem.rs::CemModels::load` and `load_variants`, `optifine/cem/model.rs::bone`, `Shape::bake` and `optifine/cem/json.rs::Json::parse`.

**Evidence.** Native model discovery and variant loading use particular roots and sibling names. `client/mobs/cem.rs::vanilla_part` removes the baby suffix at its caller but does not give the `villager_no_hat` variant the same `headwear2` and `bodywear` mappings as `villager`. The bake path marks `sprites` unread. A plain deserializer that sorts object keys would change the order of variable assignments.

**Workaround and risk.** **Mod** `src/entity_packs.rs` stages aliases over the merged source, makes Java family fallbacks only if an explicit model is absent, resolves references inside the allowed asset namespace, uses Horizon's ordered JSON tree and translates sprites to UV faces. Row/column strips let alpha cutouts show inner edges. Large, fractional or inflated sprites fall back to perimeter faces. Re-baking boxes costs geometry. A future native sprite implementation could make conversion unnecessary. Original files are never rewritten. The no-hat mappings were tested with Fresh Animations 1.11.3. In 1.3.4 two warnings remained. In 2.0 the baby villager's `bodywear` binds to `bb_main` on both prepared layers, following EMF's `EMFModelMappings`. A shared piglin animation reads the adult-only `jacket.ry`. The adapter translates that exact numeric read to EMF's zero fallback in a private baby copy of a pure motion file only. It preserves a pack's own jacket, bone references in the adult file and ambiguous multi-file cases. Both adult/baby pairs were inspected side-by-side with Fresh Animations, before and after reload. The two earlier warnings no longer occur on this pack. Layer names should be rechecked against the prepared model data at every Minecraft upgrade.

**Request.** Register additional model roots, family and reference resolvers before discovery. Expose an ordered model transformer with a bounded sprite primitive and report unhandled parts per source file. Check nested references, mirrored UVs, a transparent cutout and a pack changing after reload.

### E06 · Identity of spawn facts and resource reloads — confirmed interface gap, failure behavior unverified

**Affected.** ETF, EMF, Animatica, Continuity, Fusion, LambdaBetterGrass and Visuality. Relevant entry points include `game/interface/client_reload/runtime_sprites.rs::stage_runtime_sprites`, `crates/horizon-assets/src/resource_source.rs::ResourceSource`, `vocab/hooks/texture_atlas_stitched.rs` and `client/mobs/random_textures.rs::Choice`.

**Evidence.** The stitch notification is a non-cancellable post-publication listener. It cannot alter the input to the bake that already completed. The original per-mob `Seen` and selected family caches are private. The staged resource source and live client selector have separate lifetimes.

**Workaround and risk.** **Mod** `src/mixins/animatica.rs` lets Horizon validate other mods' sprites before `src/animation.rs::stage` overlays files. It guards recursive staging. An early 1.3.4 implementation published new rule tables during staging. The revised adapter in **mod** `src/lib.rs::{stage_entity_rules,EntityReload::prepare}` uses `vocab/hooks/add_client_reload_listeners.rs`, `vocab/client/client_reload.rs::ClientReloadListener` and `vocab/world/reload.rs::ReloadApply`. A listener can defer its own publication but its file view cannot replace the inputs of the native bake. `vocab/hooks/client_resources_reloaded.rs` is later still and skips startup.

**Lifecycle.** `game/runtime/resource_load.rs::load_resources_with_source` and `game/world/packs/mod.rs::stage_pack` currently stage the overlay and call `game/interface/client_reload/mod.rs::stage_client_reload` on the same loader thread. A thread-local handoff lets each prepared apply own its new table. `apply_client_reload` runs on the owning thread. A focused test verified that dropping a pending apply leaves the old value intact. The isolated client also applied the model and texture rules on startup, through all four EMF/ETF switch combinations and after F3+T. Moving preparation to another worker, skipped listeners during a failed startup, simultaneous windows or resampling after a mob has traveled remain risks. No forced failure on a player's pack or save was used.

**Request.** Supply a transactional resource overlay hook with immutable base, priority, virtual additions and removals, bounded reads, commit and abort notifications, and a client-specific generation token shared by the texture and model selectors. Include a read-only original spawn snapshot.

### E07 · 3D Skin Layers and first-person arms — confirmed workaround, historical geometry issue

**Affected.** Default or bundled skins, slim arms, outer face seams and first-person sleeves. See `game/network/remote/skins.rs::Game::skin_3d_model_body` and `game/interface/frame_geometry.rs::Game::first_person_arm`.

**Evidence.** A built-in skin may bypass the downloader that populated the working pixel cache. The ordinary arm event cannot provide a fitted replacement for only the outer sleeve after another mod's arm override. In the December 24 implementation some constant-UV side faces were adjacent to the opposite cap edge.

**Workaround and risk.** **Mod** `src/skin_image.rs`, `src/mixins/skin.rs` and `src/mixins/sleeve.rs` seed the existing bounded cache from pack pixels and fit the native extrusion. The first-person path respects existing arm overrides. Assumptions about cap order, cube size, UV conventions and four vertices per polygon are revision-sensitive. Recheck the historical UV repair on every update. Version 2 includes the arm perspective, body dimensions, mask and side depth in the geometry key. An applied reload advances a revision for built-in player textures in both caches. This avoids applying a previous pack’s silhouette to new pixels. Expose an applied texture revision in addition to the image location. The 64×64 resampling boundary still prevents exact higher-resolution geometry.

**Request.** Offer a skin-pixels-ready callback for built-in, downloaded and pack skins with reload and invalidation semantics. Provide a typed outer-layer geometry provider per body part that is shared by player rendering, previews and both arms, with slimness and visibility flags.

### E08 · Fancy World Animations — confirmed mesh lifecycle gap

**Affected.** Doors, trapdoors and fence gates. See `game/world/far_terrain_edits.rs::observe_light_edits`, `game/world/world_update.rs::update_world`, `advance_chunk_streaming`, `flush_immediate_meshes` and `game/blocks/moving_pistons.rs::moving_piston_geometry`.

**Evidence.** These blocks normally enter a static section mesh. Drawing an additional moving shape alone leaves the baked shape visible. A block-state notification is earlier than the eventual GPU replacement. Horizon has separate ordinary and immediate mesh paths, and a deferred upload cannot be treated as visible.

**Workaround and risk.** **Mod** `src/world_animations.rs` observes old/new state pairs, suppresses the matching static faces in the uploaded mesh, submits the animated shape through the moving-block geometry path, then dirties the section for the final static mesh. It preserves gameplay state, reverses from the visible angle and accounts for deferred uploads. It limits active swings to 32 and skips new animation batches above 128 light edits. Geometry layout, packed buffers, upload scheduling, neighbor lighting and another mod editing the same faces are dependencies. A final remesh may be needed. The same dynamic geometry path now handles moving subparts of buttons, levers, repeaters, composters and cauldrons. The static shell must match its dynamic replacement. Extra quads in a resource model can invalidate a bounds-based selection. A state change must be observable even when the affected block is outside the camera frustum. A later pass added both types of campfire, four dripleaf directions and eye insertion. Matching moving flames must include faces one pixel above the block. These are finite transitions. A perpetual swing for every chain, lantern, bell or book cannot safely keep sections masked forever. Nearby powered redstone changes have separate policies for doors, trapdoors and gates.

**Request.** Add a client-only transient block model with a per-position mesh exclusion, upload completion token and restored-static callback. Supply baked quads, packed light and tint for both states. Support cancellation, reversal and section unload without changing collision or world data. Check both hinges, vertical halves, reversals and deferred uploads. For idle motion supply a visible-instance list and replaceable submeshes, so an always-on animation can release the section immediately and stop when culled.

### E09 · Animated textures and connected-material filters — confirmed limited interception point

**Affected.** Animatica, Continuity, Fusion and LambdaBetterGrass. See `src/animation.rs` in the mod, `game/interface/render_settings.rs::apply_settings`, `optifine/lib.rs`, `crates/horizon-assets/src/resource_source.rs` and the staging path in E06.

**Evidence.** The native stitch callback exposes finished sprites, not an editable Java animation destination rectangle, CTM rule list or connected-model decision. Native render settings apply several choices through one settings pass. A native setting alone cannot implement an unknown material or blend mode.

**Workaround and risk.** The mod converts supported animation definitions into native animated sprite inputs, filters supported rule files in an in-memory overlay and adjusts the native grass mode during settings application. Limits on decoded dimensions, bytes and frame counts protect pack loading. Unrecognized formats, atlas changes and conflicting pack overlays can fall outside this conversion. No blanket resource-pack parity claim is made.

**Request.** Add pre-stitch animation descriptors with destinations, duration, ordering and interpolation. Provide typed CTM, material and grass policy hooks at model bake with adjacent-state and face information and explicit cache invalidation.

### E10 · Settings applied to already-baked resources — confirmed and reproduced

**Affected.** EMF, ETF, Animatica, Continuity and Fusion. See `game/native_hooks/base.rs::set_setting`, `game/world/packs/mod.rs::{reload_packs,selection_reload_failed}`, `game/interface/debug_keys.rs` and `vocab/hooks/client_resources_reloaded.rs`.

**Evidence.** Saving the boolean alone did not replace active resources. With a conditional cow model visible, disabling EMF marked it disabled on the Mods page and wrote the preference while the old mesh stayed on screen. This is a lifecycle mismatch between a setting and a baked asset. A renderer that already has the old data cannot infer the dependency from a mod's key. The native entity atlas pairs a single suffix in `horizon-optifine/src/emissive.rs::{suffix,Emissive::scan,pair_beside}`. ETFManager can register several from both entities.suffix.emissive and suffix.emissive. `horizon-optifine/src/random_textures.rs::RandomTextures::scan` tracks numbered variants. ETFTextureMultiple may also redirect the unnumbered base to the variant directory.

**Workaround and risk.** **Mod** `src/menu.rs::apply` marks affected edits on `src/lib.rs::Request`. `src/mixins/controls.rs` requests Horizon's normal reload once for that Apply. It does not rewrite pack files or change the selected list. Horizon can queue the reload while busy. Normal selection-reload failure handling may remove selected resource packs if a broken pack prevents loading. A paused world can show its previous or default selector state until ticks resume. The four EMF/ETF combinations took effect in the same test world without a manual reload. For ETF, `src/entity_packs.rs::{apply,extra_suffixes}` maps extra suffixes and optional family bases to the winning texture paths in memory. Tests changed an unnumbered base while keeping both overlays, then suppressed only _e, then all glow. Both the regular and entity-specific declarations worked. The base requires evidence of a variant family in the same folder. Merged directory priority cannot decide every cross-pack conflict, especially in archives. Folder mapping is restricted to the entity assets and existing variant rules.

**Request.** Allow a mod to declare a resource dependency on a setting and request a coalesced re-bake of the current selection. Distinguish a derived-resource refresh from changing packs. Report a transaction ID, successful commit or failure and retain the last working selection after a failed derived refresh. Include paused screens and two rapid Apply actions in coverage. Expose a resolved family record giving the winning pack ID and order, original, alternate base, numbered variants, blink companions and ordered per-material emissive suffixes before the atlas is baked.

### E11 · Fusion metadata supports more kinds than the terrain picker — confirmed, partial adapter

**Affected.** Fusion continuous, random and scrolling block textures. Without conversion a face can show the whole tile sheet at once. A valid connection test on the same wall does not detect this.

**Evidence.** `optifine/fusion/texture.rs::Meta::from_mcmeta` parses these variants. In `crates/horizon-client-render/src/fusion.rs`, `connecting_textures` collects metadata but `sheet` matches only `Kind::Connecting`. `FusionTextures::{load,pick}` cannot select a continuous or random cell or advance a scrolling view. The alternative hooks in `vocab/block/face_sprites.rs` register a set of sprites at startup. Workers do not get a resource-loading host, and a winning custom picker skips both native connection passes in `crates/horizon-client-render/src/mesher.rs`.

**Workaround and risk.** **Mod** `src/animation.rs::{stage,fusion_sheet,scroll_frames}` generates in-memory, low-priority repeat and random CTM rules for supported block sheets. `crates/horizon-client-render/src/connected.rs::pick` and `optifine/ctm/connect.rs::{repeat_index,random_index}` do the per-face work. A scrolling window becomes an ordinary timed strip at reload, including pause and reverse timing. The adapter bounds images, staging bytes, frame counts and total tiles. In 2.0 **mod** `src/sheets.rs` splits both whole-frame and per-tile random / continuous animations and retains frame durations and interpolation when the layout is representable. It intentionally does not overwrite user files. Native position hashing plus seed rotation is deterministic but cannot guarantee Java's exact tile sequence. Nested sub-textures, overlapping CTM precedence, non-block sprites and very large sheets remain limited. A scene with all three supported animated sheet arrangements rendered the expected distinct frames and connected edges after F3+T.

**Request.** Add reload-scoped sheet descriptors beside `Kind::Connecting`, carrying source rectangle, tile grid, orientation, seed and position/axis/face grouping. Let a timed view reference an existing sprite and provide wrap, pause and reverse behavior without expanding every frame. Define precedence against face pickers and authored CTM. Test a two-by-two repeat across a seam, a four-cell seeded sheet, and a 16-by-16 view moving through a 16-by-32 image. The isolated game showed one tile on each face, stable variants and a moving view. Disabling Fusion restored the raw sheets while the unrelated animations and CTM switched independently.

### E12 · Per-sprite emissive and biome materials — confirmed, partial adapter

**Affected.** Fusion pack materials on solid and cutout terrain. The material can exist in a valid resource without reaching the final faces.

**Evidence.** `optifine/fusion/texture.rs::{Base,Meta::parse}` reads `emissive`, `tinting` and `render_type`. In `crates/horizon-client-render/src/fusion.rs::{sheet,FusionTextures::pick}` the selection works from the connection kind and a supplied tint index. It offers no general material result for a plain sprite. `vocab/hooks/register_block_tint_sources.rs` replaces a block's list at startup, before assets are loaded. A pack can use the same block with different face materials. `crates/horizon-client-render/src/mesher.rs` gives the fluid block a particle-only tint, while the water cauldron samples biome water on its model.

**Workaround and risk.** **Mod** `src/animation.rs::fusion_sheet` aliases eligible static sprites to the pack's native emissive suffix without replacing an authored overlay. `crates/horizon-client-render/src/native_emissive.rs::{load_optifine,table}` skips shared layers and has a finite pair budget. The pack limit here is 96 after reserving 32 slots for native requests. A virtual `overlay_fixed` CTM rule uses the same sprite and an appropriate native `tintBlock`. `crates/horizon-client-render/src/connected.rs::pick` selects the overlay. A tint overlay needs another face and can interact with another rule's priority or a custom tint source. Combined materials, existing animation metadata, translucency and nested connection sheets do not have general coverage. No lighting algorithm is changed. In the isolated client the emissive face stayed bright at midnight next to a dark control. Grass and foliage appeared green. Water was initially gray using the fluid block and became blue after using the cauldron's tint source. Switching Fusion off removed all four effects.

**Request.** Expose an atlas-generation-scoped material record keyed by resolved sprite and face, applied after selection. Include a biome resolver, emissive flag, render type and precedence for explicit pack overrides. Test identical-looking adjacent sprites with different emission at night and separate grass, foliage and water faces at noon. Disable the integration and verify that normal lighting and untinted faces return.

### E13 · Partial grass transitions and tint — confirmed, working approximation

**Affected.** LambdaBetterGrass's left and right corners, double joins, side shadows, snow, paths and alternate ground surfaces.

**Evidence.** `vocab/block/face_sprites.rs::FaceSpritePicker` can substitute a registered face sprite using adjacent states. The picker runs in the mesher. It cannot compose two independently tinted and shaded layers over an arbitrary pack model. `crates/horizon-client-render/src/mesher.rs` gives a winning substitution priority over connection rules.

**Workaround and risk.** **Mod** `src/animation.rs::grass_sprites` precomposes transition masks during resource loading. `src/grass.rs::{register,shape,band}` selects them based on side direction and the neighbors, retaining Horizon's native complete step. Swapped sides, double joins, disconnected terrain, snow, mycelium, podzol, path and nylium were inspected in-game, including two reloads. Generated curves use the active textures. A competing picker, CTM on that face, unusual models, or a different pack's shading can produce a different result from Java.

**Request.** Expose the resolved, tint-aware base face and neighbor masks to a composable overlay stage with explicit ordering against CTM. Return whether the underlying layer changed with the pack generation so the mod can retire old masks.

### E14 · Independently timed animation regions and resource origin — confirmed, bounded adapters

**Affected.** Animatica multiple destination rectangles and Continuity's `resourceCondition` filter.

**Evidence.** `crates/horizon-assets/src/resource_source.rs::ResourceSource` supplies merged assets. The consumer at the mod's `src/animation.rs::{stage,continuity}` lacks the winning pack identifier. The terrain stitch path consumes frame strips and timing metadata for a whole sprite. It does not supply a separate bind or reset callback per Java animation rectangle.

**Workaround and risk.** **Mod** `src/regions.rs::compose` calculates a bounded common cycle and prepares keyframes with original durations, skips and interpolation at reload. A non-looping region holds its final frame within the staged strip. Very long or incompatible periods and independently triggered playback cannot be represented exactly. For `default` and `programmer_art` conditions the adapter follows `ResourceSource::underlay()` to the original assets and compares the winning `folder_of` when either origin is known. `ResourceRoot::prepared()` can point to a synthetic mod-content cache, while `crates/horizon-client/src/mod_content.rs` still resolves base files from the original directory. A byte check is the bounded fallback when neither source has a folder, so two identical archives remain ambiguous. A test with identical folder and ZIP copies over a disk-backed base correctly rejected both and accepted an untouched control, including after reload. Two changing rectangles on one destination were also observed.

**Request.** Return an opaque pack ID and load priority alongside resource bytes. Let an atlas entry register bounded destination regions with independent timing, explicit loop semantics and a generation-scoped release callback.

### E15 · External cape textures and moving cloth — confirmed

**Affected.** Capes on local players, other players and Elytra, plus Flowing Capes. See `vocab/hooks/resolve_player_skin.rs`, `vocab/skin_processors.rs`, `vocab/host/http.rs`, `game/network/remote/{mod,skins}.rs::update_remote_skins` and `update_remote_skins_body`, `crates/horizon-client-render/src/skins.rs::process_cape` and `game/interface/perspective.rs::player_cape_geometry`.

**Evidence.** The typed local skin override explicitly leaves cape and remote player selection unchanged. The processor accepts an otherwise rejected skin, without the player's identity, cape slot or a host. Native HTTP is permissioned, asynchronous and limited to public addresses. The API provides no automatic association of a response with the player being drawn. A skin slot stores 64×64 RGBA and the cape uses its top half. The built-in geometry routine emits the cape as a batch of vertices.

**Workaround and risk.** The optional provider client in **mod** `src/capes/online.rs` keys requests by identity, bounds concurrent responses, restricts texture locations and uses the normal PNG decoder. It overrides the cape after vanilla skin resolution, reuses a slot across animation frames and re-runs the ordinary pass when disabled. A local provider fixture exercised a stacked PNG, native fallback, Elytra and reloading. Public endpoints were not tested with player identities. Names or UUIDs leave the machine when a service is used. The original OptiFine endpoint lacks transport encryption. Cloaks+ in the reference used a bare HTTP IP and is excluded. These service constraints are separate from the mod API gap. The cloth hook in **mod** `src/flowing/umhang.rs` reads the shoulder edge from the emitted box. A changed vertex order or a model without a recognizable cape may need a different adapter. An evicted texture can be restored only when its slot can be reallocated.

**Request.** Provide a client-only player cape resolver with identity, original cape, permitted dynamic texture handle, Elytra choice and invalidation on reload and logout. Expose the shoulder transform, UV range, pose and light before cape vertices are emitted, with an option to return the original mesh unchanged.

### E16 · Static Fusion composite models — confirmed loader and occlusion boundaries

**Affected.** Fusion models with several pieces, including references, inherited texture variables and transformed cuboids.

**Evidence.** `optifine/fusion/model.rs::ModelType::of` identifies a composite, but the connection and terrain layer pickers do not perform Java’s `CompositeModelType.bakeBlockStateModel` stack and condition evaluation. Four test models with `loader = fusion:model` and composite entries were invisible with the original bytes. Native face occlusion still treated their backing blocks as full cubes. This was visible against a stone wall, and the backing block remained a full occluder even when the adapted geometry had a gap. There is no per-quad condition evaluation hook in the prebuilt client target set.

**Workaround and risk.** **Mod** `src/animation.rs::stage` uses `crates/horizon-assets/src/resource_source.rs::ResourceSource::{list_under,folder_of,read_limited}` to locate bounded pack overrides, then `src/fusion_models.rs::bake` resolves a static series into ordinary model elements. It preserves per-piece variable scope and UVs for translations. Limits include 64 entries, 16 parent levels, 512 elements and 16 MiB of inputs and results across the pass. Unsupported conditions, loaders and transformations leave the original model intact. In-game controls reproduced, corrected and reintroduced the invisible cases on disabling the adapter. Pack reload restored the converted geometry. Sparse pieces on a full solid block may still expose a hole in an adjacent surface. This mod does not change the occlusion engine.

**Request.** Expose the set of changed asset paths and a validated model-stack resolver before baking. Accept predicates and per-piece transforms with local texture scope. Include a documented visual coverage mask for derived shapes and generation-scoped invalidation on reload, independent of physical shape or collision.

## Player HUD, inventory and input

### G01 · Current mount layout across layers — confirmed contract gap

**Affected.** Better Mount HUD, AppleSkin, passive chat, held-item text, action bar, experience, mount hearts, food, air and jump charge. See `vocab/hooks/hud_status_layout.rs`, `health_hud.rs`, `gui_layer_pre.rs`, `gui_layer_post.rs` in that directory and `game/native_hooks/base.rs::native_gui_layer_pre`.

**Evidence.** `HudStatusFacts` and `HudStatusLayout` cover current row decisions. The later layer callbacks do not carry that same layout. The general health override would replace the entire group. Reading cached bounds on a mount or dismount can use the preceding frame and leave a saturation row over horse hearts.

**Workaround and risk.** **Mod** `src/mount_hud.rs::update` shares the current riding heart count with `hides_saturation` and `text_lift` before checking the Better Mount HUD switch. The player can turn off the rearrangement and still get AppleSkin suppression. It asks for food, lifts the mount row when necessary and uses `ContextualBar::next` for the experience/jump choice. `src/motion.rs` separately offsets passive chat and messages. This depends on draw order and a single active HUD. A new mount with different capabilities may need a different rule.

**Request.** Give each HUD pass a view-specific token and resolved rectangles for food, air, hearts, vehicle, contextual bars and text including interpolated jump state. Pass them to post-layer and overlay hooks. Verify first mount frame, fully charged jump, release, immediate dismount and a non-jumping vehicle with and without a health row.

### G02 · Hotbar selection sub-element — confirmed

**Affected.** Smooth Hotbar. See `game/native_hooks/base.rs::native_gui_layer_post` and `vocab/hooks/player_switch_hotbar_slot_pre.rs`, `player_switch_hotbar_slot_post.rs`, `gui_layer_draw.rs` and `slot_highlight_draw.rs`.

**Evidence.** Switch events track selection. A custom GUI layer can draw extra content. The container highlight callback concerns a hovered slot. None gives a transform of the existing hotbar selection sprite independently of the selected item, its cooldowns and native decorations.

**Workaround and risk.** **Mod** `src/motion.rs::hotbar` uses `stock_hotbar_origin` and matches both corners of a six-vertex 24 by 23 selection quad after input. It translates only that quad, skips spectator mode and backs off when missing. Geometry size, vertex order, custom hotbars, GUI rescaling and a second HUD can change or invalidate that match. Changing the active slot on a timer would delay gameplay.

**Request.** Supply a visual selection-rectangle hook with current and previous slot, exact destination, screen identity and frame time. Keep the native hit target, actual slot and wheel behavior synchronous. Test number keys, 8-to-0 wrap and fast reversals while mounted.

### G03 · Shift-drag and slot traversal — confirmed historical failure, cause partly inferred

**Affected.** Mouse Tweaks in the survival hotbar, main grid and open containers. See `vocab/hooks/container_mouse_input_pre.rs`, `screen_mouse_dragged_pre.rs`, `screen_mouse_moved_pre.rs`, `screen_pointer_motion.rs` and `container_click_sent.rs`.

**Evidence.** Real non-creative container input and live menu access are available. Pointer events describe sampled positions and deltas. A drag callback is not a list of all intersected slots. Hover-only events exclude a held button. A sent click can include prediction, with no server acknowledgment. In the earlier build a Shift-click transferred the first stack but continuing across a row did nothing. Event coalescing is one plausible explanation. It was not proved to be the only cause.

**Workaround and risk.** **Mod** `src/mouse_tweaks.rs::{input,sweep,tick}` combines native input with a tick sample, sweeps visible slot rectangles, tracks visited slots and source side, and honors the cursor stack and modifiers. In a chest both inventory rows belong to the player side. In survival inventory they are opposite sides. Native quick-move remains responsible for validity. A skipped curved path cannot be reconstructed exactly. Reordered slots, custom take rules, server corrections or a changed release sequence can cause misses. Creative has a different input path. Position-aware wheel direction counts visible opposite-side slots above and below the hovered slot using the native boxes. Within the player inventory the hotbar acts as the opposite inventory. If the host supplies no layout, the normal or inverted setting applies.

**Request.** Expose an ordered gesture stream with a stable menu instance, slot geometry, physical buttons, modifier changes, release/cancel and predicted versus acknowledged state. Provide a bounded native quick-move batch with rejection feedback. Exercise both directions starting on an occupied slot, sparse samples, full destination, recipe book, chest and close-mid-drag.

### G04 · Visual inventory transfers — confirmed

**Affected.** Smooth Swapping and its interaction with Mouse Tweaks. See `vocab/hooks/container_click_sent.rs`, `menu_slot_changed.rs` and `game/interface/inventory_slots.rs::{draw_item_icon,draw_item_decorations}`.

**Evidence.** A blockless mod menu slot event is scoped to that menu. A predicted client change does not identify the surviving visual source, target, split, merge or correction for every native container. Icon and count are submitted separately.

**Workaround and risk.** **Mod** `src/transfers.rs` compares before/after stack deltas, pairs compatible stacks and translates item and decoration draw paths together. It does not postpone the transaction. The animation duration is configurable. Equal stacks moving simultaneously can have several valid pairings. A server rollback or independent change to one draw path can make an item appear to jump or detach the count. The custom editor in `src/curve_editor.rs` previews a separate stack. Both the preview and real item draw path evaluate the same bounded points in `src/swap_curve.rs`. An eight-diamond transfer was already in slot 9 while the drawn stack was still passing over intermediate slots. Picking the icon during transit targets the actual underlying inventory slot.

**Request.** Report a presentation-only transfer list with the menu generation, confirmed or corrected transaction ID, source and destination coordinates, stack fingerprint, count and split semantics. Give icon, count and durability a common draw transform with a cancellation path.

### G05 · Interactive container tooltip — confirmed, older target unavailable

**Affected.** ShulkerBoxTooltip and coexistence with food information. See `vocab/hooks/item_tooltip.rs`, `menu_screen_tooltip.rs` and `game/blocks/stations/tooltip.rs::draw_item_tooltip`. See H01 for the December 24 target set.

**Evidence.** The general item tooltip event edits text lines. A menu-specific tooltip does not cover every native item surface. A clickable or locked, nested 27-slot component needs measured layout, item rendering, clipping and a cursor route, including when the cursor has left the parent slot.

**Workaround and risk.** **Mod** `src/containers.rs::{begin,tooltip,draw}` reads the existing component without inventory writes, draws a grid, holds its anchor and handles compact, full and locked presentation. The mixin uses the native tooltip draw point. Layout changes, a replaced font, custom components, multiple tooltips or recursion into another container can invalidate offsets. A remote stack only reveals components synchronized by the server. Compact previews compare the effective item components supplied with the stack. A count from a merged entry does not imply the stacks are equivalent for inventory operations. The adapter aggregates copies only and retains or removes components according to the selected rule.

**Request.** Add a measured tooltip component API with item-icon and decoration primitives, clamped placement, parent stack identity, focus, hover, lock/unlock and a bounded child-tooltip context. Support inventory, recipe book, creative and other vanilla item surfaces. Keep component access read-only.

### G06 · Movement with a focused screen — confirmed adaptation

**Affected.** InvMove and transparent inventory backgrounds. See `game/native_hooks/movement_input.rs::mod_movement_keys`, `game/interface/screen_backgrounds.rs::render_transparent_background`, `vocab/hooks/screen_action_pre.rs` and `screen_transparent_background.rs`.

**Evidence.** Screen action interception and background drawing are separate from the gameplay decision about which held movement keys survive an open screen. A key event alone cannot reconstruct a key held before the screen opened or guarantee that a search field did not consume it. A combined JEI and InvMove test reproduced movement in the filter. Appending W also advanced the player by 2.8 blocks.

**Workaround and risk.** **Mod** `src/mixins/inventory_movement.rs` and `inventory_background.rs` adapt the two decisions separately. Focus checks and screen classification have to follow Horizon. New screens, interactive overlays and a controller can change focus semantics. Server-side movement rules still apply. The JEI screen now publishes focus on mouse, keyboard and close paths. The movement mixin checks it before polling physical movement. An independent screen cannot see another add-on’s private focus flag. A shared text-input capture API should cover inventory overlays as well as ordinary screens.

**Request.** Expose an opt-in, per-screen movement policy after text and modal focus resolution, including the actual held-input snapshot and loss-of-focus cleanup. Expose a separate dimming policy. Preserve native defaults whenever a listener abstains.

### G07 · Vetoing Reset Keys — confirmed

**Affected.** Confirm Reset Keys. See `game/interface/options.rs::{options_mouse,options_key}`, `vocab/hooks/screen_widgets.rs`, `screen_controls.rs` and `screen_action_pre.rs`.

**Evidence.** The control presentation snapshot follows rendering. An activation can follow a focus change before the next snapshot. Keyboard/controller actions are semantic at the screen level but do not identify a reset-all operation across every input route. Responding after activation loses the previous key bindings.

**Workaround and risk.** **Mod** `src/key_guard.rs::intercept` plus `reset_mouse` and `reset_key` suspend the bulk operation and ask for confirmation. The fallback recognizes the footer in GUI coordinates to avoid matching translated labels. Changes to footer geometry, binding capture or controller dispatch can bypass or misidentify it.

**Request.** Add a single cancellable `before_reset_all_keybindings` at the command boundary with a one-shot continuation, current binding generation and initiating screen. Route mouse, keyboard, controller and accessibility activation through it. Test Enter in the same frame as a focus change, Cancel and an individual binding reset.

### G08 · AppleSkin food forecasts — confirmed sync and placement gaps

**Affected.** AppleSkin saturation and hunger previews, exhaustion underlay and estimated recovery while holding food. See `vocab/parts/payloads.rs::ask_player_exhaustion`, `vocab/entity/types.rs::PlayerFood`, `game/modding/native_server.rs::player_food`, `game/modding/native_client_session.rs::local_held_stack`, `game/interface/chat.rs::sync_rules`, `crates/horizon-client-render/src/hud_layout.rs` and `vocab/hooks/gui_layer_pre.rs`.

**Evidence.** Horizon can negotiate `horizon:exhaustion_sync` at mod registration. Remote reads substitute zero before the channel supplies a value or when the server lacks it. Vanilla health packets do not carry exhaustion. The server-side game rule API can read natural health regeneration locally. An arbitrary remote server does not have to publish it. The native health layer positions individual hearts and drumsticks with jitter and regeneration lifts, but its hooks cover the combined layer.

**Workaround and risk.** 2.0 requests Horizon’s existing channel once and uses the effective components of the eligible stack, including the offhand. `src/appleskin/mod.rs` reads the rule on integrated-server startup and change. `logic.rs::natural_healing` estimates recovery in exhaustion steps. Remote rules and custom food logic can change the outcome. The hotbar and mount logic remain authoritative. Native sprite positions are derived from scaled HUD dimensions and can differ by a pixel during low-health jitter. Registering the channel does not imply a packet was received.

**Request.** Return an optional synced exhaustion field with provenance, a permitted natural-regeneration flag, and the exact rectangles for each filled and empty status symbol in the current pass. A read-only preview of effective consume actions would also cover server-defined changes.

### G09 · Armor HUD clearance and later HUD layers — confirmed

**Affected.** uku’s Armor HUD, Status Effect Bars and the built-in boss, status effect and subtitle overlays. See `game/interface/hud.rs::hud_layers_into`, `game/native_hooks/base.rs::native_gui_layer_pre` and `native_gui_layer_post`, `game/mobs/dragon.rs::draw_boss_bars`, `game/items/potions.rs::draw_effect_icons`, `game/interface/subtitle_hud.rs::draw_subtitles` and `vocab/host/draw.rs::DrawContext::translate`.

**Evidence.** Top Center intersected both the boss title and the progress bar. Top Right covered the last armor slot with a potion effect. A translation in a mod draw callback ends at the hook boundary. The hotbar callback cannot reserve space for a later vanilla layer. The prior bounds reported for an overlay do not describe the pending draws after a GUI scale or orientation change.

**Workaround and risk.** 2.0 computes the occupied height after slot filtering and final positioning in `src/armor/mod.rs`. The same pair of layer mixins used for mount messages offsets only the affected batch range in `src/motion.rs`. This also moves the effect duration stripes. At Bottom Right, Java leaves the first 25 logical pixels for the subtitle margin. The displacement expires at the frame boundary. Layer order, batching changes, custom replacements and additional draws in other mods' post handlers may require revisiting the range.

**Request.** Let a mod declare a transient inset or translation for a named HUD layer before layout. Apply it consistently to painting, clips and reported bounds, and document ordering for post-layer decorations.

### G10 · Camera ownership, input and zoom — confirmed separate paths

**Affected.** Freecam, Zoomify, the replay camera and suppression of the local head, hands and overlays.

**Evidence.** `vocab/hooks/{camera_pose,camera_detached}.rs` allow a different view. The mouse still goes through `game/interface/perspective.rs::turn_player` and `pointer_capture.rs::apply_mouse_look`. Zoom has separate paths in `interface/fov.rs::{tick_fov,fov_degrees,hud_fov_degrees,bob_matrix,advance_spyglass}`, `extras.rs::zoomed_fov_target`, `play_input.rs::hotbar_scroll_canceled`, `render_tick.rs::{screen_quads,ask_camera_overlay}` and `hud.rs::hud_layers_into`. A pose callback alone does not redirect all input, FOV and HUD effects.

**Workaround and risk.** **Mod** `src/freecam/{mod,runtime}.rs`, `src/zoomify/{hooks,state}.rs` and the paired mixins separate camera turns from movement and scope zoom effects to their owner. Replay uses the same head proximity check. Verified camera return while disabling Freecam, zoom release, and a replay with Freecam disabled. The half-block eye clearance is an approximation for nonstandard player models. Changing host call order can cause a one-frame jump or double application.

**Request.** Add ordered camera-controller sessions with explicit capture of mouse, wheel, movement, player and hand visibility, world and hand FOV, scope, bobbing and input release. Notify on camera replacement, world transition and disable.

## Screens, layout and text

### U01 · Reflowing the title, pause and Options controls — confirmed

**Affected.** Mod Menu, the Options shortcut for Distant Horizons, the native settings return path, video settings and the title and pause buttons. See `vocab/hooks/screen_widgets.rs`, `screen_widget_click.rs`, `screen_controls.rs`, `screen_render_stages.rs`, `screen_opening.rs` and `game/interface/screens.rs::pause_layout_for`.

**Evidence.** Added buttons are overlaid. A registered control gets presentation metadata after rendering. A screen replacement can cancel the underlying screen. The pause layout still returns four icon positions. Appending a fifth control does not recenter the other four, move hitboxes or enter the native focus order. Historical results included a floating upper-left Mods button, an extra full-width title row and the LOD shortcut beside the wrong row.

**Workaround and risk.** **Mod** `src/mixins/pause_row.rs` shifts the common four-icon layout by 12 GUI units when Mod Menu is enabled. The screen hooks provide the fifth 20-unit icon with the same 4-unit gap. `src/menu.rs`, `src/mods.rs` and `src/lib.rs` coordinate custom screens, shortcuts and return paths. Hardcoded widths and priorities depend on surrounding controls, UI scale and input ordering. Adding a second mod that reflows the same row can break alignment. Title artwork and branding are a separate asset decision.

**Request.** Expose stable native control IDs, semantic rows and an insertion/removal/reorder phase before layout. Return a shared drawing, hit-test, keyboard, controller and accessibility layout. Test a five-icon row from singleplayer and multiplayer, translated labels, window resize and returning to the originating screen.

### U02 · Atomic settings changes and overlay scope — confirmed

**Affected.** Sodium-style Apply/Undo, Reese's Sodium Options, Sodium Extra, render and LOD settings and entry to Horizon-specific pages. See `vocab/hooks/client_options.rs`, `game/native_hooks/client_options.rs`, `game/interface/options.rs::handle_option_events` and `client/game.rs::render_frame`.

**Evidence.** `ClientHost::set_client_option` validates one supported preference at a time. The standard preference snapshots do not expose every Horizon-specific key with page, bounds, dependencies, dirty flags, reload cost and common Apply operation. The screen hooks do not scope all platform diagnostics to gameplay. Toggling a persistent overlay preference to suppress it in a menu would change saved settings.

**Workaround and risk.** **Mod** `src/mixins/controls.rs` drains a UI request at frame entry, validates a staged settings copy and forwards events through Horizon's existing option path. `src/overlay_state.rs` saves and restores a display override around rendering. This depends on serialized keys, the order of menu transitions and a matching render exit. A new field, earlier return, changed validation or simultaneous view can make cached data stale.

**Request.** Publish a typed discoverable option catalogue, constraints, a batch validation/apply result with per-key errors and a screen-local overlay suppression flag. Expose navigation by page ID with a return token. Keep platform-specific renderers out of menu extensions.

### U03 · Installed mod details and per-integration state — confirmed distinction

**Affected.** Mod Menu's installed list, switches, authors, images, configuration, links and discovery of newly added mods. See `game/interface/options.rs`, `client/game.rs::render_frame`, `vocab/hooks/screen_files_dropped.rs` and **mod** `src/mixins/controls.rs` where the client reads `game.settings.mods` and native settings.

**Evidence.** The host loads one native package for all bundled integrations. Its native manifest and the active installation list do not describe each logical integration as an independent loader entry. Receiving a file-drop event also does not constitute native build, permission or activation. Source metadata and config pages can be missing for external mods.

**Workaround and risk.** **Mod** `src/catalog.rs` and `src/mods.rs` combine package information with internal descriptions and switch state. External entries with no custom page retain their available native actions. An internal switch can restore default behavior while the compiled hook remains installed. Treating these entries as separately loadable packages, adding arbitrary trusted code from a drop, or inferring package version from a display name would be incorrect.

**Request.** Provide a stable read-only installation catalogue with loaded versus installed state, identity, provenance, icon, configuration endpoint and optional child features. Native install/rebuild should be a separate launcher-mediated action preserving the trust prompt. Re-query on changes.

### U04 · Iris pack presentation versus execution — confirmed scope boundary

**Affected.** Iris-style Shader Packs selection, preview, file drop, Apply/Cancel and per-pack settings. See `crates/horizon-client-render/src/shader_pack_list.rs::scan`, `game/native_hooks/client_options.rs::shader_pack_active`, `game/interface/options.rs::handle_option_events`, `vocab/hooks/shader_params.rs` and `screen_files_dropped.rs`.

**Evidence.** Horizon supports its native packs and its own implementation of the shaders-directory format. Shader parameter slots for a mod's WGSL pack do not register an Iris runtime or expose a transactional pack browser. A file extension cannot establish compatibility with a Java pack's full pipeline. Earlier routing opened Horizon's browser instead of the requested selector. On 66610a2 the integrated renderer loaded both Complementary r5.10.1 editions and BSL v10.1.10, including shadows, water and composite passes. The two Complementary packs produced default-or-zero diagnostics for heavyFog, velocity and currentRenderedItemId in crates/horizon-client-render/src/gfx/pack_post.rs::build_pass. This confirms a binding gap. The visible effect depends on the active branch. The advertised capabilities in crates/horizon-shaders/src/macros.rs and the defines from Macros::standard are different. CUSTOM_IMAGES is the only IRIS_FEATURE_* feature macro enabled. Terrain can carry mc_chunkFade and at_midBlock in gfx/pack_atlas.rs without taking the Java pack branches conditional on FADE_VARIABLE and BLOCK_EMISSION_ATTRIBUTE. ENTITY_TRANSLUCENT and DISTANT_HORIZONS branches likewise cannot be assumed.

**Workaround and risk.** **Mod** `src/iris.rs::{copy_shader,import_shader,choose_shader}` stages the selection. `src/mixins/controls.rs` checks `horizon_shader_api::Pack::read_manifest` or `horizon_shaders::Pack::open`, rescans, calls `pick_shader_pack` and processes option events. The file copy rejects links, invalid names and overwrite. Parsing alone cannot guarantee a successful shader compile. Preview and settings capabilities still follow Horizon. The pinned prebuilt functions index contains no horizon_shaders targets. The attempted hook into game/interface/shader_packs.rs::tick_shader_pack encountered E_UNSUPPORTED_MACRO during prebuilt expansion. An overlay cannot safely add missing built-in uniforms. Spoofing feature macros may select programs that require unbound buffers. No shader patches or macro overrides ship.

**Request.** Offer a client pack service with stable IDs, format and pass capabilities, validated import, option tree, reversible preview, async compile result and current selection change events. Include an explicit unsupported-feature diagnostic. Do not mark a pack active just because it was selected in a list. Provide a read-only report of actual defines and fallback uniforms per compiled pass. Add typed bindings for the active item, velocity and fog state, with a documented coordinate space and update lifetime. Report the real far-terrain clip range to packs without claiming the separate Java renderer exists.

### U05 · Distant Horizons controls versus native LOD — confirmed scope boundary

**Affected.** The existing Distant Horizons screen. See `game/interface/options.rs::handle_option_events`, `game/world/world_update.rs::advance_chunk_streaming`, `vocab/hooks/client_options.rs` and **mod** `src/lod.rs`.

**Evidence.** The native renderer supplies distance, detail, workers, disk cache and zoom choices. These are not equivalent to every named Java generation plan or its progress display. The general worker setting affects more than LOD. A Java preset does not establish a one-to-one mapping to native tiers. The native far mesher has a shaders-format path in crates/horizon-client-render/src/lod.rs::set_shader_pack and lod/mesh.rs. In a 64-chunk far-terrain world, 2,384 active tiles remained resident while the horizon was hidden in both Complementary presets. Their shaders/lib/common.glsl selects the ordinary far distance in the absence of DISTANT_HORIZONS, and shaders/lib/atmospherics/fog/mainFog.glsl uses it for border fog. The two shader projections do not establish Java DH program support.

**Workaround and risk.** The existing screen binds native values, including `g.lodDistance`, `g.farDetail`, `g.workers` and global cloud state. The generation plan and progress rows report the available behavior. They do not start a second generator. A native limit, tier change or global worker policy can affect the correspondence. No replacement LOD system was requested. A controlled test changed only the pack’s own BORDER_FOG option. Turning it off made that terrain visible in both Complementary editions and survived a reload. This changes the pack’s edge appearance and is a personal preference. Leave it unchanged automatically. BSL showed terrain with its default settings.

**Request.** Advertise LOD capabilities and numeric bounds, native preset IDs, independent scheduling if available, active task counters and progress. Unsupported controls should be explicitly read-only. Keep Horizon responsible for world generation and caches.

### U06 · Screen transforms, transitions and scrolling — confirmed

**Affected.** EaseGUI, Smooth Scrolling Refurbished, chat input and the mod's own scrollable lists. See `game/native_hooks/shared.rs::{screen_render_begin,screen_render_end}`, `game/native_hooks/base.rs::native_screen_mouse_scrolled_pre`, `vocab/hooks/screen_render_stages.rs` and `screen_mouse_scrolled_pre.rs`.

**Evidence.** Screen pre/post and wheel cancellation exist. They do not expose a shared transform and clip stack for existing content plus input, or the current logical scroll range, target, step and re-layout for every native list. The same wheel also reaches sliders, containers and controller input.

**Workaround and risk.** **Mod** `src/motion.rs::{begin,finish,wheel,move_list}` bounds its edits to the current batch, identifies known lists and interpolates movement at frame entry. It declines canceled events, fine movement, control-modified scrolling and pad-stick input where appropriate. The fallback depends on list identification, layout timing, native clipping and draw order. An unsupported list must retain its own behavior. The mod can track overflow, compress the thumb and apply configurable pushback on its own lists (`src/menu.rs::Scroll` and `src/features.rs::ScrollMotion`). It can feed deltas into the native lists but those clamp at the boundary. Without an unclamped viewport or a coordinated paint and hit-test translation, those lists cannot expose the same rebound.

**Request.** Provide a per-screen presentation transform with automatic pointer inversion and clipping, and a target-based scroll interface with units, viewport, content extent, current value, focus reveal, cancellation and reduced-motion behavior. Verify hit testing while lists are still moving.

### U07 · Chat identity, wrapping and animation — confirmed, ambiguous senders remain

**Affected.** Chat Heads and ChatAnimation. See `vocab/hooks/client_chat_received.rs`, `client_chat_display.rs`, `customize_chat_overlay.rs`, `crates/horizon-client-render/src/chat.rs::Chat::add_lines` and `game/interface/chat.rs::{draw_chat,draw_chat_screen}`.

**Evidence.** The receive event has a sender UUID for real player messages. Disguised and system senders can be nil. The retained display event offers ID, displayed text and styling, while the overlay event positions chat as a whole. A final wrapped line does not supply a reliable structured sender, inline-player insertion anchor and animation bounds together. Re-parsing formatted text can insert a head inside a rank or bracket.

**Workaround and risk.** **Mod** `src/chat_heads.rs` joins a sender to the next matching player message using its plain-text fingerprint, then to its retained ID. Replacement text must still match. The bounded cache contains IDs and fingerprints, never raw lines, and clears at disconnect. `src/mixins/name_icons.rs` uses that UUID, a player hover span or the configured name heuristic and inserts an inline player before the entire line or at a character boundary before the name. It skips lines with an existing inline object. A prior mod can rewrite or cancel the received line, and the packet and wrapping hooks must run on the same thread. `src/motion.rs` applies matching progress to a glyph and its shadow and keeps focused chat aligned with native input. Server-specific nicknames, repeated messages, inline components, non-player text and newly added wrap paths can defeat inference. In 2.0 the first wrapped line no longer appears at full opacity while the last line fades. Version 66610a2 stores one Arc<str> per wrapped message in horizon-client-render/src/chat.rs::Chat::add_lines. The animation uses Chat::message_at with row-center coordinates to count newly arrived rows, matching shared identity only during that lookup. A client that interns text, copies each fragment, or changes line positioning needs a stable message ID and wrap index per drawn row. No chat text is saved by this animation. In 2.0, optional alias detection also keeps up to 256 temporary alias-to-UUID bindings from system name announcements. Only current player-list matches qualify. The binding is a visual hint, never an authentication signal. Detection cannot verify custom server formats, and the table is cleared when leaving. An accepted resource stack containing `assets/chat_heads/disable` suppresses both the image and the spacing.

**Request.** Preserve optional verified sender metadata per retained message ID. Offer a pre-wrap inline decoration slot and post-layout line runs with age, bounds and matching input transforms. Keep presentation distinct from signed content, log and history. Test a rank prefix, a translation, wrapped links and a disguised system line with no sender.

### U08 · Chat history lifetime — confirmed

**Affected.** More Chat History. See `vocab/hooks/chat_history_capacity.rs`, `game/native_hooks/client_services.rs::native_chat_history_capacity` and `crates/horizon-client-render/src/chat.rs::Chat::push_message`.

**Evidence.** The hook is queried at startup and limits retained messages, wrapped lines and submitted history together to 100–16,384. The persisted command log is separate. A newly created chat instance can lack the original capacity. Editing a switch cannot restore already discarded messages. Chat::add_lines calls scroll_by_len against previous_lines + count before incrementing count. At the absolute oldest page, this clamps the first arriving line one row too early. In an isolated chat the top row advanced from Local101 to Local102 while the user was reading it.

**Workaround and risk.** **Mod** `src/mixins/history_default.rs` supplies a missing capacity on a fresh chat before adding a message. Initializing a new chat and resizing a populated chat are distinct operations. A changed constructor, another capacity provider or a live setting change can affect the result. The insertion hook samples the pre-insert reading position. If the absolute oldest page was selected, the next chat draw requests one more native scroll step, clamped by the current history. It leaves the normal history behavior alone when More Chat History is disabled. Expose a stable viewport anchor and a post-layout notification with visible row IDs.

**Request.** Store the resolved policy centrally, inherit it when constructing a chat and expose a bounded resize notification with an explicit eviction policy. Separate visible backlog from persisted command history.

### U09 · BetterF3 overlay, server samples and crowding — confirmed

**Affected.** BetterF3 columns, modules, hotkeys, debug crosshair, scoreboard and boss-bar overlap. See `vocab/hooks/register_debug_entries.rs`, `debug_entry_lines.rs`, `game/interface/debug_keys.rs::{draw_debug_overlay_under,debug_key,debug_crosshair}`, `game/interface/debug_lines.rs::server_debug_lines`, `game/mobs/dragon.rs::draw_boss_bars` and `game/interface/scoreboard/mod.rs::draw_scoreboard`.

**Evidence.** Debug entry hooks add lines to Horizon's layout. They do not convey ownership of both columns, all native diagnostics, the shared key state and competing HUD bounds. Java VM and Java renderer diagnostics have no direct Rust equivalents. A restricted server view must continue to withhold disallowed facts. With the stock frame panel enabled at GUI scales 2, 3 and 4 the first lines of the right debug column were obscured. `game/interface/hud.rs` draws the debug layer before `horizon-client-perf/src/perf_overlay.rs::FrameGraph::draw`. Its right-aligned panel uses y=2, three rows of 10, padding of 4 and 42 additional units in graph mode. There is no occupied rectangle in the debug event.

**Workaround and risk.** **Mod** `src/debug_view.rs` and `src/better_f3.rs` collect permitted native diagnostics while visible, sample additional local server data when it is already available, and measure columns in GUI units. The separate mixins in the index coordinate suppression and crosshair state. In 2.0 the column fit uses both dimensions and reserves space for visible beneficial and harmful status rows. This is inferred from the effect list and can miss another mod moving a row. Locale, font, GUI scale, reduced information mode, a missing server sample or a changed debug shortcut can affect results. Java-only fields are not meaningful native measurements. The mod reads the current panel mode, pending equipment bounds and visible effect categories from `src/motion.rs::top_corners`. It uses 38 or 80 HUD units for clearance with the panel and transforms those bounds to debug coordinates in `src/debug_view.rs` before fitting each column. The layout constants follow this client revision. A different graph design, moved panel or a third-party overlay can invalidate them.

**Request.** Supply a versioned, permission-filtered debug snapshot with availability per field, a two-column layout owner, explicit geometry reservations for sidebars and bars and a key-state event. Test narrow windows, GUI scale changes, hidden HUD and reduced-debug servers.

### U10 · Status icons and toast presentation — confirmed

**Affected.** Status Effect Bars and Fancy Toasts. See `game/items/potions.rs::{draw_effect_icons,draw_inventory_effects}`, `game/interface/advancements/mod.rs::{draw_toast,add_advancement_toast}`, `vocab/hooks/gather_effect_screen_tooltips.rs` and `toast_add.rs`.

**Evidence.** Effect tooltips are separate from the placement of each icon. A toast can be canceled or edited at enqueue time, before allocation and sound. That event does not provide the final animated rectangle, texture layers and per-card timing of a native advancement. Both advancement producers pass `toast_label(d.frame)` and `text_of(&d.title)` into `Toast`. Its description field therefore contains the display name, and the advancement identifier and actual display description are absent from the queue.

**Workaround and risk.** **Mod** `src/effect_bars.rs` and the `effect_hud` and `effect_inventory` mixins resolve both icon layouts. `src/status.rs::bars` now handles four directions and the responsive inventory panel width. Peak duration is the highest observed time for that effect and amplifier. Joining partway through an effect can make an already depleted bar look full. `advancement_card` and `advancement_chime` handle drawing and sound separately. A changed icon sequence, hidden effect, recipe card, replacement queue or repeated notification can separate a timer or sound from its card. The standalone 2.0 adapter respects cancellation by prior listeners, applies per-frame-type filters before slot allocation, and for custom lines matches the icon, translated title and frame against the client advancement tree once at admission. A missing or ambiguous match, or an edited announcement, leaves the original lines intact. Existing queued cards keep their prepared content until expiry. In graph mode, `src/mixins/recipe_position.rs` offsets the native slot y argument of `game/interface/advancements/mod.rs::Game::draw_toasts` under Fancy Toasts. Native card content and timings remain unchanged. `src/armor/mod.rs` resets the top-corner bounds at each hotbar and frame end, and applies the status shift to both icon and bar. The recipe callback depends on the call argument order, 32-unit slots and current HUD draw order. Extremely narrow windows or custom offsets may still overlap.

**Request.** Expose resolved effect icon rectangles with stable effect IDs, amplifier, remaining and initial duration and infinite-state flags. Provide a toast presentation callback after placement carrying progress, kind, one-shot sound policy and bounds without transferring queue ownership. Include an optional advancement ID, frame and original display components in the admission event for both network and integrated awards. Expose a common per-frame list of reserved corner rectangles, ordered by HUD priority, with a way to request clearance before toast, armor, chat, debug and status layout.

### U11 · Remove Reloading Screen — confirmed presentation boundary

**Affected.** RRLS progress and background display. See `vocab/hooks/reload_overlay.rs`, `reload_overlay_v2.rs`, `loading_overlay_style.rs` and `client_resources_reloaded.rs`.

**Evidence.** An active reload overlay can be canceled or replaced. The v2 replacement runs first. The style event also recognizes startup. None of these presentation choices makes initial loading, shader compilation, renderer synchronization or resource publication nonblocking.

**Workaround and risk.** **Mod** `src/lib.rs::reload_overlay` can suppress the branded runtime overlay and draw optional progress while normal loading continues. Another replacement may win, and a blocking upload may leave the last frame displayed. Suppressing failures or bypassing native readiness checks would be unsafe. The compact bar and the two text layouts use the host’s actual stage line and fraction. Interpolate Progress applies RRLS’s inverse InOutQuint opacity curve and RGB uses its three relative phases. This hook does not keep the overlay alive for a separate post-load fade or run a second load.

**Request.** Provide a stage-specific readiness and progress API with a safe-to-draw flag, cancellation reason, commit/failure notification and explicit startup coverage. Keep failure messages and the previous valid resources available until publication succeeds.

### U12 · Recipe discovery and transfer — confirmed data boundary

**Affected.** JEI ingredients, special recipes, stations and transfers into an active crafting menu.

**Evidence.** `vocab/host/recipes.rs::{recipes_of_type,recipe_result,transfer_recipe_check,transfer_recipe_id}` and `vocab/host/menus.rs::{menu_kind,menu_slot,menu_carried}` expose native recipes and live menus. Some special crafting templates supply a typed rule and leave the results empty until exact inputs are known. RepairItem lacks a concrete input item. Java category plugins and recipe transfer handlers do not run in the native host.

**Workaround and risk.** **Mod** `src/jei/{catalog,special_crafting,plugins,ui}.rs` assembles examples from exposed rules and delegates supported transfers to the host. It skips the unbound repair case. A live test transferred four planks from a stack of twelve. A pack or server can omit recipes and a new serializer can require a new display rule. Generic ingredient matching cannot guarantee the server's result.

**Request.** Expose typed display examples per recipe, extension registration for display and slot roles, and a per-menu capability query with precise transfer failures. Keep the server authoritative.

## Maps, data and world lifetime

### W01 · Loaded terrain and persistent map tiles — confirmed interface gap

**Affected.** Xaero-style Minimap, World Map, cave cuts, terrain shading, biome tint and remembering explored terrain. See `vocab/hooks/minimap.rs`, `map_color.rs`, `map_decorations.rs`, `crates/horizon-client-render/src/minimap.rs` and `game/world/world_update.rs::update_world`.

**Evidence.** The normal extra composes a local 128 by 128 map from chunk columns. A minimap declaration does not provide a scrollable persistent tile store, cave levels or the dirty column stream used by the native mapper. Map item coloring is an authoritative map update operation. A decoration is for a map being drawn. Neither is a history of explored terrain.

**Workaround and risk.** **Mod** `src/atlas/bridge.rs::{frame,scan,scan_tile,layer_averages}` adapts Horizon Atlas to the currently available client chunks and loaded block facts. It stores its own explored image data. No hidden remote chunks are requested. Native color table changes, resource-pack reloads and nonstandard dimensions can change appearance. The store is specific to this implementation. In 2.0 the hovered biome is resolved via `game/administration/commands/execute.rs::biome_name_at_block` after checking the client chunk. No biome is shown for a cached tile outside loaded chunks because `.atl` columns carry colour, height, depth and light only. Java save-file interoperability is unverified.

**Request.** Expose a client-only map-column snapshot with biome, height, water depth, native color, optional vertical cut and dirty-region generation ID. Deliver load, unload and invalidation notifications in bounded batches. Make any server visibility policy explicit and authoritative.

### W02 · Dynamic image ownership and in-world markers — confirmed workaround

**Affected.** Both maps, zoomed tiles, skin markers, waypoint icons and camera alignment. See `game/blocks/maps/mod.rs::map_texture`, `game/native_hooks/render_gui_post.rs::native_render_gui_post`, `game/native_hooks/shared.rs::native_camera_pose_now` and `vocab/hooks/render_gui_post.rs`.

**Evidence.** GUI drawing and a native minimap are available. The implementation needs many independently updated images, clipped, scaled and sometimes rotated, with a valid handle across eviction and resource reload. The normal map-item slot allocator serves game maps too. A single overlay position is insufficient for projecting world markers.

**Workaround and risk.** **Mod** `src/atlas/bridge.rs::{slot_for,upload,upload_minimap,upload_map_tiles,upload_faces,hud}` uses `game.maps.slots.show/claim`, removes evicted IDs from its own image table, and queues 128 by 128 `font::Patch` uploads in `game.map_patches`. The `atlas_camera` mixin reads the current pose. Slot reuse, atlas dimensions, UV changes, multiple views, resource resets or unrelated held-map churn may invalidate an image. An alternate drawing primitive alone would not fix ownership.

**Request.** Provide mod-owned, bounded image handles with region updates, eviction notifications and a resource-generation lifetime. Supply the same frame's viewport, interpolated camera, projection and clip stack. Check holding a real map through minimap and fullscreen map updates and an intervening F3+T.

### W03 · Stable world identity and fullscreen map input — confirmed dependence, collision risk suspected

**Affected.** World and dimension separation, waypoint storage, map hotkeys, panel navigation and mouse capture. See `game/native_hooks/input_key.rs::native_input_key`, `game/native_hooks/base.rs` screen callbacks, `game/world/world_session.rs::title_action`, and the `atlas_*` index entries.

**Evidence.** No single identity used by this integration stays available across the local icon capture, title transition, remote session and map overlay. A display name or host string can change independently of a world. Overlay drawing, keys, characters, drag, wheel and release are delivered separately.

**Workaround and risk.** **Mod** `src/atlas/bridge.rs::world_key` uses the local save folder when available, the retained local key or integrated world name, and the normalized remote address for servers. The map tracks dimension separately. Modal input uses the native pre-hooks. A renamed folder, replaced world, proxy hosting multiple worlds at one address or lost focus may select stale data. These are risk cases, not observed save corruption.

**Request.** Provide an opaque local world ID, client session identity, server-approved optional remote world discriminator and dimension key with explicit invalidation. Add a fullscreen in-world screen lifetime with input capture, cancellation and safe focus restoration. Avoid putting account identifiers or server addresses in user-visible filenames.

### W04 · Favorites in filtered world and server rows — confirmed

**Affected.** Cherished Worlds, star controls, selection and confirmation. See `client/title.rs::{list_worlds,world_list,world_row_at,select_world_at}`, `game/native_hooks/shared.rs::decide_screen` and `vocab/hooks/screen_controls.rs`.

**Evidence.** The title UI owns the filtered row list and scroll offset. The exposed selection hit test changes selection. Top-level screen controls do not supply a read-only, clipped rectangle and stable identity for each visible world and server row. The displayed row index can change after a search or a sort.

**Workaround and risk.** **Mod** `src/world_lists.rs::{request,scroll,tick}` obtains the visible boundary using native hit testing and restores selection. `src/world_menu.rs` draws the stars and stores favorites separately using folder or server keys. A new row height, filtering rule, side effect on selection or renamed entry can offset a star or orphan a favorite.

**Request.** Publish visible-row descriptors after filtering, with stable IDs, clipped bounds, read-only hit tests and a supported slot for actions. Let a mod propose a stable pin sort without replacing list ownership. Verify a filtered, scrolled list and selection after renaming.

### W05 · Recoverable deletion with lock ownership — confirmed

**Affected.** Delete Worlds to Trash, favorite protection and the title list. See `client/title.rs::confirm_delete`, `client/title/world_management.rs::validate_world_folder`, `game/native_hooks/shared.rs::decide_screen` and `vocab/hooks/screen_opening.rs`.

**Evidence.** A screen transition does not hand out a validated, exclusive world operation or an alternate move-to-trash destination. By the time deletion is complete it is too late to preserve the contents. Windows can refuse folder renames while a session lock is open.

**Workaround and risk.** **Mod** `src/world_lists.rs::{move_world,trash}` rechecks the listed world and path, checks the lock, verifies a real sibling directory and uses a rename into `world-trash`. This is a local recovery folder. It deliberately does not copy then delete on failure. Cross-volume moves fail. There is a small check-to-move interval and OS lock behavior varies. No live saves were used to test this update.

**Request.** Add a cancellable delete request carrying a stable world handle, validation and lock ownership. Give the host a reversible same-volume move action, collision handling, undo metadata and explicit failure result. Refresh the list only after success. Reject a busy, moved or symlinked target.

### W06 · Shared data-pack picker and reopening a world — confirmed

**Affected.** Simple Datapacks. See `vocab/hooks/add_pack_finders.rs`, `data_pack_files.rs`, `game/modding/pack_finders/mod.rs::data_packs` and `game/world/world_session.rs::title_action`.

**Evidence.** Extra repository sources and data-table contribution exist. A selection in the create-world UI must resolve to the same source when opening an existing world. Discovery of resource overlays and data overlays follows different metadata. A folder full of unrelated ZIPs is not a valid list of data packs. Ordinary file-prefixed entries can be auto-enabled.

**Workaround and risk.** **Mod** `src/shared_packs.rs::{folders,available,add,list}` reuses the pack browser, checks for a data namespace, evaluates overlays using the data pack format, gives sources separate IDs and supplies them to picker and repository. Moving an external file, duplicate names, a changed prefix convention or provider order can cause missing or different data on reopen.

**Request.** Offer one registered opt-in data-pack provider used by both picker and loader, with stable source IDs, display metadata, validation, priority, missing-file recovery and a supported copy-into-world option. Test an unrelated ZIP, disabled pack, overlay and reopening after restart.

### W07 · Returning to title before a save finishes — confirmed

**Affected.** FastQuit. See `game/network/remote/connection.rs::leave_server_with`, `game/world/saving.rs::{begin_closing_save,poll_closing_save}`, `game/world/world_session.rs::title_action`, `vocab/hooks/closing_save_screen_draw.rs` and `level_save.rs`.

**Evidence.** A closing-screen override changes what is drawn. A server level-save event reports a dimension being saved, including autosaves. Neither provides ownership of the integrated server's completion, lock, error propagation and mandatory join before shutdown or another world opens.

**Workaround and risk.** **Mod** `src/fast_quit.rs::{leave,poll,wait}` retains the integrated server owner, lets it finish on its existing thread, restores ownership on failed leave and waits at the next play/quit boundary. It never treats a visible title as proof of a completed write. The implementation assumes a single closing owner per thread. New shutdown routes, an emergency save, a second world window or process termination can defeat that assumption. Version 2 passes the result of Integrated::stop into worlds::finished and queues a native ModToast after a successful join. An aborted leave or a failed save cannot produce the success notification. A process exit may have no next frame in which to show a notification.

**Request.** Expose a host-owned closing job and completion handle with progress, error, retry, world identity and a host-enforced join before conflicting operations or exit. Include an option to return to title during the job without relinquishing save safety.

### W08 · Statistics and advancement presentation — confirmed

**Affected.** Better Statistics Screen and Better Advancements. See `game/interface/stats_screen.rs::draw_stats`, `game/interface/advancements_screen.rs::{draw_advancements,advancements_mouse,adv_scroll_by,advancements_scroll}`, `vocab/hooks/player_stat_award.rs` and `player_advancement_done.rs`.

**Evidence.** A stat award or advancement completion is incremental and can be server-side. It does not convey the entire current client view, translated display names, visible tree, progress, server-selected tab, tooltip bounds or an editable camera. Replacing only the drawing would leave native mouse, pan and zoom operating in the old coordinate system.

**Workaround and risk.** **Mod** `src/stats_view.rs` uses Horizon's live statistics and a bounded, separate local JSON viewer. The maps of awarded statistics are sparse. To show zero values, 2.0 combines their keys with the live item and mob registries. The `stat_look` mixin modifies `self.cursor.pixel()` in `game/interface/mount_menu.rs::draw_mob_preview` only on the statistics screen to hold previews still. A native preview API with an explicit aim point would remove the dependency on that private expression. `src/advancement_tree.rs` uses Horizon's visible tree and native tab notifications while translating drawing and pointer actions together. File-schema changes, asynchronous updates, hidden nodes and new input paths can desynchronize the presentation. A local file view does not change server progress.

**Request.** Expose read-only client snapshots with revision, localization keys, progress and visibility. Supply an action for selecting a tab with the normal network notification, and allow a panel to own its camera, pointer transformation and tooltip layout. Honor server-hidden data.

### W09 · Remote chunk snapshots and eviction — confirmed host boundary

**Affected.** Bobby, local storage of previously received terrain and restoration outside a server’s current cache radius.

**Evidence.** Client chunk load and unload events do not hand out an owned, lit snapshot before eviction or offer a read-only terrain insertion API. `game/network/remote/level_state.rs::forget_remote_columns_body` and `game/world/world_update.rs::update_world` have access to the columns. The codec is in `client/save.rs::{encode_with,decode_lit}`. `crates/horizon-client-render/src/streaming.rs` owns the remote radius and insertion. The mod data service allows listing, reading and writing, without deleting individual files.

**Workaround and risk.** **Mod** `src/bobby/{bobby,bridge,cache,mod}.rs` passes bounded compressed snapshots between injected client code and mod storage. Keep server data authoritative and scope cached columns to connection, world and dimension. Cache entries can be stale until a fresh column arrives. A codec change may invalidate files. Empty regions can persist after pruning. The integration starts disabled.

**Request.** Provide versioned pre-eviction snapshots, server permission and world identity, a noninteractive visual cache layer with authoritative replacement and an atomic deletion operation within mod data.

## Remaining visual integrations and earlier native-only work

### R01 · Source of fire and its material — confirmed

**Affected.** Soul Fire'd on mobs, local and remote players, drops, projectiles, inventory preview and first-person flames. See `vocab/hooks/render_entity_flames_pre.rs`, `entity_leave_level.rs::living_incoming_damage`, `enchant_effect_v2.rs`, `game/interface/frame_geometry.rs`, `game/interface/perspective.rs::player_preview_quads_no_cull`, `game/items/projectile_spawned.rs::on_projectile_spawned` and the seven `blue_*` targets in the index.

**Evidence.** The flames pre-hook can cancel a given entity's flames. It does not select replacement UVs or preserve the ignition source throughout burning. Entity fire, first-person effects and inventory preview are drawn by different functions. A client's settings have no authority over another server's damage rules or enchantment registry.

**Workaround and risk.** **Mod** `src/soul.rs` remembers active entity IDs during play, clears extinguished entries, uses native damage and data-pack hooks on an authoritative host and selects visual replacements per draw path. It does not add save-format fields. Reconnecting, ID reuse, multiple dimensions and unsynchronized causes can lose or misattribute the visual. Server-side enchantment changes require a data reload and a supporting server.

**Request.** Attach an optional synchronized ignition cause and burn style to the entity state with lifecycle clearing and a namespaced flame-material choice shared by all presentations. Keep damage, enchantment resolution and synchronization server-owned.

### R02 · Particle context and emitter placement — confirmed adaptation

**Affected.** Visuality's ambient particles, weather effects, water, equipment and entity effects. See `vocab/hooks/block_animate_tick.rs`, `client_particle_added.rs`, `register_particle_providers.rs`, `game/interface/render_tick.rs::tick_particle_spawns` and `game/native_hooks/block_animate_tick.rs::fire_block_animate_picks`. Falling Leaves also uses the ambient block picks for leaves, wind and snow.

**Evidence.** The block event is per random display pick. The vector of picks is conditional on listeners. Registered particle implementations and a callback for already-created particles do not by themselves expose that batch with the client world and renderer context needed for terrain-aware orientation. The selected host exposes tags for biomes but no equivalent of Java’s villager type lookup in this event.

**Workaround and risk.** **Mod** `src/mixins/particle_picks.rs` requests a collection only when enabled and the particle setting permits it. `visual_effects.rs` feeds the one batch to `src/visuality.rs`, preserves other listeners and uses the existing particle budget, atlas, interpolation and Polytone surface alignment. Changes to sampling, listener registration or private particle layout can omit or duplicate effects. `src/leaves/mod.rs::snowy_at` uses the vanilla snow-fox biome tag as an approximation. It misses deep frozen ocean and pack changes to the tag may change the match. Client-only ambient particles do not imply a complete record of decay events on remote servers.

**Request.** Add an optional immutable display-pick batch with a world query interface, weather, local fluid surface and particle budget. Let providers request a surface-oriented sprite without reaching into another built-in particle type. Verify that particles set to minimal remain minimal. Supply local precipitation type, biome classification and the old block state or reason for a confirmed change.

### R03 · Conditional food model layering — confirmed scope boundary

**Affected.** Eating Animation, custom foods and resource-pack item definitions. See `vocab/hooks/item_model_property.rs`, `register_range_select_item_model_property.rs`, `game/native_hooks/item_model_property.rs::native_item_model_property` and `game/interface/item_draw.rs`.

**Evidence.** Namespaced model properties can be evaluated on an owned stack. They only run for a definition that references them. They do not attach an eating sequence to every arbitrary food model. A higher-priority pack may replace the item definition and never reference this property.

**Workaround and risk.** **Mod** `src/lib.rs::item_model_property`, category preferences in `src/features.rs` and staged assets cover the original 43 food definitions. The animation uses native consumption state and timing. New items, replacement models, multi-stage use or an overriding pack can need a matching definition. A missing drawing for a food outside that set is not evidence of a broken property hook.

**Request.** Expose an optional item-use presentation decorator after model resolution. Include the resolved model, remaining and total use time, hand, render context and stack identity. Allow a mod to abstain without overriding custom art.

### R04 · Dynamic light candidates — confirmed interception gap

**Affected.** Sodium Dynamic Lights. See `game/interface/dynamic_lights.rs::gather_dynamic_lights`, `vocab/hooks/light_emission.rs` and **mod** `src/mixins/light_filters.rs`.

**Evidence.** The dynamic block light-emission callback concerns a declared block and world light emission. The client renderer instead assembles temporary light candidates from held items, burning entities and other effects. A single native master option does not express independent source, underwater, TNT, creeper, range or intensity filters.

**Workaround and risk.** The existing mod filters a candidate iterator, adds allowed transient sources and calls native `dynamic_light::select_iter`. It defers to native collection when no custom filter is needed. This depends on the shape, meaning and ordering of the renderer's source records. A new source or selection rule could be skipped. No world-light propagation or engine changes were made.

**Request.** Add a bounded client candidate extension and filtering stage before native ranking. Include source kind, stable entity ID if present, position, intensity and water state. Let the host retain ranking, capping and upload.

### R05 · Per-type visibility and transitions between visibility policies — confirmed, historical

**Affected.** BBE, More Culling and selected Sodium-style controls. See `game/blocks/piston_carry_state.rs::live_block_entity_render`, `client/game.rs::start_scene_occlusion`, `game/world/world_update.rs::advance_chunk_streaming`, `vocab/hooks/block_entity_render_bounding_box.rs` and H01.

**Evidence.** A mod block entity can advertise its own draw bounds. That does not supply a per-type distance decision for every stock live block entity. Cave visibility and deferred streaming are distinct decisions. Changing only one can leave previously hidden meshes deferred. The scene hook is absent from the earlier manifests.

**Workaround and risk.** Existing **mod** `block_limits` gates the live draw decision by eye distance. `cave_visibility` wakes hidden meshes and `cave_defer` follows the same preference. Native mesh and occlusion logic remain in charge. These sites do not cover every static face, item frame, leaf, block animation or cache represented in the Java menus. A different upload path or changed visibility state machine could leave a mismatched policy.

**Request.** Expose stock block-entity eligibility with state, type, bounds, distance and default answer. Add a host-owned reversible visibility setting with cache invalidation and readiness reporting. Keep the normal path unchanged unless an extension is enabled.

### R06 · Pre-bake controls and partial Java renderer coverage — confirmed boundary, historical

**Affected.** The custom-client prototype versus the reduced standalone port, including Sodium Shadowy Path Blocks, parts of Sodium Extra, BBE and More Culling, and Panini resolution choices. See `game/interface/render_settings.rs::apply_settings`, `vocab/hooks/client_options.rs`, `register_face_sprite_pickers.rs`, `register_runtime_sprites.rs` and **mod** `src/catalog.rs`.

**Evidence.** A face sprite picker can change an eligible sprite on a worker. It cannot by itself change the face's lighting, depth, ambient occlusion or mesh classification. Supplying a static sprite is a different operation again. Native worker and renderer options have their own units and supported ranges. A Java menu label, a custom-client implementation or a saved preference is not a proof of a standalone effect.

**Workaround and risk.** Keep supported native settings and explicit mappings. The historical standalone release did not include the path-block shading port. The earlier plan limited optional Panini scaling to the native 100–200% range. The current `g.resolutionScale` control does not establish that a Panini projection ships. The range was a project decision. No new work on Sodium, optimization integrations or Distant Horizons is included here. Private renderer edits would be hard to port and could change visual quality.

**Request.** Publish a capability table for render options, including whether a setting is runtime, requires a rebuild or is unavailable. Where safe, expose a narrow immutable face-shading input and optional per-face override with an explicit section invalidation contract. Keep lighting, meshing and culling host-owned.

## Suspected gaps and outstanding verification

The following items describe uncertainties. Check for an existing supported route first. They are not prerequisites for shipping an unrelated fix.

S01 was the missing-mod warning. Source inspection moved it to H04. Actual loss in a particular world remains unverified.

### S02 · Client window identity and rollback of staged state — suspected

**Affected.** EMF/ETF rule tables, Atlas memory, mounted HUD, chat and motion when multiple views coexist or a reload fails. See `game/interface/client_reload/mod.rs::apply_client_reload`, `game/world/packs/mod.rs`, `game/native_hooks/shared.rs`, **mod** `src/entity_rules.rs::install`, `src/mount_hud.rs` and `src/motion.rs`.

**Evidence.** Some mod state is thread-local or process-wide, while Horizon resources and HUD passes belong to a window. A staged client listener supports commit or discard for its own state, as detailed in E06. An isolated discard test passed. Cross-window contamination and a host-level failure after atlas staging have not been demonstrated. A mod cache design flaw and host lifecycle coverage must be evaluated separately.

**Workaround and risk.** The mod bounds caches, checks entity identity and resets state on known lifecycle transitions. Thread reuse, a failed prepare and a later successful publication could still mismatch a state snapshot and the screen consuming it.

**Request and check.** Identify a supported opaque view/session token and a last-successful resource generation. If unavailable, attach both to load, apply, abort, close and draw events. Simulate one failed staged reload and verify the previous generation stays in use. Check two independent views without real saves.

## Resolved investigations

### S03 · Alt input in the control client — historical, resolved on the pinned SDK

**Affected.** Shulker Box Tooltip full preview and synthetic modifier checks. See `crates/horizon-ctl/src/main.rs`, `game/runtime/control.rs::key_code`, `crates/horizon-client-input/src/keybinds.rs::{KEYS,key_code}` and `game/blocks/stations/tooltip.rs::draw_item_tooltip`.

**Evidence.** An older December 29 test mapped Shift to Alt in a temporary fixture. The short control aliases omit Alt. The December 30 parser first checks the game's full key names, which cover both Alt keys. The 1.1.1 disposable survival fixture used `key key.keyboard.left.alt down` on a filled shulker and then `key key.keyboard.left.alt up`. Its screenshots showed the hint change to the full grid with the three stacks in their assigned cells. No replacement key mapping is needed in the shipped package.

**Workaround and risk.** Use full key names. A remapped key tests the drawing code only. An injected chord still does not test operating-system focus, hardware rollover or keyboard layout.

**Request and check.** Document the long-name syntax alongside short names and add a supported-key listing or a diagnostic for unknown aliases. No new gameplay hook is needed for this case.

### S04 · A generic loader warning can accompany working Fusion connections — confirmed diagnostic, remaining model coverage uncertain

**Affected.** Fusion connecting packs, their authors and anyone diagnosing a pack reload. A loader warning alone is insufficient evidence that the connection renderer failed.

**Evidence.** `crates/horizon-assets/src/resolve.rs::resolve_chain` reports an unknown loader for a `fusion:model` block inheriting `minecraft:block/cube_all`. Separately, `optifine/fusion/model.rs::ModelType::of` and `crates/horizon-client-render/src/fusion.rs::FusionTextures::load` read the connecting declaration and use the associated texture metadata. The isolated lapis row displayed distinct left, middle and right tiles despite the warning. With Fusion off the original sheet appeared.

**Workaround and risk.** Preserve the model, loader and warning. Verify the actual tiles. Suppressing the message or stripping the loader can hide unsupported custom geometry or break an independent renderer. The simple inherited cube test makes no claim about other geometry.

**Request and check.** Have a specialized loader declare which parts it consumes. Report the exact fallback, for example that ordinary elements were resolved, connections were handled and custom geometry was unavailable. Test both a known connecting cube and a genuinely unknown model loader.

## Native target index

These are working call sites used by the standalone mod. Each file is in the pinned Horizon checkout. The selector, binding and ordinal in **mod** `horizon-mod.toml` are part of the compatibility contract. Names in the first column are local mixin IDs. A row documents the current attachment point and does not by itself indicate a defect.

| Mod mixin | Current upstream file and line | Target | Injection and selection | Mod source |
| --- | --- | --- | --- | --- |
| `controls` | `crates/horizon-client/src/game.rs:9146` | `render_frame` | `HEAD` | `src/mixins/controls.rs` |
| `menu_overlay` | `crates/horizon-client/src/game.rs:9146` | `render_frame` | `AFTER_CALL self.render_with [ordinal 0]` | `src/mixins/overlay.rs` |
| `layer_body` | `crates/horizon-client/src/game/network/remote/skins.rs:216` | `skin_3d_model_body` | `HEAD` | `src/mixins/skin.rs` |
| `sleeve` | `crates/horizon-client/src/game/interface/frame_geometry.rs:170` | `first_person_arm` | `BEFORE_CALL horizon_client::mobs::render_model [ordinal 0]` | `src/mixins/sleeve.rs` |
| `animatica` | `crates/horizon-client/src/game/interface/client_reload/runtime_sprites.rs:18` | `stage_runtime_sprites` | `HEAD` | `src/mixins/animatica.rs` |
| `ease_start` | `crates/horizon-client/src/game/native_hooks/shared.rs:1375` | `screen_render_begin` | `HEAD` | `src/mixins/ease_start.rs` |
| `ease_finish` | `crates/horizon-client/src/game/native_hooks/shared.rs:1390` | `screen_render_end` | `AFTER_CALL self.native_screen_render_post [ordinal 0]` | `src/mixins/ease_finish.rs` |
| `message_start` | `crates/horizon-client/src/game/interface/chat.rs:2075` | `draw_chat` | `BEFORE_CALL self.ui.chat.draw_at [ordinal 0]` | `src/mixins/message_start.rs` |
| `message_finish` | `crates/horizon-client/src/game/interface/chat.rs:2075` | `draw_chat` | `AFTER_CALL self.ui.chat.draw_at [ordinal 0]` | `src/mixins/message_finish.rs` |
| `chat_input_start` | `crates/horizon-client/src/game/interface/chat.rs:2198` | `draw_chat_screen` | `BEFORE_CALL horizon_client::screen_draw::paint [ordinal 0] [require 2]` | `src/mixins/chat_input_start.rs` |
| `chat_input_finish` | `crates/horizon-client/src/game/interface/chat.rs:2198` | `draw_chat_screen` | `AFTER_CALL horizon_client::screen_draw::paint [ordinal 0] [require 2]` | `src/mixins/chat_input_finish.rs` |
| `name_icons` | `crates/horizon-client-render/src/chat.rs:787` | `add_lines` | `MODIFY_EXPRESSION_VALUE self.message_text(message) [ordinal 0]` | `src/mixins/name_icons.rs` |
| `swap_icon` | `crates/horizon-client/src/game/interface/inventory_slots.rs:25` | `draw_item_icon` | `HEAD` | `src/mixins/swap_icon.rs` |
| `swap_count` | `crates/horizon-client/src/game/interface/inventory_slots.rs:126` | `draw_item_decorations` | `AFTER_CALL self.native_item_decorations [ordinal 0]` | `src/mixins/swap_count.rs` |
| `box_tooltip` | `crates/horizon-client/src/game/blocks/stations/tooltip.rs:238` | `draw_item_tooltip` | `HEAD` | `src/mixins/box_tooltip.rs` |
| `particle_picks` | `crates/horizon-client/src/game/interface/render_tick.rs:766` | `tick_particle_spawns` | `BEFORE_CALL animate_tick [ordinal 0]` | `src/mixins/particle_picks.rs` |
| `visual_effects` | `crates/horizon-client/src/game/native_hooks/block_animate_tick.rs:18` | `fire_block_animate_picks` | `HEAD` | `src/mixins/visual_effects.rs` |
| `list_wheel` | `crates/horizon-client/src/game/native_hooks/base.rs:1367` | `native_screen_mouse_scrolled_pre` | `AFTER_CALL self.fire_screen_mouse_scrolled_pre [ordinal 0]` | `src/mixins/list_wheel.rs` |
| `hotbar_outline` | `crates/horizon-client/src/game/native_hooks/base.rs:751` | `native_gui_layer_post` | `HEAD` | `src/mixins/hotbar_outline.rs` |
| `grass_change` | `crates/horizon-client/src/game/interface/render_settings.rs:191` | `apply_settings` | `MODIFY_EXPRESSION_VALUE s.better_grass_mode() [ordinal 0]` | `src/mixins/grass_change.rs` |
| `grass_apply` | `crates/horizon-client/src/game/interface/render_settings.rs:191` | `apply_settings` | `MODIFY_EXPRESSION_VALUE self.settings.better_grass_mode() [ordinal 0]` | `src/mixins/grass_apply.rs` |
| `reset_mouse` | `crates/horizon-client/src/game/interface/options.rs:451` | `options_mouse` | `HEAD` | `src/mixins/reset_mouse.rs` |
| `reset_key` | `crates/horizon-client/src/game/interface/options.rs:505` | `options_key` | `HEAD` | `src/mixins/reset_key.rs` |
| `pause_row` | `crates/horizon-client/src/game/interface/screens.rs:410` | `pause_layout_for` | `MODIFY_EXPRESSION_VALUE pause_icons(w, h, inputs.links, inputs.additions, &inputs.rows,) [ordinal 0]` | `src/mixins/pause_row.rs` |
| `effect_hud` | `crates/horizon-client/src/game/items/potions.rs:3302` | `draw_effect_icons` | `AFTER_CALL hud_layout::paint [ordinal 0]` | `src/mixins/effect_hud.rs` |
| `effect_inventory` | `crates/horizon-client/src/game/items/potions.rs:3318` | `draw_inventory_effects` | `HEAD` | `src/mixins/effect_inventory.rs` |
| `history_default` | `crates/horizon-client-render/src/chat.rs:736` | `push_message` | `HEAD` | `src/mixins/history_default.rs` |
| `inventory_movement` | `crates/horizon-client/src/game/native_hooks/movement_input.rs:15` | `mod_movement_keys` | `HEAD` | `src/mixins/inventory_movement.rs` |
| `inventory_background` | `crates/horizon-client/src/game/interface/screen_backgrounds.rs:133` | `render_transparent_background` | `HEAD` | `src/mixins/inventory_background.rs` |
| `world_removal` | `crates/horizon-client/src/game/native_hooks/shared.rs:280` | `decide_screen` | `HEAD` | `src/mixins/world_removal.rs` |
| `shared_repository` | `crates/horizon-client/src/game/modding/pack_finders/mod.rs:158` | `data_packs` | `RETURN` | `src/mixins/shared_repository.rs` |
| `shared_picker` | `crates/horizon-client/src/game/world/world_session.rs:37` | `title_action` | `MODIFY_ARG self.ui.options.open_data_packs [ordinal 0]` | `src/mixins/shared_picker.rs` |
| `save_in_background` | `crates/horizon-client/src/game/world/saving.rs:453` | `poll_closing_save` | `HEAD` | `src/mixins/save_in_background.rs` |
| `saving_singleplayer` | `crates/horizon-client/src/game/network/remote/connection.rs:919` | `leave_server_with` | `MODIFY_VARIABLE single_player LOAD [ordinal 0] [require 3]` | `src/mixins/saving_singleplayer.rs` |
| `wait_before_quit` | `crates/horizon-client/src/game/world/saving.rs:320` | `begin_closing_save` | `HEAD` | `src/mixins/wait_before_quit.rs` |
| `wait_before_play` | `crates/horizon-client/src/game/world/world_session.rs:37` | `title_action` | `HEAD` | `src/mixins/wait_before_play.rs` |
| `recipe_position` | `crates/horizon-client/src/game/interface/advancements/mod.rs:3474` | `draw_toasts` | `MODIFY_ARG self.draw_toast [ordinal 0]` | `src/mixins/recipe_position.rs` |
| `advancement_card` | `crates/horizon-client/src/game/interface/advancements/mod.rs:3552` | `draw_toast` | `HEAD` | `src/mixins/advancement_card.rs` |
| `advancement_chime` | `crates/horizon-client/src/game/interface/advancements/mod.rs:3541` | `add_advancement_toast` | `MODIFY_EXPRESSION_VALUE self.add_toast(kind, &mut toast.title, &mut toast.description) [ordinal 0]` | `src/mixins/advancement_chime.rs` |
| `stat_look` | `crates/horizon-client/src/game/interface/mount_menu.rs:703` | `draw_mob_preview` | `MODIFY_EXPRESSION_VALUE self.cursor.pixel() [ordinal 0]` | `src/mixins/stat_look.rs` |
| `stat_panel` | `crates/horizon-client/src/game/interface/stats_screen.rs:431` | `draw_stats` | `HEAD` | `src/mixins/stat_panel.rs` |
| `advancement_tree` | `crates/horizon-client/src/game/interface/advancements_screen.rs:353` | `draw_advancements` | `HEAD` | `src/mixins/advancement_tree.rs` |
| `tree_mouse` | `crates/horizon-client/src/game/interface/advancements_screen.rs:792` | `advancements_mouse` | `HEAD` | `src/mixins/tree_mouse.rs` |
| `tree_drag` | `crates/horizon-client/src/game/interface/advancements_screen.rs:292` | `adv_scroll_by` | `HEAD` | `src/mixins/tree_drag.rs` |
| `tree_zoom` | `crates/horizon-client/src/game/interface/advancements_screen.rs:854` | `advancements_scroll` | `HEAD` | `src/mixins/tree_zoom.rs` |
| `blue_mob` | `crates/horizon-client/src/game/interface/frame_geometry.rs:735` | `mob_flame_geometry` | `WRAP_OPERATION horizon_client::fire_render::flames [ordinal 0]` | `src/mixins/blue_mob.rs` |
| `blue_player` | `crates/horizon-client/src/game/interface/frame_geometry.rs:785` | `own_player_flame_geometry` | `WRAP_OPERATION horizon_client::fire_render::flames [ordinal 0]` | `src/mixins/blue_player.rs` |
| `blue_drop` | `crates/horizon-client/src/game/interface/item_draw.rs:1017` | `dropped_item_flames` | `WRAP_OPERATION horizon_client::fire_render::flames [ordinal 0]` | `src/mixins/blue_drop.rs` |
| `blue_preview` | `crates/horizon-client/src/game/interface/perspective.rs:2081` | `player_preview_quads_no_cull` | `WRAP_OPERATION horizon_client::fire_render::flames [ordinal 0]` | `src/mixins/blue_preview.rs` |
| `blue_screen` | `crates/horizon-client-render/src/screen_effects.rs:244` | `build` | `MODIFY_EXPRESSION_VALUE sprite("block/fire_1") [ordinal 0]` | `src/mixins/blue_screen.rs` |
| `blue_projectile0` | `crates/horizon-client/src/game/mobs/creatures/mod.rs:485` | `flame_geometry` | `MODIFY_EXPRESSION_VALUE atlas.sprites.get("block/fire_0").copied() [ordinal 0]` | `src/mixins/blue_projectile0.rs` |
| `blue_projectile1` | `crates/horizon-client/src/game/mobs/creatures/mod.rs:485` | `flame_geometry` | `MODIFY_EXPRESSION_VALUE atlas.sprites.get("block/fire_1").copied() [ordinal 0]` | `src/mixins/blue_projectile1.rs` |
| `soul_bow` | `crates/horizon-client/src/game/items/projectile_spawned.rs:141` | `on_projectile_spawned` | `HEAD` | `src/mixins/soul_bow.rs` |
| `light_filters` | `crates/horizon-client/src/game/interface/dynamic_lights.rs:116` | `gather_dynamic_lights` | `HEAD` | `src/mixins/light_filters.rs` |
| `readable_debug` | `crates/horizon-client/src/game/interface/debug_keys.rs:379` | `draw_debug_overlay_under` | `HEAD` | `src/mixins/readable_debug.rs` |
| `f3_key` | `crates/horizon-client/src/game/interface/debug_keys.rs:130` | `debug_key` | `HEAD` | `src/mixins/f3_key.rs` |
| `f3_crosshair` | `crates/horizon-client/src/game/interface/debug_keys.rs:711` | `debug_crosshair` | `HEAD` | `src/mixins/f3_crosshair.rs` |
| `f3_bossbar` | `crates/horizon-client/src/game/mobs/dragon.rs:4287` | `draw_boss_bars` | `HEAD` | `src/mixins/f3_bossbar.rs` |
| `f3_sidebar` | `crates/horizon-client/src/game/interface/scoreboard/mod.rs:1094` | `draw_scoreboard` | `HEAD` | `src/mixins/f3_sidebar.rs` |
| `block_limits` | `crates/horizon-client/src/game/blocks/piston_carry_state.rs:89` | `live_block_entity_render` | `HEAD` | `src/mixins/block_limits.rs` |
| `cave_visibility` | `crates/horizon-client/src/game.rs:9759` | `start_scene_occlusion` | `HEAD` | `src/mixins/cave_visibility.rs` |
| `cave_defer` | `crates/horizon-client/src/game/world/world_update.rs:510` | `advance_chunk_streaming` | `MODIFY_EXPRESSION_VALUE self.cave_culling_decides() [ordinal 0]` | `src/mixins/cave_defer.rs` |
| `debug_sample` | `crates/horizon-client/src/game/interface/debug_lines.rs:705` | `server_debug_lines` | `HEAD` | `src/mixins/debug_sample.rs` |
| `atlas_key` | `crates/horizon-client/src/game/native_hooks/input_key.rs:4` | `native_input_key` | `HEAD` | `src/atlas/key.rs` |
| `atlas_hud` | `crates/horizon-client/src/game/native_hooks/render_gui_post.rs:5` | `native_render_gui_post` | `HEAD` | `src/atlas/hud.rs` |
| `atlas_screen` | `crates/horizon-client/src/game/native_hooks/base.rs:1261` | `native_screen_render_post` | `HEAD` | `src/atlas/screen.rs` |
| `atlas_mouse` | `crates/horizon-client/src/game/native_hooks/base.rs:1282` | `native_screen_mouse_button_pressed_pre` | `HEAD` | `src/atlas/mouse.rs` |
| `atlas_release` | `crates/horizon-client/src/game/native_hooks/base.rs:1310` | `native_screen_mouse_button_released_pre` | `HEAD` | `src/atlas/release.rs` |
| `atlas_drag` | `crates/horizon-client/src/game/native_hooks/base.rs:1331` | `native_screen_mouse_dragged_pre` | `HEAD` | `src/atlas/drag.rs` |
| `atlas_scroll` | `crates/horizon-client/src/game/native_hooks/base.rs:1367` | `native_screen_mouse_scrolled_pre` | `HEAD` | `src/atlas/scroll.rs` |
| `atlas_keys` | `crates/horizon-client/src/game/native_hooks/base.rs:1398` | `native_screen_key_pressed_pre` | `HEAD` | `src/atlas/keys.rs` |
| `atlas_chars` | `crates/horizon-client/src/game/native_hooks/base.rs:1440` | `native_screen_char_typed_pre` | `HEAD` | `src/atlas/chars.rs` |
| `atlas_camera` | `crates/horizon-client/src/game/native_hooks/shared.rs:4732` | `native_camera_pose_now` | `RETURN` | `src/atlas/camera.rs` |
| `mount_message` | `crates/horizon-client/src/game/native_hooks/base.rs:724` | `native_gui_layer_pre` | `HEAD` | `src/mixins/mount_message.rs` |
| `swing_observe` | `crates/horizon-client/src/game/world/far_terrain_edits.rs:4` | `observe_light_edits` | `HEAD` | `src/mixins/swing_observe.rs` |
| `swing_stream` | `crates/horizon-client/src/game/world/world_update.rs:399` | `update_world` | `MODIFY_EXPRESSION_VALUE self.advance_chunk_streaming() [ordinal 0]` | `src/mixins/swing_stream.rs` |
| `swing_immediate` | `crates/horizon-client/src/game/world/world_update.rs:1233` | `flush_immediate_meshes` | `MODIFY_EXPRESSION_VALUE self.streaming.mesh_immediate(&mut self.world, mode, &nearby) [ordinal 0]` | `src/mixins/swing_immediate.rs` |
| `swing_draw` | `crates/horizon-client/src/game/blocks/moving_pistons.rs:9` | `moving_piston_geometry` | `HEAD` | `src/mixins/swing_draw.rs` |
| `entity_rule_matches` | `crates/horizon-client/src/game/interface/random_textures.rs:12` | `tick_random_textures` | `MODIFY_EXPRESSION_VALUE m.random_textures.due(&textures, id) [ordinal 0]` | `src/mixins/entity_rule_matches.rs` |
| `local_entity_flags` | `crates/horizon-client/src/game/network/lan/mob_states.rs:76` | `state` | `HEAD` | `src/mixins/local_entity_flags.rs` |
| `freecam_turn` | `crates/horizon-client/src/game/interface/perspective.rs:806` | `turn_player` | `HEAD` | `src/freecam/turn.rs` |
| `bobby_forget` | `crates/horizon-client/src/game/network/remote/level_state.rs:478` | `forget_remote_columns_body` | `HEAD` | `src/bobby/forget.rs` |
| `bobby_update` | `crates/horizon-client/src/game/world/world_update.rs:399` | `update_world` | `HEAD` | `src/bobby/update.rs` |
| `zoomify_fov_zoom` | `crates/horizon-client/src/game/interface/fov.rs:263` | `fov_degrees` | `MODIFY_EXPRESSION_VALUE self.zoomed_fov_degrees(fov) [ordinal 0]` | `src/zoomify/fov_zoom.rs` |
| `zoomify_hud_fov_zoom` | `crates/horizon-client/src/game/interface/fov.rs:314` | `hud_fov_degrees` | `RETURN` | `src/zoomify/hud_fov_zoom.rs` |
| `zoomify_view_bobbing` | `crates/horizon-client/src/game/interface/fov.rs:333` | `bob_matrix` | `MODIFY_EXPRESSION_VALUE self.avatar.interpolated_bob(partial) [ordinal 0]` | `src/zoomify/view_bobbing.rs` |
| `zoomify_fov_modifier` | `crates/horizon-client/src/game/interface/extras.rs:189` | `zoomed_fov_target` | `RETURN` | `src/zoomify/fov_modifier.rs` |
| `zoomify_facts` | `crates/horizon-client/src/game/interface/fov.rs:154` | `tick_fov` | `HEAD` | `src/zoomify/facts.rs` |
| `zoomify_overlay_scope` | `crates/horizon-client/src/game/interface/render_tick.rs:416` | `screen_quads` | `MODIFY_EXPRESSION_VALUE self.scoping() [ordinal 0]` | `src/zoomify/overlay_scope.rs` |
| `zoomify_hud_scope` | `crates/horizon-client/src/game/interface/fov.rs:423` | `advance_spyglass` | `MODIFY_EXPRESSION_VALUE self.scoping() [ordinal 0]` | `src/zoomify/hud_scope.rs` |
| `zoomify_camera_overlays` | `crates/horizon-client/src/game/interface/render_tick.rs:354` | `ask_camera_overlay` | `HEAD` | `src/zoomify/camera_overlays.rs` |
| `zoomify_look_time` | `crates/horizon-client/src/game/interface/pointer_capture.rs:26` | `apply_mouse_look` | `MODIFY_ARG self.mouse.handle_accumulated_movement [ordinal 0]` | `src/zoomify/look_time.rs` |
| `zoomify_look_options` | `crates/horizon-client/src/game/interface/pointer_capture.rs:26` | `apply_mouse_look` | `MODIFY_ARG self.mouse.handle_accumulated_movement [ordinal 0]` | `src/zoomify/look_options.rs` |
| `zoomify_scroll_zoom` | `crates/horizon-client/src/game/interface/play_input.rs:545` | `hotbar_scroll_canceled` | `RETURN` | `src/zoomify/scroll_zoom.rs` |
| `zoomify_sound_use_spyglass` | `crates/horizon-client/src/game/interface/fov.rs:401` | `use_spyglass` | `BEFORE_CALL self.audio.play [ordinal 0]` | `src/zoomify/sound_use_spyglass.rs` |
| `zoomify_sound_stop_spyglass` | `crates/horizon-client/src/game/interface/fov.rs:413` | `stop_spyglass` | `BEFORE_CALL self.audio.play [ordinal 0]` | `src/zoomify/sound_stop_spyglass.rs` |
| `zoomify_hud_layers` | `crates/horizon-client/src/game/interface/hud.rs:135` | `hud_layers_into` | `MODIFY_VARIABLE show_hud STORE [ordinal 0]` | `src/zoomify/hud_layers.rs` |
| `zoomify_sleep_overlay` | `crates/horizon-client/src/game/interface/hud.rs:135` | `hud_layers_into` | `MODIFY_EXPRESSION_VALUE hud_overlays::sleep_overlay(wi, hi, self.sleep_timer as i32) [ordinal 0]` | `src/zoomify/sleep_overlay.rs` |
| `zoomify_toasts` | `crates/horizon-client/src/game/interface/hud.rs:135` | `hud_layers_into` | `MODIFY_ARG self.draw_every_toast [ordinal 0]` | `src/zoomify/toasts.rs` |
| `zoomify_close_config_screen` | `crates/horizon-client/src/game/native_hooks/shared.rs:3135` | `close_mod_screen` | `HEAD` | `src/zoomify/close_config_screen.rs` |
| `flowing_beginn` | `crates/horizon-client/src/game/interface/perspective.rs:1682` | `player_cape_geometry` | `HEAD` | `src/flowing/beginn.rs` |
| `flowing_umhang` | `crates/horizon-client/src/game/interface/perspective.rs:1682` | `player_cape_geometry` | `RETURN` | `src/flowing/umhang.rs` |
| `capes_after_skin_upload` | `crates/horizon-client/src/game/network/remote/mod.rs:1470` | `update_remote_skins` | `RETURN` | `src/capes/after_skins.rs` |
