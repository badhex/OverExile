//! Import public builds from the publishers listed for the selected game.
use super::mobalytics;
use crate::game::Game;
use anyhow::{bail, ensure, Context, Result};
pub use mobalytics::{Guide, Variant};
use serde::Deserialize;
use std::sync::OnceLock;
use url::Url;

mod transport;
pub(crate) use transport::{download, get_text, get_text_limit};
mod linked;
mod maxroll;
mod pob;
mod raiddex;
mod vault;
pub(crate) use mobalytics::sets::{from_stages, Stage};

#[derive(Deserialize)]
struct Source {
    id: &'static str,
    hosts: Vec<&'static str>,
    poe1: Option<&'static str>,
}

fn sources() -> &'static [Source] {
    static SOURCES: OnceLock<Vec<Source>> = OnceLock::new();
    SOURCES.get_or_init(|| {
        serde_json::from_str(include_str!("../../assets/guide-sources.json"))
            .expect("built-in guide source catalogue")
    })
}

fn source(game: Game, url: &Url) -> Result<&'static Source> {
    sources()
        .iter()
        .find(|s| (game == Game::Poe2 || s.poe1.is_some()) && transport::allowed(url, &s.hosts))
        .with_context(|| format!("Choose a public HTTPS guide from a supported {game} guide site."))
}

pub fn load(game: Game, input: &str) -> Result<Guide> {
    let input = input.trim();
    ensure!(
        input.len() <= 4096 && !input.chars().any(|c| c.is_control() || c == '\\'),
        "Enter a valid guide URL."
    );
    let url = Url::parse(input).context("Enter a valid guide URL.")?;
    let s = source(game, &url)?;
    match s.id {
        "mobalytics" => mobalytics::load(input),
        "pobb" | "ninja" => load_shared_pob(game, &url),
        "maxroll" if url.path().starts_with("/poe2/pob/") => load_shared_pob(game, &url),
        "maxroll" => maxroll::load(&url),
        "vault" => vault::load(&url),
        "raid" => raiddex::load(&url),
        "poevault" | "poebuilds" => linked::load(game, &url),
        _ => bail!("This publisher requires an individual {game} build guide URL."),
    }
}

pub(crate) fn load_shared_pob(game: Game, url: &Url) -> Result<Guide> {
    let s = source(game, url)?;
    let (id, raw) = share_endpoint(game, s.id, url)?;
    let code = get_text(&raw, &s.hosts)?;
    pob::from_code(game, &format!("{game} build {id}"), &code, url.as_str())
}

fn share_endpoint<'a>(game: Game, publisher: &str, url: &'a Url) -> Result<(&'a str, Url)> {
    let pieces: Vec<_> = url.path().trim_end_matches('/').split('/').collect();
    let (id, base, suffix) = match (publisher, game, pieces.as_slice()) {
        ("pobb", _, ["", id] | ["", id, "raw"]) => (*id, "https://pobb.in/", "/raw"),
        (
            "ninja",
            Game::Poe1,
            ["", "pob", id]
            | ["", "pob", "raw", id]
            | ["", "poe1", "pob", id]
            | ["", "poe1", "pob", "raw", id],
        ) => (*id, "https://poe.ninja/poe1/pob/raw/", ""),
        ("ninja", Game::Poe2, ["", "poe2", "pob", id] | ["", "poe2", "pob", "raw", id]) => {
            (*id, "https://poe.ninja/poe2/pob/raw/", "")
        }
        ("maxroll", Game::Poe2, ["", "poe2", "pob", id]) => {
            (*id, "https://maxroll.gg/poe2/api/pob/", "")
        }
        _ => bail!("Paste a {game} Path of Building share URL for an individual build."),
    };
    ensure!(slug(id), "This build share has an invalid ID.");
    Ok((id, Url::parse(&format!("{base}{id}{suffix}"))?))
}

fn slug(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 180
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_legacy_and_game_specific_share_links_to_the_correct_raw_download() {
        for (game, input, raw) in [
            (
                Game::Poe1,
                "https://poe.ninja/pob/v",
                "https://poe.ninja/poe1/pob/raw/v",
            ),
            (
                Game::Poe1,
                "https://poe.ninja/poe1/pob/v",
                "https://poe.ninja/poe1/pob/raw/v",
            ),
            (
                Game::Poe1,
                "https://pobb.in/ab-c_d/raw",
                "https://pobb.in/ab-c_d/raw",
            ),
            (
                Game::Poe2,
                "https://poe.ninja/poe2/pob/raw/v",
                "https://poe.ninja/poe2/pob/raw/v",
            ),
        ] {
            let url = Url::parse(input).unwrap();
            let publisher = source(game, &url).unwrap();
            assert_eq!(
                share_endpoint(game, publisher.id, &url).unwrap().1.as_str(),
                raw
            );
        }
        for (game, input) in [
            (Game::Poe1, "https://poe.ninja/poe2/pob/v"),
            (Game::Poe2, "https://poe.ninja/pob/v"),
            (Game::Poe1, "https://poe.ninja/poe1/builds/league/character"),
            (Game::Poe1, "https://pobb.in/ab%2Fcd"),
        ] {
            let url = Url::parse(input).unwrap();
            let publisher = source(game, &url).unwrap();
            assert!(share_endpoint(game, publisher.id, &url).is_err(), "{input}");
        }
        let url = Url::parse("https://mobalytics.gg/poe-2/builds/test").unwrap();
        assert!(source(Game::Poe1, &url).is_err());
        assert!(source(Game::Poe2, &url).is_ok());
    }
}
