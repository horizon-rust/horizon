use super::*;

impl Game<'_> {
    /// `level.playSound(player, ...)`: send placement sounds and the clicked
    /// block's own use sound to everyone except the guest who predicted them.
    /// A fluid placement has no clicked block on its UseItem packet.
    pub(super) fn guest_use_sounds(
        &mut self,
        conn: u32,
        clicked: Option<[i32; 3]>,
        logged: usize,
        heard: usize,
    ) {
        if self.lan.is_none() {
            return;
        }
        let changed: Vec<(i32, i32, i32)> = self
            .world
            .block_log
            .as_ref()
            .map_or(&[][..], |log| log.get(logged..).unwrap_or(&[]))
            .to_vec();
        // BlockItem.place: `playSound(player, ...)`, for the others only. The
        // placer's client plays it as its block appears. The place sound is the
        // one the block's parts answered the placement with (`place_sound_type`).
        let placer = self
            .lan
            .as_ref()
            .and_then(|host| host.hub.guest(conn))
            .map(|g| (g.entity_id as u32, "minecraft:player"));
        let placed: Vec<([f64; 3], String)> = changed
            .iter()
            .map(|&(x, y, z)| {
                let at = [f64::from(x) + 0.5, f64::from(y) + 0.5, f64::from(z) + 0.5];
                let state = self.world.block(x, y, z);
                let place = mod_api::BlockSoundCause::Place;
                let name = self.block_sound_type([x, y, z], state, placer, place).place;
                (at, name.trim_start_matches("minecraft:").to_owned())
            })
            .collect();
        // A use changes its own block first. A block placed against a gate changes first
        // instead, and the gate it powers opens for everybody.
        let used = clicked
            .filter(|&[x, y, z]| {
                changed.first() == Some(&(x, y, z))
                    && horizon_world::level::flip::use_sound_is_the_users(
                        self.res.behaviours().data(self.world.block(x, y, z)),
                    )
            })
            .map(|pos| pos.map(|c| f64::from(c) + 0.5));
        let mut sounds = Vec::new();
        if let Some(capture) = self.audio.capture.as_mut() {
            let mut i = heard.min(capture.len());
            while i < capture.len() {
                let (name, at) = (&capture[i].event, &capture[i].position);
                let place = placed
                    .iter()
                    .any(|(p, n)| p == at && name.trim_start_matches("minecraft:") == n.as_str());
                if place || used.as_ref() == Some(at) {
                    sounds.push(capture.remove(i));
                } else {
                    i += 1;
                }
            }
        }
        for sound in sounds {
            self.send_captured_level_sound(sound, Some(conn));
        }
    }

    /// `InstrumentItem.play`'s `level.playSound(player, ...)`: the others hear
    /// a guest's horn now, the guest's own client played it as it used it.
    /// The horn is bound to the guest (`playSound(player, player, ...)`).
    pub(super) fn guest_instrument_sound(&mut self, conn: u32, heard: usize, horn: Option<String>) {
        let Some(player) = self
            .lan
            .as_ref()
            .and_then(|host| host.hub.guest(conn))
            .and_then(|g| u32::try_from(g.entity_id).ok())
        else {
            return;
        };
        let (Some(horn), Some(capture)) = (horn, self.audio.capture.as_mut()) else {
            return;
        };
        let mut sounds = Vec::new();
        let mut i = heard.min(capture.len());
        while i < capture.len() {
            if capture[i].event == horn {
                sounds.push(capture.remove(i));
            } else {
                i += 1;
            }
        }
        for mut captured in sounds {
            captured.entity = Some(player);
            self.send_captured_level_sound(captured, Some(conn));
        }
    }

    /// A level sound's old emitter must still be known at playback. Keep
    /// sounds needing a new pairing queued, with their later removals held.
    pub(in crate::game) fn lan_prepare_captured_sounds(
        &mut self,
        entities: &[horizon_client::lan::entity::EntityState],
    ) {
        let Some(host) = self.lan.as_mut() else {
            return;
        };
        let Some(sounds) = self.audio.capture.as_mut() else {
            return;
        };
        let blocks: Vec<_> = host
            .broken
            .iter()
            .cloned()
            .chain(
                self.level_outbox
                    .events
                    .iter()
                    .filter(|event| event.kind == 2001)
                    .map(|event| {
                        let state = horizon_world::registry::BlockStateId(event.data as u32);
                        let sounds = &self.res.facts().get(state).sounds;
                        (event.pos.map(f64::from), sounds.break_sound.clone())
                    }),
            )
            .collect();
        sounds.retain(|sound| !captured_block_break(sound, &blocks));
        host.hub.prepare_captured_sounds(sounds, entities);
    }

    /// Positional sounds and level events of the tick, for the guests.
    pub(in crate::game) fn lan_broadcast_effects(&mut self) {
        let Some(host) = self.lan.as_mut() else {
            return;
        };
        let sounds = self.audio.capture.take().unwrap_or_default();
        self.audio.capture = Some(Vec::new());
        let blocks = std::mem::take(&mut host.broken);
        for sound in sounds {
            // Block breaks are heard through the level event.
            if captured_block_break(&sound, &blocks) {
                continue;
            }
            self.send_captured_level_sound(sound, None);
        }
        self.send_bound_sounds();
        if let Some(host) = self.lan.as_ref() {
            host.hub.finish_captured_sounds();
        }
    }

    pub(super) fn send_captured_level_sound(
        &mut self,
        mut captured: horizon_client::audio::CapturedSound,
        except: Option<u32>,
    ) {
        let source = mod_api::SoundSource::ALL
            .get(captured.source)
            .copied()
            .unwrap_or(mod_api::SoundSource::Master);
        let sound = LevelSound {
            name: &captured.event,
            at: captured.position,
            volume: captured.volume,
            pitch: captured.pitch,
            source,
            emitter: captured.entity,
        };
        let Some(heard) = self.ask_level_sound(self.dim.id(), sound) else {
            return;
        };
        let name = heard.name.into_owned();
        captured.source = heard.source as usize;
        captured.volume = heard.volume;
        captured.pitch = heard.pitch;
        captured.event = name;
        if let Some(host) = self.lan.as_ref() {
            host.hub.captured_sound(&captured, except);
        }
    }

    /// `LivingEntity.tick`'s arrows and bee stingers falling out of the
    /// players' bodies, and their counts for the players around
    /// (`DATA_ARROW_COUNT_ID`, `DATA_STINGER_COUNT_ID`).
    pub(in crate::game) fn lan_stuck(&mut self, paused: bool) {
        let Some(host) = self.lan.as_mut() else {
            return;
        };
        if !paused {
            self.combat.stuck.tick();
        }
        // A guest is edited only when its shoulders or counts differ from what it has: the pass
        // visits every player each tick and almost none of them changes.
        host.hub.guests.update_with(
            |g| {
                let shoulders = crate::game::shoulders::shoulder_variants(g.saved.as_ref());
                let stuck = match self.guest_combat.get_mut(&g.conn) {
                    Some(combat) => {
                        if !paused {
                            combat.stuck.tick();
                        }
                        (combat.stuck.arrows, combat.stuck.stingers)
                    }
                    None => (0, 0),
                };
                (shoulders != g.shoulders || stuck != g.stuck).then_some((shoulders, stuck))
            },
            |g, (shoulders, stuck)| {
                g.shoulders = shoulders;
                g.stuck = stuck;
            },
        );
    }

    /// The guests' items in use and Riptide spins, for the players around
    /// (`LivingEntity.startUsingItem`, `stopUsingItem` and `startAutoSpinAttack`
    /// set DATA_LIVING_ENTITY_FLAGS), and for the guest's own client
    /// (`ServerEntity.sendDirtyEntityData` sends to the player too): it starts and
    /// stops its use by them (`LocalPlayer.onSyncedDataUpdated`), which is what
    /// brings the two together again after they disagree.
    pub(in crate::game) fn lan_living_flags(&mut self) {
        let Some(host) = self.lan.as_mut() else {
            return;
        };
        host.hub.guests.update_all(|g| {
            let using = host.play.get(&g.conn).and_then(GuestPlay::using);
            let spinning = g
                .motion
                .as_ref()
                .is_some_and(|m| m.auto_spin_attack_ticks > 0);
            g.living_flags = crate::game::lan::living_flags(using, spinning);
            if g.sent_living != Some(g.living_flags) {
                g.tell_living(g.living_flags);
            }
        });
    }

    /// Whether the guest's own client is told of the swing of a use: vanilla does so for a
    /// `SwingSource.SERVER_ONLY` result alone (the items and blocks named here), a client swings by itself for every
    /// other one and would swing twice. Horizon's client predicts no use and is always told.
    pub(super) fn swings_back(&self, gi: usize, hand: Hand, clicked: Option<[i32; 3]>) -> bool {
        let Some(g) = self.lan.as_ref().and_then(|host| host.hub.guests.get(gi)) else {
            return false;
        };
        if g.is_horizon() {
            return true;
        }
        let held = if hand == Hand::Off {
            g.offhand.as_ref()
        } else {
            g.inventory.get(g.selected).and_then(Option::as_ref)
        };
        let item = held.map_or("", |s| s.item.trim_start_matches("minecraft:"));
        // A thrown eye; one set into a frame is a predicted swing.
        if matches!(item, "carrot_on_a_stick" | "warped_fungus_on_a_stick")
            || (item == "ender_eye" && clicked.is_none())
        {
            return true;
        }
        let Some([x, y, z]) = clicked else {
            return false;
        };
        let block = self.res.facts().get(self.world.block(x, y, z));
        // Charging an anchor is a predicted swing; on a full one glowstone sets the spawn, which is not.
        if item == "glowstone"
            && block.has_class("RespawnAnchorBlock")
            && self.anchor_charges(self.world.block(x, y, z)) < 4
        {
            return false;
        }
        matches!(item, "bone_meal" | "lead")
            || [
                "AbstractBedBlock",
                "CampfireBlock",
                "LightBlock",
                "RespawnAnchorBlock",
                "ShelfBlock",
                "SignBlock",
                "VaultBlock",
            ]
            .iter()
            .any(|class| block.has_class(class))
    }

    /// A use the server ran swung the guest's hand: their own client is told
    /// too (`swing(hand, true)`), where `swings_back` says so.
    pub(super) fn lan_swing_back(&mut self, conn: u32, swung: Option<bool>) {
        let Some(host) = self.lan.as_ref() else {
            return;
        };
        if swung != Some(true) {
            return;
        }
        let (Some(g), Some(play)) = (host.hub.guest(conn), host.play.get(&conn)) else {
            return;
        };
        if let Some(c) = play.swing.current {
            host.hub
                .send_to(conn, &swing_packet(g.entity_id, c.hand, c.animation));
        }
    }

    /// The tick's arm swings for the players around (each guest's to everyone
    /// else), and `LivingEntity.updateSwingTime` for the guests' bodies here.
    /// The host's own in-place swings go the same way: `LivingEntity.swing`
    /// sends the packet to the tracking players, and the host's own window
    /// already plays its swing locally, as a guest's client does.
    pub(in crate::game) fn lan_swings(&mut self) {
        let Some(host) = self.lan.as_mut() else {
            return;
        };
        let conns: Vec<u32> = host.play.keys().copied().collect();
        for conn in conns {
            // By the list's index, not a look through every player for every player.
            let Some(g) = host.hub.guest(conn) else {
                continue;
            };
            let (id, at, active) = (
                g.entity_id,
                g.position,
                host.hub.here(g) && g.body_present(),
            );
            let play = host.play.get_mut(&conn).expect("play");
            let swung = std::mem::take(&mut play.swings) > 0;
            if !active {
                play.swing.current = None;
            } else if let (true, Some(c)) = (swung, play.swing.current) {
                let packet = swing_packet(id, c.hand, c.animation);
                host.hub.broadcast_near(at, 128.0, &packet, Some(conn));
            }
            play.swing.tick();
        }
        if self.lan_acting.is_none() {
            let swung = self.swings_started.wrapping_sub(self.host_swings_sent) > 0;
            self.host_swings_sent = self.swings_started;
            if swung
                && let (Some(owner), Some(c), Some(p)) = (
                    host.hub
                        .singleplayer_owner
                        .and_then(|uuid| host.hub.guests.iter().find(|g| g.uuid == uuid)),
                    self.swing.current,
                    self.player.as_ref(),
                )
                && host.hub.here(owner)
            {
                let packet = swing_packet(owner.entity_id, c.hand, c.animation);
                let at = [p.position.x, p.position.y, p.position.z];
                host.hub
                    .broadcast_near(at, 128.0, &packet, Some(owner.conn));
            }
        }
    }
}

#[cfg(test)]
mod swing_back_tests {
    use crate::game::{Game, native_guest_turn_tests::with_guests};
    use horizon_client::chunk::Chunk;
    use horizon_client::first_person::Hand;
    use horizon_client::items::ItemStack;
    use std::sync::Arc;

    const POS: [i32; 3] = [2, 64, 3];

    fn holds(game: &mut Game<'_>, item: &str) -> usize {
        let hub = &mut game.lan.as_mut().unwrap().hub;
        let gi = hub.guests.iter().position(|g| g.conn == 13).unwrap();
        hub.update_guest(13, |g| {
            let selected = g.selected;
            g.inventory[selected] = Some(ItemStack::new(item, 1));
        });
        gi
    }

    fn place(game: &mut Game<'_>, name: &str, charges: Option<u8>) {
        let registry = &game.pack.assets.registry;
        let mut state = registry.default_state(name).unwrap();
        if let Some(charges) = charges {
            let mut value = registry.state(state).unwrap().clone();
            value
                .properties
                .insert("charges".into(), charges.to_string());
            state = registry.resolve(&value).unwrap();
        }
        game.world.set(POS[0], POS[1], POS[2], state).unwrap();
    }

    /// Vanilla sends the user a swing for a `SwingSource.SERVER` result alone.
    #[test]
    #[ignore = "daily"]
    fn only_server_swings_are_sent_back() {
        with_guests(|game| {
            let chunk = Arc::new(Chunk::empty(0, 0));
            game.world.chunks.insert((0, 0), chunk);
            for (item, block, charges, told) in [
                ("minecraft:ender_eye", None, None, true),
                (
                    "minecraft:ender_eye",
                    Some("minecraft:end_portal_frame"),
                    None,
                    false,
                ),
                ("minecraft:stick", None, None, false),
                ("minecraft:bone_meal", Some("minecraft:stone"), None, true),
                ("minecraft:stone", Some("minecraft:oak_sign"), None, true),
                ("minecraft:stone", Some("minecraft:stone"), None, false),
                (
                    "minecraft:glowstone",
                    Some("minecraft:respawn_anchor"),
                    Some(0),
                    false,
                ),
                (
                    "minecraft:glowstone",
                    Some("minecraft:respawn_anchor"),
                    Some(4),
                    true,
                ),
            ] {
                if let Some(name) = block {
                    place(game, name, charges);
                }
                let gi = holds(game, item);
                assert_eq!(
                    game.swings_back(gi, Hand::Main, block.map(|_| POS)),
                    told,
                    "{item} on {block:?} {charges:?}"
                );
            }
        });
    }
}
