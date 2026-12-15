//! Default rider seats and dismount positions for otherwise unsteerable vehicles.
use horizon_core::geometry::Vec3;
use horizon_core::nbt::Tag;

/// `Avatar.DEFAULT_VEHICLE_ATTACHMENT`: a player sits this far below the vehicle's passenger point.
const PLAYER_VEHICLE_ATTACHMENT: f64 = 0.6;

/// Such a vehicle: where it is, and how tall and wide its box is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Seat {
    pub position: Vec3,
    pub height: f64,
    pub width: f32,
}

impl Seat {
    pub fn armor_stand(position: Vec3, marker: bool, small: bool) -> Self {
        // ArmorStand: sized(0.5F, 1.975F), half that when small, nothing as a
        // marker; the passenger point is the float height widened to double.
        let (height, width) = if marker {
            (0.0, 0.0)
        } else if small {
            (f64::from(0.9875_f32), 0.25)
        } else {
            (f64::from(1.975_f32), 0.5)
        };
        Self {
            position,
            height,
            width,
        }
    }

    pub fn other<'a>(
        position: Vec3,
        kind: &str,
        tag: impl FnOnce() -> Option<&'a Tag>,
    ) -> Option<Self> {
        // `Marker.couldAcceptPassenger` is false: not even `/ride`'s forced
        // `startRiding(vehicle, true, true)` puts a rider on a marker.
        if matches!(kind, "minecraft:marker" | "marker") {
            return None;
        }
        let (height, width) = other_height(kind, tag);
        Some(Self {
            position,
            height,
            width,
        })
    }

    /// `Entity.positionRider` for a player: the default passenger attachment `(0, height, 0)`
    /// (`EntityAttachments.createDefault`), less the player's vehicle attachment.
    pub fn player_seat(&self) -> Vec3 {
        Vec3::new(
            self.position.x,
            self.position.y + self.height - PLAYER_VEHICLE_ATTACHMENT,
            self.position.z,
        )
    }
    /// `Entity.getDismountLocationForPassenger`: `(getX(), getBoundingBox().maxY, getZ())`.
    pub fn dismount(&self) -> Vec3 {
        Vec3::new(
            self.position.x,
            self.position.y + self.height,
            self.position.z,
        )
    }
}

/// The box height of an entity Horizon keeps as its compound, from its type's `EntityDimensions` (the
/// passenger attachment sits on top of it): displays and markers are `sized(0, 0)`, an interaction is as
/// tall as its `height` (1 by default), an area effect cloud half a block.
fn other_height<'a>(kind: &str, tag: impl FnOnce() -> Option<&'a Tag>) -> (f64, f32) {
    match kind {
        "minecraft:interaction" => {
            let tag = tag();
            let field = |key: &str| match tag.and_then(|t| t.get(key)) {
                Some(Tag::Float(v)) => Some(f64::from(f32::from_bits(*v))),
                _ => None,
            };
            (
                field("height").unwrap_or(1.0),
                field("width").unwrap_or(1.0) as f32,
            )
        }
        "minecraft:area_effect_cloud" => (0.5, 6.0),
        _ => (0.0, 0.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_player_sits_on_the_passenger_point_and_gets_off_on_top() {
        // A display: sized(0, 0), its passenger point at its position.
        let display = Seat {
            position: Vec3::new(1.5, 64.0, -2.5),
            height: 0.0,
            width: 0.0,
        };
        assert_eq!(display.player_seat(), Vec3::new(1.5, 63.4, -2.5));
        assert_eq!(display.dismount(), Vec3::new(1.5, 64.0, -2.5));
        // An armor stand: its passenger point on top of its 1.975 box.
        let stand = Seat {
            position: Vec3::new(0.5, 64.0, 0.5),
            height: 1.975,
            width: 0.5,
        };
        assert!((stand.player_seat().y - 65.375).abs() < 1e-9);
        assert!((stand.dismount().y - 65.975).abs() < 1e-9);
    }

    #[test]
    fn kept_entities_are_as_tall_as_their_type() {
        assert_eq!(other_height("minecraft:item_display", || None), (0.0, 0.0));
        assert_eq!(other_height("minecraft:marker", || None), (0.0, 0.0));
        assert_eq!(other_height("minecraft:interaction", || None), (1.0, 1.0));
        assert_eq!(
            other_height("minecraft:area_effect_cloud", || None),
            (0.5, 6.0)
        );
    }
}
