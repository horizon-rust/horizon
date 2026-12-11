//! Minecart steps, eating, and the state the player sends back (movement, creative slots).

use super::*;

/// `ClientPacketListener.handleMinecartAlongTrack`: the steps a cart
/// recorded from `from` on, unpacked as that handler unpacks the packet's,
/// queued on `lerp` for its next batch. Returns how many joined.
fn queue_integrated_steps(
    lerp: &mut CartLerp,
    c: &crate::game::minecarts::Minecart,
    from: usize,
) -> usize {
    let at = |v: [f64; 3]| Vec3::new(v[0], v[1], v[2]);
    let steps = &c.lerp_steps[from.min(c.lerp_steps.len())..];
    lerp.pending.extend(steps.iter().map(|s| CartStep {
        position: at(s.position),
        movement: at(s.movement),
        yaw: horizon_protocol::buf::unpack_degrees(s.yaw),
        pitch: horizon_protocol::buf::unpack_degrees(s.pitch),
        weight: s.weight,
    }));
    steps.len()
}

impl Game<'_> {
    /// `AbstractMinecartRenderer.newExtractState`: sample the same weighted
    /// steps at the frame's partial tick, including corners within one tick.
    pub(super) fn remote_minecart_lerp_body(
        &self,
        id: u32,
        partial: f32,
    ) -> Option<([f64; 3], f32, f32)> {
        let lerp = self.remote.as_ref()?.cart_lerps.get(&(id as i32))?;
        if lerp.current.is_empty() {
            return None;
        }
        let (p, _, yaw, pitch) = lerp.at(partial);
        Some(([p.x, p.y, p.z], yaw, pitch))
    }

    /// Queue the steps an integrated server cart recorded this tick (from
    /// `from` in its recorded steps) and advance the batch one tick, the
    /// same playback a remote cart gets but without applying it to the
    /// cart: the integrated cart is the server's own, so
    /// only this window's camera samples it (`Camera.alignWithEntity`'s
    /// `NewMinecartBehavior` branch). The batch plays from the last step
    /// played, where vanilla's client cart stands when the batch swaps; a
    /// fresh cart plays from where it stood at the tick's start.
    pub(in crate::game) fn snapshot_integrated_cart(
        &mut self,
        c: &crate::game::minecarts::Minecart,
        from: usize,
    ) {
        let Some(r) = self.remote.as_mut() else {
            return;
        };
        let start = CartStep {
            position: c.previous,
            movement: c.velocity,
            yaw: c.previous_yaw,
            pitch: c.previous_pitch,
            weight: 0.0,
        };
        let lerp = r
            .integrated_cart_lerps
            .entry(c.id as i32)
            .or_insert_with(CartLerp::new);
        queue_integrated_steps(lerp, c, from);
        let old = lerp.current.last().copied().unwrap_or(start);
        lerp.advance(old);
    }

    /// The integrated cart's curved position at `partial`, for the rider's
    /// camera (`Camera.alignWithEntity`): the batch the server's steps are
    /// playing over 3 ticks, sampled exactly as a remote cart's is.
    pub(in crate::game) fn integrated_minecart_lerp(
        &self,
        id: u32,
        partial: f32,
    ) -> Option<([f64; 3], f32, f32)> {
        let lerp = self
            .remote
            .as_ref()?
            .integrated_cart_lerps
            .get(&(id as i32))?;
        if lerp.current.is_empty() {
            return None;
        }
        let (p, _, yaw, pitch) = lerp.at(partial);
        Some(([p.x, p.y, p.z], yaw, pitch))
    }

    /// `ClientPacketListener.handleMinecartAlongTrack`: the steps join the ones
    /// the minecart has queued, if it runs `NewMinecartBehavior`.
    pub(super) fn remote_move_minecart_body(&mut self, p: play::MoveMinecartAlongTrack) {
        if !self.minecart_improvements() || !self.carts.iter().any(|c| c.id == p.id as u32) {
            return;
        }
        let Some(r) = self.remote.as_mut() else {
            return;
        };
        let at = |v: [f64; 3]| Vec3::new(v[0], v[1], v[2]);
        r.cart_lerps
            .entry(p.id)
            .or_insert_with(CartLerp::new)
            .pending
            .extend(p.steps.iter().map(|s| CartStep {
                position: at(s.position),
                movement: at(s.movement),
                yaw: horizon_protocol::buf::unpack_degrees(s.yaw),
                pitch: horizon_protocol::buf::unpack_degrees(s.pitch),
                weight: s.weight,
            }));
    }
    /// `Consumable.onConsumeTick` for another player using a consumable: the
    /// crumbs at their mouth every 4 ticks once 21.875% of its use has passed
    /// (`shouldEmitParticlesAndSounds`; the sounds come from the server).
    pub(super) fn remote_player_eating_body(
        &mut self,
        item: &str,
        ticks: u32,
        at: [f64; 3],
        eye: f64,
        pitch: f32,
        yaw: f32,
    ) {
        let Some(consumable) = self
            .res
            .items()
            .get(item)
            .and_then(|i| i.consumable.as_ref())
            .filter(|c| c.particles)
        else {
            return;
        };
        let duration = consumable.ticks().max(0) as u32;
        let remaining = duration - ticks.min(duration);
        if !consumable.should_emit(remaining as i32) {
            return;
        }
        let options = self.item_particle(&ItemStack::new(item, 1));
        let mut spawned = Vec::new();
        horizon_client::particles::item_use_particles(
            &mut self.world.random,
            pitch,
            yaw,
            at,
            at[1] + eye,
            5,
            |p, v| spawned.push((p, v)),
        );
        for (p, v) in spawned {
            self.particles.add(&options, p, v);
        }
    }
    /// The end of the player's tick: `AbstractBoat.tick`'s paddles (the vehicle ticks before its
    /// passenger's `sendChanges`), then `LocalPlayer.sendChanges`: the input, and a passenger's look,
    /// vehicle and sprint, or `sendPosition`'s sprint and move. The held slot is not sent here:
    /// `MultiPlayerGameMode.tick` sends it at the start of the next tick (`remote_handle_input`).
    pub(super) fn remote_send_state_body(&mut self, input: u8) {
        let Some(p) = self.player.as_ref() else {
            return;
        };
        let (pos, on_ground, collision, sprinting) = (
            [p.position.x, p.position.y, p.position.z],
            p.ground.on_ground,
            p.collision.horizontal,
            p.sprinting,
        );
        let (yaw, pitch) = (self.yaw, self.pitch);
        let riding = self.riding.is_some();
        let controls_camera = self.controls_camera();
        let export = self.export.is_some() && !self.replay.playing();
        let (paddles, vehicle): (Vec<S>, Vec<S>) = self
            .remote_vehicle_packets()
            .into_iter()
            .partition(|p| matches!(p, S::PaddleBoat(_)));
        let Some(r) = self.remote.as_mut() else {
            return;
        };
        let mut out = paddles;
        if input != r.last_input {
            r.last_input = input;
            out.push(S::PlayerInput(play::PlayerInput { flags: input }));
        }
        // LocalPlayer.sendIsSprintingIfNeeded.
        let sprint = |r: &mut Remote, out: &mut Vec<S>| {
            if sprinting != r.was_sprinting {
                r.was_sprinting = sprinting;
                out.push(S::PlayerCommand(play::PlayerCommand {
                    id: r.entity_id,
                    action: if sprinting { 1 } else { 2 },
                    data: 0,
                }));
            }
        };
        let mut moved_or_rotated = false;
        if riding {
            // LocalPlayer.sendChanges: a passenger sends its look, then the
            // vehicle it controls and, only then, its sprint.
            out.push(S::MovePlayerRot(play::MovePlayerRot {
                yaw,
                pitch,
                flags: u8::from(on_ground) | u8::from(collision) << 1,
            }));
            if !vehicle.is_empty() {
                out.extend(vehicle);
                sprint(r, &mut out);
            }
            moved_or_rotated = true;
        } else {
            sprint(r, &mut out);
            if export && controls_camera {
                r.position_sender.request_position_for_chunk_change(pos);
            }
            // LocalPlayer.sendPosition: no move while the view is another
            // entity's (the server keeps the player on it).
            if controls_camera
                && let Some(packet) =
                    r.position_sender
                        .update(pos, (yaw, pitch), on_ground, collision)
            {
                out.push(packet);
                moved_or_rotated = true;
            }
        }
        if moved_or_rotated && r.session.is_recording() {
            let pkt = horizon_protocol::packets::play::Clientbound::PlayerPosition(
                horizon_protocol::packets::play::PlayerPosition {
                    teleport: 0,
                    position: pos,
                    delta: [0.0, 0.0, 0.0],
                    yaw,
                    pitch,
                    relatives: 0,
                },
            );
            r.session.record_clientbound(&pkt);
        }
        if r.session.is_recording() {
            let is_using = self.using.is_some();
            let living_flags: u8 = if is_using {
                1 | if self.hand == Hand::Off { 2 } else { 0 }
            } else {
                0
            };
            let crouching = p.local_crouching || matches!(p.pose, crate::pose::Pose::Crouching);
            let mut shared: u8 = 0;
            if crouching {
                shared |= 0x02;
            }
            if sprinting {
                shared |= 0x08;
            }
            if p.swimming {
                shared |= 0x10;
            }
            if p.fall_flying {
                shared |= 0x80;
            }
            if shared != r.was_shared_flags
                || living_flags != r.was_living_flags
                || r.last_recorded_pose != Some(p.pose)
            {
                r.was_shared_flags = shared;
                r.was_living_flags = living_flags;
                r.last_recorded_pose = Some(p.pose);
                use horizon_protocol::entity_data::{Value, serializer};
                let pkt = horizon_protocol::packets::play::Clientbound::SetEntityData(
                    horizon_protocol::packets::play::SetEntityData {
                        id: r.entity_id,
                        values: vec![
                            (0, serializer::BYTE, Value::Byte(shared as i8)),
                            (6, serializer::POSE, Value::Id(p.pose.id())),
                            (8, serializer::BYTE, Value::Byte(living_flags as i8)),
                        ],
                    },
                );
                r.session.record_clientbound(&pkt);
            }
        }
        // Creative inventory edits are sent slot by slot (SetCreativeModeSlot).
        let mut creative_slots = Vec::new();
        if self.creative {
            // A server's open menu takes clicks, which it applies itself: what
            // this client predicts for them isn't an edit to send (it would
            // overwrite the server's stacks whenever the prediction is wrong).
            let in_menu = r.menu.as_ref().is_some();
            let stacks = creative_sync_stacks(&self.inventory, &self.offhand, &self.armor);
            for (i, stack) in stacks.into_iter().enumerate() {
                if stack != r.synced[i] {
                    r.synced[i] = stack.clone();
                    if !in_menu {
                        creative_slots.push((creative_sync_slot(i), stack));
                    }
                }
            }
        }
        for packet in out {
            self.send(packet);
        }
        for (slot, stack) in creative_slots {
            let item = self.to_network(&stack);
            self.send(S::SetCreativeModeSlot(play::SetCreativeModeSlot {
                slot,
                item,
            }));
        }
    }
    pub(super) fn creative_stacks_body(&self) -> Vec<Option<ItemStack>> {
        creative_sync_stacks(&self.inventory, &self.offhand, &self.armor)
    }
    /// `CreativeInventoryListener.slotChanged`: `handleCreativeModeItemAdd` for every slot the
    /// player's inventory menu changed. `CreativeModeInventoryScreen.slotClicked` ends in
    /// `broadcastChanges`, so a click's slots go out with the click, right behind a thrown
    /// stack, and not at the end of the tick: a slot update the server sends meanwhile (the
    /// pickup of what a held Q threw) can then never land on a change still unsent and undo it.
    pub(super) fn send_creative_slots_body(&mut self) {
        if !self.creative {
            return;
        }
        let stacks = self.creative_stacks();
        let Some(r) = self.remote.as_mut() else {
            return;
        };
        let mut changed = Vec::new();
        for (i, stack) in stacks.into_iter().enumerate() {
            if stack != r.synced[i] {
                r.synced[i] = stack.clone();
                changed.push((creative_sync_slot(i), stack));
            }
        }
        for (slot, stack) in changed {
            let item = self.to_network(&stack);
            self.send(S::SetCreativeModeSlot(play::SetCreativeModeSlot {
                slot,
                item,
            }));
        }
    }
    /// Inventory as the server last described it.
    pub(super) fn remote_synced_body(&mut self) {
        let stacks = self.creative_stacks();
        if let Some(r) = self.remote.as_mut() {
            r.synced = stacks;
        }
    }
    /// The slots a server packet changed since `before` are as the server has them; the
    /// others keep what was last sent, so a creative click made since still goes out.
    pub(super) fn remote_synced_since_body(&mut self, before: &[Option<ItemStack>]) {
        let now = self.creative_stacks();
        if let Some(r) = self.remote.as_mut() {
            mark_synced(&mut r.synced, before, now);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use horizon_protocol::packets::play::MinecartStep;

    fn step(position: [f64; 3], weight: f32) -> MinecartStep {
        MinecartStep {
            position,
            movement: [0.0; 3],
            yaw: 0,
            pitch: 0,
            weight,
        }
    }

    /// `Camera.alignWithEntity`'s `NewMinecartBehavior` branch on the
    /// integrated server: the steps the cart recorded this tick join the
    /// batch queue and play over 3 ticks, so three quarters through the
    /// batch the camera sits at the curve's midpoint (halfway from the
    /// corner (1, 0, 0) toward (1, 0, 1) on an east-then-south path), not
    /// on the straight line between the tick endpoints.
    #[test]
    fn an_integrated_carts_steps_play_the_curve_for_the_riders_camera() {
        let mut cart = crate::game::minecarts::Minecart::new(
            7,
            crate::game::minecarts::CartKind::Rideable,
            Vec3::ZERO,
        );
        cart.lerp_steps = vec![step([1.0, 0.0, 0.0], 1.0), step([1.0, 0.0, 1.0], 1.0)];
        let mut lerp = CartLerp::new();
        let advance =
            |lerp: &mut CartLerp, cart: &crate::game::minecarts::Minecart, from: usize| {
                queue_integrated_steps(lerp, cart, from);
                let old = lerp.current.last().copied().unwrap_or(CartStep {
                    position: cart.previous,
                    movement: Vec3::ZERO,
                    yaw: cart.previous_yaw,
                    pitch: cart.previous_pitch,
                    weight: 0.0,
                });
                lerp.advance(old);
            };
        advance(&mut lerp, &cart, 0);
        // First tick of the batch: a third played by its end.
        let (first, _, _, _) = lerp.at(1.0);
        assert!((first.x - 2.0 / 3.0).abs() < 1e-6, "{first:?}");
        assert_eq!(first.z, 0.0);
        // Third tick at a quarter: alpha 3/4 over the batch, halfway
        // between the east and south steps (the curve's midpoint).
        advance(&mut lerp, &cart, cart.lerp_steps.len());
        advance(&mut lerp, &cart, cart.lerp_steps.len());
        let (mid, _, _, _) = lerp.at(0.25);
        assert!((mid.x - 1.0).abs() < 1e-6, "{mid:?}");
        assert!((mid.z - 0.5).abs() < 1e-6, "{mid:?}");
        // No steps recorded: nothing queues.
        let mut idle = CartLerp::new();
        assert_eq!(
            queue_integrated_steps(&mut idle, &cart, cart.lerp_steps.len()),
            0
        );
        assert!(idle.pending.is_empty() && idle.current.is_empty());
    }
}
