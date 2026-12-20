//! Convert a published Mobalytics guide into a combined PoB2 loadout file and individual variants.
pub(crate) mod author;
mod catalogue;
pub(crate) use catalogue::unique_base;
mod items;
mod notes;
pub(crate) mod sets;
mod tree_ids;
use anyhow::{bail, ensure, Context, Result};
use base64::{
    engine::general_purpose::{URL_SAFE, URL_SAFE_NO_PAD},
    Engine,
};
use flate2::{read::ZlibDecoder, write::ZlibEncoder, Compression};
use serde::Serialize;
use serde_json::{json, Value};
use sets::Stage;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::io::{Read, Write};
use std::sync::OnceLock;
use url::Url;

const ENDPOINT: &str = "https://mobalytics.gg/api/poe-2/v1/graphql/query";
const ITEM_CATALOGUE: &str = "https://www.pathofexile.com/api/trade2/data/items";
const MAX_BODY: u64 = 8 * 1024 * 1024;
const MAX_XML: usize = 1024 * 1024;
const MAX_CODES: usize = 2 * 1024 * 1024;
const MAX_VARIANTS: usize = 64;

// Profile links may use the document ID when the publisher hasn't assigned a slug.
// All user input goes in GraphQL variables and the network destination is fixed.
const DOCUMENT_QUERY: &str = "query PublicPoe2Guide($input: Poe2UserGeneratedDocumentInputById!) {
    poe2 { documents { guide: userGeneratedDocumentById(input: $input) { error data { ...Guide } } } } }";
const PROFILE_QUERY: &str = "query PublicPoe2Guide($input: NgfUserGeneratedDocumentInputBySlugifiedName!) {
    poe2 { documents { guide: userGeneratedDocumentBySlugifiedName(input: $input) { error data { ...Guide } } } } }";
const FEATURED_QUERY: &str = "query PublicPoe2Guide($input: Poe2UserGeneratedDocumentInputBySlug!) {
    poe2 { documents { guide: userGeneratedDocumentBySlug(input: $input) { error data { ...Guide } } } } }";
const GUIDE_FIELDS: &str = "
fragment Item on Poe2DocumentUgWidgetEquipmentCommonV1 {
    slug name isUnique itemClassSlug implicitDescriptions {description mustHave} explicitDescriptions {description mustHave}
    prefixes {slug mustHave} suffixes {slug mustHave}
    requirements {name value} stats {name value} poe2TradeRequest {query}
}
fragment Guide on Poe2UserGeneratedDocument {
    status type tags {data {groupSlug name}}
    content {
        ... on NgfDocumentContent {id}
        ... on NgfDocumentCmWidgetContentVariantsV1 { data { childrenVariants {id title childrenIds description {value}} } }
        ... on NgfDocumentCmSectionAuto1V1 { data {childrenIds} }
        ... on NgfDocumentCmSectionAuto3V1 { data {childrenIds} }
        ... on NgfDocumentCmSectionAuto400V1 { data {childrenIds} }
        ... on NgfDocumentCmWidgetRichTextSimplifiedV2 { data {title richText: content {value}} }
        ... on NgfDocumentCmWidgetRichTextSimplifiedV1 { data {title legacyText: content} }
        ... on NgfDocumentCmWidgetStrengthsAndWeaknessesV1 { data {title strengths {value} weaknesses {value}} }
        ... on NgfDocumentCmWidgetVideoV2 { data {title videoUrl} }
        ... on Poe2DocumentUgWidgetEquipmentV1 { data {title equipmentNotes: description {value} equipmentSubtitle: subTitle {value}} }
        ... on Poe2DocumentUgWidgetSkillGemsV1 { data {title skillNotes: description {value} skillSubtitle: subTitle {value}} }
        ... on Poe2DocumentUgWidgetPassiveTreeV1 { data {title passiveNotes: description {value} passiveSubtitle: subTitle {value}} }
        ... on Poe2DocumentUgWidgetAtlasTreeV1 { data {title atlasNotes: description {value} atlasSubtitle: subTitle {value}} }
    }
    data {name pobCode lootFilter buildVariants {values {
        id passiveTree {
            mainTree {selectedSlugs priorityList {slug name description}} ascendancyTree {selectedSlugs priorityList {slug name description}}
            set1Tree {selectedSlugs} set2Tree {selectedSlugs} set3Tree {selectedSlugs}
            attributeNodes {attribute nodeSlug}
            jewels {jewelSlug nodeSlug prefixSlugs suffixSlugs}
        }
        atlasTree {mainTree {selectedSlugs} breachTree {selectedSlugs} expeditionTree {selectedSlugs}
            deliriumTree {selectedSlugs} ritualTree {selectedSlugs} bossTree {selectedSlugs} pinnacleBossTree {selectedSlugs} abyssalTree {selectedSlugs}}
        skillGems {gems {activeSkill {name gemSlug level} weaponSet grantedByWeaponSet subSkills {gemSlug gemType parentActiveSkillGemSlug}}
            priorityGems {gemSlug name description parentActiveSkillGemSlug}}
        equipment {
            mainHand {
                set1 {commonItem {...Item} runes {slug} providedSkill {name gemSlug}}
                set2 {commonItem {...Item} runes {slug} providedSkill {name gemSlug}}
                set3 {commonItem {...Item} runes {slug} providedSkill {name gemSlug}}
            }
            offHand {
                set1 {commonItem {...Item} runes {slug} providedSkill {name gemSlug}}
                set2 {commonItem {...Item} runes {slug} providedSkill {name gemSlug}}
                set3 {commonItem {...Item} runes {slug} providedSkill {name gemSlug}}
            }
            helmet {commonItem {...Item} runes {slug}} body {commonItem {...Item} runes {slug}} gloves {commonItem {...Item} runes {slug}}
            boots {commonItem {...Item} runes {slug}} amulet {commonItem {...Item} anointment {slug}} belt {commonItem {...Item}}
            leftRing {commonItem {...Item}} rightRing {commonItem {...Item}} extraRing {commonItem {...Item}}
            flask1 {commonItem {...Item}} flask2 {commonItem {...Item}} charm1 {commonItem {...Item}}
            charm2 {commonItem {...Item}} charm3 {commonItem {...Item}}
            priorityList {name slug description isExcluded notes {value}}
        }
    }}}
}";

#[derive(Debug, Serialize)]
pub struct Guide {
    pub title: String,
    #[serde(rename = "fullGuide", skip_serializing_if = "Option::is_none")]
    pub full_guide: Option<Variant>,
    #[serde(rename = "fullGuideError", skip_serializing_if = "Option::is_none")]
    pub full_guide_error: Option<String>,
    pub variants: Vec<Variant>,
    pub selected: usize,
}

#[derive(Debug, Serialize)]
pub struct Variant {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub name: String,
    pub code: String,
}

struct Link {
    canonical: String,
    profile: Option<String>,
    slug: String,
    variant: Option<String>,
}

fn public_slug(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 160
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
}

impl Link {
    fn parse(input: &str) -> Result<Self> {
        const INVALID: &str = "Paste an HTTPS link to a public Mobalytics PoE2 build guide.";
        let input = input.trim();
        ensure!(
            input.len() <= 4096 && !input.chars().any(|c| c.is_control() || c == '\\'),
            INVALID
        );
        // Check the original path before URL's standard dot-segment/percent normalization.
        let location = input.split(['?', '#']).next().unwrap_or_default();
        let (scheme, authority_path) = location.split_once("://").context(INVALID)?;
        let authority = authority_path
            .split('/')
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        ensure!(
            scheme.eq_ignore_ascii_case("https")
                && matches!(
                    authority.as_str(),
                    "mobalytics.gg"
                        | "mobalytics.gg:443"
                        | "www.mobalytics.gg"
                        | "www.mobalytics.gg:443"
                ),
            INVALID
        );
        ensure!(
            !location.contains('%') && !location.contains("/.") && !location.contains('@'),
            INVALID
        );
        let url = Url::parse(input).map_err(|_| anyhow::anyhow!(INVALID))?;
        ensure!(
            url.scheme() == "https"
                && matches!(url.host_str(), Some("mobalytics.gg" | "www.mobalytics.gg"))
                && url.port().is_none()
                && url.username().is_empty()
                && url.password().is_none(),
            INVALID
        );
        let path = url.path().strip_suffix('/').unwrap_or(url.path());
        let parts: Vec<_> = path.split('/').collect();
        let (profile, slug) = match parts.as_slice() {
            ["", "poe-2", "profile", user, "builds", slug]
                if public_slug(user) && public_slug(slug) =>
            {
                (Some((*user).to_owned()), *slug)
            }
            ["", "poe-2", "builds", slug] if public_slug(slug) => (None, *slug),
            _ => bail!(INVALID),
        };
        let mut variant: Option<String> = None;
        let mut select = |candidate: &str| -> Result<()> {
            ensure!(
                public_slug(candidate) && variant.as_deref().is_none_or(|v| v == candidate),
                "The guide link contains an invalid variant selection."
            );
            variant = Some(candidate.to_owned());
            Ok(())
        };
        for (key, value) in url.query_pairs() {
            if key.starts_with("ws-") {
                if let Some(id) = value.strip_prefix("activeVariantId,") {
                    select(id)?;
                }
            } else if key == "widgets-state" {
                let bytes = decode_base64(&value)
                    .context("The guide link contains an invalid widget selection.")?;
                let state: Value = serde_json::from_slice(&bytes)
                    .context("The guide link contains an invalid widget selection.")?;
                if let Some(widgets) = state.as_object() {
                    for widget in widgets.values() {
                        if let Some(id) = widget
                            .pointer("/filters/activeVariantId")
                            .and_then(Value::as_str)
                        {
                            select(id)?;
                        }
                    }
                }
            }
        }
        Ok(Self {
            canonical: format!("https://mobalytics.gg{path}"),
            profile,
            slug: slug.to_owned(),
            variant,
        })
    }

    fn request(&self) -> Value {
        let is_document_id = self.slug.split('-').map(str::len).eq([8, 4, 4, 4, 12])
            && self
                .slug
                .bytes()
                .all(|c| c == b'-' || c.is_ascii_hexdigit());
        let (operation, variables) = match &self.profile {
            Some(_) if is_document_id => (DOCUMENT_QUERY, json!({"id": self.slug})),
            Some(user) => (
                PROFILE_QUERY,
                json!({"slugifiedName": self.slug, "authorProfileName": user}),
            ),
            None => (FEATURED_QUERY, json!({"slug": self.slug, "type": "builds"})),
        };
        json!({"query": format!("{operation}\n{GUIDE_FIELDS}"), "variables": {"input": variables}})
    }
}

fn decode_base64(code: &str) -> Result<Vec<u8>> {
    Ok(URL_SAFE_NO_PAD
        .decode(code)
        .or_else(|_| URL_SAFE.decode(code))?)
}

pub fn load(url: &str) -> Result<Guide> {
    load_source(url, false)
}

pub(super) fn is_guide_url(value: &str) -> bool {
    Link::parse(value).is_ok()
}

pub(super) fn load_source(url: &str, require_linked: bool) -> Result<Guide> {
    let link = Link::parse(url)?;
    let request = serde_json::to_vec(&link.request())?;
    let response = public_json(ENDPOINT, Some(&request), "25")?;
    let doc = &response["data"]["poe2"]["documents"]["guide"]["data"];
    let bases = catalogue::resolve(doc);
    let linked_url = text(&doc["data"]["pobCode"])
        .and_then(|s| Url::parse(s).ok())
        .filter(|u| {
            doc["status"] == "PUBLISHED"
                && doc["type"] == "builds"
                && super::guides::is_shared_pob(crate::game::Game::Poe2, u)
        });
    let linked_code = if let Some(url) = linked_url {
        let fetched = super::guides::load_shared_pob(crate::game::Game::Poe2, &url);
        match fetched {
            Ok(guide) => guide.full_guide.map(|variant| variant.code),
            Err(error) if require_linked => {
                return Err(error)
                    .context("Could not load the author’s linked Path of Building export.")
            }
            Err(_) => None,
        }
    } else {
        None
    };
    convert_with_author(&link, &response, Some(&bases), linked_code)
}

fn public_json(endpoint: &'static str, request: Option<&[u8]>, seconds: &str) -> Result<Value> {
    let url = Url::parse(endpoint)?;
    let body = super::guides::download(
        &url,
        &[url.host_str().context("Missing publisher host.")?],
        request,
        MAX_BODY as usize,
        seconds,
    )?;
    serde_json::from_str(&body).context("The server did not return published game data.")
}

fn list(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}

fn text(value: &Value) -> Option<&str> {
    value.as_str().map(str::trim).filter(|s| !s.is_empty())
}

fn title(value: &Value) -> Option<&str> {
    text(value).filter(|s| s.len() <= 512 && !s.chars().any(char::is_control))
}

pub(crate) type UniqueBases = BTreeMap<String, BTreeSet<String>>;

fn unique_bases(data: &Value) -> UniqueBases {
    let mut bases = UniqueBases::new();
    for group in list(&data["result"]) {
        for item in list(&group["entries"]) {
            if item["flags"]["unique"] != true {
                continue;
            }
            if let (Some(name), Some(base)) = (title(&item["name"]), title(&item["type"])) {
                bases
                    .entry(name.to_owned())
                    .or_default()
                    .insert(base.to_owned());
            }
        }
    }
    bases
}

fn published_base(item: &Value) -> Option<String> {
    let trade: Value = serde_json::from_str(text(&item["poe2TradeRequest"]["query"])?).ok()?;
    title(&trade["query"]["type"]).map(str::to_owned)
}

#[cfg(test)]
fn convert(link: &Link, response: &Value, bases: Option<&UniqueBases>) -> Result<Guide> {
    convert_with_author(link, response, bases, None)
}

fn convert_with_author(
    link: &Link,
    response: &Value,
    bases: Option<&UniqueBases>,
    linked_code: Option<String>,
) -> Result<Guide> {
    ensure!(
        list(&response["errors"]).is_empty(),
        "Mobalytics could not supply this published guide."
    );
    let result = &response["data"]["poe2"]["documents"]["guide"];
    let doc = &result["data"];
    ensure!(
        result["error"].is_null() && doc["status"] == "PUBLISHED" && doc["type"] == "builds",
        "This guide is unavailable. Use a published PoE2 build from Mobalytics."
    );
    let data = &doc["data"];
    let name = title(&data["name"]).context("The published guide has no build title.")?;
    let rows = list(&data["buildVariants"]["values"]);
    ensure!(
        rows.len() <= MAX_VARIANTS,
        "This guide has too many variants to import."
    );

    let mut metadata = BTreeMap::new();
    let mut order = Vec::new();
    for widget in list(&doc["content"]) {
        for row in list(&widget["data"]["childrenVariants"]) {
            if let Some(id) = text(&row["id"]) {
                ensure!(
                    metadata.insert(id, row).is_none(),
                    "The guide lists the same variant twice."
                );
                order.push(id);
            }
        }
    }
    let mut by_id = BTreeMap::new();
    for row in rows {
        let id = text(&row["id"])
            .filter(|s| public_slug(s))
            .context("The guide contains a variant without a valid ID.")?;
        ensure!(
            by_id.insert(id, row).is_none(),
            "The guide contains duplicate variants."
        );
        if !metadata.contains_key(id) {
            order.push(id);
        }
    }
    ensure!(
        order.len() <= MAX_VARIANTS,
        "This guide has too many variants to import."
    );
    let sections = notes::Sections::new(doc);
    let mut shared_notes = sections.shared(doc, &metadata, &link.canonical);
    let authored = linked_code.or_else(|| text(&data["pobCode"]).and_then(valid_pob));
    if authored.is_none() {
        if let Some(value) = text(&data["pobCode"]).filter(|s| Url::parse(s).is_err()) {
            write!(
                shared_notes,
                "\n\nAuthor’s published PoB code (unreadable)\n{value}"
            )?;
        }
    }
    if rows.is_empty() {
        ensure!(
            link.variant.is_none(),
            "The linked guide variant is unavailable."
        );
        let code = authored.context("This guide has no supported public build data.")?;
        for id in &order {
            let info = metadata[id];
            let stage_notes = sections.variant(info, &Value::Null);
            if !stage_notes.trim().is_empty() {
                write!(
                    shared_notes,
                    "\n\n{}\n{stage_notes}",
                    title(&info["title"]).unwrap_or(id)
                )?;
            }
        }
        let full = author::append_notes(&code, &shared_notes);
        return Ok(make_guide(
            name,
            full,
            vec![Variant {
                id: Some("pob:main".into()),
                name: name.to_owned(),
                code,
            }],
            0,
        ));
    }

    let mut stages = Vec::new();
    let mut names = BTreeSet::new();
    for (index, id) in order.into_iter().enumerate() {
        let info = metadata.get(id).copied().unwrap_or(&Value::Null);
        let row = by_id.get(id).copied().unwrap_or(&Value::Null);
        let label = title(&info["title"]).map(str::to_owned).unwrap_or_else(|| {
            if rows.len() == 1 {
                name.to_owned()
            } else {
                format!("Variant {}", index + 1)
            }
        });
        // Exact-set linking in the native planner requires distinct, matching names.
        let mut unique = label.clone();
        for suffix in 2.. {
            if names.insert(unique.to_lowercase()) {
                break;
            }
            unique = format!("{label} ({suffix})");
        }
        let detail = sections.variant(info, row);
        stages.push(read_stage(doc, row, id, unique, detail, bases)?);
    }
    let selected_stage = match link.variant.as_deref() {
        Some(id) => stages
            .iter()
            .position(|stage| stage.id == id)
            .context("The linked variant is no longer in this guide.")?,
        None => stages
            .iter()
            .position(|stage| stage.id == "default-variant")
            .unwrap_or(0),
    };
    match authored.as_deref() {
        Some(code) => {
            sets::from_stages_with_author(name, &shared_notes, &stages, selected_stage, Some(code))
        }
        None => sets::from_stages(name, &shared_notes, &stages, selected_stage),
    }
}

fn full_code(xml: &str) -> Result<String> {
    ensure!(
        xml.len() <= MAX_BODY as usize,
        "The complete guide exceeds the 8 MiB native export limit."
    );
    let code = compress_xml(xml)?;
    ensure!(
        code.len() <= MAX_CODES,
        "The complete guide exceeds the 2 MiB compressed export limit."
    );
    Ok(code)
}

fn make_guide(name: &str, full: Result<String>, variants: Vec<Variant>, selected: usize) -> Guide {
    let (full_guide, full_guide_error) = match full {
        Ok(code) => (
            Some(Variant {
                id: None,
                name: name.to_owned(),
                code,
            }),
            None,
        ),
        Err(error) => (None, Some(error.to_string())),
    };
    Guide {
        title: name.to_owned(),
        full_guide,
        full_guide_error,
        variants,
        selected,
    }
}

fn lexical_text(value: &Value) -> String {
    fn append(node: &Value, out: &mut String) {
        if let Some(s) = node["text"].as_str() {
            out.push_str(s);
        }
        if node["type"] == "static-data-widget" {
            if let Some(label) = text(&node["label"]).or_else(|| text(&node["id"])) {
                out.push_str(label);
            }
            if let Some(url) = text(&node["link"]) {
                if let Ok(url) = Url::parse("https://mobalytics.gg").and_then(|base| base.join(url))
                {
                    write!(out, " ({url})").unwrap();
                }
            }
        }
        for child in list(&node["children"]) {
            append(child, out);
        }
        if node["type"] == "link" || node["type"] == "autolink" {
            if let Some(url) = text(&node["url"]) {
                if !out.ends_with(url) {
                    write!(out, " ({url})").unwrap();
                }
            }
        }
        if matches!(
            node["type"].as_str(),
            Some("paragraph" | "heading" | "listitem" | "linebreak")
        ) {
            out.push('\n');
        }
    }
    let mut out = String::new();
    if let Some(s) = value.as_str() {
        out.push_str(s);
    } else {
        append(value.get("root").unwrap_or(value), &mut out);
    }
    out.trim().to_owned()
}

fn valid_pob(code: &str) -> Option<String> {
    author::document(code).ok().map(|_| code.to_owned())
}

pub(crate) fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\n' | '\t' | '\r' => out.push(c),
            c if c >= ' ' && c != '\u{fffe}' && c != '\u{ffff}' => out.push(c),
            _ => {}
        }
    }
    out
}

// Legacy rows are in TreeData/0_5 order. TreeData/1_0 orders classes by game ID.
// The PoB Spec needs both the game's internal IDs and the legacy table positions.
struct Class {
    name: &'static str,
    game_id: u8,
    branches: &'static [(&'static str, &'static str)],
}
const CLASSES: &[Class] = &[
    Class {
        name: "Ranger",
        game_id: 2,
        branches: &[("Deadeye", "Ranger1"), ("Pathfinder", "Ranger3")],
    },
    Class {
        name: "Huntress",
        game_id: 8,
        branches: &[
            ("Amazon", "Huntress1"),
            ("Spirit Walker", "Huntress2"),
            ("Ritualist", "Huntress3"),
        ],
    },
    Class {
        name: "Warrior",
        game_id: 6,
        branches: &[
            ("Titan", "Warrior1"),
            ("Warbringer", "Warrior2"),
            ("Smith of Kitava", "Warrior3"),
        ],
    },
    Class {
        name: "Mercenary",
        game_id: 9,
        branches: &[
            ("Tactician", "Mercenary1"),
            ("Witchhunter", "Mercenary2"),
            ("Gemling Legionnaire", "Mercenary3"),
        ],
    },
    Class {
        name: "Druid",
        game_id: 11,
        branches: &[("Oracle", "Druid1"), ("Shaman", "Druid2")],
    },
    Class {
        name: "Witch",
        game_id: 1,
        branches: &[
            ("Infernalist", "Witch1"),
            ("Blood Mage", "Witch2"),
            ("Lich", "Witch3"),
            ("Abyssal Lich", "Witch3b"),
        ],
    },
    Class {
        name: "Sorceress",
        game_id: 7,
        branches: &[
            ("Stormweaver", "Sorceress1"),
            ("Chronomancer", "Sorceress2"),
            ("Disciple of Varashta", "Sorceress3"),
        ],
    },
    Class {
        name: "Monk",
        game_id: 10,
        branches: &[
            ("Martial Artist", "Monk1"),
            ("Invoker", "Monk2"),
            ("Acolyte of Chayula", "Monk3"),
        ],
    },
    Class {
        name: "Duelist",
        game_id: 3,
        branches: &[("Master at Arms", "Duelist1"), ("Knight", "Duelist2")],
    },
    Class {
        name: "Shadow",
        game_id: 4,
        branches: &[("Assassin", "Shadow1"), ("Infiltrator", "Shadow2")],
    },
];

fn tag<'a>(doc: &'a Value, group: &str) -> Option<&'a str> {
    list(&doc["tags"]["data"])
        .iter()
        .find(|v| v["groupSlug"] == group)
        .and_then(|v| title(&v["name"]))
}

fn node_id(value: &Value) -> Result<u32> {
    let number = value
        .as_str()
        .and_then(|s| s.strip_prefix("node-"))
        .filter(|s| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit()))
        .and_then(|s| s.parse::<u32>().ok())
        .filter(|&id| id != 0);
    number.context("The guide uses a passive node ID this importer cannot read.")
}

fn tree_nodes(tree: &Value, group: &str) -> Result<BTreeSet<u32>> {
    let nodes = &tree[group]["selectedSlugs"];
    ensure!(
        nodes.is_null() || nodes.is_array(),
        "The guide contains an invalid passive tree."
    );
    ensure!(
        list(nodes).len() <= 6000,
        "The guide contains too many passive nodes."
    );
    list(nodes).iter().map(node_id).collect()
}

fn ids(values: &BTreeSet<u32>) -> String {
    values
        .iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(",")
}

// Solved Exile iterates all three lists whenever AttributeOverride is present.
// Omitting a list crashes the planner when it opens that particular loadout.
pub(crate) fn append_attribute_overrides(
    spec: &mut String,
    attributes: &BTreeMap<&str, BTreeSet<u32>>,
) -> Result<()> {
    if !attributes.is_empty() {
        spec.push_str("<Overrides><AttributeOverride");
        for stat in ["str", "dex", "int"] {
            let nodes = attributes.get(stat).map(ids).unwrap_or_default();
            write!(spec, " {stat}Nodes=\"{nodes}\"")?;
        }
        spec.push_str("/></Overrides>");
    }
    Ok(())
}

pub(crate) fn class_attributes(
    class_tag: &str,
    ascendancy: Option<&str>,
    version: Option<(u16, u16)>,
) -> Result<(String, String)> {
    let (class_index, class) = CLASSES
        .iter()
        .enumerate()
        .find(|(_, v)| v.name.eq_ignore_ascii_case(class_tag))
        .with_context(|| {
            format!("The planner importer does not yet support the {class_tag} class.")
        })?;
    let (asc_index, asc_name, asc_internal) = match ascendancy
        .filter(|name| !name.eq_ignore_ascii_case("None"))
    {
        Some(name) => {
            let compact = name.replace(' ', "");
            let (index, &(label, internal)) = class.branches.iter().enumerate()
                .find(|(_, (label, internal))| label.replace(' ', "").eq_ignore_ascii_case(&compact) || internal.eq_ignore_ascii_case(&compact))
                .with_context(|| format!("The planner importer does not recognize the {name} ascendancy for {class_tag}."))?;
            (index + 1, label, internal)
        }
        None => (0, "None", ""),
    };
    let spec_id = if version.is_some_and(|(major, _)| major == 0) && class_index < 8 {
        class_index + 1
    } else {
        // In 1.0 game ID 5 is unused. The PoB class table has no gap.
        usize::from(class.game_id - u8::from(class.game_id > 5))
    };
    Ok((format!("className=\"{}\" ascendClassName=\"{}\"",class.name,asc_name),
        format!("classId=\"{}\" classInternalId=\"{}\" ascendClassId=\"{}\" ascendancyInternalId=\"{}\"",spec_id,class.game_id,asc_index,asc_internal)))
}

pub(crate) fn read_stage(
    doc: &Value,
    row: &Value,
    id: &str,
    name: String,
    mut notes: String,
    bases: Option<&UniqueBases>,
) -> Result<Stage> {
    let class_tag =
        tag(doc, "class").context("The published guide does not identify a character class.")?;
    let version = tag(doc, "patch")
        .and_then(|s| s.split_whitespace().next())
        .and_then(|s| s.split_once('.'))
        .and_then(|(a, b)| {
            Some((
                a.parse::<u16>().ok()?,
                b.split('.').next()?.parse::<u16>().ok()?,
            ))
        });
    let tree = &row["passiveTree"];
    let shared = tree_nodes(tree, "mainTree")?;
    let ascendancy = tree_nodes(tree, "ascendancyTree")?;
    let sets = [
        tree_nodes(tree, "set1Tree")?,
        tree_nodes(tree, "set2Tree")?,
        tree_nodes(tree, "set3Tree")?,
    ];
    let all: BTreeSet<u32> = sets
        .iter()
        .chain([&shared, &ascendancy])
        .flatten()
        .copied()
        .collect();
    // The patch tag covers the entire article, including archived loadouts.
    // Use the legacy layout only with positive evidence and no 1.0-only nodes.
    // The PoB class index also depends on the layout.
    let version = if version == Some((1, 0))
        && (all
            .iter()
            .any(|n| tree_ids::ONLY_0_5.binary_search(n).is_ok())
            || text(&doc["data"]["name"]).is_some_and(|s| s.starts_with("[0.5.5]")))
        && !all
            .iter()
            .any(|n| tree_ids::ONLY_1_0.binary_search(n).is_ok())
    {
        Some((0, 5))
    } else {
        version
    };
    let (build_attributes, spec_class) =
        class_attributes(class_tag, tag(doc, "ascendancy"), version)?;
    let mut xml = format!(" {spec_class} nodes=\"{}\"", ids(&all));
    if let Some((major, minor)) = version {
        write!(xml, " treeVersion=\"{major}_{minor}\"")?;
    }
    // Mobalytics publishes the Lessons in War branches without the
    // corresponding choice. The 1.0 tree's unlockConstraint identifies
    // the style unambiguously when only one branch has been selected.
    if version == Some((1, 0)) && ascendancy.contains(&635) {
        let mut styles = [
            (19007, [52449, 15479, 29066, 15234]),
            (19993, [40578, 26959, 54987, 38214]),
            (20051, [2349, 5252, 9029, 62321]),
        ]
        .into_iter()
        .filter(|(_, nodes)| nodes.iter().any(|n| ascendancy.contains(n)));
        if let (Some((effect, _)), None) = (styles.next(), styles.next()) {
            write!(xml, " masteryEffects=\"{{635,{effect}}}\"")?;
        }
    }
    xml.push('>');
    for (index, this) in sets.iter().enumerate() {
        // Shared allocation is represented by membership in Spec.nodes alone.
        let only: BTreeSet<_> = this
            .iter()
            .filter(|node| !shared.contains(node) && !ascendancy.contains(node))
            .filter(|node| sets.iter().filter(|set| set.contains(node)).count() == 1)
            .copied()
            .collect();
        if !only.is_empty() {
            write!(xml, "<WeaponSet{} nodes=\"{}\"/>", index + 1, ids(&only))?;
        }
    }
    let mut overrides: BTreeMap<&str, BTreeSet<u32>> = BTreeMap::new();
    for attr in list(&tree["attributeNodes"]) {
        let id = node_id(&attr["nodeSlug"])?;
        if let Some(stat @ ("str" | "dex" | "int")) = attr["attribute"].as_str() {
            if all.contains(&id) {
                overrides.entry(stat).or_default().insert(id);
            }
        }
    }
    append_attribute_overrides(&mut xml, &overrides)?;
    xml.push_str("</Spec>");
    let mut skill_groups = String::new();
    let skills = append_skills(&mut skill_groups, &row["skillGems"], &mut notes)?;
    let items = items::read(&row["equipment"], &mut notes, bases)?;
    let mut extra_items = Vec::new();
    let jewels = items::jewels(tree, &mut extra_items)?;
    let has_build_data = !all.is_empty()
        || skills != 0
        || !items.is_empty()
        || !jewels.is_empty()
        || !extra_items.is_empty();
    Ok(Stage {
        id: id.to_owned(),
        name,
        build_attributes,
        spec: xml,
        skill_groups,
        items,
        extra_items,
        jewels,
        notes,
        has_build_data,
    })
}

fn compress(xml: &str) -> Result<String> {
    ensure!(
        xml.len() <= MAX_XML,
        "This guide variant is too large to import."
    );
    compress_xml(xml)
}

fn compress_xml(xml: &str) -> Result<String> {
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(xml.as_bytes())?;
    Ok(URL_SAFE.encode(encoder.finish()?))
}

fn append_skills(xml: &mut String, skills: &Value, notes: &mut String) -> Result<usize> {
    let groups = list(&skills["gems"]);
    ensure!(
        groups.len() <= 128,
        "The guide contains too many skill groups."
    );
    let mut names = BTreeMap::new();
    for gem in list(&skills["priorityGems"])
        .iter()
        .chain(groups.iter().map(|g| &g["activeSkill"]))
    {
        if let (Some(slug), Some(name)) = (text(&gem["gemSlug"]), title(&gem["name"])) {
            names.insert(slug, name);
        }
    }
    let mut count = 0;
    for group in groups {
        let active = &group["activeSkill"];
        let Some(name) = title(&active["name"]).map(str::to_owned).or_else(|| {
            let slug = text(&active["gemSlug"])?;
            Some(
                names
                    .get(slug)
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| display_slug(slug)),
            )
        }) else {
            continue;
        };
        let set = text(&group["weaponSet"])
            .or_else(|| text(&group["grantedByWeaponSet"]))
            .unwrap_or_default();
        let set = set.strip_prefix("set").unwrap_or(set).parse().unwrap_or(0);
        write!(xml, "<Skill enabled=\"true\" mainActiveSkill=\"1\" {} label=\"{}\"><Gem enabled=\"true\" nameSpec=\"{}\"",
            sets::skill_weapon_set(set), escape(&name), escape(&name))?;
        if let Some(level) = active["level"].as_u64().filter(|n| (1..=100).contains(n)) {
            write!(xml, " level=\"{level}\"")?;
        }
        xml.push_str("/>");
        let supports = list(&group["subSkills"]);
        ensure!(
            supports.len() <= 32,
            "The guide contains too many linked gems."
        );
        for support in supports {
            let slug = text(&support["gemSlug"]);
            let label = title(&support["name"]).or_else(|| names.get(slug?).copied());
            let display = match (label, slug) {
                (Some(label), _) => label.to_owned(),
                (None, Some(slug)) => {
                    writeln!(notes, "\n{name} linked gem — {slug}")?;
                    display_slug(slug)
                }
                (None, None) => continue,
            };
            write!(
                xml,
                "<Gem enabled=\"true\" nameSpec=\"{}\"/>",
                escape(&display)
            )?;
        }
        xml.push_str("</Skill>");
        count += 1;
    }
    Ok(count)
}

pub(crate) fn display_slug(slug: &str) -> String {
    slug.split('-')
        .filter(|word| !word.is_empty())
        .enumerate()
        .map(|(index, word)| {
            if matches!(word, "i" | "ii" | "iii" | "iv" | "v" | "vi") {
                return word.to_uppercase();
            }
            if index > 0
                && matches!(
                    word,
                    "of" | "the" | "on" | "to" | "and" | "for" | "in" | "at"
                )
            {
                return word.to_owned();
            }
            let mut chars = word.chars();
            chars
                .next()
                .map(|first| first.to_uppercase().collect::<String>() + chars.as_str())
                .unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

const SLOTS: &[(&str, &str)] = &[
    ("/mainHand/set1", "Weapon 1"),
    ("/offHand/set1", "Weapon 2"),
    ("/mainHand/set2", "Weapon 1 Swap"),
    ("/offHand/set2", "Weapon 2 Swap"),
    ("/mainHand/set3", "Weapon 1 Set 3"),
    ("/offHand/set3", "Weapon 2 Set 3"),
    ("/helmet", "Helmet"),
    ("/body", "Body Armour"),
    ("/gloves", "Gloves"),
    ("/boots", "Boots"),
    ("/amulet", "Amulet"),
    ("/leftRing", "Ring 1"),
    ("/rightRing", "Ring 2"),
    ("/extraRing", "Ring 3"),
    ("/belt", "Belt"),
    ("/flask1", "Flask 1"),
    ("/flask2", "Flask 2"),
    ("/charm1", "Charm 1"),
    ("/charm2", "Charm 2"),
    ("/charm3", "Charm 3"),
];

#[cfg(test)]
mod tests {
    use super::*;

    const GUIDE: &str = "https://mobalytics.gg/poe-2/profile/p4wnyhof/builds/plant-druid-perfected";

    // A small, independently authored fixture using the public published-guide response shape.
    fn published() -> Value {
        let variants = json!([
            {"id":"default-variant","passiveTree":{"mainTree":{"selectedSlugs":["node-50084","node-32194"]},
                "ascendancyTree":{"selectedSlugs":["node-46577"]},"set1Tree":{"selectedSlugs":["node-19","node-50","node-32194"]},
                "set2Tree":{"selectedSlugs":["node-23","node-50","node-50084","node-46577"]},"attributeNodes":[{"attribute":"str","nodeSlug":"node-32194"}]},
                "skillGems":{"gems":[{"activeSkill":{"name":"Entangle","gemSlug":"entangle","level":4},"weaponSet":"set2","subSkills":[{"gemSlug":"upheaval-i"}]}],
                    "priorityGems":[{"gemSlug":"upheaval-i","name":"Upheaval I"}]},
                "equipment":{"mainHand":{"set1":{"commonItem":{"name":"Attuned Wand","isUnique":false,
                    "implicitDescriptions":[{"description":"+10 Mana"}],"explicitDescriptions":[{"description":"53% increased Spell Damage"}]}},
                    "set2":{"commonItem":{"name":"Nettle Talisman","isUnique":false}}},
                    "amulet":{"commonItem":{"name":"Stone of Lazhwar","isUnique":true}},
                    "boots":{"commonItem":{"name":"Birth of Fury","isUnique":true,"explicitDescriptions":[{"description":"+4 to Strength"}]}}}},
            {"id":"second","passiveTree":{"mainTree":{"selectedSlugs":["node-12"]}}}
        ]);
        let content = json!([
            {"data":{"childrenVariants":[{"id":"second","title":"Later"},{"id":"default-variant","title":"Act 1",
                "description":{"value":{"root":{"children":[{"type":"paragraph","children":[{"text":"Plant <seed> & cast."}]}]}}}}]}},
            {"data":{"title":"Overview","richText":{"value":{"root":{"children":[{"type":"paragraph","children":[{"text":"Use the wand."}]}]}}}}}
        ]);
        json!({"data":{"poe2":{"documents":{"guide":{"error":null,"data":{
            "status":"PUBLISHED","type":"builds","tags":{"data":[{"groupSlug":"class","name":"Druid"},{"groupSlug":"ascendancy","name":"Oracle"},{"groupSlug":"patch","name":"0.4 TLotD"}]},
            "content":content,"data":{"name":"Plant & Flame","buildVariants":{"values":variants}}
        }}}}}})
    }

    fn document(response: &mut Value) -> &mut Value {
        &mut response["data"]["poe2"]["documents"]["guide"]["data"]
    }

    fn xml(code: &str) -> String {
        let bytes = decode_base64(code).unwrap();
        let mut body = String::new();
        ZlibDecoder::new(bytes.as_slice())
            .read_to_string(&mut body)
            .unwrap();
        body
    }

    #[test]
    fn tracked_published_variant_survives_reordering_and_detects_its_own_author_edits() {
        use crate::{build::guides::GuideTarget, game::Game};
        let link = Link::parse(GUIDE).unwrap();
        let target = GuideTarget::Variant {
            id: Some("default-variant".into()),
            name: Some("Act 1".into()),
        };
        let revision = |response: &Value| {
            let guide = convert(&link, response, None).unwrap();
            target
                .resolve(&guide)
                .unwrap()
                .1
                .revision(Game::Poe2, &guide.title)
                .unwrap()
        };
        let mut response = published();
        let original = revision(&response);
        let doc = document(&mut response);
        doc["data"]["buildVariants"]["values"]
            .as_array_mut()
            .unwrap()
            .reverse();
        let rows = doc["content"][0]["data"]["childrenVariants"]
            .as_array_mut()
            .unwrap();
        rows.reverse();
        rows[1]["description"] = json!({"value":"Changed advice for the other variant."});
        assert_eq!(revision(&response), original);
        document(&mut response)["content"][0]["data"]["childrenVariants"][0]["description"] =
            json!({"value":"Change to these support gems."});
        assert_ne!(revision(&response), original);
    }

    #[test]
    fn profile_guides_without_a_slug_resolve_by_document_id() {
        let id = "12345678-abcd-4abc-8def-123456789abc";
        let url = format!("https://mobalytics.gg/poe-2/profile/guide-author/builds/{id}");
        let link = Link::parse(&format!("{url}?ws-tree=activeVariantId%2Cearly")).unwrap();
        assert_eq!(link.canonical, url);
        assert_eq!(link.variant.as_deref(), Some("early"));
        let request = link.request();
        assert_eq!(request["variables"]["input"], json!({"id":id}));
        assert!(request["query"]
            .as_str()
            .unwrap()
            .contains("userGeneratedDocumentById("));
        let named = Link::parse(&url.replace("12345678-", "leveling-"))
            .unwrap()
            .request();
        assert_eq!(
            named["variables"]["input"]["authorProfileName"],
            "guide-author"
        );
        let mut response = published();
        document(&mut response)["status"] = json!("DRAFT");
        assert!(convert(&link, &response, None).is_err());
    }

    #[test]
    fn validates_guide_origin_and_public_path() {
        let alias = Link::parse(
            "https://www.mobalytics.gg:443/poe-2/builds/fubgun-deadeye-leveling/?weaponSet=set1",
        )
        .unwrap();
        assert_eq!(
            alias.canonical,
            "https://mobalytics.gg/poe-2/builds/fubgun-deadeye-leveling"
        );
        assert_eq!(alias.request()["variables"]["input"]["type"], "builds");
        assert_eq!(
            Link::parse(GUIDE).unwrap().request()["variables"]["input"]["authorProfileName"],
            "p4wnyhof"
        );
        for invalid in [
            "http://mobalytics.gg/poe-2/builds/test",
            "https://mobalytics.gg.invalid/poe-2/builds/test",
            "https://user@mobalytics.gg/poe-2/builds/test",
            "https://mobalytics.gg:44/poe-2/builds/test",
            "https://mobalytics.gg/poe-2/builds/x/../test",
            "https://mobalytics.gg/poe-2/builds/test%2Fsecret",
            "https://mobalytics.gg/poe-2/profile/user/test",
            "https://mobalytics.gg/poe-2/builds/test/other",
            "https://mobalytics.gg/poe-2/builds/test?ws-example=activeVariantId%2C",
            "https:////mobalytics.gg/poe-2/builds/test",
            "https://mobalytics.gg/poe-2/builds/%2E%2E/test",
            "https://mobalytics.gg\\@evil.test/poe-2/builds/test",
            "https://mobalytics.gg/poe-2/builds/",
        ] {
            assert!(Link::parse(invalid).is_err(), "accepted {invalid}");
        }
    }

    #[test]
    fn imports_tree_sets_ascendancy_gems_gear_and_notes() {
        let catalogue = json!({"result":[{"entries":[
            {"flags":{"unique":true},"name":"Stone of Lazhwar","type":"Lapis Amulet"},
            {"flags":{"unique":true},"name":"Birth of Fury","type":"Stone Greaves"},
            {"flags":{"unique":true},"name":"Birth of Fury","type":"Runemastered Stone Greaves"}
        ]}]});
        let guide = convert(
            &Link::parse(GUIDE).unwrap(),
            &published(),
            Some(&unique_bases(&catalogue)),
        )
        .unwrap();
        assert_eq!(guide.title, "Plant & Flame");
        assert_eq!(
            guide
                .variants
                .iter()
                .map(|v| v.name.as_str())
                .collect::<Vec<_>>(),
            ["Later", "Act 1"]
        );
        assert_eq!(guide.selected, 1);
        let build = xml(&guide.variants[1].code);
        for expected in [
            "<PathOfBuilding2>", r#"className="Druid" ascendClassName="Oracle""#,
            r#"classId="5" classInternalId="11" ascendClassId="1" ascendancyInternalId="Druid1""#,
            r#"buildName="Plant &amp; Flame — Act 1""#, r#"treeVersion="0_4""#,
            r#"nodes="19,23,50,32194,46577,50084""#, r#"<WeaponSet1 nodes="19"/>"#, r#"<WeaponSet2 nodes="23"/>"#,
            r#"<AttributeOverride strNodes="32194" dexNodes="" intNodes=""/>"#, r#"set1="false" set2="true""#,
            r#"nameSpec="Entangle" level="4""#, r#"nameSpec="Upheaval I""#, r#"name="Weapon 1 Swap""#,
            "Rarity: RARE\nAttuned Wand\nAttuned Wand\nImplicits: 1\n+10 Mana\n53% increased Spell Damage",
            "Rarity: UNIQUE\nStone of Lazhwar\nLapis Amulet", "Boots — Birth of Fury (unique)\n+4 to Strength",
            "Plant &lt;seed&gt; &amp; cast.", "Use the wand.", GUIDE,
        ] { assert!(build.contains(expected), "missing {expected}"); }
        assert!(!build.contains("Item Level:"));
        assert_eq!(build.matches("<Item id=").count(), 3);
        assert!(valid_pob(&guide.variants[1].code).is_some());
        assert!(!xml(&guide.variants[0].code).contains("Attuned Wand"));
    }

    #[test]
    fn third_weapon_tree_includes_exclusive_nodes_and_keeps_shared_nodes_shared() {
        let mut response = published();
        let doc = document(&mut response);
        doc["tags"]["data"] = json!([{"groupSlug":"class","name":"Duelist"},
            {"groupSlug":"ascendancy","name":"Master at Arms"},{"groupSlug":"patch","name":"1.0 CoW"}]);
        let variant = &mut doc["data"]["buildVariants"]["values"][0];
        variant["equipment"]["offHand"]["set3"] = json!({"commonItem":{"name":"Sickle Sword"}});
        variant["skillGems"]["gems"][0]["weaponSet"] = json!("set3");
        variant["passiveTree"] = json!({
            "mainTree":{"selectedSlugs":["node-1"]},
            "set1Tree":{"selectedSlugs":["node-2","node-3"]},
            "set2Tree":{"selectedSlugs":["node-4"]},
            "set3Tree":{"selectedSlugs":["node-1","node-3","node-5"]}
        });
        let link = Link::parse(GUIDE).unwrap();
        let guide = convert(&link, &response, None).unwrap();
        let body = xml(&guide.variants[1].code);
        assert!(body.contains(r#"nodes="1,2,3,4,5""#));
        assert!(body.contains(r#"<WeaponSet1 nodes="2"/>"#));
        assert!(body.contains(r#"<WeaponSet2 nodes="4"/>"#));
        assert!(body.contains(r#"<WeaponSet3 nodes="5"/>"#));
        assert!(body.contains(r#"set1="false" set2="false" set3="true""#));
        assert!(body.contains(r#"name="Weapon 2 Set 3""#));
        assert!(link.request()["query"]
            .as_str()
            .unwrap()
            .contains("set3Tree"));
    }

    #[test]
    #[ignore = "requires both pinned PoE2 exports"]
    fn tree_ids_match_pinned_exports() {
        let ids = |key| {
            let data = std::fs::read_to_string(std::env::var(key).unwrap()).unwrap();
            crate::build::TreeGraph::from_pinned_json(&data).unwrap();
            let tree: Value = serde_json::from_str(&data).unwrap();
            ["nodes", "skillOverrides"]
                .into_iter()
                .flat_map(|field| tree[field].as_object().unwrap().keys())
                .filter_map(|id| id.parse::<u32>().ok())
                .collect::<BTreeSet<_>>()
        };
        let old = ids("OVEREXILE_VISION_GRAPH");
        let live = ids("OVEREXILE_POE2_100_GRAPH");
        assert_eq!(
            old.difference(&live).copied().collect::<Vec<_>>(),
            tree_ids::ONLY_0_5
        );
        assert_eq!(
            live.difference(&old).copied().collect::<Vec<_>>(),
            tree_ids::ONLY_1_0
        );
    }

    #[test]
    fn uses_confirmed_helmet_renames_and_the_planners_life_then_mana_flask_slots() {
        for (name, slug, expected) in [
            ("Coral Circlet", "vermeil-circlet", "Vermeil Circlet"),
            ("Gladiatoral Helm", "cassis-helm", "Cassis Helm"),
            ("Coral Circlet", "other", "Coral Circlet"),
        ] {
            let equipment = json!({
                "helmet":{"commonItem":{"name":name,"slug":slug}},
                "flask1":{"commonItem":{"name":"Colossal Mana Flask","itemClassSlug":"manaflask"}},
                "flask2":{"commonItem":{"name":"Transcendent Life Flask","itemClassSlug":"lifeflask"}}
            });
            let items = items::read(&equipment, &mut String::new(), None).unwrap();
            let item = |slot| &items.iter().find(|(s, _)| *s == slot).unwrap().1;
            assert!(item("Helmet").contains(expected));
            assert!(item("Flask 1").contains("Life Flask"));
            assert!(item("Flask 2").contains("Mana Flask"));
        }
    }

    #[test]
    fn a_current_guide_can_keep_legacy_loadouts_without_downgrading_mixed_trees() {
        let mut response = published();
        let doc = document(&mut response);
        doc["tags"]["data"][2]["name"] = json!("1.0 CoW");
        let spec = |doc: &Value, nodes: &[u32]| {
            let row = json!({"passiveTree":{"mainTree":{"selectedSlugs":
                nodes.iter().map(|n| format!("node-{n}")).collect::<Vec<_>>()}}});
            read_stage(doc, &row, "stage", "Stage".into(), String::new(), None)
                .unwrap()
                .spec
        };
        let legacy = spec(doc, &[43155]);
        assert!(legacy.contains(r#"treeVersion="0_5""#));
        assert!(legacy.contains(r#"classId="5""#));
        assert!(spec(doc, &[43155, 20952]).contains(r#"treeVersion="1_0""#));
        assert!(spec(doc, &[5571]).contains(r#"treeVersion="1_0""#));
        doc["data"]["name"] = json!("[0.5.5] Plants Oracle");
        assert!(spec(doc, &[5571]).contains(r#"treeVersion="0_5""#));
        assert!(spec(doc, &[20952]).contains(r#"treeVersion="1_0""#));
    }

    #[test]
    fn lessons_in_war_keeps_the_style_required_by_its_branch() {
        let mut response = published();
        let doc = document(&mut response);
        doc["tags"]["data"] = json!([{"groupSlug":"class","name":"Duelist"},
            {"groupSlug":"ascendancy","name":"Master at Arms"},{"groupSlug":"patch","name":"1.0 CoW"}]);
        for (node, effect) in [(52449, 19007), (40578, 19993), (5252, 20051)] {
            let row = json!({"passiveTree":{"ascendancyTree":{
                "selectedSlugs":["node-635", format!("node-{node}")]}}});
            let stage = read_stage(doc, &row, "act", "Act".into(), String::new(), None).unwrap();
            assert!(stage
                .spec
                .contains(&format!(r#"masteryEffects="{{635,{effect}}}""#)));
        }
    }

    #[test]
    fn conquerors_guides_use_the_planner_tree_version_for_every_spec() {
        let mut response = published();
        document(&mut response)["tags"]["data"][2]["name"] = json!("1.0 CoW");
        let guide = convert(&Link::parse(GUIDE).unwrap(), &response, None).unwrap();
        for build in guide.variants.iter().chain(guide.full_guide.as_ref()) {
            let body = xml(&build.code);
            let specs = body.matches("<Spec ").count();
            assert!(specs > 0);
            assert_eq!(body.matches(r#"treeVersion="1_0""#).count(), specs);
        }
        assert_eq!(
            xml(&guide.full_guide.unwrap().code)
                .matches("<Spec ")
                .count(),
            2
        );
    }

    #[test]
    fn accepts_both_shared_variant_selectors_and_requires_an_actual_match() {
        let response = published();
        let serialized =
            serde_json::to_vec(&json!({"widget":{"filters":{"activeVariantId":"second"}}}))
                .unwrap();
        for query in [
            String::from("ws-ngf5-widget=activeVariantId%2Csecond"),
            format!("widgets-state={}", URL_SAFE_NO_PAD.encode(serialized)),
        ] {
            let link = Link::parse(&format!("{GUIDE}?{query}")).unwrap();
            assert_eq!(convert(&link, &response, None).unwrap().selected, 0);
        }
        let old =
            Link::parse(&format!("{GUIDE}?ws-ngf5-widget=activeVariantId%2Cdeleted")).unwrap();
        assert!(convert(&old, &response, None)
            .unwrap_err()
            .to_string()
            .contains("linked variant"));
        assert!(Link::parse(&format!(
            "{GUIDE}?ws-a=activeVariantId,one&ws-b=activeVariantId,two"
        ))
        .is_err());
    }

    #[test]
    fn preserves_genuine_single_author_export_and_does_not_reuse_it_across_variants() {
        let link = Link::parse(GUIDE).unwrap();
        let code =
            compress("<PathOfBuilding2><Build className=\"Ranger\"/></PathOfBuilding2>").unwrap();
        let mut response = published();
        document(&mut response)["data"]["pobCode"] = json!(code);
        assert!(convert(&link, &response, None)
            .unwrap()
            .variants
            .iter()
            .all(|v| v.code != code));
        document(&mut response)["data"]["buildVariants"]["values"] = json!([]);
        assert_eq!(
            convert(&link, &response, None).unwrap().variants[0].code,
            code
        );
        for bad in [
            "<PathOfBuilding></PathOfBuilding>",
            "<!DOCTYPE nope><PathOfBuilding2></PathOfBuilding2>",
        ] {
            assert!(valid_pob(&compress(bad).unwrap()).is_none());
        }
        document(&mut response)["data"]["pobCode"] = json!("garbage");
        assert!(convert(&link, &response, None).is_err());
    }

    #[test]
    fn refuses_private_invalid_and_duplicate_data_and_skips_empty_optional_variants() {
        let link = Link::parse(GUIDE).unwrap();
        for status in ["DRAFT", "PRIVATE", "UNLISTED"] {
            let mut response = published();
            document(&mut response)["status"] = json!(status);
            assert!(convert(&link, &response, None).is_err());
        }
        let mut empty = published();
        document(&mut empty)["data"]["buildVariants"]["values"][1] = json!({"id":"second"});
        assert_eq!(convert(&link, &empty, None).unwrap().variants.len(), 1);
        let mut malformed = published();
        document(&mut malformed)["data"]["buildVariants"]["values"][1]["passiveTree"]["mainTree"]
            ["selectedSlugs"][0] = json!("invented-12");
        assert!(convert(&link, &malformed, None).is_err());
        let mut duplicate = published();
        document(&mut duplicate)["data"]["buildVariants"]["values"][1]["id"] =
            json!("default-variant");
        assert!(convert(&link, &duplicate, None).is_err());
    }
    #[test]
    fn full_guide_links_every_named_tree_skill_item_and_config_set_in_source_order() {
        let mut response = published();
        let doc = document(&mut response);
        doc["data"]["buildVariants"]["values"][1]["equipment"] = json!({
            "mainHand":{"set1":{"commonItem":{"name":"Second-stage Staff","isUnique":false}}}
        });
        let guide = convert(&Link::parse(GUIDE).unwrap(), &response, None).unwrap();
        let payload = serde_json::to_value(guide).unwrap();
        assert_eq!(payload["fullGuide"]["name"], "Plant & Flame");
        let all = xml(payload["fullGuide"]["code"]
            .as_str()
            .expect("complete guide code"));
        for label in ["Later", "Act 1"] {
            assert_eq!(
                all.matches(&format!(r#"title="{label}""#)).count(),
                4,
                "{label}"
            );
        }
        for active in [
            "activeSpec",
            "activeItemSet",
            "activeSkillSet",
            "activeConfigSet",
        ] {
            assert!(all.contains(&format!(r#"{active}="2""#)), "{active}");
        }
        let a = all.find("Second-stage Staff").unwrap();
        let b = all.find("Attuned Wand").unwrap();
        assert!(a < b);
        assert_eq!(all.matches("<Item id=\"1\"").count(), 1);
        assert!(
            all.contains(r#"<Slot name="Weapon 1" itemId="2"/>"#),
            "{all}"
        );
        assert_eq!(all.matches("Use the wand.").count(), 1);
        assert!(all.contains("Plant &lt;seed&gt; &amp; cast."));
        assert_eq!(payload["variants"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn full_guide_keeps_note_only_stages_and_late_rich_text_sections() {
        let mut response = published();
        let doc = document(&mut response);
        doc["data"]["buildVariants"]["values"][1] = json!({"id":"second"});
        let content = doc["content"].as_array_mut().unwrap();
        content.push(
            json!({"data":{"title":"Long section","richText":{"value":"guide ".repeat(2000)}}}),
        );
        content.push(json!({"data":{"title":"Last section","richText":{"value":{"root":{"children":[
            {"type":"paragraph","children":[{"type":"text","text":"Socket "},{"type":"static-data-widget","label":"Thunderstorm"}]}
        ]}}}}}));
        let guide = convert(&Link::parse(GUIDE).unwrap(), &response, None).unwrap();
        let payload = serde_json::to_value(guide).unwrap();
        let all = xml(payload["fullGuide"]["code"]
            .as_str()
            .expect("complete guide code"));
        assert_eq!(all.matches(r#"title="Later""#).count(), 4);
        assert!(all.contains("Socket Thunderstorm"));
        assert!(all.contains("Last section"));
    }

    #[test]
    fn binds_each_widget_to_its_stage_and_preserves_gems_runes_jewels_and_affixes() {
        let mut response = published();
        let doc = document(&mut response);
        doc["content"][0]["data"]["childrenVariants"][1]["childrenIds"] = json!(["section"]);
        let widgets = doc["content"].as_array_mut().unwrap();
        widgets.push(json!({"id":"section","data":{"childrenIds":["gear","section"]}}));
        widgets.push(json!({"id":"gear","data":{"title":"Equipment guide","equipmentNotes":{"value":"Slot advice for Act 1."}}}));
        widgets.push(json!({"id":"pros","data":{"title":"Pros and cons","strengths":{"value":"Fast"},"weaknesses":{"value":"Fragile"}}}));
        let row = &mut doc["data"]["buildVariants"]["values"][0];
        row["passiveTree"]["jewels"] = json!([
            {"nodeSlug":"node-19","jewelSlug":"ruby","prefixSlugs":["JewelMeleeDamage"]},
            {"nodeSlug":"node-","jewelSlug":"sapphire","suffixSlugs":["JewelCastSpeed"]}]);
        row["equipment"]["mainHand"]["set1"]["runes"] =
            json!([{"slug":"soulcore-runeenhance"},{"slug":"greater-iron-rune"}]);
        row["equipment"]["mainHand"]["set1"]["commonItem"]["stats"] =
            json!([{"name":"Item Level","value":"45"}]);
        row["equipment"]["mainHand"]["set1"]["commonItem"]["prefixes"] =
            json!([{"slug":"SpellDamage1","mustHave":true}]);
        row["skillGems"]["gems"][0]["subSkills"] = json!([{"gemSlug":"upheaval-i"},{"gemSlug":"bone-cage","gemType":"ACTIVE"},
                   {"name":"Accelerated Growth II"},{"gemSlug":"older-label","name":"Blind II"}]);
        let g = convert(&Link::parse(GUIDE).unwrap(), &response, None).unwrap();
        let out = xml(&g.full_guide.unwrap().code);
        for expected in [
            "Strengths\nFast",
            "Weaknesses\nFragile",
            "Prefix: SpellDamage1 (required)",
            "Prefix: JewelMeleeDamage",
            "Suffix: JewelCastSpeed",
            "Skill enabled=",
            "nameSpec=\"Bone Cage\"",
            "nameSpec=\"Accelerated Growth II\"",
            "nameSpec=\"Blind II\"",
            "Item Level: 45\nSockets: S S\nRune: Iron Rune\nRune: Greater Iron Rune",
        ] {
            assert!(out.contains(expected), "{expected}");
        }
        let parsed = xmltree::Element::parse(out.as_bytes()).unwrap();
        let trees = parsed.get_child("Tree").unwrap();
        let spec = trees
            .children
            .iter()
            .filter_map(xmltree::XMLNode::as_element)
            .find(|e| e.attributes["title"] == "Act 1")
            .unwrap();
        assert_eq!(
            spec.get_child("Sockets")
                .unwrap()
                .get_child("Socket")
                .unwrap()
                .attributes["nodeId"],
            "19"
        );
        assert_eq!(out.matches("<Socket nodeId=").count(), 1);
        assert_eq!(out.matches("Slot advice for Act 1.").count(), 1);
        assert!(!xml(&g.variants[0].code).contains("Slot advice for Act 1."));
    }

    #[test]
    fn an_indented_empty_author_note_does_not_duplicate_the_source_link() {
        let mut response = published();
        let main = "<PathOfBuilding2><Build/><Tree><Spec nodes=\"17\"/></Tree><Notes>\n\t\t\n\t</Notes></PathOfBuilding2>";
        document(&mut response)["data"]["pobCode"] = json!(compress(main).unwrap());
        let guide = convert(&Link::parse(GUIDE).unwrap(), &response, None).unwrap();
        let full = guide.full_guide.unwrap();
        let (_, code) = full
            .export_with_source(crate::game::Game::Poe2, &guide.title, GUIDE)
            .unwrap();
        let doc = author::document(&code).unwrap();
        let notes = doc.get_child("Notes").unwrap().get_text().unwrap();
        assert!(notes.starts_with(GUIDE));
        assert_eq!(notes.matches(GUIDE).count(), 1);
        assert!(notes.contains("Use the wand."));
    }

    #[test]
    fn full_import_keeps_author_settings_and_remaps_item_and_socket_ids() {
        let mut response = published();
        let doc = document(&mut response);
        let main = r#"<?xml version="1.0"?>
<PathOfBuilding2><Build className="Druid"/><Tree><Spec nodes="17"/></Tree>
<Items><Item id="12">Original item</Item><Slot name="Boots" itemId="12"/></Items>
<Skills><Skill label="Original skill"/></Skills><Config><Input name="conditionMoving" boolean="true"/></Config>
<Notes>Original author notes</Notes><Calcs foo="keep"/></PathOfBuilding2>"#;
        doc["data"]["pobCode"] = json!(compress(main).unwrap());
        doc["data"]["buildVariants"]["values"][0]["passiveTree"]["jewels"] =
            json!([{"nodeSlug":"node-19","jewelSlug":"ruby"}]);
        let g = convert(&Link::parse(GUIDE).unwrap(), &response, None).unwrap();
        let full = author::document(&g.full_guide.unwrap().code).unwrap();
        let children = |name: &str| full.get_child(name).unwrap();
        assert!(children("Calcs").attributes.contains_key("foo"));
        assert!(children("Notes")
            .get_text()
            .unwrap()
            .contains("Original author notes"));
        assert_eq!(children("Tree").attributes["activeSpec"], "3");
        assert_eq!(
            children("Items")
                .get_child("ItemSet")
                .unwrap()
                .get_child("Slot")
                .unwrap()
                .attributes["itemId"],
            "12"
        );
        assert!(children("Skills")
            .get_child("SkillSet")
            .unwrap()
            .get_child("Skill")
            .is_some());
        assert_eq!(
            children("Config")
                .get_child("ConfigSet")
                .unwrap()
                .get_child("Input")
                .unwrap()
                .attributes["boolean"],
            "true"
        );
        let socket = children("Tree")
            .children
            .iter()
            .filter_map(xmltree::XMLNode::as_element)
            .find_map(|s| s.get_child("Sockets"))
            .unwrap()
            .get_child("Socket")
            .unwrap();
        let id = &socket.attributes["itemId"];
        assert_ne!(id, "12");
        assert!(children("Items")
            .children
            .iter()
            .filter_map(xmltree::XMLNode::as_element)
            .any(|e| e.name == "Item"
                && e.attributes.get("id") == Some(id)
                && e.get_text().unwrap().contains("Ruby")));
    }

    #[test]
    fn returns_single_builds_with_a_full_export_error_when_complete_notes_exceed_limit() {
        let mut response = published();
        let doc = document(&mut response);
        let variants = &mut doc["content"][0]["data"]["childrenVariants"];
        for row in variants.as_array_mut().unwrap() {
            row["description"] = json!({"value":"x".repeat(4*1024*1024)});
        }
        let guide = convert(&Link::parse(GUIDE).unwrap(), &response, None).unwrap();
        assert!(guide.full_guide.is_none());
        assert!(guide.full_guide_error.unwrap().contains("8 MiB"));
        assert_eq!(guide.variants.len(), 2);
        assert!(xml(&guide.variants[1].code).contains("Further notes are in the published guide."));
    }
}
