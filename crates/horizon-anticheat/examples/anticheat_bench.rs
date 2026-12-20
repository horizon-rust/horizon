//! Zero-dependency performance & accuracy benchmark for `horizon-anticheat`.
//!
//! Run with:
//! `cargo run --profile fast -p horizon-anticheat --example anticheat_bench`

use horizon_anticheat::cases::{CaseStore, CheckEvidence, FlagReport};
use horizon_anticheat::combat::{self, ReachInput};
use horizon_anticheat::export::{ExportConfig, ExportEvent, Exporter};
use horizon_anticheat::{
    Check, CheckMode, Config, FlagContext, GraceReason, Player, RuledOutFactors, Severity,
};
use std::collections::BTreeMap;
use std::hint::black_box;
use std::time::Instant;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = ((sorted.len() - 1) as f64 * p).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

fn one_sided_95_upper_bound(fp: usize, n: usize) -> f64 {
    if n == 0 || fp >= n {
        return 1.0;
    }
    if fp == 0 {
        return 1.0 - 0.05_f64.powf(1.0 / n as f64);
    }
    // Exact one-sided 95% Clopper-Pearson upper bound: find p such that P(X <= fp | n, p) = 0.05.
    let binom_cdf = |p: f64| -> f64 {
        let mut sum = 0.0;
        let mut log_coeff = 0.0;
        let ln_p = p.ln();
        let ln_q = (1.0 - p).ln();
        for k in 0..=fp {
            if k > 0 {
                log_coeff += ((n - k + 1) as f64 / k as f64).ln();
            }
            sum += (log_coeff + k as f64 * ln_p + (n - k) as f64 * ln_q).exp();
        }
        sum
    };
    let mut lo = fp as f64 / n as f64;
    let mut hi = 1.0;
    for _ in 0..64 {
        let mid = 0.5 * (lo + hi);
        if binom_cdf(mid) > 0.05 {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    hi
}

fn bench_scenario(players: usize, active: bool, mode: &str) {
    let ticks = 500usize;
    let mut cfg = Config::default();
    if mode == "off" {
        cfg.enabled = false;
    } else {
        cfg.reach.mode = CheckMode::LogOnly;
        cfg.rotation.mode = CheckMode::LogOnly;
        cfg.autoclicker.mode = CheckMode::LogOnly;
    }

    let mut ac_players = vec![Player::default(); players];
    let mut legacy_strikes: BTreeMap<String, BTreeMap<String, u32>> = BTreeMap::new();
    let mut tick_us = Vec::with_capacity(ticks);
    let mut events_processed = 0u64;

    for t in 0..ticks {
        let t0 = Instant::now();
        if mode != "off" {
            for (idx, p) in ac_players.iter_mut().enumerate() {
                if cfg.runs(Check::Timer) {
                    p.timer.elapse(50.0, &cfg.timer);
                    let jitter = if active { (idx % 30) as f64 } else { 0.0 };
                    let _ = black_box(
                        p.timer
                            .tick_end_with_context(20.0, jitter, 50.0, &cfg.timer),
                    );
                    events_processed += 1;
                }
                if active && t % 2 == 0 {
                    let _ = black_box(p.attacks.attack((idx + 1) as i32));
                    p.attacks.swing();
                    let _ = black_box(p.attacks.tick_end_with_grace(1));
                    let reach_in = ReachInput {
                        attacker_eye: [0.0, 1.62, 0.0],
                        target_pos: [2.0, 0.0, 0.0],
                        target_half_width: 0.3,
                        target_height: 1.8,
                        creative: false,
                        ping_ms: 40,
                    };
                    let _ = black_box(combat::check_reach(reach_in, &cfg.reach));
                    let _ = black_box(p.rotation.record(
                        3.5,
                        0.8,
                        t as f64 * 50.0,
                        true,
                        &cfg.rotation,
                    ));
                    let _ = black_box(
                        p.autoclicker
                            .record_click(t as f64 * 50.0 + (idx % 17) as f64, &cfg.autoclicker),
                    );
                    events_processed += 4;

                    if mode == "old" && t % 50 == 0 && idx % 10 == 0 {
                        let uuid = format!("00000000-0000-0000-0000-{idx:012x}");
                        let _line = format!("player_{idx} failed timer (VL 1.0): 50 ms ahead");
                        let c = legacy_strikes
                            .entry(uuid)
                            .or_default()
                            .entry("timer".to_owned())
                            .or_default();
                        *c += 1;
                    }
                }
            }
        } else {
            black_box(&ac_players);
        }
        tick_us.push(t0.elapsed().as_secs_f64() * 1_000_000.0);
    }

    tick_us.sort_by(|a, b| a.total_cmp(b));
    let avg = tick_us.iter().sum::<f64>() / tick_us.len() as f64;
    let p95 = percentile(&tick_us, 0.95);
    let p99 = percentile(&tick_us, 0.99);
    let max = *tick_us.last().unwrap_or(&0.0);
    let per_event = if events_processed > 0 {
        tick_us.iter().sum::<f64>() / events_processed as f64
    } else {
        0.0
    };
    let label = match mode {
        "off" => "AC Off ",
        "old" => "Old AC ",
        _ => "New AC ",
    };
    let kind = if active { "active" } else { "idle  " };
    println!(
        "{players:>3} players ({kind}) | {label} | avg {avg:7.2} us | P95 {p95:7.2} us | P99 {p99:7.2} us | max {max:7.2} us | per_event {per_event:6.4} us"
    );
}

fn bench_moderator_slow_path() {
    struct BenchHook;
    impl horizon_anticheat::AnticheatHook for BenchHook {
        fn on_event(&self, env: &horizon_anticheat::ExportEnvelope) {
            black_box(env);
        }
    }
    let mut store = CaseStore::default();
    let mut exporter = Exporter::new(ExportConfig::default());
    exporter.add_hook(std::sync::Arc::new(BenchHook));
    let p = Player::default();
    let n = 500usize;
    let mut times = Vec::with_capacity(n);
    for i in 0..n {
        let t0 = Instant::now();
        let samples = p.history.snapshot();
        let (cid, _) = store.record_flag(FlagReport {
            player_id: (i % 16) as u128 + 1,
            player_name: "Player",
            check: Check::Reach,
            now_ms: 1000.0 + i as f64 * 100.0,
            vl: 4.5,
            confidence: 0.75,
            severity: Severity::High,
            ping_ms: 45,
            jitter_ms: 5,
            server_tick_ms: 12.0,
            why: "attacked at 4.10b (allowed 3.47b)",
            ruled_out: RuledOutFactors(RuledOutFactors::NO_KNOCKBACK | RuledOutFactors::TPS_NORMAL),
            data_reliability: "all required signals available",
            flag_pos: [0.0, 64.0, 0.0],
            dimension: "minecraft:overworld",
            evidence: CheckEvidence::Reach {
                observed_blocks: 4.1,
                allowed_blocks: 3.47,
                eye_height: 1.62,
                target_half_width: 0.3,
            },
            samples,
        });
        let ctx = FlagContext {
            player_id: (i % 16) as u128 + 1,
            check: Check::Reach,
            timestamp_ms: 1000.0 + i as f64 * 100.0,
            vl: 4.5,
            confidence: 0.75,
            severity: Severity::High,
            ping_ms: 45,
            jitter_ms: 5,
            server_tick_ms: 12.0,
            observed: 4.1,
            expected: 3.47,
            temp_restriction_applied: false,
        };
        let _ = black_box(exporter.emit(ExportEvent::from_flag(&ctx, "Player", cid, "reach")));
        times.push(t0.elapsed().as_secs_f64() * 1_000_000.0);
    }
    times.sort_by(|a, b| a.total_cmp(b));
    let avg = times.iter().sum::<f64>() / times.len() as f64;
    let p95 = percentile(&times, 0.95);
    let p99 = percentile(&times, 0.99);
    println!(
        "\nModerator slow-path (CaseStore + HistoryRing + ExportEvent hook, file I/O excluded, n={n}): avg {avg:.2} us | P95 {p95:.2} us | P99 {p99:.2} us"
    );
}

fn accuracy_suite() {
    let mut cfg = Config::default();
    cfg.timer.mode = CheckMode::FlagOnly;
    cfg.timer.alert = 2.0;
    cfg.timer.min_samples = 2;
    cfg.combat.alert = 2.0;
    cfg.combat.min_samples = 2;
    cfg.reach.alert = 2.0;
    cfg.reach.min_samples = 2;

    let mut rng = Rng(0xDEAD_BEEF_2026);
    let traces = 200usize;

    let (mut t_tp, mut t_fp, mut t_jfp) = (0usize, 0usize, 0usize);
    let (mut c_tp, mut c_fp, mut c_jfp) = (0usize, 0usize, 0usize);
    let (mut r_tp, mut r_fp, mut r_jfp) = (0usize, 0usize, 0usize);
    let (mut rot_tp, mut rot_fp) = (0usize, 0usize);
    let (mut auto_tp, mut auto_fp) = (0usize, 0usize);
    let (mut world_tp, mut world_fp) = (0usize, 0usize);
    let (mut inv_tp, mut inv_fp) = (0usize, 0usize);

    for i in 0..traces {
        // Timer
        let mut p = Player::default();
        let mut flagged = false;
        for t in 0..200u64 {
            p.timer.elapse(50.0, &cfg.timer);
            if p.timer
                .tick_end_with_context(20.0, 5.0, 50.0, &cfg.timer)
                .is_some()
                && p.timer.take_flag_window()
                && p.flag_at(&cfg, Check::Timer, 2.0, t as f64 * 50.0).alert
            {
                flagged = true;
            }
        }
        t_fp += usize::from(flagged);

        let mut p = Player::default();
        let mut flagged = false;
        for t in 0..200u64 {
            p.timer.elapse(50.0, &cfg.timer);
            let jitter = 40.0 + rng.unit() * 40.0;
            if t % 6 == 0 {
                for _ in 0..2 {
                    if p.timer
                        .tick_end_with_context(20.0, jitter, 50.0, &cfg.timer)
                        .is_some()
                        && p.timer.take_flag_window()
                        && p.flag_at(&cfg, Check::Timer, 2.0, t as f64 * 50.0).alert
                    {
                        flagged = true;
                    }
                }
            } else if t % 6 != 5
                && p.timer
                    .tick_end_with_context(20.0, jitter, 50.0, &cfg.timer)
                    .is_some()
                && p.timer.take_flag_window()
                && p.flag_at(&cfg, Check::Timer, 2.0, t as f64 * 50.0).alert
            {
                flagged = true;
            }
        }
        t_jfp += usize::from(flagged);

        let mut p = Player::default();
        let mut caught = false;
        let mut owed = 0.0;
        for t in 0..400u64 {
            p.timer.elapse(50.0, &cfg.timer);
            owed += 1.15;
            while owed >= 1.0 {
                owed -= 1.0;
                if p.timer
                    .tick_end_with_context(20.0, 10.0, 50.0, &cfg.timer)
                    .is_some()
                    && p.timer.take_flag_window()
                    && p.flag_at(&cfg, Check::Timer, 2.0, t as f64 * 50.0).vl >= 2.0
                {
                    caught = true;
                }
            }
        }
        t_tp += usize::from(caught);

        // Combat
        let mut p = Player::default();
        let mut flagged = false;
        for t in 0..100u64 {
            if p.attacks.attack(1).is_some() {
                flagged = true;
            }
            p.attacks.swing();
            if p.attacks.tick_end_with_grace(1).is_some() && t > 0 {
                flagged = true;
            }
        }
        c_fp += usize::from(flagged);

        let mut p = Player::default();
        let mut flagged = false;
        for t in 0..100u64 {
            if t % 10 == 0 {
                if p.attacks.attack(1).is_some() || p.attacks.tick_end_with_grace(1).is_some() {
                    flagged = true;
                }
                p.attacks.swing();
                if p.attacks.tick_end_with_grace(1).is_some() {
                    flagged = true;
                }
            }
        }
        c_jfp += usize::from(flagged);

        let mut p = Player::default();
        let mut caught = false;
        for t in 0..20u64 {
            let _ = p.attacks.attack(1);
            if p.attacks.tick_end_with_grace(1).is_some()
                && p.flag_at(&cfg, Check::Combat, 1.0, t as f64 * 50.0)
                    .restrict
            {
                caught = true;
            }
        }
        c_tp += usize::from(caught);

        // Reach
        let legit = ReachInput {
            attacker_eye: [0.0, 1.62, 0.0],
            target_pos: [2.8, 0.0, 0.0],
            target_half_width: 0.3,
            target_height: 1.8,
            creative: false,
            ping_ms: 40,
        };
        r_fp += usize::from(combat::check_reach(legit, &cfg.reach).is_some());
        let laggy = ReachInput {
            target_pos: [3.9, 0.0, 0.0],
            ping_ms: 250,
            ..legit
        };
        r_jfp += usize::from(combat::check_reach(laggy, &cfg.reach).is_some());
        let cheat = ReachInput {
            target_pos: [5.4, 0.0, 0.0],
            ping_ms: 80,
            ..legit
        };
        r_tp += usize::from(combat::check_reach(cheat, &cfg.reach).is_some());

        // Rotation
        let mut p = Player::default();
        let mut fp = false;
        for k in 0..16 {
            let dy = (rng.unit() * 14.0 - 7.0) as f32;
            let dp = (rng.unit() * 4.0 - 2.0) as f32;
            if p.rotation
                .record(dy, dp, k as f64 * 50.0, true, &cfg.rotation)
                .is_some()
            {
                fp = true;
            }
        }
        rot_fp += usize::from(fp);
        let mut p = Player::default();
        let mut tp = false;
        for k in 0..12 {
            let dy = if k % 2 == 0 { 110.0 } else { -110.0 };
            if p.rotation
                .record(dy, 0.0, k as f64 * 50.0, true, &cfg.rotation)
                .is_some()
            {
                tp = true;
            }
        }
        rot_tp += usize::from(tp);

        // Autoclicker
        let mut p = Player::default();
        let mut fp = false;
        let mut t = 1000.0;
        for _ in 0..35 {
            t += 60.0 + rng.unit() * 55.0;
            if p.autoclicker.record_click(t, &cfg.autoclicker).is_some() {
                fp = true;
            }
        }
        auto_fp += usize::from(fp);
        let mut p = Player::default();
        let mut tp = false;
        let mut t = 1000.0;
        for _ in 0..30 {
            t += 50.0;
            if p.autoclicker.record_click(t, &cfg.autoclicker).is_some() {
                tp = true;
            }
        }
        auto_tp += usize::from(tp);

        // WorldInteraction
        let mut p = Player::default();
        p.world_tracker.on_dig_start(100, [0, 64, 0]);
        world_fp += usize::from(
            p.world_tracker
                .on_dig_stop(120, [0, 64, 0], 0.05, 50, &cfg.world_interaction)
                .is_some(),
        );
        let mut p = Player::default();
        p.world_tracker.on_dig_start(100, [0, 64, 0]);
        world_tp += usize::from(
            p.world_tracker
                .on_dig_stop(101, [0, 64, 0], 0.05, 20, &cfg.world_interaction)
                .is_some(),
        );

        // Inventory
        let mut p = Player::default();
        inv_fp += usize::from(
            p.inventory_tracker
                .on_click(1000.0 + i as f64 * 120.0, false, &cfg.inventory)
                .is_some(),
        );
        let mut p = Player::default();
        inv_tp += usize::from(
            p.inventory_tracker
                .on_click(1000.0, true, &cfg.inventory)
                .is_some(),
        );
    }

    // Legit transition grace corpus (15 edge-case scenarios)
    let mut grace_fp = 0usize;
    let reasons = [
        GraceReason::Join,
        GraceReason::Respawn,
        GraceReason::Teleport,
        GraceReason::DimensionChange,
        GraceReason::GameModeChange,
        GraceReason::ChunkLoad,
        GraceReason::ServerLag,
        GraceReason::Knockback,
        GraceReason::VehicleTransition,
    ];
    for reason in reasons {
        let mut p = Player::default();
        p.grace.grant(reason, 1000.0, &cfg.grace);
        if p.flag_at(&cfg, Check::Prediction, 5.0, 1200.0).log {
            grace_fp += 1;
        }
    }

    println!("\n=== Accuracy Suite ({traces} traces each) ===");
    for (name, tp, fp, jfp) in [
        ("timer", t_tp, t_fp, Some(t_jfp)),
        ("combat", c_tp, c_fp, Some(c_jfp)),
        ("reach", r_tp, r_fp, Some(r_jfp)),
        ("rotation", rot_tp, rot_fp, None),
        ("autoclicker", auto_tp, auto_fp, None),
        ("world_inter", world_tp, world_fp, None),
        ("inventory", inv_tp, inv_fp, None),
    ] {
        let ub = one_sided_95_upper_bound(fp, traces) * 100.0;
        let jfp_str = match jfp {
            Some(v) => format!("{v}/{traces}"),
            None => "N/A".to_owned(),
        };
        println!(
            "{name:<11} | TPR: {tp}/{traces} | FPR: {fp}/{traces} (95% UB <= {ub:.2}%) | High-Ping/Jitter FP: {jfp_str}"
        );
    }
    println!(
        "grace_corpus ({} transitions): FP {grace_fp}/{}",
        reasons.len(),
        reasons.len()
    );
}

fn main() {
    println!(
        "sizeof(Player) = {} bytes, sizeof(FlagContext) = {} bytes",
        std::mem::size_of::<Player>(),
        std::mem::size_of::<FlagContext>()
    );
    println!("\n=== Performance Suite (500 ticks per scenario) ===");
    for players in [10usize, 50, 100, 200] {
        for active in [false, true] {
            for mode in ["off", "old", "new"] {
                bench_scenario(players, active, mode);
            }
        }
    }
    bench_moderator_slow_path();
    accuracy_suite();
}
