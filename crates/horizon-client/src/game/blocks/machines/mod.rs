pub(super) enum Slots<'a> {
    Range(std::ops::Range<usize>),
    Slice(&'static [usize]),
    Mod(&'a [usize]),
}

impl Slots<'_> {
    #[inline]
    fn len(&self) -> usize {
        match self {
            Slots::Range(r) => r.len(),
            Slots::Slice(s) => s.len(),
            Slots::Mod(s) => s.len(),
        }
    }
}

impl Iterator for Slots<'_> {
    type Item = usize;
    #[inline]
    fn next(&mut self) -> Option<usize> {
        match self {
            Slots::Range(r) => r.next(),
            Slots::Slice(s) => {
                let (&first, rest) = s.split_first()?;
                *s = rest;
                Some(first)
            },
            Slots::Mod(s) => {
                let (&first, rest) = s.split_first()?;
                *s = rest;
                Some(first)
            },
        }
    }
    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.len(), Some(self.len()))
    }
}
impl ExactSizeIterator for Slots<'_> {
    #[inline]
    fn len(&self) -> usize {
        self.len()
    }
}

impl Game<'_> {
    pub(super) fn tick_hopper(&mut self, pos: (i32, i32, i32)) {
        // Real hopper transfer: eject from source, suck into destination
        if let Some(BlockEntity::Chest(items)) = self.world.block_entities.get(&pos) {
            for slot in 0..items.len() {
                if let Some(stack) = &items[slot] {
                    // Fire extract request with real stack
                    self.fire_block_entity_item_extract_request(
                        mod_api::BlockEntityRef::new(self.world.block_entity(pos).map(|e| e.id()).unwrap_or_default(), pos.0, pos.1, pos.2),
                        pos,
                        mod_api::LevelRef::new(self.world.game_time as u32, self.dim.id()),
                        stack.clone(),
                        stack.count,
                    );
                }
            }
            // Fire insert request for destination
            if let Some(dest) = self.world.block_entities.get(&(pos.0, pos.1 - 1, pos.2)) {
                if let BlockEntity::Chest(dest_items) = dest {
                    if let Some(source_stack) = items.iter().find(|s| s.is_some()) {
                        self.fire_block_entity_item_insert_request(
                            mod_api::BlockEntityRef::new(dest.id(), pos.0, pos.1 - 1, pos.2),
                            pos,
                            mod_api::LevelRef::new(self.world.game_time as u32, self.dim.id()),
                            source_stack.unwrap().clone(),
                            source_stack.unwrap().count,
                        );
                    }
                }
            }
        }
    }
}