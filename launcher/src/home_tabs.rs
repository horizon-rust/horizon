//! The selected instance's tabs under Home's hero (docs/design-system.md, "Night"; plan R0, screen
//! 5): Overview (what Play needs), then its worlds, servers, packs, screenshots and the console.
//! One at a time, instead of one long page under the hero.
use super::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum HomeTab {
    #[default]
    Overview,
    Mods,
    Worlds,
    Multiplayer,
    /// Resource packs.
    Packs,
    Shaders,
    Screenshots,
    Console,
}

impl HomeTab {
    /// `HORIZON_LAUNCHER_PAGE=worlds` (or `instance-mods`, `multiplayer`, `packs`, `screenshots`,
    /// `console`) opens Home on that tab, for screenshots.
    pub(super) fn from_env() -> Self {
        match std::env::var("HORIZON_LAUNCHER_PAGE").as_deref() {
            Ok("instance-mods") => HomeTab::Mods,
            Ok(page) if page.starts_with("mod-") => HomeTab::Mods,
            Ok("worlds") => HomeTab::Worlds,
            Ok("multiplayer") => HomeTab::Multiplayer,
            Ok("packs") => HomeTab::Packs,
            Ok("shader-packs") => HomeTab::Shaders,
            Ok("screenshots") => HomeTab::Screenshots,
            Ok("console") => HomeTab::Console,
            _ => HomeTab::Overview,
        }
    }
}

impl Launcher {
    /// The tabs the selected instance has now, with how many things each holds (None: not known
    /// yet, or nothing to count). The glass look shows every tab (an empty one says so); the
    /// blocky look shows Screenshots only once there is something in it.
    pub(super) fn home_tab_list(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Vec<(HomeTab, Option<usize>)> {
        let mut tabs = vec![(HomeTab::Overview, None)];
        if self.selected_instance().is_none() {
            tabs.push((HomeTab::Console, None));
            return tabs;
        }
        if self.has_mods_tab() {
            tabs.push((HomeTab::Mods, self.instance_mods_count(cx)));
        }
        tabs.push((HomeTab::Worlds, self.worlds_count(cx)));
        tabs.push((HomeTab::Multiplayer, self.servers_count(cx)));
        let counts = self.pack_counts(cx);
        tabs.push((HomeTab::Packs, counts.map(|(resource, _)| resource)));
        tabs.push((HomeTab::Shaders, counts.map(|(_, shader)| shader)));
        tabs.push((HomeTab::Screenshots, Some(self.screenshots_count())));
        tabs.push((HomeTab::Console, None));
        tabs
    }

    /// The tab Home has open. One that went away (no screenshots left, another instance) falls
    /// back to Overview.
    pub(super) fn open_home_tab(&mut self, cx: &mut Context<Self>) -> HomeTab {
        (self.home_tab_list(cx).into_iter())
            .map(|(tab, _)| tab)
            .find(|tab| *tab == self.home_tab)
            .unwrap_or_default()
    }
}
