use super::*;

impl Game<'_> {
    /// A block part's `block_animate`: told the pick (`state`, `pos`, `random`) when a part is
    /// attached to the state's block. Client-side.
    pub(in crate::game) fn native_block_animate(&mut self, call: super::fire::BlockAnimateCall<'_>) {
        self.fire_block_animate(call);
    }
}
