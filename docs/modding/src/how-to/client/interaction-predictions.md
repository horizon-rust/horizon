# Predicting an interaction

When the player uses a block or an item, a callback of a mod runs on both sides. The server's makes the
real change; the client's can show it at once, so the player does not wait a round trip for it. The
server's answer then keeps the change or takes it back.

| `ClientHost` call | Shows | From |
| --- | --- | --- |
| `predict_block(pos, state)` | the block, with its neighbours' shapes | a click |
| `predict_block_entity_data(pos, data)` | `data`'s fields merged into the client's copy of a mod's block entity | a click |
| `predict_inventory_slot(slot, stack)` | the stack in a slot of the local player's, numbered as `PlayerRef::set_inventory_slot` numbers them (0 to 40) | a click, or a use over time |

```rust,ignore
impl Hooks for Crusher {
    fn right_click_block(&self, host: HostSide<'_>, event: &mut RightClickBlockEvent<'_>) -> Flow {
        let pos = event.click.pos;
        let on_crusher = |host: &dyn Host| {
            let level = host.level(host.dimension());
            let state = level.and_then(|level| level.block_state(host, pos));
            state.is_some_and(|state| state.block() == self.block)
        };
        let Some(left) = one_less(event.click.stack) else {
            return Flow::Continue;
        };
        match host {
            HostSide::Server(host) => {
                if !on_crusher(host) {
                    return Flow::Continue;
                }
                self.load(host, event.click.player, pos);
            }
            HostSide::Client(host) => {
                if !on_crusher(host) {
                    return Flow::Continue;
                }
                // The slot of the hand that clicked, the block and what its screen shows.
                let slot = match event.click.hand {
                    Hand::Off => 40,
                    Hand::Main => host.local_selected_slot().map_or(0, u32::from),
                };
                let shown = host
                    .predict_block(pos, self.running.clone())
                    .and_then(|()| host.predict_block_entity_data(pos, loaded_tag()))
                    .and_then(|()| host.predict_inventory_slot(slot, left));
                if let Err(refused) = shown {
                    log::debug!("not predicted: {refused}");
                }
            }
        }
        *event.cancellation_result = InteractionResult::Success;
        Flow::Cancel
    }
}
```

A click is `right_click_block`, `use_item_on_block`, `use_on`, `right_click_item` or `use_item`. A use over
time is `living_entity_use_item_start`, `_tick`, `_stop` and `_finish`, `on_use_tick`, `release_using`
and `on_stop_using`. It has no block sequence the server answers, so it predicts inventory slots alone.
In `living_entity_use_item_finish` the event's `result` is what the used slot gets: change that one, and
predict the other slots.

## What the server's answer does

Nothing is sent, and nothing of the server's is changed. What the server says while a prediction stands is
kept, and shown when the server acknowledges the click:

- **It made the same change.** The screen stays as it is.
- **It refused.** The block, the block entity and the slots go back to what they were. A server that changed
  nothing sends no update, and needs none.
- **It did something else.** Its block, its block entity updates in their order and its stacks are what shows.

Clicks made one after another each wait for their own answer: a position or a slot predicted again by a
later click keeps the later prediction until that click is acknowledged.

A slot predicted in a use over time takes the server's stack as soon as the server sends the one predicted,
or half a second and one round trip after the last prediction. A slot changed again meanwhile, by the player
in a menu or by the game's own use of the item, is left to the ordinary updates. All predictions end with the level and with the
connection.

A block and its block entity go back to the server's before the click is answered when:

- the player respawns, in the same level too, or the chunk unloads. The answer then changes nothing there,
  also when the chunk has loaded again;
- a 65th update of the block entity arrives, or another block replaces it after an update was kept.

`block_entity_data_received` hears every update the server sent, one call each and in order, however the
prediction ends. Fields meant to be seen once, such as a sound to play, are safe to send while a click waits.

## When a call is refused

Every refusal is a `PredictionError`, and changes nothing.

| Error | When |
| --- | --- |
| `OutsideUse` | Another hook called it, a hook that a prediction itself ran (`on_block_state_change`), or a side without a server's connection |
| `NoSequence` | A block or its data in a use over time |
| `Unloaded { pos }` | The client has no chunk there, or `pos` is above or below the world |
| `UnknownState` | The state is not in the client's registry |
| `NoBlockEntity { pos }` | No mod's block entity is there. One the same callback just placed counts |
| `SlotOutOfRange { slot, last }` | A slot past 40 |
| `Stack(..)` | A stack the game cannot hold, such as a count over its limit |

To draw another block without predicting a change, use a
[ghost block](client-effects.md#drawing-a-different-block).
