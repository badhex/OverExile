//! Import public builds from the publishers listed for the selected game.
use super::mobalytics;
use crate::game::Game;
use anyhow::{bail, ensure, Context, Result};
pub use mobalytics::{Guide, Variant};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::sync::OnceLock;
use url::Url;

mod transport;
pub(crate) use transport::{download, get_text, get_text_limit};
mod linked;
mod maxroll;
mod pob;
mod raiddex;
mod summary;
mod supports;
mod tracking_notes;
mod vault;
pub(crate) use mobalytics::sets::{from_stages, Stage};

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum GuideTarget {
    Preferred,
    Full,
    Variant {
        #[serde(skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackingRequest {
    pub target: GuideTarget,
    #[serde(default)]
    pub include_code: bool,
}

impl GuideTarget {
    fn for_variant(export: &Variant) -> Self {
        Self::Variant {
            id: export.id.clone(),
            name: Some(export.name.clone()),
        }
    }

    pub fn resolve<'a>(&self, guide: &'a Guide) -> Result<(Self, &'a Variant)> {
        match (self, guide.full_guide.as_ref()) {
            (Self::Full | Self::Preferred, Some(full)) => Ok((Self::Full, full)),
            (Self::Full, None) => bail!(
                "{}",
                guide
                    .full_guide_error
                    .as_deref()
                    .unwrap_or("The source did not provide the tracked full guide.")
            ),
            (Self::Preferred, None) => {
                let selected = guide
                    .variants
                    .get(guide.selected)
                    .context("The source did not provide an importable build.")?;
                Self::for_variant(selected).resolve(guide)
            }
            (Self::Variant { id, name }, _) => {
                ensure!(
                    id.as_deref().is_some_and(|id| !id.is_empty())
                        || name.as_deref().is_some_and(|name| !name.trim().is_empty()),
                    "The tracked variant needs a publisher ID or a name."
                );
                let mut matches = guide.variants.iter().filter(|v| match id {
                    Some(id) => v.id.as_ref() == Some(id),
                    None => Some(v.name.as_str()) == name.as_deref(),
                });
                let found = matches.next().context("The tracked variant is no longer available. Choose a guide again in OverExile settings.")?;
                ensure!(
                    matches.next().is_none(),
                    "The source has more than one matching variant."
                );
                Ok((Self::for_variant(found), found))
            }
        }
    }
}

impl Variant {
    /// Compare the imported document, independent of zlib encoding or XML attribute order.
    pub fn revision(&self, game: Game, guide_title: &str) -> Result<String> {
        Ok(self.author_content(game, guide_title)?.1)
    }

    pub fn revision_summary(&self, game: Game, title: &str) -> Result<(String, Value)> {
        let (document, revision) = self.author_content(game, title)?;
        Ok((revision, summary::describe(&document, title, &self.name)))
    }

    pub fn export_with_source(
        &self,
        game: Game,
        guide_title: &str,
        url: &str,
    ) -> Result<(String, String)> {
        let (revision, code, _) = self.export_with_summary(game, guide_title, url)?;
        Ok((revision, code))
    }

    pub fn export_with_summary(
        &self,
        game: Game,
        title: &str,
        url: &str,
    ) -> Result<(String, String, Value)> {
        let (mut document, revision) = self.author_content(game, title)?;
        let summary = summary::describe(&document, title, &self.name);
        // Solved Exile rejects PoE2 gems with no level or quality. Supply
        // missing values after hashing to avoid spurious guide updates.
        if game == Game::Poe2 {
            if let Some(skills) = document.get_mut_child("Skills") {
                for_each_gem(skills, |gem| {
                    for (key, value) in [("level", "1"), ("quality", "0")] {
                        gem.attributes
                            .entry(key.into())
                            .or_insert_with(|| value.into());
                    }
                });
            }
        }
        tracking_notes::prepend(game, &mut document, url)?;
        let code = mobalytics::author::write_code(&document)?;
        Ok((revision, code, summary))
    }

    fn author_content(&self, game: Game, guide_title: &str) -> Result<(xmltree::Element, String)> {
        let mut document = mobalytics::author::document_for(game, &self.code)?;
        tracking_notes::remove(game, &mut document);
        if game == Game::Poe2 {
            if let Some(skills) = document.get_mut_child("Skills") {
                for_each_gem(skills, supports::identify_gem);
            }
        }
        let mut hash = Sha256::new();
        for name in [guide_title, self.name.as_str()] {
            hash.update((name.len() as u64).to_be_bytes());
            hash.update(name.as_bytes());
        }
        document.write_with_config(
            &mut hash,
            xmltree::EmitterConfig::new()
                .write_document_declaration(false)
                .cdata_to_characters(true),
        )?;
        Ok((document, format!("{:x}", hash.finalize())))
    }
}

fn for_each_gem(skills: &mut xmltree::Element, visit: fn(&mut xmltree::Element)) {
    for node in skills
        .children
        .iter_mut()
        .filter_map(xmltree::XMLNode::as_mut_element)
    {
        match node.name.as_str() {
            "SkillSet" | "Skill" => for_each_gem(node, visit),
            "Gem" => visit(node),
            _ => {}
        }
    }
}

/// Scope a publisher's identifiers without exposing arbitrarily long source URLs or titles in IPC.
fn variant_id(parts: &[&str]) -> String {
    let mut hash = Sha256::new();
    for part in parts {
        hash.update((part.len() as u64).to_be_bytes());
        hash.update(part.as_bytes());
    }
    format!("{:x}", hash.finalize())
}

/// Unnamed or ambiguously named source records can only be reidentified while their content matches.
fn member_id(value: &Value, peers: &[Value], name: fn(&Value) -> Option<&str>) -> String {
    let id = &value["id"];
    if (id.as_str().is_some_and(|s| !s.is_empty()) || id.is_number())
        && peers.iter().filter(|other| &other["id"] == id).count() == 1
    {
        return variant_id(&["id", &id.to_string()]);
    }
    if let Some(label) = name(value) {
        if peers
            .iter()
            .filter(|other| name(other) == Some(label))
            .count()
            == 1
        {
            return variant_id(&["name", label]);
        }
    }
    variant_id(&["content", &value.to_string()])
}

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
    load_source(game, input, false)
}

/// An unreachable linked build can be skipped by an interactive import. A partial download
/// must never become the source revision offered for updating a saved build.
pub fn load_for_tracking(game: Game, input: &str) -> Result<Guide> {
    load_source(game, input, true)
}

fn load_source(game: Game, input: &str, require_linked: bool) -> Result<Guide> {
    let input = input.trim();
    ensure!(
        input.len() <= 4096 && !input.chars().any(|c| c.is_control() || c == '\\'),
        "Enter a valid guide URL."
    );
    let url = Url::parse(input).context("Enter a valid guide URL.")?;
    let s = source(game, &url)?;
    match s.id {
        "mobalytics" => mobalytics::load_source(input, require_linked),
        "pobb" | "ninja" => load_shared_pob(game, &url),
        "maxroll" if url.path().starts_with("/poe2/pob/") => load_shared_pob(game, &url),
        "maxroll" => maxroll::load(&url),
        "vault" => vault::load(&url),
        "raid" => raiddex::load(&url),
        "poevault" | "poebuilds" => linked::load(game, &url, require_linked),
        _ => bail!("This publisher requires an individual {game} build guide URL."),
    }
}

pub(crate) fn load_shared_pob(game: Game, url: &Url) -> Result<Guide> {
    let s = source(game, url)?;
    let (id, raw) = share_endpoint(game, s.id, url)?;
    let code = get_text(&raw, &s.hosts)?;
    pob::from_code(game, &format!("{game} build {id}"), &code, url.as_str())
}

pub(super) fn is_shared_pob(game: Game, url: &Url) -> bool {
    source(game, url).is_ok_and(|s| share_endpoint(game, s.id, url).is_ok())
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
    fn summary_follows_author_content() {
        let xml = include_str!("../../tests/fixtures/full-guide.xml");
        let summary = |xml: &str| {
            let document = xmltree::Element::parse(xml.as_bytes()).unwrap();
            let variant = Variant {
                id: None,
                name: "Acts".into(),
                code: mobalytics::author::write_code(&document).unwrap(),
            };
            let (revision, summary) = variant.revision_summary(Game::Poe2, "Campaign").unwrap();
            assert_eq!(revision, variant.revision(Game::Poe2, "Campaign").unwrap());
            summary
        };
        let a = summary(xml);
        assert_eq!(a["version"], 1);
        assert_eq!(a["stages"][0]["name"], "Early Gear");
        assert_eq!(a["stages"][0]["nodes"], serde_json::json!([50459, 56651]));
        assert_eq!(a["stages"][1]["groups"][0][0], "Spark (2)");
        assert!(a["stages"][1]["slots"]["Boots"].is_string());
        assert!(!a.to_string().contains("Bright Stride"));
        let renumbered = summary(
            &xml.replace("id=\"4\"", "id=\"9\"")
                .replace("itemId=\"4\"", "itemId=\"9\""),
        );
        assert_eq!(a["stages"], renumbered["stages"]);
        let renamed = summary(&xml.replace(
            r#"<ItemSet id="2" title="Late Gear""#,
            r#"<ItemSet id="2" title="Final""#,
        ));
        assert_eq!(
            renamed["stages"][1]["sections"],
            serde_json::json!(["Spec", "SkillSet"])
        );
        assert_eq!(
            renamed["stages"][2]["sections"],
            serde_json::json!(["ItemSet"])
        );
        assert_eq!(renamed["stages"][2]["slots"], a["stages"][1]["slots"]);
        let edited = summary(
            &xml.replace("Bright Stride", "New boots")
                .replace("Full guide memo", "Edited notes")
                .replace("level=\"2\"", "level=\"3\""),
        );
        assert_ne!(a["notes"], edited["notes"]);
        assert_ne!(a["stages"][1]["slots"], edited["stages"][1]["slots"]);
        assert_ne!(a["stages"][1]["groups"], edited["stages"][1]["groups"]);
        assert_eq!(
            summary(&xml.replace(
                "Full guide memo",
                "https://pobb.in/example\n\nFull guide memo"
            )),
            a
        );
    }

    #[test]
    fn guide_exports_supply_poe2_gem_defaults_without_changing_authored_values() {
        for (game, root) in [
            (Game::Poe2, "PathOfBuilding2"),
            (Game::Poe1, "PathOfBuilding"),
        ] {
            let xml = format!(
                r#"<{root}><Build level="39"/><Skills>
                <Skill><Gem nameSpec="Spark" level="8"/></Skill>
                <SkillSet id="1"><Skill><Gem nameSpec="Lightning Arrow" quality="14"/></Skill></SkillSet>
                <SkillSet id="2"><Skill><Gem nameSpec="Scattershot"/></Skill></SkillSet>
            </Skills></{root}>"#
            );
            let doc = xmltree::Element::parse(xml.as_bytes()).unwrap();
            let variant = Variant {
                id: None,
                name: "Campaign".into(),
                code: mobalytics::author::write_code(&doc).unwrap(),
            };
            let (revision, code) = variant
                .export_with_source(game, "Guide", "https://pobb.in/campaign")
                .unwrap();
            assert_eq!(revision, variant.revision(game, "Guide").unwrap());
            let out = mobalytics::author::document_for(game, &code).unwrap();
            let gems: Vec<_> = out
                .get_child("Skills")
                .unwrap()
                .children
                .iter()
                .filter_map(xmltree::XMLNode::as_element)
                .map(|set| {
                    let skill = set.get_child("Skill").unwrap_or(set);
                    assert!(!skill.attributes.contains_key("source"));
                    let gem = &skill.get_child("Gem").unwrap().attributes;
                    (
                        gem.get("level").map(String::as_str),
                        gem.get("quality").map(String::as_str),
                    )
                })
                .collect();
            let level = (game == Game::Poe2).then_some("1");
            let quality = (game == Game::Poe2).then_some("0");
            assert_eq!(
                gems,
                [(Some("8"), quality), (level, Some("14")), (level, quality)]
            );
        }
    }

    #[test]
    fn guide_exports_identify_renamed_poe2_supports_in_each_skill_set() {
        let mut skills = xmltree::Element::parse(br#"<Skills>
          <SkillSet id="1"><Skill><Gem nameSpec="accelerated  growth 2 Support" enabled="false"/></Skill></SkillSet>
          <SkillSet id="2"><Skill><Gem nameSpec="Brutality III" gemId="Metadata/Items/Gems/SkillGemBrutalitySupportThree" level="2"/></Skill></SkillSet>
          <Skill><Gem nameSpec="Brutality III" gemId="AuthorSpecifiedGem"/></Skill>
          <Skill><Gem nameSpec="Empowered Sparks II" gemId="Metadata/Items/Gems/SupportGemEmpoweredSparksTwo" skillId="SupportEmpoweredSparksPlayer"/></Skill>
          <Skill><Gem nameSpec="Empowered Sparks II" skillId="SupportEmpoweredSparksPlayer"/></Skill>
          <Skill><Gem nameSpec="Ambush" skillId="SupportDifferentGem"/></Skill>
          <Skill><Gem gemId="Metadata/Items/Gems/SkillGemMultipleProjectilesSupport"/></Skill>
          <Skill><Gem nameSpec="Brutality IV"/></Skill>
        </Skills>"#.as_slice()).unwrap();
        for_each_gem(&mut skills, supports::identify_gem);
        let attrs: Vec<_> = skills
            .children
            .iter()
            .filter_map(xmltree::XMLNode::as_element)
            .map(|set| {
                &set.get_child("Skill")
                    .unwrap_or(set)
                    .get_child("Gem")
                    .unwrap()
                    .attributes
            })
            .collect();
        assert_eq!(
            attrs[0]["gemId"],
            "Metadata/Items/Gems/SupportGemExplosiveGrowthTwo"
        );
        assert_eq!(attrs[0]["enabled"], "false");
        assert_eq!(attrs[0]["nameSpec"], "Malignant Growth");
        assert_eq!(attrs[1]["skillId"], "SupportBrutalityPlayerThree");
        assert_eq!(attrs[1]["nameSpec"], "Pure Brutality");
        assert_eq!(attrs[1]["level"], "2");
        assert_eq!(attrs[2]["gemId"], "AuthorSpecifiedGem");
        assert!(!attrs[2].contains_key("skillId"));
        assert_eq!(attrs[3]["nameSpec"], "Polar Sparks");
        assert_eq!(attrs[3]["skillId"], "SupportEmpoweredSparksPlayerTwo");
        assert_eq!(attrs[4]["skillId"], "SupportEmpoweredSparksPlayer");
        assert!(!attrs[4].contains_key("gemId"));
        assert_eq!(attrs[5]["nameSpec"], "Ambush");
        assert_eq!(attrs[6]["nameSpec"], "Multishot I");
        assert_eq!(attrs[7].len(), 1);
    }

    #[test]
    fn revisions_follow_importable_content_in_both_games_across_encodings() {
        use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
        use flate2::{write::ZlibEncoder, Compression};
        use std::io::Write;

        for (game, root) in [
            (Game::Poe1, "PathOfBuilding"),
            (Game::Poe2, "PathOfBuilding2"),
        ] {
            let export = |attributes: &str, note: &str, compression| {
                let xml = format!(
                    r#"<{root}><Build {attributes}/><Skills><Skill><Gem nameSpec="Blind I"/></Skill></Skills><Notes>{note}</Notes></{root}>"#
                );
                let mut encoder = ZlibEncoder::new(Vec::new(), compression);
                encoder.write_all(xml.as_bytes()).unwrap();
                Variant {
                    id: None,
                    name: "Acts".into(),
                    code: URL_SAFE_NO_PAD.encode(encoder.finish().unwrap()),
                }
            };
            let first = export(
                r#"level="8" buildName="Guide""#,
                "Take the wand",
                Compression::none(),
            );
            let same = export(
                r#"buildName="Guide" level="8""#,
                "Take the wand",
                Compression::best(),
            );
            let changed = export(
                r#"level="8" buildName="Guide""#,
                "Take the bow",
                Compression::fast(),
            );
            let new_level = export(
                r#"level="9" buildName="Guide""#,
                "Take the wand",
                Compression::fast(),
            );
            let hash = first.revision(game, "Guide").unwrap();
            let (_, first_summary) = first.revision_summary(game, "Guide").unwrap();
            assert_eq!(
                first_summary,
                same.revision_summary(game, "Guide").unwrap().1
            );
            assert!(first_summary["stages"][0]["groups"][0][0].is_string());
            let (doc, _) = first.author_content(game, "Guide").unwrap();
            let socket = doc
                .get_child("Skills")
                .unwrap()
                .get_child("Skill")
                .unwrap()
                .get_child("Gem")
                .unwrap();
            assert_eq!(
                socket.attributes["nameSpec"],
                if game == Game::Poe2 {
                    "Surprise Attack"
                } else {
                    "Blind I"
                }
            );
            assert_eq!(
                socket.attributes.contains_key("skillId"),
                game == Game::Poe2
            );
            assert_eq!(hash.len(), 64);
            assert_ne!(first.code, same.code);
            assert_eq!(hash, same.revision(game, "Guide").unwrap());
            assert_ne!(hash, changed.revision(game, "Guide").unwrap());
            assert_ne!(hash, new_level.revision(game, "Guide").unwrap());
            assert_ne!(hash, same.revision(game, "Renamed guide").unwrap());
        }
    }

    #[test]
    fn tracking_requires_the_requested_variant_or_full_export() {
        let variant = |id: &str, name: &str| Variant {
            id: Some(id.into()),
            name: name.into(),
            code: id.into(),
        };
        let mut guide = Guide {
            title: "Guide".into(),
            full_guide: None,
            full_guide_error: Some("The complete guide exceeds the limit.".into()),
            variants: vec![variant("early", "Leveling"), variant("late", "Endgame")],
            selected: 1,
        };
        let exact: GuideTarget =
            serde_json::from_value(serde_json::json!({"kind":"variant","id":"early"})).unwrap();
        let by_name = GuideTarget::Variant {
            id: None,
            name: Some("Leveling".into()),
        };
        assert_eq!(exact.resolve(&guide).unwrap().1.code, "early");
        assert_eq!(by_name.resolve(&guide).unwrap().1.code, "early");
        assert_eq!(
            GuideTarget::Preferred.resolve(&guide).unwrap().1.code,
            "late"
        );
        assert!(GuideTarget::Full
            .resolve(&guide)
            .unwrap_err()
            .to_string()
            .contains("exceeds the limit"));
        guide.full_guide = Some(variant("full", "Full"));
        assert_eq!(
            GuideTarget::Preferred.resolve(&guide).unwrap().0,
            GuideTarget::Full
        );
        guide.variants[1].name = "Leveling".into();
        assert!(by_name.resolve(&guide).is_err());
        guide.variants.reverse();
        assert_eq!(exact.resolve(&guide).unwrap().1.code, "early");
        guide.variants.pop();
        assert!(exact.resolve(&guide).is_err());
        let stale = GuideTarget::Variant {
            id: Some("early".into()),
            name: Some("Leveling".into()),
        };
        assert!(stale.resolve(&guide).is_err());
        guide.variants.push(variant("late", "Another"));
        let collision = GuideTarget::Variant {
            id: Some("late".into()),
            name: Some("Leveling".into()),
        };
        assert!(collision.resolve(&guide).is_err());
    }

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
            (
                Game::Poe2,
                "https://maxroll.gg/poe2/pob/abc-d",
                "https://maxroll.gg/poe2/api/pob/abc-d",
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
        for supported in sources() {
            for host in &supported.hosts {
                let url = Url::parse(&format!("https://{host}/example")).unwrap();
                assert_eq!(source(Game::Poe1, &url).is_ok(), supported.poe1.is_some());
                assert_eq!(source(Game::Poe2, &url).unwrap().id, supported.id);
            }
        }
    }
}
