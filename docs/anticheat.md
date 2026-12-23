# The dedicated server's anticheat

Horizon's dedicated server checks player packets and movement beyond vanilla's built-in checks. It is **on** by default, **never auto-bans**, and **auto-kick is disabled by default** (`[anticheat.punishment] allow_auto_kick = false`). Permanent punishments are always issued manually by moderators.

## Check Modes

Each check runs in one of five modes (`mode`):
- `disabled`: skipped completely on the hot path.
- `log_only`: records structured `FlagContext` lines to `logs/anticheat.log` (default for `timer`, `prediction`, `blatant`, `reach`, `rotation`, `autoclicker`, `criticals`, `world_interaction`, `inventory`).
- `alert_only`: logs and notifies online moderators / console without escalating into tracked review cases or restrictions.
- `flag_only`: logs, notifies moderators, and records review cases (`CaseStore`) without restricting actions.
- `flag_and_temporary_restriction`: logs, notifies moderators, records review cases, and temporarily restricts only the targeted invalid action (e.g., drops invalid `combat` attacks or false `ground` claims; default for `combat` and `ground`).

## Configuration (`server.toml`)

```toml
[anticheat]
enabled = true             # false: vanilla's checks only
alerts = true              # tell online moderators (alert_level, default 2) in their chat
alert_level = 2
log = "logs/anticheat.log" # structured flag log; "" writes none
lenient_floating = false   # true: spare floating near collidable entities
observation_window_ms = 5000.0

[anticheat.punishment]
allow_auto_kick = false    # master switch (default OFF); auto-ban is intentionally absent
kick_reason = "Unusual movement or combat activity detected"

[anticheat.budget]
max_replay_ticks_per_server_tick = 256
max_tick_budget_us = 2000

[anticheat.jitter]
unstable_jitter_ms = 80
skip_jitter_ms = 150

[anticheat.circuit_breaker]
enabled = true
window_ms = 30000.0
max_distinct_players = 5
max_flags_in_window = 30
cooldown_ms = 300000.0
downgrade_to = "log_only"

[anticheat.export]
enabled = false
path = "logs/anticheat-events.jsonl"
max_mb = 50
retention_days = 14
```

### Migration from Legacy `strikes` Configuration
- Legacy `anticheat.strikes` and automatic bans have been removed.
- Use per-check `mode = "flag_and_temporary_restriction"` for targeted action drops, and `[anticheat.punishment] allow_auto_kick = true` + per-check `auto_kick = true` + `kick_vl` only if your SMP explicitly opts in to auto-kick.

## Checks Overview

| Check | Default Mode | Thresholds (`restrict`, `alert`, `decay`, `min_samples`) | Catches |
|---|---|---|---|
| `combat` | `flag_and_temporary_restriction` | `3.0`, `6.0`, `0.5`, `2` (1000 ms) | Missing swing (`NoSwing`), multi-target same-tick (`TwoTargets`) |
| `ground` | `flag_and_temporary_restriction` | `4.0`, `8.0`, `2.0`, `2` (500 ms) | False ground claims (no-fall, jesus); drops claim only |
| `timer` | `log_only` | `2.0`, `2.0`, `0.05`, `2` | Client clock speed-up with jitter/TPS-spike tolerance |
| `prediction` | `log_only` | `5.0`, `15.0`, `2.0`, `2` | Vanilla movement replay deviation (speed, step, fly, jesus) |
| `blatant` | `log_only` | `20.0`, `20.0`, `1.0`, `2` (500 ms) | Gross speed / air hover + shadow score |
| `reach` | `log_only` | `5.0`, `8.0`, `0.5`, `3` | Lag-compensated PvP reach + hitbox ray deviation |
| `rotation` | `log_only` | `8.0`, `10.0`, `0.4`, `2` | Snap-and-return spikes and constant-velocity aimbot sweeps |
| `autoclicker` | `log_only` | `8.0`, `10.0`, `0.4`, `2` | Low-variance / low-entropy robotic click cadence (never flags human jitter) |
| `criticals` | `log_only` | `6.0`, `8.0`, `0.5`, `3` | Attacks claiming on-ground state with active fall distance |
| `world_interaction` | `log_only` | `8.0`, `10.0`, `0.5`, `2` | Fast-break, same-tick nuker, fast-place/scaffold bursts |
| `inventory` | `log_only` | `6.0`, `8.0`, `0.5`, `2` | Clicking open containers while actively sprinting or at burst rates |

### Intentionally Omitted Checks
- **Duplication:** Handled by the dedicated `horizon-antidupe` system (WAL, provenance ledger, quarantine, `/antidupe`), not duplicated here.
- **Anti-Xray / Chunk Obfuscation:** Requires server-side chunk packet block masking and reveal-on-exposure in the chunk streaming/meshing pipeline.

## False-Positive Protection & Moderator Review
- **Grace / Mute Windows (`[anticheat.grace]`):** Automatically mutes relevant checks after join, respawn, teleport, dimension/gamemode changes, chunk loads, server lag, knockback, and vehicle transitions.
- **Independent-Signal Rule:** Single isolated signals are capped at `0.65` confidence and `medium` severity; `high`/`critical` requires multiple independent signals corroborating within the sliding observation window.
- **FP Circuit Breaker:** If a check flags abnormally across multiple players in a short window, it automatically downgrades to `log_only` and alerts moderators of a calibration issue.
- **Moderator Commands (`/anticheat`):** `status`, `alerts on|off`, `top`, `cases [check]`, `case <id>`, `history <player>`, `spectate <id>`, and `label <id> <cheat|legit|unsure> [note]`. See [docs/anticheat-moderator-guide.md](anticheat-moderator-guide.md).
- **Hash-chained JSONL Export (`schema_version: 1`):** Each record carries `seq`, `prev_hash`, and chained SHA-256 `integrity_hash`. The hashes have no key, so this is not a signature: `verify_chain` finds an accidental or careless edit, but not a chain someone recomputed after editing it, nor records cut from the end. External wrappers (Discord, web panels) can implement `AnticheatHook` or tail the JSONL file; external routing is intentionally out of scope.

### `packets` check details
- **Values, Repeats, Tick order, Answers** (31 rules read from the vanilla 26.3 client; see `crates/horizon-anticheat/src/packets.rs`). It only flags and never drops a packet or sends the player back, regardless of mode. After a Login or Respawn, rules comparing with earlier packets forget prior state and stay quiet for 10 client ticks.

## Reviewing prediction corrections

Set `log_only_unanswered = true` in `[anticheat.prediction]` to log delayed
ping replies without adding violation points. Replay history stays bounded.
Set `alerts_only = true` in `[anticheat.recorder]` to open windows on alerts
(at most one new window per minute per player, across regions). Clean samples still apply.
Both default to false.

Run `python3 tools/anticheat_review.py logs/anticheat.log --split YYYY-MM-DD`
with logs oldest first. Supply `--since` to restrict the reference period to
the same correction settings. Use `--details` privately to see names and
client labels. Brand and build are self-reported. Old logs share an unknown group.

The report groups flags separated by at most ten seconds, excludes ping incidents
and uses the first logged movement discrepancy per group. It measures horizontal
distance minus replay distance and signed height difference. For each measure it
ranks the observation against earlier account medians for that client, ground/air,
sprint and jump state, excluding the subject. It reports the median rank over at
least three matched incidents with at least ten peers each. These are ranks among
flagged players. Logs select the worst tick, omit clean turns and cannot establish
intent, actual gain, independence or the probability of cheating.

## Flag windows

`prediction` logs only by default because real players can hit edge cases that synthetic fuzzers do not model. The recorder keeps bounded movement windows around flags (off by default):

```toml
[anticheat.recorder]
enabled = false
dir = "anticheat-windows"   # relative to the server's folder
before_seconds = 30         # kept before a flag
after_seconds = 10          # recorded after it; a flag in an open window extends it...
max_seconds = 120           # ...to at most this long
sample_rate = 0.01          # share of player-minutes of clean play written too
min_free_gb = 5             # no window written with less disk free
max_mb_per_day = 500        # nor once the day's windows reach this
max_total_mb = 0            # cap on all windows together; 0 (default) is none
retention_days = 14         # older windows are deleted
record_pvp_deaths = true    # also persist involved participants' windows on PvP deaths
```
