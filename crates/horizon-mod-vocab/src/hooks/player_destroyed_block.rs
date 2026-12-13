//! The `player_destroyed_block` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// A player's break removed the block `state` from `pos`: the `Block.destroy(level, pos, state)`
    /// moment on both logical sides.
    ///
    /// - **Server (`HostSide::Server`)**: fires at `ServerPlayerGameMode.destroyBlock`'s
    ///   `Block.destroy` call only after `Level.removeBlock` succeeded, before a creative player's
    ///   return and `playerDestroy`'s drops. `state` is the block the removal took out, read just
    ///   before it: what `playerWillDestroy` left there (a cracked decorated pot; a disarmed
    ///   tripwire, where vanilla passes `Block.destroy` the armed one) or what a `break_block`
    ///   listener put there. `block_entity` is the saved data of the block entity that stood at
    ///   `pos` (`BlockEntity.saveWithoutMetadata`, read with `state`), none for a block without
    ///   one; the entity itself is gone from the level by now, so a live handle would be stale.
    ///   The level is writable and the host's helpers read the acting player. Not heard for a
    ///   break `break_block` canceled, nor for a break the level makes (a piston, water, an
    ///   explosion).
    /// - **Client (`HostSide::Client`)**: fires for the local player's predicted break
    ///   (`MultiPlayerGameMode.destroyBlock`) right after the predicted removal changed the block,
    ///   with `state` read before the removal (vanilla's `oldState`) and `block_entity` always
    ///   `None`. Listeners may perform local effects (particles, sounds); there are no
    ///   authoritative writes. Not heard for another player's break, nor when the break is refused
    ///   before prediction (adventure without `can_break`, spectator, creative-restricted item,
    ///   outside the world border, or a debug stick).
    ///
    /// Note that `state` differs by side (post-`playerWillDestroy` / post-`break_block` on the
    /// server, pre-removal `oldState` on the client) and `block_entity` is always `None` on the
    /// client. Version 2 switches from `ServerHost` to `HostSide` and adds the breaking client.
    #[notes = r#"## Player destroyed block

- **`player_destroyed_block(host, event)`**: a player's break has removed the block, heard on both logical sides via `HostSide` (version 2).
  - **Server (`HostSide::Server`)**: `event.pos` and `event.state` are where it stood and what the removal took out (read just before it, so after `playerWillDestroy` and `break_block`: a cracked decorated pot, a disarmed tripwire where vanilla passes `Block.destroy` the armed one, or a block a `break_block` listener put there), `event.block_entity` is the saved data of that block's block entity (`BlockEntity.saveWithoutMetadata`) or none, and the host's helpers name the acting player. It fires at the `Block.destroy` call that vanilla's `ServerPlayerGameMode.destroyBlock` makes only once `Level.removeBlock` succeeded: after the removal and before a creative player's return and `playerDestroy`'s item drops, statistics and experience. A break `break_block` cancels, or one that removes nothing, is not heard; neither is a level-side break (a piston, water, an explosion): those never go through `destroyBlock`. The block entity is read before the removal only while a mod listens, because the entity is gone afterwards and a `BlockEntityRef` would be stale.
  - **Client (`HostSide::Client`)**: fires for the local player's predicted break (`MultiPlayerGameMode.destroyBlock`) right after the predicted removal changed the block. `event.state` is the block read before the removal (vanilla's `oldState`), and `event.block_entity` is always `None`. Listeners may play local effects (particles, sounds) with no authoritative writes. Another player's break is not heard, nor is a break refused before prediction (adventure without `can_break`, spectator, creative-restricted item, outside the world border, or a debug stick).
  - Because `state` differs by side and `block_entity` is always `None` on the client, match `HostSide::Server` or `HostSide::Client` explicitly. There is no NeoForge event for this moment: the name and contract are this fork's."#]
    #[hook(
        side = "both",
        version = 2,
        contract = "listen",
        neoforge = "none (NeoForge has no event for Block.destroy; BreakEvent fires before the removal)"
    )]
    fn player_destroyed_block();
}
