//! The servers the player was in, and when they last joined each: read from the game's own logs in
//! an instance's folder, as the server list has no dates. Both Horizon and Mojang's game write
//! `Connecting to host, port` for each join, from a thread of its own (`ConnectScreen.connect`),
//! into a `latest.log` that becomes `2026-10-14-1.log.gz` as the day or the run ends.
use chrono::{Local, NaiveDate, NaiveDateTime, NaiveTime, TimeZone};
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read};
use std::path::Path;
use std::time::SystemTime;

/// How many of the newest logs are read, and how much of one: weeks of play, in a moment.
const LOGS: usize = 80;
const LONGEST: u64 = 64 << 20;

#[derive(Clone, Debug, PartialEq)]
pub struct Joined {
    /// The address as the server list writes it: the port only when it isn't 25565.
    pub ip: String,
    pub at: SystemTime,
}

/// Each server joined from the instance in `home`, once, the last joined first.
pub fn joined(home: &Path) -> Vec<Joined> {
    let dir = home.join("logs");
    let mut logs: Vec<(NaiveDate, u32, String)> = (fs::read_dir(&dir).into_iter().flatten())
        .filter_map(|f| {
            let name = f.ok()?.file_name().into_string().ok()?;
            let (day, n) = archive(&name)?;
            Some((day, n, name))
        })
        .collect();
    logs.sort_by_key(|(day, n, _)| std::cmp::Reverse((*day, *n)));
    logs.truncate(LOGS);
    let mut found: Vec<Joined> = Vec::new();
    if let Ok(file) = File::open(dir.join("latest.log")) {
        let changed = file.metadata().and_then(|m| m.modified());
        if let Ok(changed) = changed {
            let day = chrono::DateTime::<Local>::from(changed).date_naive();
            read(file, day, &mut found);
        }
    }
    for (day, _, name) in logs {
        if let Ok(file) = File::open(dir.join(name)) {
            read(flate2::read::MultiGzDecoder::new(file), day, &mut found);
        }
    }
    found.sort_by_key(|j| std::cmp::Reverse(j.at));
    let mut once: Vec<Joined> = Vec::new();
    for j in found {
        if !once
            .iter()
            .any(|o| crate::server_list::same_address(&o.ip, &j.ip))
        {
            once.push(j);
        }
    }
    once
}

/// The day and the number in a kept log's name.
fn archive(name: &str) -> Option<(NaiveDate, u32)> {
    let (day, n) = name.strip_suffix(".log.gz")?.rsplit_once('-')?;
    Some((
        NaiveDate::parse_from_str(day, "%Y-%m-%d").ok()?,
        n.parse().ok()?,
    ))
}

/// Adds the joins of one log last written on `day`: a line from before a midnight it was open over
/// is of the day before. A log cut short gives what it has.
fn read(log: impl Read, day: NaiveDate, found: &mut Vec<Joined>) {
    let mut log = BufReader::new(log.take(LONGEST));
    let mut line = Vec::new();
    let mut joins = Vec::new();
    let (mut hour, mut midnights) = (0, 0);
    while matches!(log.read_until(b'\n', &mut line), Ok(n) if n > 0) {
        let text = String::from_utf8_lossy(&line);
        if let Some(now) = time_of(&text).and_then(|(time, _)| time.get(..2)?.parse::<u32>().ok()) {
            // Threads write a moment out of order, so going back into the last hour is no midnight.
            if now + 1 < hour {
                midnights += 1;
            }
            hour = now;
        }
        if let Some((time, ip)) = join(&text) {
            joins.push((
                midnights,
                time,
                connector(&text).map(|(n, _)| n.to_owned()),
                ip,
            ));
        } else if let Some((n, said)) = connector(&text) {
            // A connection that couldn't be made is no join.
            if said.starts_with("Couldn't connect to server") {
                if let Some(at) = joins.iter().rposition(|j| j.2.as_deref() == Some(n)) {
                    joins.remove(at);
                }
            }
        }
        line.clear();
    }
    for (before, time, _, ip) in joins {
        let day = day - chrono::Days::new(midnights - before);
        let at = Local.from_local_datetime(&NaiveDateTime::new(day, time));
        if let Some(at) = at.earliest() {
            found.push(Joined { ip, at: at.into() });
        }
    }
}

/// A line's time, `17:02:43`, and what follows it. NeoForge writes the date before the time.
fn time_of(line: &str) -> Option<(&str, &str)> {
    let (time, rest) = line.strip_prefix('[')?.split_once("] ")?;
    Some((time.rsplit(' ').next()?.get(..8)?, rest))
}

/// The number of the `Server Connector` thread that wrote a line, and what it said.
fn connector(line: &str) -> Option<(&str, &str)> {
    let rest = time_of(line)?.1.strip_prefix("[Server Connector #")?;
    let (n, rest) = rest.split_once('/')?;
    Some((n, rest.split_once("]: ")?.1))
}

/// A join's time and address: `[17:02:43] [Server Connector #1/INFO]: Connecting to host, port`.
/// NeoForge writes the class after the thread. What a player says in chat comes from another thread.
fn join(line: &str) -> Option<(NaiveTime, String)> {
    let time = NaiveTime::parse_from_str(time_of(line)?.0, "%H:%M:%S").ok()?;
    let to = connector(line)?.1.strip_prefix("Connecting to ")?;
    let (host, port) = to.trim_end().rsplit_once(", ")?;
    let ip = match (port, host.contains(':')) {
        ("25565", false) => host.to_string(),
        ("25565", true) => format!("[{host}]"),
        (_, true) => format!("[{host}]:{port}"),
        (_, false) => format!("{host}:{port}"),
    };
    Some((time, ip))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn at(day: &str, time: &str) -> SystemTime {
        let t = NaiveDateTime::parse_from_str(&format!("{day} {time}"), "%Y-%m-%d %H:%M:%S");
        Local.from_local_datetime(&t.unwrap()).unwrap().into()
    }

    #[test]
    fn each_server_is_there_once_with_its_last_join() {
        let home = tempfile::tempdir().unwrap();
        let logs = home.path().join("logs");
        fs::create_dir(&logs).unwrap();
        let keep = |name: &str, text: &str| {
            let file = File::create(logs.join(name)).unwrap();
            let mut gz = flate2::write::GzEncoder::new(file, flate2::Compression::fast());
            gz.write_all(text.as_bytes()).unwrap();
            gz.finish().unwrap();
        };
        keep(
            "2026-10-03-1.log.gz",
            "[17:02:43] [Server Connector #1/INFO]: Connecting to play.example.net, 25565\n\
             [17:09:00] [Server Connector #2/INFO]: Connecting to old.example.net, 25570\n",
        );
        keep(
            "2026-10-04-2.log.gz",
            "[09:00:00] [Render thread/INFO]: [CHAT] Connecting to chat.example.net, 25565\n\
             [04Oct2026 09:10:11.123] [Server Connector #1/INFO] [net.minecraft.client.gui.screens.ConnectScreen/]: Connecting to PLAY.example.net, 25565\r\n",
        );
        keep(
            "debug-1.log.gz",
            "[09:00:00] [Server Connector #1/INFO]: Connecting to no, 1\n",
        );
        assert_eq!(
            joined(home.path()),
            [
                Joined {
                    ip: "PLAY.example.net".into(),
                    at: at("2026-10-04", "09:10:11"),
                },
                Joined {
                    ip: "old.example.net:25570".into(),
                    at: at("2026-10-03", "17:09:00"),
                },
            ]
        );
    }

    #[test]
    fn a_join_before_midnight_is_of_the_day_before_the_logs_last() {
        let mut found = Vec::new();
        read(
            "[22:30:00] [Server Connector #1/INFO]: Connecting to early.example.net, 25565\n\
             [23:59:59] [Render thread/INFO]: Saving\n\
             [00:10:00] [Server Connector #2/INFO]: Connecting to late.example.net, 25565\n"
                .as_bytes(),
            NaiveDate::from_ymd_opt(2026, 10, 4).unwrap(),
            &mut found,
        );
        assert_eq!(found[0].at, at("2026-10-03", "22:30:00"));
        assert_eq!(found[1].at, at("2026-10-04", "00:10:00"));
    }

    #[test]
    fn a_connection_that_failed_is_no_join() {
        let mut found = Vec::new();
        read(
            "[10:00:00] [Server Connector #1/INFO]: Connecting to up.example.net, 25565\n\
             [10:05:00] [Server Connector #2/INFO]: Connecting to down.example.net, 25565\n\
             [10:05:30] [Server Connector #2/ERROR]: Couldn't connect to server: timed out\n"
                .as_bytes(),
            NaiveDate::from_ymd_opt(2026, 10, 4).unwrap(),
            &mut found,
        );
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].ip, "up.example.net");
    }

    #[test]
    fn a_folder_without_logs_has_none() {
        assert!(joined(tempfile::tempdir().unwrap().path()).is_empty());
    }
}
