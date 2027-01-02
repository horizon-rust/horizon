//! The selected instance's server list on Home (`horizon_launcher::server_list`, the game's own
//! `servers.dat`): each server with the picture the game last saw, Join (the game starts straight
//! into it), Remove after a confirmation, and a line to add one. The official server is put on top
//! once, as the game does, at the address links.json gives (`server_list::add_official`).
use super::*;
use gpui::{Image, ImageFormat};
use horizon_launcher::server_list::{self, Server};
use servers_page::Field;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Default)]
pub(super) struct Multiplayer {
    /// The game folder the list is of, and the list as last read with each picture decoded.
    home: Option<PathBuf>,
    pub(super) list: Vec<(Server, Option<Arc<Image>>)>,
    /// The servers joined from the instance, the last first (`server_history`).
    pub(super) joined: Vec<horizon_launcher::server_history::Joined>,
    /// `latest.log`'s time when the logs were last read: they are read again only once the
    /// game has written since.
    logged: Option<Option<std::time::SystemTime>>,
    /// The number of the latest read of the logs: an older one's answer is dropped.
    history: u64,
    fresh: bool,
    /// Whether a read of `home` has arrived: until then the list is empty, not read.
    arrived: bool,
    /// The list's read on a thread: decoding and shrinking each server's picture is too slow
    /// to do while drawing.
    reads: modpacks_page::PackReads,
    pub(super) adding: bool,
    /// The row whose Remove waits for its confirmation, by its place in `list`. Any change to
    /// the list drops it (`stale`).
    pub(super) confirm_remove: Option<usize>,
    pub(super) error: Option<String>,
    /// What each address answered to the status ping, asked once per list.
    pub(super) reach: HashMap<String, Reach>,
}

/// A saved server as its status ping found it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Reach {
    Asking,
    Online { players: u64, max: u64 },
    Offline,
}

impl Multiplayer {
    /// Read again on the next frame: the game may have changed its list.
    pub(super) fn stale(&mut self) {
        self.fresh = false;
        self.confirm_remove = None;
        self.reads.changed();
    }

    /// Whether the rows show the file as it is: after a change, until the new read arrives,
    /// their places may name other servers, so they offer no Remove.
    pub(super) fn current(&self) -> bool {
        self.fresh
    }
}

impl Launcher {
    /// Asks each listed server for its players once, as the game's Multiplayer list does when it
    /// opens; the rows show the answer (the mockup's dot and "3 of 10" or "Offline").
    pub(super) fn ping_servers(&mut self, cx: &mut Context<Self>) {
        let asks: Vec<String> = self
            .multiplayer
            .list
            .iter()
            .map(|(s, _)| s.ip.clone())
            .filter(|ip| !self.multiplayer.reach.contains_key(ip))
            .collect();
        for ip in asks {
            self.multiplayer.reach.insert(ip.clone(), Reach::Asking);
            let address = ip.clone();
            let task = cx
                .background_executor()
                .spawn(async move { horizon_launcher::telemetry::server_players(&address) });
            cx.spawn(async move |this, cx| {
                let answer = task.await;
                let _ = this.update(cx, |this, cx| {
                    let reach = match answer {
                        Some(p) => Reach::Online {
                            players: p.online,
                            max: p.max,
                        },
                        None => Reach::Offline,
                    };
                    this.multiplayer.reach.insert(ip, reach);
                    cx.notify();
                });
            })
            .detach();
        }
    }

    /// Reads the server list of `home` in the background when it is missing, out of date or of
    /// another instance: each server's picture is decoded and made small
    /// (`pictures::list_picture`).
    pub(super) fn load_servers(&mut self, home: PathBuf, cx: &mut Context<Self>) {
        if self.multiplayer.home.as_ref() != Some(&home) {
            // The read numbers go on, so a read of the instance picked before never applies.
            let mut reads = std::mem::take(&mut self.multiplayer.reads);
            reads.changed();
            self.multiplayer = Multiplayer {
                home: Some(home.clone()),
                reads,
                ..Multiplayer::default()
            };
        }
        if self.multiplayer.fresh || self.multiplayer.reads.running() {
            return;
        }
        // On this thread, as every other edit of the list: it reads no picture. A list that
        // can't be read is the game's to report: the page shows it empty.
        let _ = server_list::add_official(
            &home,
            &self.links.official_server,
            &self.links.official_server_previous,
        );
        let read = self.multiplayer.reads.ask();
        let of = home.clone();
        let logged = std::fs::metadata(home.join("logs/latest.log"))
            .and_then(|m| m.modified())
            .ok();
        let joined = (self.multiplayer.logged.replace(logged) != Some(logged)).then(|| {
            let logs = home.clone();
            (cx.background_executor())
                .spawn(async move { horizon_launcher::server_history::joined(&logs) })
        });
        self.multiplayer.history += u64::from(joined.is_some());
        let history = self.multiplayer.history;
        let task = cx.background_executor().spawn(async move {
            server_list::List::load(&home)
                .servers()
                .into_iter()
                .map(|s| {
                    let icon = s
                        .icon
                        .clone()
                        .map(|png| Arc::new(Image::from_bytes(ImageFormat::Png, png)));
                    (s, icon)
                })
                .collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let list = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.multiplayer.reads.arrived(read) {
                    this.multiplayer.list = list;
                    this.multiplayer.fresh = true;
                    this.multiplayer.arrived = true;
                    cx.notify();
                }
            });
            let Some(joined) = joined else {
                return;
            };
            let joined = joined.await;
            let _ = this.update(cx, |this, cx| {
                let latest = this.multiplayer.history == history;
                if latest && this.multiplayer.home.as_ref() == Some(&of) {
                    this.multiplayer.joined = joined;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Edits the list as the file holds it now, and saves it when `edit` says it changed. Reads
    /// no picture.
    pub(super) fn edit_servers(
        &mut self,
        edit: impl FnOnce(&mut server_list::List) -> Result<bool, String>,
    ) {
        let Some(home) = self.multiplayer.home.clone() else {
            return;
        };
        let mut list = server_list::List::load(&home);
        self.multiplayer.error = edit(&mut list)
            .and_then(|changed| match changed {
                true => list.save(&home),
                false => Ok(()),
            })
            .err();
        self.multiplayer.stale();
    }

    /// The confirmed Remove of the server a row showed at `index`: removed from the file as it
    /// is now only when it is still there (`List::remove_confirmed`).
    pub(super) fn remove_server(&mut self, index: usize, server: &Server) {
        self.edit_servers(|list| Ok(list.remove_confirmed(index, &server.name, &server.ip)));
    }

    /// Enter in the address field, or Add.
    pub(super) fn add_server(&mut self) {
        let name = self.servers.value(Field::ServerName).to_string();
        let address = self.servers.value(Field::ServerAddress).to_string();
        self.edit_servers(|list| list.add(&name, &address).map(|()| true));
        if self.multiplayer.error.is_none() {
            self.servers.text(Field::ServerName).set(String::new());
            self.servers.text(Field::ServerAddress).set(String::new());
            self.multiplayer.adding = false;
        }
    }

    /// How many servers the selected instance's list has; none until the first read of its list
    /// has arrived.
    pub(super) fn servers_count(&mut self, cx: &mut Context<Self>) -> Option<usize> {
        let home = self.selected_instance()?.home.clone();
        self.load_servers(home, cx);
        self.multiplayer
            .arrived
            .then_some(self.multiplayer.list.len())
    }
}
