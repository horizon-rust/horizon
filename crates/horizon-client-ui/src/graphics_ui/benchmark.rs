use super::{Group, H, Item, Page, Row, Sheet, Value, lang};
use std::path::PathBuf;
use std::sync::Arc;

pub(super) const NAME: &str = "Graphics Benchmark";
pub(super) const ABOUT: &str = "Find which extra settings make the game faster on this computer. Results stay on this computer.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BenchmarkAction {
    /// Lists the settings to check before starting.
    Run,
    Start,
    /// Leaves that list.
    Back,
    Stop,
    /// Tries the extra settings.
    TestSettings,
    /// Measures the other graphics APIs, each in a game of its own.
    TestApis,
    /// Switches a suggestion on, or back to what it was.
    Toggle(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BenchmarkRow {
    Action(BenchmarkAction),
    /// The way to the Resource Packs screen, among the settings to check.
    ResourcePacks,
    Status,
    /// A line of the measurement.
    Summary(usize),
    /// A graphics API's line.
    Api(usize),
}

#[derive(Clone, Debug, Default)]
pub struct BenchmarkView {
    pub status: &'static str,
    /// Percent done of what `status` says is running.
    pub progress: Option<u32>,
    pub can_start: bool,
    /// Shown in a world, where no run can start: it opens a world of its own.
    pub in_world: bool,
    pub can_test_settings: bool,
    pub can_test_apis: bool,
    /// The graphics APIs as measured, the one in use first.
    pub apis: Vec<BenchmarkApi>,
    pub summary: Option<BenchmarkSummary>,
    pub suggestions: Vec<BenchmarkSuggestion>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BenchmarkLimit {
    Cpu,
    Gpu,
    Even,
    Unknown,
}

/// The player's own settings as measured.
#[derive(Clone, Copy, Debug)]
pub struct BenchmarkSummary {
    pub average: u32,
    pub low: u32,
    pub stutters: u64,
    pub limit: BenchmarkLimit,
}

#[derive(Clone, Debug)]
pub struct BenchmarkApi {
    pub name: String,
    /// Average and 1% low frames a second; `None` when it didn't run.
    pub frames: Option<(u32, u32)>,
    /// Percent more frames than the API in use, 0 within the noise; `None` for that one.
    pub faster: Option<i32>,
}

#[derive(Clone, Debug)]
pub struct BenchmarkSuggestion {
    /// The setting's key and the suggested value, as `options-set` takes them.
    pub key: String,
    pub value: String,
    /// Percent more frames a second, measured on its own; negative when slower.
    pub gain: i32,
    /// The setting has the suggested value now.
    pub on: bool,
    /// The scene without and with it.
    pub pictures: Option<[PathBuf; 2]>,
}

/// What switching a suggestion on does, in the player's words.
pub fn suggestion_name(suggestion: &BenchmarkSuggestion) -> String {
    change_name(&suggestion.key, &suggestion.value)
}

/// What changing `key` to `value` does, in the player's words.
pub fn change_name(key: &str, value: &str) -> String {
    let text = |name: &str| lang::get(name);
    let within = |name: &str| lang::tr(name, &[&value]);
    match key {
        "simpleDistantChunks" => within("Simple distant chunks past %s chunks"),
        "simpleDistantLighting" => within("Simple distant lighting past %s chunks"),
        "simpleDistantDecorations" => within("Simple distant decorations past %s blocks"),
        "simpleDistantMobs" => within("Simple distant mobs past %s blocks"),
        "improvedTransparency" => text("Improved transparency off"),
        "renderClouds" => text("Clouds off"),
        "particles" => text("Minimal particles"),
        "entityShadows" => text("Entity shadows off"),
        "mipmapLevels" => text("Mipmaps off"),
        "biomeBlendRadius" => text("Biome blend off"),
        "entityDistanceScaling" => lang::tr("Entity distance %s%%", &[&"50"]),
        "weatherRadius" => within("Weather radius %s"),
        "cutoutLeaves" => text("Solid leaves"),
        "graphicsApi" => within("Use %s (restart to apply)"),
        other => other.to_owned(),
    }
}

fn api_line(api: &BenchmarkApi) -> String {
    let Some((average, low)) = api.frames else {
        return lang::get("Didn't run on this computer");
    };
    let frames = lang::tr(
        "%s FPS | %s 1%% FPS",
        &[&average.to_string(), &low.to_string()],
    );
    let Some(faster) = api.faster else {
        return frames;
    };
    let percent = faster.unsigned_abs().to_string();
    let compared = match faster.signum() {
        0 => lang::get("about the same"),
        1 => lang::tr("%s%% faster", &[&percent]),
        _ => lang::tr("%s%% slower", &[&percent]),
    };
    format!("{frames} ({compared})")
}

const GREEN: u32 = crate::menu_style::hud_colour(0x55ff55, 255);
const ORANGE: u32 = crate::menu_style::hud_colour(0xffaa00, 255);
const RED: u32 = crate::menu_style::hud_colour(0xff5555, 255);

/// Green where 60 FPS holds, orange where it plays but dips, red where it doesn't.
fn fps_colour(low: u32) -> u32 {
    if low >= 60 {
        GREEN
    } else if low >= 30 {
        ORANGE
    } else {
        RED
    }
}

fn button(action: BenchmarkAction, name: &str, agent_id: &'static str) -> Row<Item> {
    let mut row = Row::new(
        Item::Benchmark(BenchmarkRow::Action(action)),
        lang::get(name),
        Value::Press,
    );
    row.agent_id = Some(agent_id);
    row
}

/// The settings to check, with Resource Packs above Shader Packs.
fn with_resource_packs(mut rows: Vec<Row<Item>>) -> Vec<Row<Item>> {
    let at = rows
        .iter()
        .position(|r| r.id == Item::Horizon(H::ShaderPacks))
        .unwrap_or(rows.len());
    let mut packs = Row::new(
        Item::Benchmark(BenchmarkRow::ResourcePacks),
        lang::get("options.resourcepack"),
        Value::Press,
    );
    packs.agent_id = Some("graphics-benchmark-resource-packs");
    rows.insert(at, packs);
    rows
}

/// The sheet; with `setup`, the player's settings as rows, to check before starting.
pub(super) fn sheet(view: &Arc<BenchmarkView>, setup: Option<Vec<Row<Item>>>) -> Sheet<Page, Item> {
    let item = |row| Item::Benchmark(row);
    let status = match view.progress {
        Some(percent) => lang::tr(
            "%s (%s%%)",
            &[&lang::get(view.status), &percent.to_string()],
        ),
        None => lang::get(view.status),
    };
    if let Some(rows) = setup {
        let start = button(
            BenchmarkAction::Start,
            "Start benchmark",
            "graphics-benchmark-start",
        )
        .about(lang::get(
            "Measures in this window. These settings are never changed.",
        ))
        .live(view.can_start);
        let back = button(BenchmarkAction::Back, "Back", "graphics-benchmark-back");
        return page(vec![
            Group {
                name: "Set these how you want to play",
                rows: with_resource_packs(rows),
            },
            Group {
                name: "Then start",
                rows: vec![start, back],
            },
        ]);
    }
    let run = if view.in_world {
        button(
            BenchmarkAction::Run,
            "Run benchmark",
            "graphics-benchmark-run",
        )
        .about(lang::get(
            "Leave the world first: the benchmark runs from the title screen.",
        ))
        .live(false)
    } else if view.can_start {
        button(
            BenchmarkAction::Run,
            "Run benchmark",
            "graphics-benchmark-run",
        )
        .about(lang::get(
            "First shows the settings you choose, then measures your FPS with them.",
        ))
    } else {
        button(
            BenchmarkAction::Stop,
            "Stop benchmark",
            "graphics-benchmark-stop",
        )
    };
    let mut groups = vec![Group {
        name: "Benchmark controls",
        rows: vec![
            Row::new(
                item(BenchmarkRow::Status),
                lang::get("Benchmark status"),
                Value::Read(status),
            ),
            run,
        ],
    }];
    if view.can_test_settings {
        groups[0].rows.push(
            button(
                BenchmarkAction::TestSettings,
                "Test other graphic settings",
                "graphics-benchmark-settings",
            )
            .about(lang::get(
                "Finds which extra settings make the game faster. Takes a few minutes.",
            )),
        );
    }
    if view.can_test_apis {
        groups[0].rows.push(
            button(
                BenchmarkAction::TestApis,
                "Test other graphics APIs",
                "graphics-benchmark-apis",
            )
            .about(lang::get(
                "Opens a second window for each, as changing API needs a restart.",
            )),
        );
    }
    if let Some(summary) = view.summary {
        let line = |i, name: &str, value: String| {
            Row::new(
                item(BenchmarkRow::Summary(i)),
                lang::get(name),
                Value::Read(value),
            )
        };
        let speed = line(
            0,
            "Your settings",
            lang::tr(
                "%s FPS | %s 1%% FPS",
                &[&summary.average.to_string(), &summary.low.to_string()],
            ),
        )
        .tint(fps_colour(summary.low));
        let limit = lang::get(match summary.limit {
            BenchmarkLimit::Cpu => "Processor",
            BenchmarkLimit::Gpu => "Graphics card",
            BenchmarkLimit::Even => "Both evenly",
            BenchmarkLimit::Unknown => "Unknown",
        });
        groups.push(Group {
            name: "What was measured",
            rows: vec![
                speed,
                line(1, "Held back by", limit),
                line(2, "Stutters", summary.stutters.to_string()),
            ],
        });
    }
    if !view.apis.is_empty() {
        let rows = view.apis.iter().enumerate().map(|(i, api)| {
            let name = if i == 0 {
                lang::tr("%s (in use)", &[&api.name])
            } else {
                api.name.clone()
            };
            Row::new(item(BenchmarkRow::Api(i)), name, Value::Read(api_line(api)))
        });
        groups.push(Group {
            name: "Graphics APIs",
            rows: rows.collect(),
        });
    }
    let rows = view.suggestions.iter().enumerate().map(|(i, suggestion)| {
        let figure = match suggestion.gain {
            1.. => lang::tr("%s%% FPS", &[&format!("+{}", suggestion.gain)]),
            0 => lang::get("no change"),
            _ => lang::tr("%s%% FPS", &[&suggestion.gain.to_string()]),
        };
        let name = format!("{}: {figure}", suggestion_name(suggestion));
        let mut about =
            lang::get("Measured on its own: several together may gain less than their sum.");
        if suggestion.pictures.is_some() {
            about = format!("{} {about}", lang::get("Middle click to compare pictures."));
        }
        let row = Row::new(
            item(BenchmarkRow::Action(BenchmarkAction::Toggle(i))),
            name,
            Value::Switch(suggestion.on),
        )
        .about(about);
        match suggestion.gain {
            1.. => row.highlight(figure, crate::text::GREEN),
            0 => row,
            _ => row.highlight(figure, crate::text::RED),
        }
    });
    let rows: Vec<_> = rows.collect();
    if !rows.is_empty() {
        groups.push(Group {
            name: "Changes",
            rows,
        });
    }
    page(groups)
}

fn page(groups: Vec<Group<Item>>) -> Sheet<Page, Item> {
    Sheet {
        id: Page::Benchmark,
        name: lang::get(NAME),
        about: lang::get(ABOUT),
        warning: None,
        groups,
        listed: true,
        heading: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_measured_api_has_a_line_against_the_one_in_use() {
        let api = |name: &str, frames, faster| BenchmarkApi {
            name: name.into(),
            frames,
            faster,
        };
        let view = Arc::new(BenchmarkView {
            apis: vec![
                api("Vulkan", Some((200, 100)), None),
                api("OpenGL", Some((150, 90)), Some(-25)),
                api("DirectX 12", None, None),
            ],
            ..BenchmarkView::default()
        });
        let sheet = sheet(&view, None);
        let lines: Vec<_> = sheet
            .groups
            .last()
            .unwrap()
            .rows
            .iter()
            .map(|r| (r.name.clone(), r.value.clone()))
            .collect();
        let line = |name: &str, value: &str| (name.to_owned(), Value::Read(value.into()));
        assert_eq!(
            lines,
            [
                line("Vulkan (in use)", "200 FPS | 100 1% FPS"),
                line("OpenGL", "150 FPS | 90 1% FPS (25% slower)"),
                line("DirectX 12", "Didn't run on this computer"),
            ]
        );
    }

    #[test]
    fn every_change_is_a_switch_with_its_gain_or_loss_in_colour() {
        let suggestion = |gain| BenchmarkSuggestion {
            key: "simpleDistantChunks".into(),
            value: "8".into(),
            gain,
            on: true,
            pictures: Some(Default::default()),
        };
        let view = Arc::new(BenchmarkView {
            suggestions: vec![suggestion(20), suggestion(0), suggestion(-12)],
            ..BenchmarkView::default()
        });
        let sheet = sheet(&view, None);
        let rows = &sheet.groups.last().unwrap().rows;
        let shown: Vec<_> = rows
            .iter()
            .map(|r| (r.name.as_str(), r.highlight.as_ref().map(|h| h.1)))
            .collect();
        assert_eq!(
            shown,
            [
                (
                    "Simple distant chunks past 8 chunks: +20% FPS",
                    Some(crate::text::GREEN)
                ),
                ("Simple distant chunks past 8 chunks: no change", None),
                (
                    "Simple distant chunks past 8 chunks: -12% FPS",
                    Some(crate::text::RED)
                ),
            ]
        );
        assert_eq!(rows[0].value, Value::Switch(true));
    }
}
