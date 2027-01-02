//! Launch… on Home's Instance row: what runs around the selected instance's game
//! (`horizon_launcher::launch`): a command before it, a wrapper, and environment variables.
use super::servers_page::Field;
use super::*;
use gpui::FontWeight;
use horizon_launcher::launch;

pub(super) struct LaunchPanel {
    /// The instance it is for: picking another closes it.
    instance: String,
    /// What Save did: Ok with the summary of what runs (None when nothing runs), or Err with reason.
    saved: Option<Result<Option<String>, String>>,
    /// What this computer has for the Linux switches, looked at when the panel opens.
    found: launch::Found,
    /// The Linux switches (GameMode, MangoHud, dedicated card) as flipped, kept with Save like
    /// the commands: None until one is flipped.
    switches: Option<[bool; 3]>,
}

/// A Linux switch: which one, its label, and what it does.
#[derive(Clone, Copy)]
enum Toggle {
    GameMode,
    MangoHud,
    Gpu,
}

impl Launcher {
    pub(super) fn toggle_launch(&mut self) {
        if self.launch.take().is_some() {
            return;
        }
        let Some(i) = self.selected_instance().cloned() else {
            return;
        };
        self.servers
            .text(Field::PreLaunch)
            .set(i.launch.pre_launch.clone());
        self.servers
            .text(Field::Wrapper)
            .set(i.launch.wrapper.clone());
        self.servers
            .text(Field::LaunchEnv)
            .set(launch::env_line(&i.launch.env));
        self.servers
            .text(Field::PostExit)
            .set(i.launch.post_exit.clone());
        self.launch = Some(LaunchPanel {
            instance: i.id,
            saved: None,
            found: launch::Found::here(),
            switches: None,
        });
    }

    /// What the hook fields hold now, when the panel is open for `id`: the commands before and
    /// after the game, the wrapper and the variables, as typed.
    pub(super) fn hooks_typed(&self, id: &str) -> Option<[String; 4]> {
        self.launch.as_ref().filter(|p| p.instance == id)?;
        let typed = |f: Field| self.servers.value(f).trim().to_string();
        Some([
            typed(Field::PreLaunch),
            typed(Field::Wrapper),
            typed(Field::PostExit),
            typed(Field::LaunchEnv),
        ])
    }

    /// The Linux switches as flipped in the open panel for `id`, when one was.
    pub(super) fn switches_typed(&self, id: &str) -> Option<[bool; 3]> {
        self.launch.as_ref().filter(|p| p.instance == id)?.switches
    }

    /// Parse the open command fields (and the flipped switches) without writing any instance
    /// settings.
    pub(super) fn parsed_launch(&self, id: &str) -> Option<Result<launch::Launch, String>> {
        let fields = self.hooks_typed(id)?;
        let saved = self.instances.list.iter().find(|i| i.id == id)?;
        let switches = self.switches_typed(id);
        Some(
            parse_commands(saved.launch.clone(), fields).map(|mut launch| {
                if let Some([gamemode, mangohud, gpu]) = switches {
                    launch.gamemode = gamemode;
                    launch.mangohud = mangohud;
                    launch.dedicated_gpu = gpu;
                }
                launch
            }),
        )
    }

    pub(super) fn save_launch(&mut self) {
        let Some(id) = self.launch.as_ref().map(|p| p.instance.clone()) else {
            return;
        };
        let Some(parsed) = self.parsed_launch(&id) else {
            return;
        };
        let saved = parsed.and_then(|launch| instances::edit_id(&id, |m| m.launch = launch));
        let saved = saved.map(|i| {
            self.reload_instances();
            i.launch.summary()
        });
        if let Some(p) = &mut self.launch {
            p.saved = Some(saved);
        }
    }

    /// Flips a Linux switch in the draft: Save keeps it with the rest, Cancel drops it.
    fn flip(&mut self, toggle: Toggle) {
        let Some(panel) = &self.launch else {
            return;
        };
        let Some(saved) = self.instances.list.iter().find(|i| i.id == panel.instance) else {
            return;
        };
        let l = &saved.launch;
        let mut switches = panel
            .switches
            .unwrap_or([l.gamemode, l.mangohud, l.dedicated_gpu]);
        let i = match toggle {
            Toggle::GameMode => 0,
            Toggle::MangoHud => 1,
            Toggle::Gpu => 2,
        };
        switches[i] = !switches[i];
        if let Some(panel) = &mut self.launch {
            panel.switches = Some(switches);
        }
    }
}

impl Launcher {
    /// The instance sheet's Launch section in the glass look: the commands around the game, its
    /// variables, and the Linux switches this computer can use. Opens the panel's state for the
    /// selected instance when it isn't yet.
    pub(super) fn glass_hooks(&mut self, cx: &mut Context<Self>) -> Option<Div> {
        use crate::glass_ui as ui;
        use horizon_theme::glass::ink;
        let t = self.theme;
        let selected = self.selected_instance()?.clone();
        if self.launch.as_ref().map(|p| &p.instance) != Some(&selected.id) {
            self.launch = None;
            self.toggle_launch();
        }
        let panel = self.launch.as_ref()?;
        let (saved, found) = (panel.saved.clone(), panel.found);
        let row = |this: &mut Self,
                   cx: &mut Context<Self>,
                   label: &'static str,
                   field: Field,
                   placeholder: &'static str,
                   about: &'static str| {
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(ui::text(13.5, FontWeight::MEDIUM, ink::FULL).child(tr(label)))
                .child(this.field(field, tr(placeholder), 560., cx))
                .child(ui::text(12.5, FontWeight::NORMAL, ink::NOTE).child(tr(about)))
        };
        let mut body = div()
            .flex()
            .flex_col()
            .gap(px(18.))
            .child(row(
                self,
                cx,
                "Before the game",
                Field::PreLaunch,
                "For example ./backup.sh",
                "A shell command, run in the instance's folder. The game starts only if it succeeds.",
            ))
            .child(row(
                self,
                cx,
                "Run the game through",
                Field::Wrapper,
                "For example nice -n 5",
                "A program and its arguments; the game's command line goes after them.",
            ))
            .child(row(
                self,
                cx,
                "After the game",
                Field::PostExit,
                "For example ./backup.sh",
                "A shell command, run in the instance's folder once the game has exited.",
            ))
            .child(row(
                self,
                cx,
                "Environment variables",
                Field::LaunchEnv,
                "For example NAME=value OTHER=\"two words\"",
                "For the game and the commands; INST_NAME, INST_DIR and the other instance variables are set too.",
            ));
        let result = saved.map(|s| match s {
            Ok(Some(what)) => ui::text(12.5, FontWeight::NORMAL, ink::NOTE)
                .child(trf("Saved: the next Play {what}.", &[("what", &what)])),
            Ok(None) => ui::text(12.5, FontWeight::NORMAL, ink::NOTE)
                .child(tr("Saved: nothing runs around the game.")),
            Err(e) => ui::text(12.5, FontWeight::NORMAL, ink::FULL)
                .text_color(ui::color(horizon_theme::glass::DANGER_HOVER))
                .child(e),
        });
        body = body.child(div().flex().items_center().gap(px(12.)).children(result));
        // Linux only, and only what this computer has (`launch::Found`).
        if found.any() {
            let mut now = selected.launch.clone();
            if let Some([gamemode, mangohud, gpu]) = self.switches_typed(&selected.id) {
                (now.gamemode, now.mangohud, now.dedicated_gpu) = (gamemode, mangohud, gpu);
            }
            let gpu_about = match found.nvidia {
                true => "NVIDIA render offload: __NV_PRIME_RENDER_OFFLOAD and its Vulkan layer.",
                false => "Mesa's DRI_PRIME=1, so Vulkan picks the other card.",
            };
            let mut list =
                div().flex().flex_col().gap(px(12.)).child(
                    ui::text(13.5, FontWeight::MEDIUM, ink::FULL).child(tr("On this computer")),
                );
            for (toggle, shown, on, label, about) in [
                (
                    Toggle::GameMode,
                    found.gamemode,
                    now.gamemode,
                    "GameMode",
                    "Feral's gamemoderun: CPU and scheduler tuned while you play.",
                ),
                (
                    Toggle::MangoHud,
                    found.mangohud,
                    now.mangohud,
                    "MangoHud",
                    "The frame time, CPU and GPU overlay.",
                ),
                (
                    Toggle::Gpu,
                    found.two_gpus,
                    now.dedicated_gpu,
                    "Dedicated graphics card",
                    gpu_about,
                ),
            ] {
                if !shown {
                    continue;
                }
                list = list.child(ui::setting_row(
                    tr(label),
                    Some(div().child(tr(about)).into_any_element()),
                    Some(
                        ui::toggle(
                            SharedString::from(format!("hook-{label}")),
                            tr(label),
                            on,
                            self.look.accent,
                            self.look.on_accent,
                            &t,
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.flip(toggle);
                            cx.notify();
                        }))
                        .into_any_element(),
                    ),
                ));
            }
            body = body.child(list);
        }
        Some(body)
    }
}

fn parse_commands(
    mut launch: launch::Launch,
    [pre, wrapper, post, env]: [String; 4],
) -> Result<launch::Launch, String> {
    launch.env = launch::parse_env(&env)?;
    launch.pre_launch = pre;
    launch.wrapper = wrapper;
    launch.post_exit = post;
    Ok(launch)
}

#[cfg(test)]
mod command_tests {
    use super::*;

    #[test]
    fn parsing_commands_is_an_unsaved_draft() {
        let saved = launch::Launch::default();
        let fields = [
            "backup".into(),
            "wrapper".into(),
            "after".into(),
            "MODE=play".into(),
        ];
        let draft = parse_commands(saved.clone(), fields).unwrap();
        assert!(saved.pre_launch.is_empty());
        assert!(saved.env.is_empty());
        assert_eq!(draft.pre_launch, "backup");
        assert_eq!(draft.wrapper, "wrapper");
        assert_eq!(draft.post_exit, "after");
        assert_eq!(draft.env.get("MODE").unwrap(), "play");
        assert!(parse_commands(
            saved,
            [
                String::new(),
                String::new(),
                String::new(),
                "not an assignment".into()
            ]
        )
        .is_err());
    }
}
