//! Built-in client mod (`appleskin`): AppleSkin 26.3 for Fabric, ported to Horizon's typed mod
//! API.
//!
//! AppleSkin shows what a player's hunger bar does not: the food and saturation a held food
//! would restore (`hud`), the same values in an item's tooltip (`tooltip`), the player's own
//! saturation on the hunger bar and the exhaustion that eats it, an estimate of the health
//! food's natural regeneration would bring back, and a line in the F3 overlay (`debug`). It
//! also sends the saturation and exhaustion vanilla never syncs to its own client half
//! (`sync`).
//!
//! What the port keeps from the original: the same overlays from the same inputs, with the
//! same geometry, the same flash cycle, the same icon jitter (AppleSkin's `LegacyRandom`
//! copy is `random`), the same sprite sheet and the same option names, keys and defaults
//! (`settings`). What it changes is only the plumbing:
//!
//! * AppleSkin mixins into `Hud.extractFood`/`extractHearts` and draws over the rows vanilla
//!   laid out. Horizon has no per-row hook and its `health_hud` hook replaces the complete
//!   row list, so the port answers `health_hud` with nothing (Horizon keeps drawing armour,
//!   hearts, food and air) and takes the inputs it is handed. The overlays are translucent
//!   and additive in AppleSkin too, so they draw around the same layer: the exhaustion
//!   underlay in `gui_layer_pre` for `minecraft:player_health` (behind the hunger icons, as
//!   AppleSkin's `HEAD` injection draws it), everything else in `gui_layer_post` (as its
//!   `RETURN` injections do).
//! * AppleSkin appends a `ClientTooltipComponent` to the tooltip lines; the port answers
//!   `tooltip_component` with the component's size and draws it in `tooltip_component_draw`.
//! * AppleSkin writes the values it receives from its server half into the client's
//!   `FoodData`. A mod cannot write another object's food data here, so the port keeps them
//!   beside the HUD state and reads them in place of the client's copies. The overlays show
//!   the same numbers; a *mod* reading the player's food data itself still sees the client's.
//! * The F3 line joins vanilla's `Memory` group: Horizon's debug entries pick a vanilla
//!   group, where AppleSkin opens a section of its own (`appleskin:debug_info`).
//!
//! Not ported: the REI/JEI plugins, the ModMenu/cloth-config screen and the Fabric
//! entrypoints, none of which exist here. Instructions are in `docs/appleskin.md`.
//!
//! Deliberate divergences, each explained where it is made and again in `docs/appleskin.md`:
//! the peaceful gate of the estimated-health overlay stays open, because the mod API has no
//! client-side difficulty read; and the overlays do not consult a level's
//! `show_food_while_riding` decision, which nothing sets by default.

#![forbid(unsafe_code)]

pub mod debug;
pub mod food;
pub mod hud;
pub mod random;
pub mod settings;
pub mod sync;
pub mod tooltip;

use mod_api::{
    ClientHost, ClientTickPostEvent, DebugEntry, DebugEntryLinesEvent, DebugGroup, Flow, GuiDraw,
    GuiLayerPostEvent, GuiLayerPreEvent, Hand, HealthHudEvent, Hooks, HostSide, Identifier,
    ModEntry, PlayerLoggedInEvent, PlayerTickPostEvent, Registrar, RegisterDebugEntriesEvent,
    RegisterRuntimeSpritesEvent, RegistrationContext, RuntimeSprite, ServerHost, Side,
    TextureAtlas, TooltipComponentDrawEvent, TooltipComponentEvent,
};
use std::sync::{Arc, Mutex, MutexGuard};

/// Embedded manifest for `appleskin`.
pub const MANIFEST_TOML: &str = include_str!("../horizon-mod.toml");

/// Static built-in identity descriptor for `horizon-mod-host`.
pub const BUILT: mod_api::__private::native::BuiltMod = mod_api::__private::native::BuiltMod {
    id: settings::MOD_ID,
    version: "0.1.0",
    side: Side::Client,
};

/// AppleSkin's icon sheet, byte for byte as it ships (Unlicense): the saturation arcs and
/// the exhaustion bar.
const ICONS_PNG: &[u8] = include_bytes!("../assets/appleskin/textures/gui/icons.png");
/// The tinted border of a tooltip hunger icon, as it ships.
const TOOLTIP_HUNGER_OUTLINE_PNG: &[u8] =
    include_bytes!("../assets/appleskin/textures/gui/tooltip_hunger_outline.png");

/// Construct the `ModEntry` for `appleskin`.
pub fn entry() -> ModEntry {
    ModEntry::new(settings::MOD_ID, Box::new(AppleSkin::default()))
}

/// Everything the mod remembers between hooks.
#[derive(Default)]
pub(crate) struct State {
    /// The overlays' state: the flash, the icon offsets and what the server synced.
    hud: hud::HudState,
    /// The server half's last values, per player.
    server: sync::ServerSync,
    /// The three channels, once `register` handed them out.
    payloads: Option<sync::SyncPayloads>,
    /// This frame's status-row inputs, from `health_hud`; `gui_layer_pre`/`_post` draw with
    /// them, and the same layer's `gui_layer_post` clears them.
    frame: Option<hud::Frame>,
}

/// The mod: one shared state, because the client half's payload handlers and the hooks both
/// touch it.
#[derive(Default)]
pub struct AppleSkin {
    state: Arc<Mutex<State>>,
}

impl AppleSkin {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

#[mod_api::horizon_mod]
impl Hooks for AppleSkin {
    fn register(&self, reg: &mut dyn Registrar, _cx: &RegistrationContext) {
        settings::register(reg);
        let payloads = sync::register(reg, Arc::clone(&self.state));
        self.lock().payloads = payloads;
    }

    /// AppleSkin ships `textures/icons.png` and `gui/sprites/tooltip_hunger_outline.png` in
    /// its jar and loads them from `assets/appleskin/`; a Horizon mod hands the PNG bytes
    /// over instead, and they land in the GUI atlas under the same ids.
    fn register_runtime_sprites(
        &self,
        _cx: &RegistrationContext,
        event: &mut RegisterRuntimeSpritesEvent<'_>,
    ) {
        for (id, png) in [
            (hud::MOD_ICONS, ICONS_PNG),
            (hud::TOOLTIP_HUNGER_OUTLINE, TOOLTIP_HUNGER_OUTLINE_PNG),
        ] {
            let Ok(id) = Identifier::parse(id) else {
                debug_assert!(false, "{id} is the mod's own sprite id");
                continue;
            };
            event.sprites.push(RuntimeSprite {
                atlas: TextureAtlas::Gui,
                id,
                png: png.to_vec(),
            });
        }
    }

    /// AppleSkin's `ClientTickEvents.END_CLIENT_TICK` handler: the flash advances whether or
    /// not the HUD shows it.
    fn client_tick_post(&self, host: &mut dyn ClientHost, _: &mut ClientTickPostEvent) {
        let mut state = self.lock();
        state.hud.prefs = settings::read(host);
        state.hud.tick();
    }

    /// The row inputs, taken without replacing the rows. Whatever the rows were drawn from is
    /// what the overlays must match, so the port reads them here rather than guessing from
    /// the player: `tick` in particular is the counter the icons' jitter is seeded with.
    fn health_hud(
        &self,
        host: &mut dyn ClientHost,
        event: &mut HealthHudEvent<'_>,
    ) -> Option<Vec<GuiDraw>> {
        let inputs = event.inputs;
        // Vanilla's `Hud.extractFood` reads the hunger row's own exhaustion; it is not part
        // of the row inputs, so ask the player's food data, as AppleSkin's mixin does through
        // `getFoodData()`.
        let exhaustion = host
            .local_player()
            .and_then(|player| host.player_food(player))
            .map_or(0.0, |food| food.exhaustion);
        let mut state = self.lock();
        state.frame = Some(hud::Frame {
            tick: inputs.tick,
            health: inputs.health,
            max_health: inputs.max_health,
            absorption: inputs.absorption,
            food: inputs.food,
            saturation: inputs.saturation,
            exhaustion,
            hardcore: inputs.hardcore,
            vehicle_hearts: inputs.vehicle_hearts,
            // Vanilla's `showFood = vehicleHearts == 0`, unless a mod asks otherwise
            // (`HudStatusLayout.show_food_while_riding`, which nothing sets by default).
            show_food: inputs.vehicle_hearts == 0,
            // The hook fires only where the heart row draws: creative and spectator have no
            // hearts to overlay.
            can_hurt_player: true,
            // `shouldShowEstimatedHealth` hides the estimate on peaceful, where the player heals
            // without food. Vanilla's client learns the difficulty from
            // `ClientboundChangeDifficultyPacket`; the mod API has no client-side read of it
            // (the level's is a server read), so this gate stays open and the estimate can
            // appear where AppleSkin would hide it. `docs/appleskin.md` records it.
            peaceful: false,
            poison: inputs.kind == mod_api::client::hud_layout::HeartKind::Poisoned,
            wither: inputs.kind == mod_api::client::hud_layout::HeartKind::Withered,
            regeneration: inputs.regeneration,
        });
        // Horizon keeps drawing its own rows: AppleSkin's overlays are translucent and draw
        // on top of vanilla's, not instead of them.
        None
    }

    /// `Hud.extractFood`'s `HEAD` injection: the exhaustion progress bar goes behind the
    /// hunger icons.
    fn gui_layer_pre(
        &self,
        _host: &dyn ClientHost,
        event: &mut GuiLayerPreEvent<'_>,
    ) -> Flow {
        if event.layer != PLAYER_HEALTH_LAYER {
            return Flow::Continue;
        }
        let state = self.lock();
        if let Some(frame) = state.frame {
            state.hud.draw_exhaustion_underlay(event.draw, &frame);
        }
        Flow::Continue
    }

    /// `Hud.extractFood`'s and `Hud.extractHearts`' `RETURN` injections: the saturation,
    /// hunger and estimated-health icons draw over the rows.
    fn gui_layer_post(&self, host: &dyn ClientHost, event: &mut GuiLayerPostEvent<'_>) {
        if event.layer != PLAYER_HEALTH_LAYER {
            return;
        }
        let mut state = self.lock();
        let Some(frame) = state.frame.take() else {
            return;
        };
        if !state.hud.prefs.shows_any_hud_overlay() {
            // AppleSkin skips the held-food query entirely, so the flash keeps its cycle.
            return;
        }
        let main = host.local_held_stack(Hand::Main);
        let off = host.local_held_stack(Hand::Off);
        let _ = state.hud.held_food(&frame, main.as_ref(), off.as_ref(), host);
        state.hud.draw_overlays(event.draw, &frame);
    }

    /// `SyncHandler.onPlayerLoggedIn`.
    fn player_logged_in(&self, host: &mut dyn ServerHost, event: &mut PlayerLoggedInEvent<'_>) {
        let player = event.player;
        let natural_regeneration = sync::natural_regeneration_rule(&*host);
        let mut state = self.lock();
        let State {
            server, payloads, ..
        } = &mut *state;
        let Some(payloads) = payloads.as_ref() else {
            return;
        };
        server.player_logged_in(player);
        // AppleSkin tells a joining player about the rule when it is off; the port tells them
        // whatever it is, so a client that joined after a change still hears it.
        if let Some(natural_regeneration) = natural_regeneration {
            server.natural_regeneration(&mut *host, player, payloads, natural_regeneration);
        }
    }

    /// `SyncHandler`'s server tick: send the saturation and exhaustion vanilla does not, and
    /// the `natural_regeneration` rule when it changes. In single player and on a LAN host
    /// this side runs beside the client that reads it, as AppleSkin's does.
    fn player_tick_post(&self, host: HostSide<'_>, event: &mut PlayerTickPostEvent) {
        let HostSide::Server(host) = host else {
            return;
        };
        let player = event.player;
        let Some(food) = host.player_food(player) else {
            return;
        };
        let natural_regeneration = sync::natural_regeneration_rule(&*host);
        let mut state = self.lock();
        let State {
            server, payloads, ..
        } = &mut *state;
        let Some(payloads) = payloads.as_ref() else {
            return;
        };
        server.player_update(&mut *host, player, payloads, food.saturation, food.exhaustion);
        if let Some(natural_regeneration) = natural_regeneration {
            server.natural_regeneration(&mut *host, player, payloads, natural_regeneration);
        }
    }

    /// Client-side image component for a food's tooltip, sized as AppleSkin's `getWidth` and
    /// `getHeight` measure it.
    fn tooltip_component(
        &self,
        host: &dyn ClientHost,
        event: &mut TooltipComponentEvent<'_>,
    ) -> Option<[f32; 2]> {
        let prefs = settings::read(host);
        tooltip::component_size(host, event.stack, &prefs)
    }

    fn tooltip_component_draw(
        &self,
        host: &dyn ClientHost,
        event: &mut TooltipComponentDrawEvent<'_>,
    ) {
        let prefs = settings::read(host);
        tooltip::draw_component(host, event.draw, event.stack, event.origin, &prefs);
    }

    /// AppleSkin's `DebugScreenEntry`: one entry, listed and toggled with vanilla's.
    fn register_debug_entries(
        &self,
        _cx: &RegistrationContext,
        event: &mut RegisterDebugEntriesEvent<'_>,
    ) {
        event.entries.push(DebugEntry {
            id: debug::ENTRY_ID.to_owned(),
            group: DebugGroup::Memory,
        });
    }

    /// `DebugInfoHudEntry.display`'s line, from the same three values: the synced ones where
    /// a sync arrived, as its `ExhaustionHelper` reads them.
    fn debug_entry_lines(&self, host: &dyn ClientHost, event: &mut DebugEntryLinesEvent<'_>) {
        if event.id != debug::ENTRY_ID {
            return;
        }
        let Some(food) = host
            .local_player()
            .and_then(|player| host.player_food(player))
        else {
            return;
        };
        let state = self.lock();
        event
            .lines
            .push(debug::line(
                food.level,
                state.hud.sync.saturation.unwrap_or(food.saturation),
                state.hud.sync.exhaustion.unwrap_or(food.exhaustion),
            ));
    }
}

/// The vanilla HUD layer the health, armour, food and air rows draw in.
const PLAYER_HEALTH_LAYER: &str = "minecraft:player_health";
