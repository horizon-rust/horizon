use super::*;
use horizon_launcher::game_log;

pub(super) fn share(instance: Option<&str>, as_json: bool) -> Result<(), String> {
    let i = named_or_selected(instance)?;
    let path = i.home.join("logs/latest.log");
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let names = game_log::names(&[&i.home, &backend::game_home()]);
    let text = game_log::private(&text, dirs::home_dir().as_deref(), &names);
    let shared = game_log::share(&text)?;
    if as_json {
        json(serde_json::json!({
            "url": shared.url, "delete": format!("{}:{}", shared.id, shared.token),
        }));
    } else {
        println!("{}", shared.url);
        println!(
            "Delete it: horizon-launcher unshare-log {}:{}",
            shared.id, shared.token
        );
    }
    Ok(())
}

pub(super) fn unshare(shared: &str) -> Result<(), String> {
    let (id, token) = shared
        .split_once(':')
        .ok_or("Give the \"<id>:<token>\" share-log printed.")?;
    game_log::unshare(&game_log::Shared {
        url: String::new(),
        id: id.into(),
        token: token.into(),
    })?;
    println!("Deleted the shared log {id}.");
    Ok(())
}

pub(super) fn logs(lines: usize, crash: bool, launcher: bool, as_json: bool) -> Result<(), String> {
    let (path, text) = if launcher {
        backend::read_launcher_log(lines)?
    } else {
        backend::read_logs(lines, crash)?
    };
    if as_json {
        json(serde_json::json!({ "path": path, "text": text }));
    } else {
        print!("{text}");
    }
    Ok(())
}

pub(super) fn bug_report(text: &str, log: bool, as_json: bool) -> Result<(), String> {
    if let Some(note) = old_launcher_note() {
        eprintln!("{note}");
    }
    let path = horizon_launcher::bug_report::write(text, log)?;
    if as_json {
        json(serde_json::json!({ "path": path }));
    } else {
        println!(
            "Wrote {}: read it, then attach it to your issue.",
            path.display()
        );
    }
    Ok(())
}

pub(super) fn links(as_json: bool) {
    let links = backend::links();
    if as_json {
        json(serde_json::to_value(&links).unwrap());
    } else {
        for (name, url) in [
            ("Website", &links.website),
            ("Roadmap", &links.roadmap),
            ("Documentation", &links.docs),
            ("Discord", &links.discord),
            ("Sponsor", &links.sponsor),
        ] {
            println!("{name:<8} {}", if url.is_empty() { "(none)" } else { url });
        }
    }
}
