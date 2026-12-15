//! Vehicles with nothing of their own to steer or seat with: armor stands, display entities,
//! interactions and the other entities Horizon keeps as their compound (a marker, which takes no rider at
//! all, is not one of them). `RideCommand.mount` forces the ride
//! (`startRiding(vehicle, true, true)`), so any of them takes a rider; the rider then sits at the vehicle's
//! default passenger attachment and gets off on sneak, as vanilla's `Entity` does for a vehicle that
//! overrides neither.
use super::{Game, Keys};
use horizon_core::geometry::Vec3;
use horizon_gameplay::seats::Seat;

impl Game<'_> {
    /// The armor stand or kept entity `id` as a vehicle, if it is one.
    pub(super) fn seat(&self, id: u32) -> Option<Seat> {
        if let Some(a) = self.armor_stands.iter().find(|a| a.id == id) {
            return Some(Seat::armor_stand(a.position, a.marker, a.small));
        }
        let o = self.others.iter().find(|o| o.id == id)?;
        Seat::other(o.position, &o.kind, || self.persist_raw(id))
    }

    /// Seats the player in place on such a vehicle (`ServerPlayer.startRiding`: at once, as a teleport).
    pub(super) fn board_seat(&mut self, id: u32, seat: Seat) {
        let at = seat.player_seat();
        if let Some(player) = self.player.as_mut() {
            player.position = at;
            player.velocity = Vec3::ZERO;
            player.fall_distance = 0.0;
            player.teleported = true;
        }
        self.previous_position = at;
        self.start_riding(id);
    }

    /// `LivingEntity.stopRiding` off such a vehicle: `dismountVehicle` on top of it. A vehicle that is
    /// gone lets the rider go where it is.
    pub(super) fn get_off_seat(&mut self) {
        let Some(id) = self.riding else {
            return;
        };
        if !self.native_may_leave(id) {
            return;
        }
        self.riding = None;
        let Some(seat) = self.seat(id) else {
            return;
        };
        let at = seat.dismount();
        if let Some(p) = self.player.as_mut() {
            self.previous_position = p.position;
            p.position = at;
            p.velocity = Vec3::ZERO;
            p.fall_distance = 0.0;
        }
    }

    /// `Player.rideTick` on such a vehicle: keep the seat (the vehicle may have been moved), get off on
    /// sneak. The seat, or None once off.
    pub(super) fn tick_seat_riding(&mut self, keys: Keys) -> Option<Vec3> {
        let seat = self.seat(self.riding?)?;
        if keys.shift {
            self.get_off_seat();
            return None;
        }
        let at = seat.player_seat();
        if let Some(p) = self.player.as_mut() {
            self.previous_position = p.position;
            p.position = at;
            p.velocity = Vec3::ZERO;
            p.fall_distance = 0.0;
        }
        Some(at)
    }

    /// `Entity.positionRider` for the mobs riding such a vehicle: its passenger attachment less the
    /// rider's own vehicle attachment. A server sends no position for a passenger, so every client seats
    /// it here.
    pub(super) fn seat_static_mobs(&mut self, riding: &super::passengers::Riders) {
        for (&vehicle, js) in riding {
            let Some(seat) = self.seat(vehicle) else {
                continue;
            };
            for &j in js {
                let m = &mut self.mobs[j];
                let offset = horizon_client::mobs::riders::vehicle_attachment(m, seat.width);
                let at = Vec3::new(
                    seat.position.x,
                    seat.position.y + seat.height - offset,
                    seat.position.z,
                );
                m.position = at;
                m.previous = at;
                m.velocity = Vec3::ZERO;
                m.fall_distance = 0.0;
                m.on_ground = false;
                m.extra.passenger = true;
                m.ai.nav.stop();
            }
        }
    }
}
