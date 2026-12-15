//! The `player_pose` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// The player's pose is about to be chosen (`Player.updatePlayerPose`'s `getDesiredPose`: sleeping, swimming, gliding, Riptide's spin, crouching or standing). A mod may replace `pose`; the room check that follows is vanilla's, so a pose that does not fit still falls back to crouching or crawling, and a pose a player never takes (`Pose::Croaking`) is ignored. `effects` are the player's active effects as namespaced ids, `amplifiers` their amplifiers and `durations` their remaining ticks (-1 for infinite), in the same order. The pose is the player's box too, and it reaches other players through the server's copy, which asks the same hook. Fires on both sides with the loop `context` of the side that ticks the player: register the mod on both, and keep the listener a pure function of its inputs. Beyond NeoForge: Java mods mix into `Player.updatePlayerPose`. Diverges from upstream: new hook.
    #[notes = r#"## Player pose

- **`player_pose(context, entity, effects, amplifiers, durations, pose)`**: replace the pose `Player.updatePlayerPose` wants (a blackout effect lays the player down with `Pose::Swimming`). The fit check stays vanilla's. Both sides, loop `context`, pure listener. Diverges from upstream: new hook."#]
    #[hook(
        side = "both",
        contract = "listen",
        context = "loop",
        cancellable = false,
        version = 2,
        target = "horizon_client_lib::motion::native_player_pose",
        neoforge = "none (vanilla Player.updatePlayerPose; NeoForge adds no event for it)"
    )]
    fn player_pose();
}
