//! Read a published Mobalytics PoE2 guide and produce one standard PoB2 import per variant.
use anyhow::{bail, ensure, Context, Result};
use base64::{
    engine::general_purpose::{URL_SAFE, URL_SAFE_NO_PAD},
    Engine,
};
use flate2::{read::ZlibDecoder, write::ZlibEncoder, Compression};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use url::Url;

const ENDPOINT: &str = "https://mobalytics.gg/api/poe-2/v1/graphql/query";
const ITEM_CATALOGUE: &str = "https://www.pathofexile.com/api/trade2/data/items";
const MAX_BODY: u64 = 8 * 1024 * 1024;
const MAX_XML: usize = 1024 * 1024;
const MAX_CODES: usize = 2 * 1024 * 1024;
const MAX_VARIANTS: usize = 64;
const MAX_PROSE: usize = 8 * 1024;

// Both operations resolve public, human-readable share slugs through the same first-party
// endpoint. All user input goes in GraphQL variables; the network destination is fixed.
const PROFILE_QUERY: &str = "query PublicPoe2Guide($input: NgfUserGeneratedDocumentInputBySlugifiedName!) {
    poe2 { documents { guide: userGeneratedDocumentBySlugifiedName(input: $input) { error data { ...Guide } } } } }";
const FEATURED_QUERY: &str = "query PublicPoe2Guide($input: Poe2UserGeneratedDocumentInputBySlug!) {
    poe2 { documents { guide: userGeneratedDocumentBySlug(input: $input) { error data { ...Guide } } } } }";
const GUIDE_FIELDS: &str = "
fragment Item on Poe2DocumentUgWidgetEquipmentCommonV1 {
    name isUnique implicitDescriptions {description} explicitDescriptions {description} poe2TradeRequest {query}
}
fragment Guide on Poe2UserGeneratedDocument {
    status type tags {data {groupSlug name}}
    content {
        ... on NgfDocumentCmWidgetContentVariantsV1 { data { childrenVariants {id title description {value}} } }
        ... on NgfDocumentCmWidgetRichTextSimplifiedV2 { data { title richText: content {value} } }
    }
    data {name pobCode buildVariants {values {
        id passiveTree {
            mainTree {selectedSlugs} ascendancyTree {selectedSlugs}
            set1Tree {selectedSlugs} set2Tree {selectedSlugs} attributeNodes {attribute nodeSlug}
        }
        skillGems {gems {activeSkill {name gemSlug level} weaponSet subSkills {gemSlug}} priorityGems {gemSlug name}}
        equipment {
            mainHand {set1 {commonItem {...Item}} set2 {commonItem {...Item}}}
            offHand {set1 {commonItem {...Item}} set2 {commonItem {...Item}}}
            helmet {commonItem {...Item}} body {commonItem {...Item}} gloves {commonItem {...Item}}
            boots {commonItem {...Item}} amulet {commonItem {...Item}} belt {commonItem {...Item}}
            leftRing {commonItem {...Item}} rightRing {commonItem {...Item}} extraRing {commonItem {...Item}}
            flask1 {commonItem {...Item}} flask2 {commonItem {...Item}} charm1 {commonItem {...Item}}
            charm2 {commonItem {...Item}} charm3 {commonItem {...Item}}
        }
    }}}
}";

#[derive(Debug, Serialize)]
pub struct Guide {
    pub title: String,
    pub variants: Vec<Variant>,
    pub selected: usize,
}

#[derive(Debug, Serialize)]
pub struct Variant {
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
        let (operation, variables) = match &self.profile {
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
    let link = Link::parse(url)?;
    let request = serde_json::to_vec(&link.request())?;
    let response = public_json(ENDPOINT, Some(&request), "25")?;
    let doc = &response["data"]["poe2"]["documents"]["guide"]["data"];
    let needs_bases = doc["status"] == "PUBLISHED"
        && doc["type"] == "builds"
        && list(&doc["data"]["buildVariants"]["values"])
            .iter()
            .any(|row| {
                SLOTS
                    .iter()
                    .filter_map(|(path, _)| row["equipment"].pointer(path))
                    .any(|slot| {
                        let item = &slot["commonItem"];
                        item["isUnique"] == true && published_base(item).is_none()
                    })
            });
    // All guide variants share the same catalogue. A failure in this optional lookup
    // leaves the original item recommendation in Notes and is retried on a later import.
    static BASES: OnceLock<BTreeMap<String, BTreeSet<String>>> = OnceLock::new();
    if needs_bases && BASES.get().is_none() {
        if let Ok(data) = public_json(ITEM_CATALOGUE, None, "3") {
            let bases = unique_bases(&data);
            if !bases.is_empty() {
                let _ = BASES.set(bases);
            }
        }
    }
    convert(&link, &response, BASES.get())
}

fn public_json(endpoint: &'static str, request: Option<&[u8]>, seconds: &str) -> Result<Value> {
    // Store the bounded response in a private temporary file. Curl writes only the HTTP
    // status to stdout, so a login or challenge page can never be parsed as build data.
    let body = tempfile::NamedTempFile::new().context("Could not prepare the guide download.")?;
    #[cfg(windows)]
    let mut curl = {
        use std::os::windows::process::CommandExt;
        let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
        let mut cmd = Command::new(
            std::path::Path::new(&root)
                .join("System32")
                .join("curl.exe"),
        );
        cmd.creation_flags(0x08000000);
        cmd
    };
    #[cfg(not(windows))]
    let mut curl = Command::new("/usr/bin/curl");
    curl.args([
        "--disable",
        "--silent",
        "--proto",
        "=https",
        "--connect-timeout",
        "5",
        "--max-time",
        seconds,
        "--max-filesize",
        &MAX_BODY.to_string(),
        "--user-agent",
        concat!("OverExile/", env!("CARGO_PKG_VERSION")),
    ]);
    if request.is_some() {
        curl.args([
            "--header",
            "Content-Type: application/json",
            "--data-binary",
            "@-",
        ]);
    }
    let mut child = curl
        .arg("--output")
        .arg(body.path())
        .args(["--write-out", "%{http_code}", endpoint])
        .stdin(if request.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("Could not start curl to load the public Mobalytics guide.")?;
    let write = match request {
        Some(bytes) => child
            .stdin
            .take()
            .context("Could not send the guide request.")?
            .write_all(bytes),
        None => Ok(()),
    };
    let result = child
        .wait_with_output()
        .context("Could not finish the guide request.")?;
    let status = std::str::from_utf8(&result.stdout).unwrap_or_default();
    match status {
        "401" | "403" | "429" => {
            bail!("Mobalytics restricted this guide request. Try again later.")
        }
        "404" => bail!("The published Mobalytics guide could not be found."),
        "200" => {}
        _ => bail!("Could not reach the public Mobalytics guide service. Try again later."),
    }
    ensure!(
        result.status.success() && write.is_ok() && body.as_file().metadata()?.len() <= MAX_BODY,
        "The Mobalytics guide was too large or its transfer was interrupted."
    );
    serde_json::from_reader(body.reopen()?)
        .context("The server did not return published game data.")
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

type UniqueBases = BTreeMap<String, BTreeSet<String>>;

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

fn convert(link: &Link, response: &Value, bases: Option<&UniqueBases>) -> Result<Guide> {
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
    let mut notes = String::new();
    for widget in list(&doc["content"]) {
        let fields = &widget["data"];
        for row in list(&fields["childrenVariants"]) {
            if let Some(id) = text(&row["id"]) {
                ensure!(
                    metadata.insert(id, row).is_none(),
                    "The guide lists the same variant twice."
                );
                order.push(id);
            }
        }
        let prose = lexical_text(&fields["richText"]["value"]);
        if !prose.is_empty() && notes.len() < MAX_PROSE {
            if let Some(heading) = title(&fields["title"]) {
                writeln!(notes, "{heading}")?;
            }
            writeln!(notes, "{prose}\n")?;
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
    // A guide-level author export describes the whole build. Never substitute it for an
    // individual variant in a multi-variant guide.
    let authored = text(&data["pobCode"]).and_then(valid_pob);
    if rows.is_empty() {
        ensure!(
            link.variant.is_none(),
            "The linked guide variant is unavailable."
        );
        let code = authored.context("This guide has no supported public build data.")?;
        return Ok(Guide {
            title: name.to_owned(),
            variants: vec![Variant {
                name: name.to_owned(),
                code,
            }],
            selected: 0,
        });
    }
    let mut variants = Vec::new();
    let mut ids = Vec::new();
    let mut total = 0usize;
    for id in order {
        let Some(row) = by_id.remove(id) else {
            continue;
        };
        let info = metadata.get(id).copied().unwrap_or(&Value::Null);
        let label = title(&info["title"]).map(str::to_owned).unwrap_or_else(|| {
            if rows.len() == 1 {
                name.to_owned()
            } else {
                format!("Variant {}", variants.len() + 1)
            }
        });
        let code = if let Some(authored) = authored.as_ref().filter(|_| rows.len() == 1) {
            authored.clone()
        } else {
            let variant_notes = lexical_text(&info["description"]["value"]);
            let export_name = if rows.len() == 1 || name == label {
                name.to_owned()
            } else {
                format!("{name} — {label}")
            };
            let mut prose = format!("{variant_notes}\n{notes}");
            if prose.len() > MAX_PROSE {
                let end = prose
                    .char_indices()
                    .take_while(|(i, _)| *i <= MAX_PROSE)
                    .last()
                    .map_or(0, |(i, _)| i);
                prose.truncate(end);
                prose.push_str("…\nSee the source guide for the remaining notes.");
            }
            let Some(code) = build_code(
                doc,
                row,
                &export_name,
                &format!("{}\n\n{}", link.canonical, prose),
                bases,
            )?
            else {
                continue;
            };
            code
        };
        total += code.len() + label.len();
        ensure!(
            total <= MAX_CODES,
            "This guide has too much build data to import."
        );
        variants.push(Variant { name: label, code });
        ids.push(id);
    }
    ensure!(
        !variants.is_empty(),
        "This guide has no supported public build data."
    );
    let selected = match link.variant.as_deref() {
        Some(wanted) => ids
            .iter()
            .position(|id| *id == wanted)
            .context("The linked variant is no longer in this guide.")?,
        None => ids
            .iter()
            .position(|id| *id == "default-variant")
            .unwrap_or(0),
    };
    Ok(Guide {
        title: name.to_owned(),
        variants,
        selected,
    })
}

fn lexical_text(value: &Value) -> String {
    fn append(node: &Value, out: &mut String) {
        if let Some(s) = node["text"].as_str() {
            out.push_str(s);
        }
        for child in list(&node["children"]) {
            append(child, out);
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
        append(&value["root"], &mut out);
    }
    out.trim().to_owned()
}

fn valid_pob(code: &str) -> Option<String> {
    if code.len() > MAX_XML {
        return None;
    }
    let decoded = decode_base64(code).ok()?;
    let mut xml = String::new();
    ZlibDecoder::new(decoded.as_slice())
        .take((MAX_XML + 1) as u64)
        .read_to_string(&mut xml)
        .ok()?;
    if xml.len() > MAX_XML || xml.contains("<!") {
        return None;
    }
    let mut root = xml.trim_start();
    if root.starts_with("<?xml ") {
        root = root.split_once("?>")?.1.trim_start();
    }
    (root.starts_with("<PathOfBuilding2>") && root.trim_end().ends_with("</PathOfBuilding2>"))
        .then(|| code.to_owned())
}

fn escape(s: &str) -> String {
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

// Game and PoB IDs from the PoE2 skill-tree export (PoB TreeData/0_5/tree.lua).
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

fn build_code(
    doc: &Value,
    row: &Value,
    display: &str,
    notes: &str,
    bases: Option<&UniqueBases>,
) -> Result<Option<String>> {
    let class_tag =
        tag(doc, "class").context("The published guide does not identify a character class.")?;
    let (class_index, class) = CLASSES
        .iter()
        .enumerate()
        .find(|(_, v)| v.name.eq_ignore_ascii_case(class_tag))
        .with_context(|| {
            format!("The planner importer does not yet support the {class_tag} class.")
        })?;
    let (asc_index, asc_name, asc_internal) = match tag(doc, "ascendancy") {
        Some(name) => {
            let compact = name.replace(' ', "");
            let (index, &(label, internal)) = class.branches.iter().enumerate()
                .find(|(_, (label, _))| label.replace(' ', "").eq_ignore_ascii_case(&compact))
                .with_context(|| format!("The planner importer does not recognize the {name} ascendancy for {class_tag}."))?;
            (index + 1, label, internal)
        }
        None => (0, "None", ""),
    };
    let tree = &row["passiveTree"];
    let shared = tree_nodes(tree, "mainTree")?;
    let ascendancy = tree_nodes(tree, "ascendancyTree")?;
    let set1 = tree_nodes(tree, "set1Tree")?;
    let set2 = tree_nodes(tree, "set2Tree")?;
    let all: BTreeSet<u32> = [&shared, &ascendancy, &set1, &set2]
        .into_iter()
        .flatten()
        .copied()
        .collect();
    let mut xml = format!("<PathOfBuilding2><Build targetVersion=\"0_1\" buildName=\"{}\" className=\"{}\" ascendClassName=\"{}\"/><Tree activeSpec=\"1\"><Spec title=\"{}\" classId=\"{}\" classInternalId=\"{}\" ascendClassId=\"{}\" ascendancyInternalId=\"{}\" nodes=\"{}\"",
        escape(display), class.name, asc_name, escape(display), class_index + 1, class.game_id, asc_index, asc_internal, ids(&all));
    if let Some((major, minor)) = tag(doc, "patch")
        .and_then(|s| s.split_whitespace().next())
        .and_then(|s| s.split_once('.'))
        .and_then(|(a, b)| {
            Some((
                a.parse::<u16>().ok()?,
                b.split('.').next()?.parse::<u16>().ok()?,
            ))
        })
    {
        write!(xml, " treeVersion=\"{major}_{minor}\"")?;
    }
    xml.push('>');
    for (index, (this, other)) in [(&set1, &set2), (&set2, &set1)].into_iter().enumerate() {
        // Shared allocation is represented by membership in Spec.nodes alone.
        let only = this.difference(other).copied().collect();
        if !this.is_empty() {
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
    if !overrides.is_empty() {
        xml.push_str("<Overrides><AttributeOverride");
        for (stat, nodes) in overrides {
            write!(xml, " {stat}Nodes=\"{}\"", ids(&nodes))?;
        }
        xml.push_str("/></Overrides>");
    }
    xml.push_str("</Spec></Tree>");
    let mut notes = notes.to_owned();
    let skill_count = append_skills(&mut xml, &row["skillGems"], &mut notes)?;
    let item_count = append_items(&mut xml, &row["equipment"], &mut notes, bases)?;
    if all.is_empty() && skill_count == 0 && item_count == 0 {
        return Ok(None);
    }
    write!(
        xml,
        "<Notes>{}</Notes></PathOfBuilding2>",
        escape(notes.trim())
    )?;
    compress(&xml).map(Some)
}

fn compress(xml: &str) -> Result<String> {
    ensure!(
        xml.len() <= MAX_XML,
        "This guide variant is too large to import."
    );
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
    xml.push_str("<Skills activeSkillSet=\"1\"><SkillSet id=\"1\">");
    let mut count = 0;
    for group in groups {
        let active = &group["activeSkill"];
        let Some(name) =
            title(&active["name"]).or_else(|| names.get(text(&active["gemSlug"])?).copied())
        else {
            continue;
        };
        let set = text(&group["weaponSet"]).unwrap_or_default();
        write!(xml, "<Skill enabled=\"true\" mainActiveSkill=\"1\" set1=\"{}\" set2=\"{}\" label=\"{}\"><Gem enabled=\"true\" nameSpec=\"{}\"",
            !matches!(set, "set2" | "2"), !matches!(set, "set1" | "1"), escape(name), escape(name))?;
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
            let Some(slug) = text(&support["gemSlug"]) else {
                continue;
            };
            if let Some(display) = names.get(slug) {
                write!(
                    xml,
                    "<Gem enabled=\"true\" nameSpec=\"{}\"/>",
                    escape(display)
                )?;
            } else {
                writeln!(notes, "\n{name} support listed by Mobalytics: {slug}")?;
            }
        }
        xml.push_str("</Skill>");
        count += 1;
    }
    xml.push_str("</SkillSet></Skills>");
    Ok(count)
}

const SLOTS: &[(&str, &str)] = &[
    ("/mainHand/set1", "Weapon 1"),
    ("/offHand/set1", "Weapon 2"),
    ("/mainHand/set2", "Weapon 1 Swap"),
    ("/offHand/set2", "Weapon 2 Swap"),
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

fn append_items(
    xml: &mut String,
    equipment: &Value,
    notes: &mut String,
    bases: Option<&UniqueBases>,
) -> Result<usize> {
    let mut slots = String::new();
    let mut count = 0;
    xml.push_str("<Items activeItemSet=\"1\">");
    for &(path, slot) in SLOTS {
        let Some(item) = equipment
            .pointer(path)
            .and_then(|entry| entry.get("commonItem"))
        else {
            continue;
        };
        let Some(name) = title(&item["name"]) else {
            continue;
        };
        let descriptions = |field: &str| {
            list(&item[field])
                .iter()
                .filter_map(|d| text(&d["description"]))
                .flat_map(str::lines)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
        };
        let implicit = descriptions("implicitDescriptions");
        let explicit = descriptions("explicitDescriptions");
        let mut raw = if item["isUnique"] == true {
            // An optional, first-party trade filter may include the exact base type.
            // A name alone cannot establish a unique's base. Preserve it and its mods in Notes.
            let supplied = published_base(item);
            let base = supplied.as_deref().or_else(|| {
                let options = bases?.get(name)?;
                (options.len() == 1)
                    .then(|| options.first().map(String::as_str))
                    .flatten()
            });
            let Some(base) = base else {
                writeln!(notes, "\n{slot} — {name} (unique)")?;
                for line in implicit.iter().chain(&explicit) {
                    writeln!(notes, "{line}")?;
                }
                continue;
            };
            format!("Rarity: UNIQUE\n{name}\n{base}\n")
        } else if explicit.is_empty() {
            format!("Rarity: NORMAL\n{name}\n")
        } else {
            // This is a PoB template for the published base and rolls. Mobalytics supplies
            // no generated rare name or item level, so use the base as its display label.
            format!("Rarity: RARE\n{name}\n{name}\n")
        };
        writeln!(raw, "Implicits: {}", implicit.len())?;
        for line in implicit.iter().chain(&explicit) {
            writeln!(raw, "{line}")?;
        }
        count += 1;
        write!(
            xml,
            "<Item id=\"{count}\">{}</Item>",
            escape(raw.trim_end())
        )?;
        write!(slots, "<Slot name=\"{slot}\" itemId=\"{count}\"/>")?;
    }
    write!(xml, "<ItemSet id=\"1\">{slots}</ItemSet></Items>")?;
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;

    const GUIDE: &str = "https://mobalytics.gg/poe-2/profile/p4wnyhof/builds/plant-druid-perfected";

    // A small, independently authored fixture using the public published-guide response shape.
    fn published() -> Value {
        let variants = json!([
            {"id":"default-variant","passiveTree":{"mainTree":{"selectedSlugs":["node-50084","node-32194"]},
                "ascendancyTree":{"selectedSlugs":["node-46577"]},"set1Tree":{"selectedSlugs":["node-19","node-50"]},
                "set2Tree":{"selectedSlugs":["node-23","node-50"]},"attributeNodes":[{"attribute":"str","nodeSlug":"node-32194"}]},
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
            r#"<AttributeOverride strNodes="32194"/>"#, r#"set1="false" set2="true""#,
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
}
