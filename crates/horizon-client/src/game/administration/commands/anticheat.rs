//! `/anticheat` moderator commands: `top [minutes]`, `alerts on|off`, `status`,
//! `cases [check]`, `case <id>`, `history <player>`, `spectate <id>`, and `label`.
use super::{Arg, Context, Game, R, Text, err};
use horizon_anticheat::{EnglishCatalog, ExportEvent, LabelDecision, MessageCatalog, MessageKey};
use horizon_client::command::{Dispatcher, args::ArgType};
use std::sync::PoisonError;
use std::time::Duration;

const DEFAULT_MINUTES: i32 = 15;
const MAX_MINUTES: i32 = 60;
const TOP_PLAYERS: usize = 10;

pub(in crate::game) fn register(tree: &mut Dispatcher, level: u8) {
    if let Some(root) = tree.find("anticheat") {
        let has = |command| {
            tree.nodes[root]
                .children
                .iter()
                .any(|&child| tree.nodes[child].command == Some(command))
        };
        if has("anticheat.status") {
            return;
        }
        tree.nodes[0].children.retain(|&child| child != root);
    }
    let root = tree.literal(0, "anticheat");
    tree.requires(root, level);

    let top = tree.literal(root, "top");
    tree.executes(top, "anticheat.top");
    let minutes = tree.argument(
        top,
        "minutes",
        ArgType::Integer {
            min: 1,
            max: MAX_MINUTES,
        },
    );
    tree.executes(minutes, "anticheat.top");

    let alerts = tree.literal(root, "alerts");
    for (word, id) in [
        ("on", "anticheat.alerts.on"),
        ("off", "anticheat.alerts.off"),
    ] {
        let node = tree.literal(alerts, word);
        tree.executes(node, id);
    }

    let status = tree.literal(root, "status");
    tree.executes(status, "anticheat.status");

    let cases = tree.literal(root, "cases");
    tree.executes(cases, "anticheat.cases");
    let filter = tree.argument(cases, "check", ArgType::Word);
    tree.executes(filter, "anticheat.cases");

    let case = tree.literal(root, "case");
    let case_id = tree.argument(
        case,
        "id",
        ArgType::Integer {
            min: 1,
            max: i32::MAX,
        },
    );
    tree.executes(case_id, "anticheat.case");

    let history = tree.literal(root, "history");
    let player = tree.argument(history, "player", ArgType::Word);
    tree.executes(player, "anticheat.history");

    let spectate = tree.literal(root, "spectate");
    let spec_id = tree.argument(
        spectate,
        "id",
        ArgType::Integer {
            min: 1,
            max: i32::MAX,
        },
    );
    tree.executes(spec_id, "anticheat.spectate");

    let label = tree.literal(root, "label");
    let label_id = tree.argument(
        label,
        "id",
        ArgType::Integer {
            min: 1,
            max: i32::MAX,
        },
    );
    let decision = tree.argument(label_id, "decision", ArgType::Word);
    tree.executes(decision, "anticheat.label");
    let note = tree.argument(decision, "note", ArgType::Greedy);
    tree.executes(note, "anticheat.label");
}

impl Game<'_> {
    pub(super) fn cmd_anticheat(&mut self, id: &str, ctx: &Context) -> R<i32> {
        let unavailable = || err("command.unknown.command", &[]);
        let host = self.lan.as_mut().ok_or_else(unavailable)?;
        let level = host.hub.anticheat_command_level().ok_or_else(unavailable)?;
        if self.ui.registries.permission < level {
            return Err(unavailable());
        }
        // As `/antidupe`: a silent source gets no output, and only a guest or the console asks
        // (not rcon, a command block, a command-block cart or an entity).
        if self.command_source.is_some_and(|source| source.silent) {
            return Ok(0);
        }
        let from_console = !self.rcon_source
            && self.command_source.is_some_and(|source| {
                !source.origin_player && source.block.is_none() && source.cart.is_none()
            });
        if self.lan_acting.is_none() && !from_console {
            return Err(unavailable());
        }
        let ac = host.hub.anticheat.as_ref().ok_or_else(unavailable)?;
        let mod_name = if let Some(conn) = self.lan_acting {
            host.hub
                .guest(conn)
                .map(|g| g.name.clone())
                .unwrap_or_else(|| "Moderator".to_owned())
        } else {
            "Console".to_owned()
        };
        let catalog = EnglishCatalog;

        match id {
            "anticheat.top" => {
                let minutes = match ctx.get("minutes") {
                    Some(Arg::Int(n)) => *n,
                    _ => DEFAULT_MINUTES,
                };
                let lines = ac.top_flags(Duration::from_secs(minutes as u64 * 60), TOP_PLAYERS);
                if lines.is_empty() {
                    self.system_message(Text::tr("horizon.anticheat.top.none", &[&minutes]));
                    return Ok(0);
                }
                self.system_message(Text::tr("horizon.anticheat.top.header", &[&minutes]));
                for line in lines {
                    self.system_message(Text::literal(line));
                }
                Ok(1)
            }
            "anticheat.alerts.on" | "anticheat.alerts.off" => {
                // The alert switch is per player: the console has no chat to quiet.
                let uuid = self
                    .lan_acting
                    .and_then(|conn| host.hub.guest(conn))
                    .map(|g| g.uuid)
                    .ok_or_else(unavailable)?;
                let on = id == "anticheat.alerts.on";
                ac.set_alerts_for(uuid, on);
                self.system_message(Text::tr(
                    if on {
                        "horizon.anticheat.alerts.on"
                    } else {
                        "horizon.anticheat.alerts.off"
                    },
                    &[],
                ));
                Ok(1)
            }
            "anticheat.status" => {
                let case_count = ac
                    .cases
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .list_cases(None, 256)
                    .len();
                let export = match (ac.config.export.enabled, ac.export_failing()) {
                    (false, _) => "off",
                    (true, false) => "on",
                    (true, true) => "failing",
                };
                let line = format!(
                    "Anticheat: enabled={}, alerts={}, budget_skips={}, unstable_jitter_skips={}, cases={case_count}, export={export}",
                    ac.config.enabled, ac.config.alerts, ac.budget_skips, ac.skips.unstable_jitter,
                );
                self.feedback_unbroadcast(Text::literal(line));
                Ok(1)
            }
            "anticheat.cases" => {
                let filter = match ctx.get("check") {
                    Some(Arg::Str(s)) => Some(s.as_str()),
                    _ => None,
                };
                let lines: Vec<String> = {
                    let cases = ac.cases.lock().unwrap_or_else(PoisonError::into_inner);
                    cases
                        .list_cases(filter, 10)
                        .into_iter()
                        .map(|c| {
                            let label = c
                                .label
                                .as_ref()
                                .map_or("unlabeled", |l| l.decision.as_str());
                            format!(
                                "#{} {} | {} | {} | conf {:.0}% | peak VL {:.1} | x{} | {} | [{}]",
                                c.id,
                                c.player_name,
                                c.check,
                                c.severity.as_str(),
                                c.confidence * 100.0,
                                c.peak_vl,
                                c.flag_count,
                                c.recommended_action.as_str(),
                                label,
                            )
                        })
                        .collect()
                };
                if lines.is_empty() {
                    self.feedback_unbroadcast(Text::literal("No matching cases."));
                } else {
                    self.feedback_unbroadcast(Text::literal("Priority cases:"));
                    for line in lines {
                        self.feedback_unbroadcast(Text::literal(line));
                    }
                }
                Ok(1)
            }
            "anticheat.case" => {
                let Some(Arg::Int(raw_id)) = ctx.get("id") else {
                    return Err(unavailable());
                };
                let cid = *raw_id as u64;
                let lines: Option<Vec<String>> = {
                    let cases = ac.cases.lock().unwrap_or_else(PoisonError::into_inner);
                    cases.get_case(cid).map(|c| {
                        let mut out = vec![
                            format!(
                                "Case #{} — {} ({}, {}, conf {:.0}%, action {})",
                                c.id,
                                c.player_name,
                                c.check,
                                c.severity.as_str(),
                                c.confidence * 100.0,
                                c.recommended_action.as_str(),
                            ),
                            format!(
                                "Flags: {} | Total VL {:.1} (peak {:.1}) | Ping {}ms (jitter {}ms) | Tick {:.1}ms",
                                c.flag_count,
                                c.total_vl,
                                c.peak_vl,
                                c.ping_ms,
                                c.jitter_ms,
                                c.server_tick_ms,
                            ),
                            format!("Why: {}", c.why),
                            format!("Ruled out: {}", c.ruled_out),
                            format!("Data: {}", c.data_reliability),
                            format!(
                                "Location: {} at {:.2} {:.2} {:.2} ({} samples)",
                                c.dimension,
                                c.flag_pos[0],
                                c.flag_pos[1],
                                c.flag_pos[2],
                                c.samples.len(),
                            ),
                        ];
                        if c.updated_ms > c.flagged_ms {
                            out.push(format!("Latest flag: {} — {}", c.last_check, c.last_why));
                        }
                        if let Some(l) = &c.label {
                            out.push(format!(
                                "Label: {} by {} ({})",
                                l.decision.as_str(),
                                l.moderator,
                                l.note
                            ));
                        }
                        out
                    })
                };
                let Some(lines) = lines else {
                    self.feedback_unbroadcast(Text::literal(format!("Case #{cid} not found.")));
                    return Ok(0);
                };
                for line in lines {
                    self.feedback_unbroadcast(Text::literal(line));
                }
                Ok(1)
            }
            "anticheat.history" => {
                let Some(Arg::Str(player)) = ctx.get("player") else {
                    return Err(unavailable());
                };
                let summary: Option<String> = {
                    let cases = ac.cases.lock().unwrap_or_else(PoisonError::into_inner);
                    cases.profile_by_name(player).map(|p| {
                        let recent: Vec<String> = p
                            .recent_case_ids
                            .iter()
                            .map(|id| format!("#{id}"))
                            .collect();
                        format!(
                            "{}: flags={}, cases={}, labels(cheat={}, legit={}), recent=[{}]",
                            p.player_name,
                            p.total_flags,
                            p.total_cases,
                            p.cheat_labels,
                            p.legit_labels,
                            recent.join(", "),
                        )
                    })
                };
                match summary {
                    Some(line) => self.feedback_unbroadcast(Text::literal(line)),
                    None => self.feedback_unbroadcast(Text::literal(format!(
                        "No history found for {player}."
                    ))),
                }
                Ok(1)
            }
            "anticheat.spectate" => {
                let Some(Arg::Int(raw_id)) = ctx.get("id") else {
                    return Err(unavailable());
                };
                let cid = *raw_id as u64;
                if self.lan_acting.is_none() {
                    self.feedback_unbroadcast(Text::literal(
                        "Only an in-game moderator can spectate a case.",
                    ));
                    return Ok(0);
                }
                if self.ui.registries.permission < 2 {
                    self.feedback_unbroadcast(Text::literal(
                        "Spectating a case requires operator permission level 2.",
                    ));
                    return Ok(0);
                }
                let target = {
                    let cases = ac.cases.lock().unwrap_or_else(PoisonError::into_inner);
                    cases
                        .get_case(cid)
                        .map(|c| (c.flag_pos, c.dimension.clone()))
                };
                let Some((pos, dim)) = target else {
                    self.feedback_unbroadcast(Text::literal(format!("Case #{cid} not found.")));
                    return Ok(0);
                };
                let gm_ok = self.run_command(&format!("gamemode spectator {mod_name}"));
                let tp_ok = self.run_command(&format!(
                    "execute in {dim} run tp {mod_name} {:.2} {:.2} {:.2}",
                    pos[0], pos[1], pos[2]
                ));
                if !(gm_ok && tp_ok) {
                    self.feedback_unbroadcast(Text::literal(format!(
                        "Failed to spectate case #{cid} in {dim}."
                    )));
                    return Ok(0);
                }
                self.feedback_unbroadcast(Text::literal(format!(
                    "Teleported to case #{cid} ({dim} at {:.2}, {:.2}, {:.2}) in spectator mode.",
                    pos[0], pos[1], pos[2]
                )));
                Ok(1)
            }
            "anticheat.label" => {
                let Some(Arg::Int(raw_id)) = ctx.get("id") else {
                    return Err(unavailable());
                };
                let Some(Arg::Str(raw_decision)) = ctx.get("decision") else {
                    return Err(unavailable());
                };
                let Some(decision) = LabelDecision::parse(raw_decision) else {
                    return Err(err("parsing.enum.invalid", &[raw_decision]));
                };
                let note = match ctx.get("note") {
                    Some(Arg::Str(s)) => s.clone(),
                    _ => String::new(),
                };
                let cid = *raw_id as u64;
                let now_ms = ac.now_ms(host.hub.ticks);
                let updated = {
                    let mut cases = ac.cases.lock().unwrap_or_else(PoisonError::into_inner);
                    cases
                        .label_case(cid, decision, &mod_name, &note, now_ms)
                        .is_some()
                };
                if !updated {
                    self.feedback_unbroadcast(Text::literal(format!("Case #{cid} not found.")));
                    return Ok(0);
                }
                let exported = ac.enqueue_export(ExportEvent::ModeratorLabel {
                    case_id: cid,
                    decision: decision.as_str().to_owned(),
                    moderator: mod_name.clone(),
                    note,
                    at_ms: now_ms,
                });
                let msg = catalog.render(&MessageKey::LabelRecorded {
                    case_id: cid,
                    label: decision.as_str(),
                    moderator: &mod_name,
                });
                if exported && ac.export_failing() {
                    self.feedback_unbroadcast(Text::literal(format!(
                        "{msg} (Warning: the JSONL export is failing, the server log says why; this decision may be missing from it.)"
                    )));
                } else if exported {
                    self.feedback_unbroadcast(Text::literal(msg));
                } else {
                    self.feedback_unbroadcast(Text::literal(format!(
                        "{msg} (Warning: export queue full or unavailable; decision was not queued for JSONL export.)"
                    )));
                }
                Ok(1)
            }
            _ => Err(unavailable()),
        }
    }
}
