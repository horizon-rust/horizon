//! The server half: vanilla syncs a player's hunger bar but not the saturation above it, and
//! never the exhaustion that eats both, so AppleSkin sends both to its own client half.
//!
//! AppleSkin's `SyncHandler` (server) and `ClientSyncHandler` (client) are ported here as
//! typed payloads: `SaturationSyncPayload`, `ExhaustionSyncPayload` and
//! `NaturalRegenerationSyncPayload`, on the same three channels and with the same triggers:
//!
//! * saturation whenever it changed since the last tick,
//! * exhaustion when it moved by 0.01 or more, since it changes in small fractions every tick,
//! * the `natural_regeneration` game rule when it changes, and once to a joining player.
//!
//! AppleSkin writes the received values into the client's own `FoodData`; a mod cannot write
//! another object's food data here, so the port keeps them beside the HUD state and the
//! overlays read them in place of the client's unsynced copies. Everything the HUD shows is
//! the same either way; what differs is that a mod reading the player's food data itself
//! sees the client's stale values, not AppleSkin's patched ones.

use crate::State;
use mod_api::{
    GameRuleValue, Host, IPayloadContext, PayloadCodec, PayloadId, PlayerRef, Registrar, ServerHost,
    ToClient,
};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// `appleskin:saturation`.
pub const SATURATION_CHANNEL: &str = "appleskin:saturation";
/// `appleskin:exhaustion`.
pub const EXHAUSTION_CHANNEL: &str = "appleskin:exhaustion";
/// `appleskin:natural_regeneration`.
pub const NATURAL_REGENERATION_CHANNEL: &str = "appleskin:natural_regeneration";

/// `SaturationSyncPayload`.
#[derive(PayloadCodec, Clone, Copy, Debug, PartialEq)]
pub struct SaturationSync {
    pub saturation: f32,
}

/// `ExhaustionSyncPayload`.
#[derive(PayloadCodec, Clone, Copy, Debug, PartialEq)]
pub struct ExhaustionSync {
    pub exhaustion: f32,
}

/// `NaturalRegenerationSyncPayload`.
#[derive(PayloadCodec, Clone, Copy, Debug, PartialEq)]
pub struct NaturalRegenerationSync {
    pub natural_regeneration: bool,
}

/// The tokens registration handed out, kept to send with.
pub struct SyncPayloads {
    pub saturation: ToClient<SaturationSync>,
    pub exhaustion: ToClient<ExhaustionSync>,
    pub natural_regeneration: ToClient<NaturalRegenerationSync>,
}

/// What the client half last received. AppleSkin keeps the same three values in statics.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ClientSync {
    /// `ClientSyncHandler.naturalRegeneration`: true until a server says otherwise.
    pub natural_regeneration: Option<bool>,
    pub saturation: Option<f32>,
    pub exhaustion: Option<f32>,
}

impl ClientSync {
    /// Whether natural regeneration is on, assuming AppleSkin's default of on.
    pub fn natural_regeneration(&self) -> bool {
        self.natural_regeneration.unwrap_or(true)
    }

    /// `ClientSyncHandler.init`'s receivers: one value each, no reply.
    pub fn receive_saturation(&mut self, value: SaturationSync) {
        self.saturation = Some(value.saturation);
    }

    pub fn receive_exhaustion(&mut self, value: ExhaustionSync) {
        self.exhaustion = Some(value.exhaustion);
    }

    pub fn receive_natural_regeneration(&mut self, value: NaturalRegenerationSync) {
        self.natural_regeneration = Some(value.natural_regeneration);
    }
}

/// `SyncHandler`'s three maps, per player, so one player's changes do not hide another's.
#[derive(Debug, Default)]
pub struct ServerSync {
    saturation: HashMap<u128, f32>,
    exhaustion: HashMap<u128, f32>,
    natural_regeneration: HashMap<u128, bool>,
}

impl ServerSync {
    /// `SyncHandler.onPlayerLoggedIn`: forget the player's last values, so the first tick
    /// sends everything again.
    pub fn player_logged_in(&mut self, player: PlayerRef) {
        let uuid = player.uuid();
        self.saturation.remove(&uuid);
        self.exhaustion.remove(&uuid);
        self.natural_regeneration.remove(&uuid);
    }

    /// `SyncHandler.onPlayerUpdate`: send what changed. `false` when nothing did.
    pub fn player_update(
        &mut self,
        host: &mut dyn ServerHost,
        player: PlayerRef,
        payloads: &SyncPayloads,
        saturation: f32,
        exhaustion: f32,
    ) -> bool {
        let uuid = player.uuid();
        let mut sent = false;
        // AppleSkin compares saturation for exact equality: it only moves in whole steps and
        // on eating, so a change is a real one.
        if self.saturation.get(&uuid).copied() != Some(saturation) {
            if payloads
                .saturation
                .send(host, player, &SaturationSync { saturation })
                .is_ok()
            {
                self.saturation.insert(uuid, saturation);
                sent = true;
            }
        }
        // Exhaustion creeps up every tick in fractions; only a visible move is worth a packet.
        let last = self.exhaustion.get(&uuid).copied();
        if last.is_none_or(|last| (last - exhaustion).abs() >= 0.01) {
            if payloads
                .exhaustion
                .send(host, player, &ExhaustionSync { exhaustion })
                .is_ok()
            {
                self.exhaustion.insert(uuid, exhaustion);
                sent = true;
            }
        }
        sent
    }

    /// The `natural_regeneration` gamerule broadcast: remembered per player, so each client
    /// hears a change once.
    pub fn natural_regeneration(
        &mut self,
        host: &mut dyn ServerHost,
        player: PlayerRef,
        payloads: &SyncPayloads,
        natural_regeneration: bool,
    ) -> bool {
        let uuid = player.uuid();
        if self.natural_regeneration.get(&uuid).copied() == Some(natural_regeneration) {
            return false;
        }
        if payloads
            .natural_regeneration
            .send(
                host,
                player,
                &NaturalRegenerationSync {
                    natural_regeneration,
                },
            )
            .is_err()
        {
            return false;
        }
        self.natural_regeneration.insert(uuid, natural_regeneration);
        true
    }
}

/// Register the three channels on the client half, keeping the tokens it sends with.
///
/// `optional()`: AppleSkin's overlays work without a server that speaks them (a vanilla
/// server, or Horizon without the mod), so a peer that never declares the channels must
/// still be joinable.
pub fn register(reg: &mut dyn Registrar, state: Arc<Mutex<State>>) -> Option<SyncPayloads> {
    let mut payloads = reg.payload_handlers();
    let mut view = payloads.registrar("1").optional();

    let saturation = {
        let state = Arc::clone(&state);
        view.play_to_client_typed::<SaturationSync>(
            PayloadId(SATURATION_CHANNEL.into()),
            move |value, _: &mut dyn IPayloadContext| {
                receive(&state, |sync| sync.receive_saturation(value))
            },
        )
    };
    let exhaustion = {
        let state = Arc::clone(&state);
        view.play_to_client_typed::<ExhaustionSync>(
            PayloadId(EXHAUSTION_CHANNEL.into()),
            move |value, _: &mut dyn IPayloadContext| {
                receive(&state, |sync| sync.receive_exhaustion(value))
            },
        )
    };
    let natural_regeneration = {
        let state = Arc::clone(&state);
        view.play_to_client_typed::<NaturalRegenerationSync>(
            PayloadId(NATURAL_REGENERATION_CHANNEL.into()),
            move |value, _: &mut dyn IPayloadContext| {
                receive(&state, |sync| sync.receive_natural_regeneration(value))
            },
        )
    };
    Some(SyncPayloads {
        saturation,
        exhaustion,
        natural_regeneration,
    })
}

/// Hand one received value to the HUD state's client half.
fn receive(
    state: &Mutex<State>,
    apply: impl FnOnce(&mut ClientSync),
) -> Result<(), String> {
    let mut state = state
        .lock()
        .map_err(|_| "appleskin: the sync state is poisoned".to_owned())?;
    apply(&mut state.hud.sync);
    Ok(())
}

/// `serverLevel.getGameRules().getBoolean(NATURAL_REGENERATION)`: the one server-wide store,
/// readable from the first server hook on. None when the rule cannot be read here (an
/// unknown id, or a hook that runs before the world exists).
pub fn natural_regeneration_rule(host: &dyn Host) -> Option<bool> {
    match host.game_rule("minecraft:natural_regeneration") {
        Ok(GameRuleValue::Bool(value)) => Some(value),
        _ => None,
    }
}
