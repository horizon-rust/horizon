//! `mods filters` and `mods project`: what a page of the mod browser needs besides the results.
use super::{KindArg, SourceArg};
use horizon_launcher::browser::details::{category_label, Sort};
use horizon_launcher::browser::Query;
use horizon_launcher::i18n::tr;

#[derive(Clone, Copy, clap::ValueEnum)]
pub(super) enum SortArg {
    Relevance,
    Downloads,
    Follows,
    Newest,
    Updated,
}

/// The choices of the browser's Filters panel.
#[derive(Clone, clap::Args)]
pub(super) struct FilterArgs {
    /// The order (default: by relevance with search text, else by downloads)
    #[arg(long, value_enum)]
    sort: Option<SortArg>,
    /// Only what has this category; may be given again (`mods filters` lists them)
    #[arg(long)]
    category: Vec<String>,
    /// Only what has this tag; may be given again. Horizon's registry only
    #[arg(long)]
    tag: Vec<String>,
    /// Made for this Minecraft version instead of the one Horizon plays
    #[arg(long)]
    game_version: Option<String>,
}

impl FilterArgs {
    pub(super) fn apply(self, query: &mut Query) {
        let filters = &mut query.filters;
        filters.sort = self.sort.map(|sort| match sort {
            SortArg::Relevance => Sort::Relevance,
            SortArg::Downloads => Sort::Downloads,
            SortArg::Follows => Sort::Follows,
            SortArg::Newest => Sort::Newest,
            SortArg::Updated => Sort::Updated,
        });
        filters.categories = self.category;
        filters.tags = self.tag;
        if self.game_version.is_some() {
            filters.game_version = self.game_version;
        }
    }
}

pub(super) fn filters(kind: KindArg, source: SourceArg, as_json: bool) -> Result<(), String> {
    let tags = source.get()?.tags(kind.kind())?;
    if as_json {
        let categories: Vec<_> = (tags.categories.iter())
            .map(|c| {
                serde_json::json!({
                    "name": c.name, "label": tr(&category_label(&c.name)), "group": c.header,
                })
            })
            .collect();
        println!(
            "{}",
            serde_json::json!({
                "categories": categories, "tags": tags.tags, "game_versions": tags.game_versions,
            })
        );
        return Ok(());
    }
    let categories: Vec<_> = tags.categories.iter().map(|c| c.name.as_str()).collect();
    for (name, values) in [
        ("--category", categories.join(", ")),
        ("--tag", tags.tags.join(", ")),
        ("--game-version", tags.game_versions.join(", ")),
    ] {
        if !values.is_empty() {
            println!("{name}: {values}");
        }
    }
    Ok(())
}

pub(super) fn project(id: &str, source: SourceArg, as_json: bool) -> Result<(), String> {
    let source = source.get()?;
    let project = source.project(id)?;
    let details = source.details(&project)?;
    if !as_json {
        println!("{}  {}\n\n{}", project.title, project.page, details.body);
        return Ok(());
    }
    let dependencies: Vec<_> = (details.dependencies.iter())
        .map(|d| {
            serde_json::json!({
                "id": d.id, "name": d.name, "kind": d.kind.label(), "version": d.version_req,
            })
        })
        .collect();
    let gallery: Vec<_> = (details.gallery.iter())
        .map(|i| serde_json::json!({"url": i.url, "title": i.title}))
        .collect();
    let links: Vec<_> = (details.links.iter())
        .map(|l| serde_json::json!({"label": l.label, "url": l.url}))
        .collect();
    let categories: Vec<_> = (details.categories.iter())
        .map(|c| tr(&category_label(c)).to_string())
        .collect();
    println!(
        "{}",
        serde_json::json!({
            "id": project.id, "title": project.title, "body": details.body,
            "authors": details.authors, "followers": details.followers,
            "stars": details.github.as_ref().map(|g| g.stars),
            "published": details.published, "updated": details.updated,
            "categories": categories, "gallery": gallery, "links": links,
            "dependencies": dependencies,
        })
    );
    Ok(())
}
