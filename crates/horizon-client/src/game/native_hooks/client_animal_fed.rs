use super::*;

impl Game<'_> {
    /// A player fed `item` to an animal that entered love mode. Client-side.
    pub(in crate::game) fn native_client_animal_fed(&mut self, entity: u32, item: &str) {
        self.fire_client_animal_fed(entity, item);
    }
}
