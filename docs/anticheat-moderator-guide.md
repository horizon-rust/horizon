# Horizon SMP Anticheat Moderator Guide

This guide explains how to triage `/anticheat` alerts and cases quickly without punishing legitimate players.

## Golden Rules for Moderators
1. **Never ban off a single low-confidence or single-signal flag.** Wait for corroborated cases (`high` / `critical` severity or multiple independent checks).
2. **Check the hover / `/anticheat case <id>` context first:**
   - Look at `Ping`, `Jitter`, and `Server tick` (`MSPT > 40ms` indicates server lag).
   - Read `Why:` and `Ruled out:` to see whether knockback, TPS, or ping were already ruled out.
3. **Use `/anticheat spectate <id>`** before issuing manual bans on borderline movement/combat cases.
4. **Always label reviewed cases** with `/anticheat label <id> <cheat|legit|unsure> [note]` so calibration metrics stay accurate.

## Command Reference
- `/anticheat status` — Check enabled state, budget skips, jitter skips, and active case count.
- `/anticheat alerts on|off` — Toggle chat alerts for your own session.
- `/anticheat top` — Top players by total flags and moderator labels.
- `/anticheat cases [check]` — Priority-sorted list of cases (highest severity & confidence first).
- `/anticheat case <id>` — Full case breakdown (`Why`, `Ruled out`, `Data`, ping/jitter/MSPT, location, sample count).
- `/anticheat history <player>` — Session/historical profile for a player (VL resets on disconnect, review history stays bounded).
- `/anticheat spectate <id>` — Switches you to spectator mode and teleports to the flag location.
- `/anticheat label <id> <cheat|legit|unsure> [note]` — Records your verdict into the case store and hash-chained JSONL export.

## Per-Check Triage Guide
- **`timer`:**
  - *Legit causes:* VPN route changes, sudden Wi-Fi stall recovery exceeding 1.3s.
  - *Cheat indicators:* Repeated flags every 10s with low jitter and normal server tick (<25ms).
- **`ground`:**
  - *Legit causes:* Ghost blocks from rapid mining/placing, standing on edge of boats/shulkers.
  - *Cheat indicators:* Repeated `claims the ground in the air` or `on a fluid` while moving across open air/water.
- **`prediction` / `blatant`:**
  - *Legit causes:* Unmodeled piston contraptions, extreme elytra/riptide edge cases, high packet loss.
  - *Cheat indicators:* Consistent horizontal/vertical offset with `Ruled out: ... TPS normal` and low ping.
- **`combat` / `reach` / `rotation` / `autoclicker` / `criticals`:**
  - *Legit causes:* `reach` alone on a fast-retreating target with >200ms ping; high CPS jitter clicking (autoclicker ignores human variance).
  - *Cheat indicators:* Multiple independent combat signals (`reach` + `rotation` snap + `combat` no-swing) in the same case.
- **`world_interaction` / `inventory`:**
  - *Legit causes:* Haste II + Efficiency V instant mining; lag-coalesced block breaks.
  - *Cheat indicators:* `Nuker` (3+ survival breaks in 1 tick) or clicking containers while actively sprinting.

## Manual Real-Client Verification Checklist
The following scenarios require a live graphical client (`horizon-client`) for final sign-off on SMP:
- [ ] Sprint-jumping on packed ice, soul sand, honey blocks, slime blocks, and cobwebs (`prediction` = 0 flags).
- [ ] Swimming in water, bubble columns, and launching with Riptide III trident (`prediction` / `ground` = 0 flags).
- [ ] Elytra flight + firework boosting + landing (`prediction` / `blatant` = 0 flags).
- [ ] PvP with knockback, bow/crossbow, and high-CPS jitter clicking (`combat` / `reach` / `autoclicker` = 0 flags).
- [ ] `/anticheat spectate <id>` teleporting smoothly in spectator mode in-game.
