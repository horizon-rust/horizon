use super::*;

impl Game<'_> {
    /// Apply a consuming result's swing on its owning logical side.
    pub(in crate::game) fn interaction_consumed(
        &mut self,
        answer: mod_api::InteractionResult,
    ) -> bool {
        use mod_api::InteractionResult as Answer;
        if (answer == Answer::Success && self.remote.is_some())
            || (answer == Answer::SuccessServer && self.remote.is_none())
        {
            self.swing_arm();
        }
        answer.consumes_action()
    }

    /// `ItemStack.useOn` after the block and before the item's implementation.
    pub(in crate::game) fn item_on_interaction(
        &mut self,
        hit: &crate::game::Hit,
        hand: Hand,
        stack: &ItemStack,
    ) -> Option<mod_api::InteractionResult> {
        if !mod_api::__private::has_part_hook(mod_api::HookId::UseOn) {
            return None;
        }
        let snapshot = stack.try_into_api().ok()?;
        let (player, player_entity_id) = self.native_clicker();
        let mut result = None;
        self.native_use_on(mod_api::__private::UseOnCall {
            stack: &snapshot,
            pos: hit.pos,
            face: hit.face,
            hand,
            hit: hit.native(),
            player,
            player_entity_id,
            result: &mut result,
        });
        let answer = result.filter(|answer| {
            !matches!(
                answer,
                mod_api::InteractionResult::Pass | mod_api::InteractionResult::TryWithEmptyHand
            )
        });
        // `ItemStack.useOn`: a consuming answer is a SUCCESS item interaction,
        // so the server counts one use of the stack, as the broadcast
        // ItemAfterBlock path does. A remote client only predicts here.
        if answer.is_some_and(|answer| answer.consumes_action()) && self.remote.is_none() {
            self.award_stat("used", &stack.item, 1);
        }
        answer
    }

    /// `Player.interactOn`: Fail skips this interaction, not the hand loop.
    pub(in crate::game) fn entity_interaction(&mut self, hand: Hand, id: i32) -> Option<bool> {
        if self.spectator() || !mod_api::__private::listened(mod_api::HookId::EntityInteract) {
            return None;
        }
        // A remote client holds a general entity outside its level rows.
        let remote_general = self
            .remote
            .as_ref()
            .and_then(|r| r.general_entities.shown(id))
            .map(|row| row.kind.clone());
        let kind = match remote_general {
            Some(kind) => kind,
            None => self.target_type(self.level_entity(id)?),
        };
        let stack = self.with_hand(hand, |g| g.held().cloned());
        let mut result = None;
        let dimension = self.dim.id();
        self.native_entity_interact(dimension, hand, id, &kind, stack.as_ref(), &mut result);
        match result? {
            mod_api::InteractionResult::Pass | mod_api::InteractionResult::TryWithEmptyHand => None,
            answer => Some(self.with_hand(hand, |g| g.interaction_consumed(answer))),
        }
    }

    pub(in crate::game) fn client_item_interaction(
        &mut self,
        hand: Hand,
        stack: &ItemStack,
    ) -> Option<mod_api::InteractionResult> {
        if let Some(answer) = self.right_click_item(hand, stack) {
            if answer == mod_api::InteractionResult::Success {
                self.with_hand(hand, Game::swing_arm);
            }
            return Some(answer);
        }
        self.with_hand(hand, |g| g.item_part_result(stack))
    }

    /// Dispatch the item Part and apply the result on this logical side: whether the use is
    /// consumed, or None to go on to the item's own.
    pub(in crate::game) fn use_item_in_hand(&mut self, stack: &ItemStack) -> Option<bool> {
        self.item_part_result(stack)
            .map(mod_api::InteractionResult::consumes_action)
    }

    /// [`Self::use_item_in_hand`] with the Part's answer.
    fn item_part_result(&mut self, stack: &ItemStack) -> Option<mod_api::InteractionResult> {
        use mod_api::InteractionResult as Result;
        let mut result = None;
        if mod_api::__private::has_part_hook(mod_api::HookId::UseItem)
            && let Ok(snapshot) = stack.try_into_api()
        {
            let (player, player_entity_id) = self.native_clicker();
            self.native_use_item(mod_api::__private::UseItemCall {
                stack: &snapshot,
                hand: self.hand,
                player,
                player_entity_id,
                result: &mut result,
            });
        }
        let answer = result?;
        match answer {
            Result::Pass | Result::TryWithEmptyHand => None,
            Result::Success => {
                if self.remote.is_some() {
                    self.swing_arm();
                }
                Some(answer)
            }
            Result::SuccessServer => {
                if self.remote.is_none() {
                    self.swing_arm();
                }
                Some(answer)
            }
            Result::Consume | Result::Fail => Some(answer),
            _ => None,
        }
    }
}
