use super::*;

impl Game<'_> {
    pub(in crate::game) fn native_client_hand_hold(
        &self,
        call: mod_api::__private::ClientHandHoldCall<'_>,
    ) {
        self.fire_client_hand_hold(call);
    }
}
