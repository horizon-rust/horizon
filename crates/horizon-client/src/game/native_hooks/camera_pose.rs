use super::*;

/// The hook points. Each does nothing in Horizon.
impl Game<'_> {
    /// The camera this frame is drawn from, `partial` ticks past the last tick, after vanilla
    /// placed it (`Camera.update`): its position, and its yaw and pitch in degrees. Set them to
    /// draw the world from anywhere: a cinematic or replay camera. Only the picture, the sound's
    /// listener and the billboards facing the camera follow it; the player, where they aim, the
    /// first-person hand and which chunks load stay the player's
    /// (`PlayerRef::set_view_center` moves the chunks). Values that aren't finite keep
    /// vanilla's. Not called on the title screen's panorama. API 402.
    /// `camera_roll`, asked right after, rolls it.
    pub(in crate::game) fn native_camera_pose(
        &self,
        partial: f32,
        position: &mut [f64; 3],
        yaw: &mut f32,
        pitch: &mut f32,
    ) {
        self.fire_camera_pose(partial, position, yaw, pitch);
    }
}

/// What the camera calls of the host read and set.
impl Game<'_> {
    pub(in crate::game) fn camera_placement(&self) -> Option<mod_api::CameraPlacement> {
        self.player.as_ref()?;
        let view = &self.view;
        // `self.camera_type`, not `view.detached`, which a mod may report as it likes.
        let distance = if self.camera_type.is_first_person() {
            0.0
        } else {
            glam::DVec3::from_array(view.position).distance(glam::DVec3::from_array(view.eye)) as f32
        };
        Some(mod_api::CameraPlacement::new(view.eye, distance))
    }
    pub(in crate::game) fn set_hand_follows_camera(&self, follows: bool) {
        self.hand_follows_camera.set(follows);
    }
    /// `to_world`, the hand's pose under vanilla's view, carried over to the posed one when a
    /// mod asked for that: the hand then lands where vanilla shows it.
    pub(in crate::game) fn hand_under_posed_view(&self, to_world: glam::Mat4) -> glam::Mat4 {
        match self.posed_rotation {
            Some((yaw, pitch)) if self.hand_follows_camera.get() => {
                horizon_client::camera::view_matrix(yaw, pitch).inverse()
                    * horizon_client::camera::view_matrix(self.view.y_rot, self.view.x_rot)
                    * to_world
            }
            _ => to_world,
        }
    }
}

/// The pose a native mod asks for the first-person hand, each out-of-range
/// or non-finite component replaced by its identity.
pub(in crate::game) fn hand_pose_matrix(values: [f32; 7]) -> glam::Mat4 {
    let valid = |value: f32, min: f32, max: f32, default: f32| {
        if value.is_finite() && (min..=max).contains(&value) {
            value
        } else {
            default
        }
    };
    let [x, y, z, pitch, yaw, roll, scale] = values;
    glam::Mat4::from_translation(glam::Vec3::new(
        valid(x, -16.0, 16.0, 0.0),
        valid(y, -16.0, 16.0, 0.0),
        valid(z, -16.0, 16.0, 0.0),
    )) * glam::Mat4::from_rotation_x(valid(pitch, -3600.0, 3600.0, 0.0).to_radians())
        * glam::Mat4::from_rotation_y(valid(yaw, -3600.0, 3600.0, 0.0).to_radians())
        * glam::Mat4::from_rotation_z(valid(roll, -3600.0, 3600.0, 0.0).to_radians())
        * glam::Mat4::from_scale(glam::Vec3::splat(valid(scale, 0.01, 100.0, 1.0)))
}

/// `shake` scaled by `scale` (Distortion Effects) and bounded on each axis;
/// a value that isn't finite counts as none.
pub(super) fn bounded_shake(shake: Shake, scale: f32) -> Shake {
    let scale = if scale.is_finite() {
        scale.clamp(0.0, 1.0)
    } else {
        1.0
    };
    let turn = |v: f32| {
        if v.is_finite() {
            (v * scale).clamp(-SHAKE_MAX_DEGREES, SHAKE_MAX_DEGREES)
        } else {
            0.0
        }
    };
    let shift = |v: f32| {
        if v.is_finite() {
            (v * scale).clamp(-SHAKE_MAX_OFFSET, SHAKE_MAX_OFFSET)
        } else {
            0.0
        }
    };
    Shake {
        pitch: turn(shake.pitch),
        yaw: turn(shake.yaw),
        roll: turn(shake.roll),
        offset: shake.offset.map(shift),
    }
}
