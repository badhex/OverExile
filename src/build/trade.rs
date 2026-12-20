//! Item searches open the official trade website in the user's browser.
use super::guides::{download, get_text_limit};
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
    #[serde(default)]
    unmatched: Vec<UnmatchedStat>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Stat {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<Roll>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(untagged, deny_unknown_fields)]
pub enum Roll {
    Minimum { min: f64 },
    Maximum { max: f64 },
}

#[derive(Clone, Debug, Deserialize)]
struct UnmatchedStat {
    kind: String,
    template: String,
    value: Option<Roll>,
}

fn trade_kind(kind: &str) -> bool {
    matches!(
        kind,
        "explicit"
            | "implicit"
            | "rune"
            | "skill"
            | "enchant"
            | "crafted"
            | "fractured"
            | "desecrated"
    )
}

fn valid_stat(id: &str) -> bool {
    id.split_once('.').is_some_and(|(kind, key)| {
        // The trade catalogue identifies individual anoints and Mage's
        // Legacies with a numeric option after the base stat identifier.
        let (key, option) = key
            .split_once('|')
            .map_or((key, None), |(key, n)| (key, Some(n)));
        trade_kind(kind)
            && !key.is_empty()
            && key.len() <= 80
            && key.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
            && option.is_none_or(|n| {
                !n.is_empty() && n.len() <= 10 && n.bytes().all(|c| c.is_ascii_digit())
            })
    })
}

fn valid_roll(roll: &Option<Roll>) -> bool {
    roll.as_ref().is_none_or(|v| {
        let value = match v {
            Roll::Minimum { min } => min,
            Roll::Maximum { max } => max,
        };
        value.is_finite() && value.abs() <= 100000.
    })
}

// Path of Building distributes the full public trade catalogue. Read only its
// generated id and text string fields. The export is data and is never executed.
type TradeIndex = HashMap<(String, String), Option<String>>;

fn index_trade_export(source: &str) -> TradeIndex {
    let mut index = TradeIndex::new();
    let mut pending_id = None;
    for line in source.lines() {
        let line = line.trim();
        if let Some(id) = line
            .strip_prefix("[\"id\"] = \"")
            .and_then(|s| s.strip_suffix("\","))
        {
            pending_id = valid_stat(id).then_some(id);
        } else if let Some(text) = line
            .strip_prefix("[\"text\"] = ")
            .and_then(|s| s.strip_suffix(','))
        {
            let Some(id) = pending_id.take() else {
                continue;
            };
            let Ok(text) = serde_json::from_str::<String>(text) else {
                continue;
            };
            let template = text
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .replace("+#", "#")
                .to_lowercase();
            let kind = id.split_once('.').unwrap().0.to_owned();
            index
                .entry((kind, template))
                .and_modify(|prior| {
                    if prior.as_deref() != Some(id) {
                        *prior = None;
                    }
                })
                .or_insert_with(|| Some(id.to_owned()));
        }
    }
    index
}

fn full_trade_index(game: Game) -> Result<&'static TradeIndex> {
    static POE1: OnceLock<TradeIndex> = OnceLock::new();
    static POE2: OnceLock<TradeIndex> = OnceLock::new();
    let (cache, repo) = match game {
        Game::Poe1 => (&POE1, "PathOfBuilding"),
        Game::Poe2 => (&POE2, "PathOfBuilding-PoE2"),
    };
    if let Some(index) = cache.get() {
        return Ok(index);
    }
    let source = "https://raw.githubusercontent.com/PathOfBuildingCommunity";
    let url = Url::parse(&format!("{source}/{repo}/dev/src/Data/TradeSiteStats.lua"))?;
    let data = download(
        &url,
        &["raw.githubusercontent.com"],
        None,
        6 * 1024 * 1024,
        "6",
    )?;
    let index = index_trade_export(&data);
    ensure!(
        !index.is_empty(),
        "The trade modifier catalogue is unavailable."
    );
    Ok(cache.get_or_init(|| index))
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
            && self
                .stats
                .iter()
                .all(|stat| valid_stat(&stat.id) && valid_roll(&stat.value))
            && self.unmatched.len() <= 96
            && self.unmatched.iter().all(|stat| {
                trade_kind(&stat.kind)
                    && !stat.template.is_empty()
                    && stat.template.len() <= 1200
                    && !stat.template.chars().any(char::is_control)
                    && valid_roll(&stat.value)
            })
    }

    fn resolved_stats(&self, index: &TradeIndex) -> Result<Vec<Stat>> {
        let mut stats = self.stats.clone();
        for missing in &self.unmatched {
            if stats.len() >= 12 {
                break;
            }
            if let Some(Some(id)) = index.get(&(missing.kind.clone(), missing.template.clone())) {
                if !stats.iter().any(|stat| stat.id == *id) {
                    stats.push(Stat {
                        id: id.clone(),
                        value: missing.value.clone(),
                    });
                }
            }
        }
        ensure!(
            self.unmatched.is_empty() || !stats.is_empty(),
            "None of this item's enabled modifiers could be matched to a trade filter."
        );
        Ok(stats)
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
        if self.unmatched.is_empty() || self.stats.len() == 12 {
            return self.url_for(game, &league, &self.stats);
        }
        let index = match full_trade_index(game) {
            Ok(index) => index,
            Err(_) if !self.stats.is_empty() => return self.url_for(game, &league, &self.stats),
            Err(_) => anyhow::bail!("Could not load the trade modifier catalogue. Please retry."),
        };
        self.url_for(game, &league, &self.resolved_stats(index)?)
    }

    fn url_for(&self, game: Game, league: &str, stats: &[Stat]) -> Result<Url> {
        let mut query = json!({"status":{"option":"available"},
            "filters":{"type_filters":{"filters":{"rarity":{"option":self.rarity}}}},
            "stats":[{"type":"and","filters":stats}]});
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
        .context("Could not find the current league. In Trade, select an item slot, choose a league under Market and try again.")?;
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
    fn trade_accepts_catalogue_option_ids_and_signed_roll_limits() {
        let mut item: ItemSearch=serde_json::from_value(json!({
            "base":"Utility Belt","rarity":"rare","league":"Standard",
            "stats":[{"id":"explicit.stat_264262054|6"},{"id":"explicit.stat_388617051","value":{"max":-21}}]
        })).unwrap();
        assert!(item.valid());
        let url = item.url(Game::Poe1).unwrap();
        let q: Value = serde_json::from_str(&url.query_pairs().next().unwrap().1).unwrap();
        assert_eq!(
            q["query"]["stats"][0]["filters"][1]["value"],
            json!({"max":-21.})
        );
        for bad in [
            "explicit.stat_1|",
            "explicit.stat_1|n",
            "explicit.stat_1|2|3",
        ] {
            item.stats[0].id = bad.into();
            assert!(!item.valid());
        }
    }

    #[test]
    fn season_prefers_the_current_public_softcore_economy() {
        let index = json!({"oldEconomyLeagues":[{"name":"Old"}],"economyLeagues":[{"name":"Standard"},
            {"name":"Private","isPrivate":true},{"name":"Hardcore Foo"},{"name":"Foo"}]});
        assert_eq!(seasonal_league(&index), Some("Foo"));
    }

    #[test]
    fn staff_augments_and_granted_skills_keep_their_own_trade_ids_and_rolls() {
        let item: ItemSearch = serde_json::from_value(json!({"base":"Chiming Staff","rarity":"rare",
            "stats":[{"id":"rune.stat_3278136794","value":{"min":20}},{"id":"explicit.stat_3278136794","value":{"min":34}}],
            "unmatched":[{"kind":"rune","template":"bonded: #% increased magnitude of shock you inflict","value":{"min":60}},
                         {"kind":"skill","template":"grants skill: level # sigil of power","value":{"min":18}}]})).unwrap();
        assert!(item.valid());
        let catalogue = r#"
                ["id"] = "rune.stat_2430860292",
                ["text"] = "Bonded: #% increased Magnitude of Shock you inflict",
                ["id"] = "skill.sigil_of_power",
                ["text"] = "Grants Skill: Level # Sigil of Power",
        "#;
        let stats = item.resolved_stats(&index_trade_export(catalogue)).unwrap();
        assert_eq!(stats.len(), 4);
        assert_eq!(stats[2].id, "rune.stat_2430860292");
        assert_eq!(stats[2].value, Some(Roll::Minimum { min: 60. }));
        assert_eq!(stats[3].id, "skill.sigil_of_power");
        assert_eq!(stats[3].value, Some(Roll::Minimum { min: 18. }));
        let missing: ItemSearch =
            serde_json::from_value(json!({"base":"Chiming Staff","rarity":"rare",
            "unmatched":[{"kind":"explicit","template":"missing from catalogue"}]}))
            .unwrap();
        assert!(missing.resolved_stats(&HashMap::new()).is_err());
    }
}
