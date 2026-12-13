//! Item searches open the official trade website in the user's browser.
use super::guides::get_text_limit;
use crate::game::Game;
use anyhow::{ensure, Context, Result};
use base64::{engine::general_purpose::URL_SAFE, Engine};
use flate2::{write::GzEncoder, Compression};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    io::Write,
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};
use url::Url;

#[derive(Clone, Debug, Deserialize)]
pub struct ItemSearch {
    pub base: String,
    pub name: Option<String>,
    pub rarity: String,
    pub league: Option<String>,
    #[serde(default)]
    pub stats: Vec<Stat>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Stat {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<Minimum>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Minimum {
    pub min: f64,
}

fn label(value: &str) -> bool {
    !value.trim().is_empty() && value.len() <= 200 && !value.chars().any(char::is_control)
}

impl ItemSearch {
    pub fn valid(&self) -> bool {
        (label(&self.base)
            || (self.base.is_empty()
                && matches!(self.rarity.as_str(), "unique" | "uniquefoil")
                && self.name.as_deref().is_some_and(label)))
            && self.name.as_deref().is_none_or(label)
            && self.league.as_deref().is_none_or(label)
            && matches!(
                self.rarity.as_str(),
                "normal" | "magic" | "rare" | "unique" | "uniquefoil"
            )
            && self.stats.len() <= 12
            && self.stats.iter().all(|stat| {
                stat.id
                    .strip_prefix("explicit.")
                    .or_else(|| stat.id.strip_prefix("implicit."))
                    .is_some_and(|id| {
                        !id.is_empty()
                            && id.len() <= 80
                            && id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
                    })
                    && stat
                        .value
                        .as_ref()
                        .is_none_or(|v| v.min.is_finite() && v.min.abs() <= 100000.)
            })
    }

    pub fn url(&self, game: Game) -> Result<Url> {
        ensure!(
            self.valid(),
            "The selected item has incomplete trade details."
        );
        let league = match &self.league {
            Some(league) => league.clone(),
            None => current_league(game)?,
        };
        self.url_for(game, &league)
    }

    fn url_for(&self, game: Game, league: &str) -> Result<Url> {
        let mut query = json!({"status":{"option":"available"},
            "filters":{"type_filters":{"filters":{"rarity":{"option":self.rarity}}}},
            "stats":[{"type":"and","filters":self.stats}]});
        if !self.base.is_empty() {
            query["type"] = json!(self.base);
        }
        if matches!(self.rarity.as_str(), "unique" | "uniquefoil") {
            if let Some(name) = &self.name {
                query["name"] = json!(name);
            }
        }
        let mut url = Url::parse("https://www.pathofexile.com")?;
        if game == Game::Poe2 {
            let mut gzip = GzEncoder::new(Vec::new(), Compression::fast());
            gzip.write_all(&serde_json::to_vec(&query)?)?;
            let encoded = URL_SAFE.encode(gzip.finish()?);
            url.path_segments_mut()
                .unwrap()
                .extend(["trade2", "search", "poe2", league, &encoded]);
        } else {
            url.path_segments_mut()
                .unwrap()
                .extend(["trade", "search", league]);
            url.query_pairs_mut().append_pair(
                "q",
                &json!({"query":query,"sort":{"price":"asc"}}).to_string(),
            );
        }
        ensure!(
            url.as_str().len() <= 4096,
            "This item's search is too long to open."
        );
        Ok(url)
    }
}

fn seasonal_league(index: &Value) -> Option<&str> {
    let names = index["economyLeagues"]
        .as_array()?
        .iter()
        .filter(|row| {
            row["isPrivate"] != true && row["hardcore"] != true && row["indexed"] != false
        })
        .filter_map(|row| row["name"].as_str())
        .filter(|name| label(name))
        .collect::<Vec<_>>();
    names
        .iter()
        .copied()
        .find(|name| {
            *name != "Standard"
                && !name
                    .split_whitespace()
                    .any(|part| matches!(part, "Hardcore" | "HC" | "Ruthless" | "SSF"))
        })
        .or_else(|| names.into_iter().find(|name| *name == "Standard"))
}

fn current_league(game: Game) -> Result<String> {
    // Only the game name goes to the public economy index. The item stays
    // local until the player opens their own browser on the official search.
    static CACHE: OnceLock<Mutex<HashMap<Game, (Instant, String)>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Mutex::default);
    if let Some((_, name)) = cache
        .lock()
        .unwrap()
        .get(&game)
        .filter(|(at, _)| at.elapsed() < Duration::from_secs(6 * 3600))
    {
        return Ok(name.clone());
    }
    let url = Url::parse(&format!(
        "https://poe.ninja/{}/api/data/index-state",
        game.as_str()
    ))?;
    let result = get_text_limit(&url, &["poe.ninja"], 512*1024)
        .and_then(|raw| Ok(serde_json::from_str::<Value>(&raw)?))
        .ok().and_then(|index| seasonal_league(&index).map(str::to_owned))
        .context("Could not find the current league. Choose a league in Trade → Search options and retry.")?;
    cache
        .lock()
        .unwrap()
        .insert(game, (Instant::now(), result.clone()));
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    #[test]
    fn item_search_round_trips_both_trade_formats_and_keeps_rare_names_out() {
        let mut item:ItemSearch=serde_json::from_value(json!({"base":"Gold Ring","name":"Doom Loop",
            "rarity":"rare","league":"HC Spring / Summer","stats":[{"id":"explicit.stat_3299347043","value":{"min":40}}]})).unwrap();
        let poe2 = item.url(Game::Poe2).unwrap();
        assert!(poe2
            .path()
            .starts_with("/trade2/search/poe2/HC%20Spring%20%2F%20Summer/"));
        let bytes = URL_SAFE
            .decode(poe2.path_segments().unwrap().next_back().unwrap())
            .unwrap();
        let mut data = Vec::new();
        flate2::read::GzDecoder::new(&bytes[..])
            .read_to_end(&mut data)
            .unwrap();
        let query: Value = serde_json::from_slice(&data).unwrap();
        assert_eq!(query["status"]["option"], "available");
        assert_eq!(query["type"], "Gold Ring");
        assert!(query.get("name").is_none());
        assert_eq!(query["stats"][0]["filters"][0]["value"]["min"], 40.);
        item.rarity = "unique".into();
        item.name = Some("Andvarius".into());
        let poe1 = item.url(Game::Poe1).unwrap();
        let payload: Value = serde_json::from_str(&poe1.query_pairs().next().unwrap().1).unwrap();
        assert_eq!(payload["query"]["status"]["option"], "available");
        assert_eq!(payload["query"]["name"], "Andvarius");
        assert_eq!(
            payload["query"]["filters"]["type_filters"]["filters"]["rarity"]["option"],
            "unique"
        );
    }

    #[test]
    fn season_prefers_the_current_public_softcore_economy() {
        let index = json!({"oldEconomyLeagues":[{"name":"Old"}],"economyLeagues":[{"name":"Standard"},
            {"name":"Private","isPrivate":true},{"name":"Hardcore Foo"},{"name":"Foo"}]});
        assert_eq!(seasonal_league(&index), Some("Foo"));
    }
}
