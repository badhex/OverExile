//! Import the published Remix document used by Maxroll's PoE2 planner and guide pages.
mod catalogue;
mod notes;
mod profile;
#[cfg(test)]
mod tests;

use super::{from_stages, get_text, get_text_limit, slug as token, Guide, Stage};
use crate::build::mobalytics::escape;
use anyhow::{anyhow, ensure, Context, Result};
use catalogue::Catalogue;
use scraper::{Html, Selector};
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::OnceLock;
use url::Url;

const HOSTS: &[&str] = &["maxroll.gg", "www.maxroll.gg"];
// Maxroll's bare URL still serves the 404 (0.5) catalogue on some CDN
// edges. Use a revisioned cache key for the 405 (1.0) items and gems.
const CATALOGUE: &str = "https://assets-ng.maxroll.gg/poe2planner/game/data.min.json?v=405";
const MAX_STAGES: usize = 64;

fn selector(css: &str) -> Selector {
    Selector::parse(css).expect("static guide CSS selector")
}

fn list(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or(&[])
}
fn label(v: &Value) -> Option<&str> {
    v.as_str().map(str::trim).filter(|s| !s.is_empty())
}
struct Article {
    title: String,
    notes: String,
    planners: Vec<(String, Option<String>)>,
    snapshots: BTreeMap<String, Planner>,
}

fn article(html: &str, url: &Url) -> Result<Article> {
    let doc = Html::parse_document(html);
    let body = doc
        .select(&selector("article"))
        .next()
        .context("This Maxroll page has no published build article.")?;
    let title = doc
        .select(&selector("h1"))
        .next()
        .map(|h| h.text().collect::<String>())
        .or_else(|| {
            doc.select(&selector("meta[property='og:title']"))
                .next()?
                .attr("content")
                .map(str::to_owned)
        })
        .context("The Maxroll article has no title.")?;
    let mut planners: Vec<(String, Option<String>)> = Vec::new();
    let mut snapshots = BTreeMap::new();
    if let Some(state) = hydration(&doc)? {
        fn read_blocks(
            blocks: &Value,
            planners: &mut Vec<(String, Option<String>)>,
            snapshots: &mut BTreeMap<String, Planner>,
        ) {
            for block in list(blocks) {
                if block["blockName"] == "maxroll/planner-page" {
                    let profile = &block["plannerProfile"];
                    if let Some(id) = label(&profile["id"]).filter(|s| token(s)) {
                        if let (Some(name), Some(data)) = (
                            label(&profile["name"]),
                            profile
                                .get("data")
                                .filter(|v| v.is_object() || v.is_string()),
                        ) {
                            if !snapshots.contains_key(id) {
                                planners.push((id.into(), None));
                            }
                            snapshots.insert(
                                id.into(),
                                Planner {
                                    name: name.into(),
                                    data: data
                                        .as_str()
                                        .map_or_else(|| data.to_string(), str::to_owned),
                                },
                            );
                        }
                    }
                }
                read_blocks(&block["innerBlocks"], planners, snapshots);
            }
        }
        if let Some(blocks) = state.pointer("/state/loaderData/branch-posts/post/gutenbergBlock") {
            read_blocks(blocks, &mut planners, &mut snapshots);
        }
    }
    for el in body.select(&selector(
        "[data-poe2-profile][data-poe2-id=planner], a[href]",
    )) {
        let mut variant = el
            .attr("data-poe2-variant")
            .filter(|s| token(s))
            .map(str::to_owned);
        let id = if let Some(id) = el.attr("data-poe2-profile") {
            id.to_owned()
        } else {
            let Some(target) = el.attr("href").and_then(|link| url.join(link).ok()) else {
                continue;
            };
            if target.scheme() != "https" || !target.host_str().is_some_and(|h| HOSTS.contains(&h))
            {
                continue;
            }
            let Some(id) = target
                .path()
                .trim_end_matches('/')
                .strip_prefix("/poe2/planner/")
            else {
                continue;
            };
            if matches!(id, "maxroll-builds" | "community" | "community-builds") {
                continue;
            }
            variant = target
                .query_pairs()
                .find(|(k, v)| k == "variant" && token(v))
                .map(|(_, v)| v.into_owned());
            id.to_owned()
        };
        if !token(&id) || (!snapshots.is_empty() && !snapshots.contains_key(&id)) {
            continue;
        }
        if let Some((_, old)) = planners.iter_mut().find(|(s, _)| s == &id) {
            if old.is_none() {
                *old = variant;
            }
        } else {
            planners.push((id, variant));
        }
    }
    ensure!(
        !planners.is_empty(),
        "This Maxroll article does not link a published PoE2 planner."
    );
    ensure!(
        planners.len() <= 16,
        "The Maxroll article links too many planners."
    );
    Ok(Article {
        title,
        notes: notes::article(body, url),
        planners,
        snapshots,
    })
}

#[derive(Deserialize)]
struct Planner {
    name: String,
    data: String,
}

fn hydration(doc: &Html) -> Result<Option<Value>> {
    for script in doc.select(&selector("script")) {
        let body = script.text().collect::<String>();
        let Some(tail) = body.trim_start().strip_prefix("window.__remixContext") else {
            continue;
        };
        let Some(tail) = tail.trim_start().strip_prefix('=') else {
            continue;
        };
        return Ok(Some(Value::deserialize(
            &mut serde_json::Deserializer::from_str(tail.trim_start()),
        )?));
    }
    Ok(None)
}

fn read_planner(html: &str) -> Result<Planner> {
    let data = hydration(&Html::parse_document(html))?
        .context("Maxroll did not return its published planner data.")?;
    let value = data
        .pointer("/state/loaderData/poe2-planner-by-id/profile")
        .filter(|v| v.is_object())
        .context("Maxroll did not publish a planner at this URL.")?;
    serde_json::from_value(value.clone()).context("The Maxroll planner response was incomplete.")
}

fn catalogue() -> Result<&'static Catalogue> {
    static GAME: OnceLock<Catalogue> = OnceLock::new();
    if let Some(game) = GAME.get() {
        return Ok(game);
    }
    let text = get_text_limit(
        &Url::parse(CATALOGUE)?,
        &["assets-ng.maxroll.gg"],
        32 * 1024 * 1024,
    )?;
    let mut game =
        Catalogue::new(&text).context("Could not read the Maxroll item and gem catalogue.")?;
    // Tree node hashes appear in anointments and unique jewel affixes. The same
    // publisher's versioned tree maps these to the English names used in PoB.
    if let Some(version) = game.default_version {
        let tree = Url::parse(&format!(
            "https://assets-ng.maxroll.gg/poe2planner/game/tree{version}.json"
        ))?;
        if let Ok(text) = get_text(&tree, &["assets-ng.maxroll.gg"]) {
            game.add_tree(&text)?;
        }
    }
    Ok(GAME.get_or_init(|| game))
}

pub(super) fn load(url: &Url) -> Result<Guide> {
    let segments: Vec<_> = url.path().trim_matches('/').split('/').collect();
    let requested = url
        .query_pairs()
        .find(|(k, _)| k == "variant")
        .map(|(_, v)| v.into_owned());
    let mut stages = Vec::new();
    let mut selected = 0;
    let mut shared = url.as_str().to_string();
    let title = match segments.as_slice() {
        ["poe2", "planner", id] if token(id) => {
            let planner = read_planner(&get_text(url, HOSTS)?)?;
            let game = catalogue()?;
            let part = profile::stages(&planner, game, requested.as_deref(), None)?;
            selected = part.selected;
            notes::paragraph(&mut shared, &part.notes);
            stages = part.stages;
            planner.name
        }
        ["poe2", "build-guides", slug] if token(slug) => {
            let mut article = article(&get_text(url, HOSTS)?, url)?;
            notes::paragraph(&mut shared, &article.notes);
            let multiple = article.planners.len() > 1;
            let game = catalogue()?;
            for (index, (id, variant)) in article.planners.into_iter().enumerate() {
                let planner_url = Url::parse(&format!("https://maxroll.gg/poe2/planner/{id}"))?;
                let planner = match article.snapshots.remove(&id) {
                    Some(published) => published,
                    None => read_planner(&get_text(&planner_url, HOSTS)?)?,
                };
                let part = profile::stages(
                    &planner,
                    game,
                    variant.as_deref(),
                    multiple.then_some(planner.name.as_str()),
                )?;
                if index == 0 {
                    selected = part.selected;
                }
                notes::paragraph(&mut shared, planner_url.as_str());
                notes::paragraph(&mut shared, &part.notes);
                stages.extend(part.stages.into_iter().map(|mut stage| {
                    stage.id = super::variant_id(&[&id, &stage.id]);
                    stage
                }));
                ensure!(
                    stages.len() <= MAX_STAGES,
                    "This Maxroll guide has too many named loadouts."
                );
            }
            article.title
        }
        _ => {
            return Err(anyhow!(
                "Use a published Maxroll PoE2 build guide or planner URL."
            ))
        }
    };
    from_stages(&title, &shared, &stages, selected)
}
