//! The selector and score paths a datapack clock runs every tick return what they did before they
//! were made cheap: `tag=` read in place, `type=` first with `scores=`, `@s` in the level in
//! place, the names `execute if score` reads, and the display a silent source still keeps.
use super::*;
use horizon_core::geometry::Vec3;

fn select(game: &mut Game<'_>, text: &str) -> Vec<Target> {
    let selector = horizon_client::command::selector::parse(
        &mut horizon_client::command::Reader::new(text),
        &game.ui.registries,
        true,
    )
    .unwrap();
    game.select(&selector)
}

fn game<'a>(resources: &'a mut Option<std::sync::Arc<crate::game::Resources>>) -> Game<'a> {
    use horizon_client::motion::PlayerMotion;
    let mut game = crate::game::game_tests::tests::server_game(resources);
    game.build_registries();
    game.set_allow_commands(true);
    game.player = Some(PlayerMotion::new(game.motion, Vec3::new(0.5, 64.0, 0.5)).unwrap());
    assert!(game.run_command("difficulty easy"));
    assert!(game.run_command("scoreboard objectives add fast dummy"));
    for (i, (kind, tags, score)) in [
        ("pig", "[\"a\",\"b\"]", Some(3)),
        ("pig", "[\"b\"]", Some(0)),
        ("pig", "[]", None),
        ("cow", "[\"a\"]", Some(5)),
        ("zombie", "[]", Some(7)),
    ]
    .into_iter()
    .enumerate()
    {
        let n = i as i32 + 1;
        assert!(game.run_command(&format!(
            "summon {kind} {}.5 64 4.5 {{UUID:[I;281,0,0,{n}],NoAI:1b,NoGravity:1b,Tags:{tags}}}",
            4 + 2 * n
        )));
        if let Some(v) = score {
            assert!(game.run_command(&format!("scoreboard players set @e[nbt={{UUID:[I;281,0,0,{n}]}}] fast {v}")));
        }
    }
    game
}

fn uuids(game: &Game<'_>, found: &[Target]) -> Vec<i32> {
    let mut n: Vec<i32> = found
        .iter()
        .filter_map(|t| (1..=5).find(|n| game.target_with_uuid([281, 0, 0, *n]) == Some(*t)))
        .collect();
    n.sort();
    n
}

#[test]
#[ignore = "daily"]
fn tag_is_read_in_place() {
    let mut resources = None;
    let mut game = game(&mut resources);
    for (text, want) in [
        ("@e[type=pig,tag=a]", vec![1]),
        ("@e[type=pig,tag=b]", vec![1, 2]),
        ("@e[type=pig,tag=!a]", vec![2, 3]),
        ("@e[type=pig,tag=]", vec![3]),
        ("@e[type=pig,tag=!]", vec![1, 2]),
        ("@e[tag=a,tag=b]", vec![1]),
        ("@e[type=cow,tag=a]", vec![4]),
    ] {
        let found = select(&mut game, text);
        assert_eq!(uuids(&game, &found), want, "{text}");
    }
}

#[test]
#[ignore = "daily"]
fn type_comes_before_scores_without_changing_the_answer() {
    let mut resources = None;
    let mut game = game(&mut resources);
    for (text, want) in [
        ("@e[type=pig,scores={fast=1..}]", vec![1]),
        ("@e[scores={fast=1..},type=pig]", vec![1]),
        ("@e[type=!pig,scores={fast=1..}]", vec![4, 5]),
        ("@e[type=#minecraft:undead,scores={fast=1..}]", vec![5]),
        ("@e[type=pig,scores={fast=0}]", vec![2]),
        ("@e[type=cow,scores={fast=..4}]", vec![]),
        ("@e[type=pig,scores={fast=1..},tag=b]", vec![1]),
    ] {
        let found = select(&mut game, text);
        assert_eq!(uuids(&game, &found), want, "{text}");
    }
}

#[test]
#[ignore = "daily"]
fn self_and_players_do_not_visit_the_other_levels() {
    let mut resources = None;
    let mut game = game(&mut resources);
    assert_eq!(select(&mut game, "@s"), vec![Target::Player]);
    assert_eq!(select(&mut game, "@a"), vec![Target::Player]);
    assert_eq!(select(&mut game, "@p[tag=nope]"), vec![]);
    let pig = game.target_with_uuid([281, 0, 0, 1]).unwrap();
    // `@s` as a mob is that mob, whichever levels are parked.
    let source = crate::game::commands::execute::Source {
        entity: Some(pig),
        ..game.server_source()
    };
    let found = game.with_source(source, |g| select(g, "@s[type=pig,tag=a]"));
    assert_eq!(found, vec![pig]);
}

#[test]
#[ignore = "daily"]
fn execute_if_score_reads_the_same_holders() {
    let mut resources = None;
    let mut game = game(&mut resources);
    for (cond, want) in [
        ("if score @e[type=pig,tag=a,limit=1] fast matches 3", 1),
        ("if score @e[type=pig,tag=a,limit=1] fast matches 4..", 0),
        ("unless score @e[type=pig,tag=!a,tag=!b,limit=1] fast matches 0..", 1),
        ("if score @e[type=zombie,limit=1] fast = @e[type=zombie,limit=1] fast", 1),
        ("if score @e[type=cow,limit=1] fast > @e[type=pig,tag=a,limit=1] fast", 1),
        ("if score @e[type=chicken,limit=1] fast matches 0..", 0),
    ] {
        let line = format!("execute store success score #r fast run execute {cond}");
        let _ = game.execute_line(&line, game.server_source());
        let got = game.score.board.score("#r", "fast").map(|s| s.value);
        assert_eq!(got, Some(want), "{cond}");
    }
}

#[test]
#[ignore = "daily"]
fn silent_source_keeps_the_display_a_player_source_keeps() {
    let mut resources = None;
    let mut game = game(&mut resources);
    assert!(game.run_command("scoreboard objectives add shown dummy"));
    assert!(game.run_command("scoreboard objectives modify shown displayautoupdate true"));
    assert!(game.run_command("team add red"));
    assert!(game.run_command("team modify red prefix \"[R] \""));
    assert!(game.run_command("data merge entity @e[nbt={UUID:[I;281,0,0,1]},limit=1] {CustomName:'\"Bob\"'}"));
    assert!(game.run_command("data merge entity @e[nbt={UUID:[I;281,0,0,2]},limit=1] {CustomName:'\"Bob\"'}"));
    assert!(game.run_command("team join red @e[nbt={UUID:[I;281,0,0,1]},limit=1]"));
    assert!(game.run_command("team join red @e[nbt={UUID:[I;281,0,0,2]},limit=1]"));
    // Chat command: the full holder. Server source (a function's): the plain one.
    assert!(game.run_command("scoreboard players set @e[nbt={UUID:[I;281,0,0,1]},limit=1] shown 1"));
    let _ = game.execute_line(
        "scoreboard players set @e[nbt={UUID:[I;281,0,0,2]},limit=1] shown 1",
        game.server_source(),
    );
    let name = |n| uuid_text([281, 0, 0, n]);
    let (a, b) = (name(1), name(2));
    let shown = |h: &str| game.score.board.score(h, "shown").and_then(|s| s.display.clone());
    assert_eq!(shown(&a), shown(&b));
    // The team prefix and the name, whatever the quoting of the name.
    let text = shown(&a).as_ref().and_then(|c| c.as_str().map(str::to_owned));
    assert!(text.as_deref().is_some_and(|t| t.starts_with("[R] ") && t.contains("Bob")), "{text:?}");
}

#[test]
#[ignore = "daily"]
fn a_function_line_run_again_is_parsed_once_and_does_the_same() {
    let mut resources = None;
    let mut game = game(&mut resources);
    let source = game.server_source();
    game.fns.parse_cache.clear();
    let before = game.fns.parse_cache.counts();
    for _ in 0..3 {
        game.execute_line("scoreboard players add #p fast 1", source).unwrap();
        game.execute_line("execute as @e[type=pig,scores={fast=0..}] run scoreboard players add @s fast 1", source).unwrap();
    }
    let after = game.fns.parse_cache.counts();
    assert_eq!((after.0 - before.0, after.1 - before.1), (4, 2));
    assert!(game.run_command("execute if score #p fast matches 3"));
    // pigs 1 and 2 had scores 3 and 0: both were visited three times.
    assert!(game.run_command("execute if entity @e[type=pig,scores={fast=6}]"));
    assert!(game.run_command("execute if entity @e[type=pig,scores={fast=3}]"));
    // A reload-style rebuild empties it: the next run parses again.
    game.build_registries();
    let before = game.fns.parse_cache.counts();
    game.execute_line("scoreboard players add #p fast 1", source).unwrap();
    assert_eq!(game.fns.parse_cache.counts().1 - before.1, 1);
}

#[test]
#[ignore = "daily"]
fn at_e_candidates_keep_their_order_and_their_count_between_calls() {
    let mut resources = None;
    let game = game(&mut resources);
    let first = game.global_selector_candidates();
    assert_eq!(first.len(), game.level_candidates().len());
    // The scratch map is emptied after each use: a later call sees none of the earlier counts.
    for _ in 0..3 {
        assert_eq!(game.global_selector_candidates(), first);
    }
    // Every candidate once: the walk order is a permutation of the level's candidates.
    let mut sorted: Vec<String> = first.iter().map(|t| format!("{t:?}")).collect();
    let mut level: Vec<String> = game.level_candidates().iter().map(|t| format!("{t:?}")).collect();
    sorted.sort();
    level.sort();
    assert_eq!(sorted, level);
}
