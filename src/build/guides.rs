//! Import publicly shared PoE2 builds from the publishers listed in the Import sheet.
use super::mobalytics;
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
}

fn sources() -> &'static [Source] {
    static SOURCES: OnceLock<Vec<Source>> = OnceLock::new();
    SOURCES.get_or_init(|| {
        serde_json::from_str(include_str!("../../assets/guide-sources.json"))
            .expect("built-in guide source catalogue")
    })
}

fn source(url: &Url) -> Result<&'static Source> {
    sources()
        .iter()
        .find(|s| transport::allowed(url, &s.hosts))
        .context("Choose a public HTTPS guide from a site listed under Supported guide sites.")
}

pub fn load(input: &str) -> Result<Guide> {
    let input = input.trim();
    ensure!(
        input.len() <= 4096 && !input.chars().any(|c| c.is_control() || c == '\\'),
        "Enter a valid guide URL."
    );
    let url = Url::parse(input).context("Enter a valid guide URL.")?;
    let s = source(&url)?;
    match s.id {
        "mobalytics" => mobalytics::load(input),
        "pobb" | "ninja" => load_shared_pob(&url),
        "maxroll" if url.path().starts_with("/poe2/pob/") => load_shared_pob(&url),
        "maxroll" => maxroll::load(&url),
        "vault" => vault::load(&url),
        "raid" => raiddex::load(&url),
        "poevault" | "poebuilds" => linked::load(&url),
        _ => bail!("This publisher requires an individual PoE 2 build guide URL."),
    }
}

pub(crate) fn load_shared_pob(url: &Url) -> Result<Guide> {
    let s = source(url)?;
    let pieces: Vec<_> = url.path().trim_end_matches('/').split('/').collect();
    let (id, base, suffix) = match (s.id, pieces.as_slice()) {
        ("pobb", ["", id] | ["", id, "raw"]) => (*id, "https://pobb.in/", "/raw"),
        ("ninja", ["", "poe2", "pob", id] | ["", "poe2", "pob", "raw", id]) => {
            (*id, "https://poe.ninja/poe2/pob/raw/", "")
        }
        ("maxroll", ["", "poe2", "pob", id]) => (*id, "https://maxroll.gg/poe2/api/pob/", ""),
        _ => bail!("Paste a Path of Building 2 share URL for an individual build."),
    };
    ensure!(slug(id), "This build share has an invalid ID.");
    let raw = Url::parse(&format!("{base}{id}{suffix}"))?;
    let code = get_text(&raw, &s.hosts)?;
    pob::from_code(&format!("PoE2 build {id}"), &code, url.as_str())
}

fn slug(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 180
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}
