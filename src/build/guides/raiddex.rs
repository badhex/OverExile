//! Read RaidDex's published setups and the matching, fully resolved character sheet.
use super::super::mobalytics::{class_attributes, escape};
use super::{from_stages, get_text, Guide, Stage};
use anyhow::{ensure, Context, Result};
use scraper::{ElementRef, Html, Selector};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use url::Url;

const HOSTS: &[&str] = &["raiddex.com", "www.raiddex.com"];

fn selector(css: &str) -> Selector {
    Selector::parse(css).expect("valid built-in RaidDex selector")
}

pub(super) fn detail_url(url: &Url) -> bool {
    let parts: Vec<_> = url.path().trim_matches('/').split('/').collect();
    super::transport::allowed(url, HOSTS)
        && matches!(parts.as_slice(),["en"|"de","path-of-exile-2","builds",slug] | ["path-of-exile-2","builds",slug] if super::slug(slug))
}

pub(super) fn load(url: &Url) -> Result<Guide> {
    ensure!(
        detail_url(url),
        "Paste the individual RaidDex PoE2 build URL."
    );
    let page = get_text(url, HOSTS)?;
    if !url.path().starts_with("/en/") {
        let doc = Html::parse_document(&page);
        let english = doc
            .select(&selector("link[hreflang=en]"))
            .next()
            .and_then(|link| link.attr("href"))
            .and_then(|link| url.join(link).ok())
            .filter(|u| detail_url(u) && u.path().starts_with("/en/"));
        if let Some(mut english) = english {
            english.set_query(url.query());
            return parse_guide(&get_text(&english, HOSTS)?, &english, true);
        }
    }
    parse_guide(&page, url, true)
}

fn string(value: &Value) -> Option<&str> {
    value
        .as_str()
        .or_else(|| value.get("en").and_then(Value::as_str))
        .map(str::trim)
        .filter(|v| !v.is_empty())
}
fn setup_name(setup: &Value) -> Option<&str> {
    string(&setup["name"])
        .or_else(|| string(&setup["title"]))
        .or_else(|| string(&setup["label"]))
}
fn array(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}
fn words(element: ElementRef<'_>) -> String {
    element
        .text()
        .flat_map(str::split_whitespace)
        .collect::<Vec<_>>()
        .join(" ")
}
fn description(value: &Value) -> String {
    match value {
        Value::Array(a) => a
            .iter()
            .map(description)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n"),
        Value::Object(o) if string(value).is_none() => o
            .iter()
            .filter(|(k, _)| k.as_str() != "icon")
            .filter_map(|(k, v)| {
                let d = description(v);
                (!d.is_empty()).then(|| format!("{k}: {d}"))
            })
            .collect::<Vec<_>>()
            .join(", "),
        Value::String(_) | Value::Object(_) => string(value).unwrap_or_default().to_owned(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        _ => String::new(),
    }
}
fn section(out: &mut String, label: &str, body: &str) {
    if !body.trim().is_empty() {
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        if !label.is_empty() {
            out.push_str(label);
            out.push('\n');
        }
        out.push_str(body.trim());
    }
}

fn embedded(doc: &Html, css: &str) -> Result<Value> {
    let script = doc
        .select(&selector(css))
        .next()
        .context("RaidDex did not publish a build setup on this page.")?;
    serde_json::from_str(&script.inner_html())
        .context("Could not read RaidDex’s published build setup.")
}

struct Names {
    labels: BTreeMap<String, String>,
    known_bases: BTreeMap<String, String>,
    network: bool,
}
impl Names {
    fn from_page(doc: &Html, character: &Value, network: bool) -> Self {
        let mut names = BTreeMap::new();
        for node in doc.select(&selector("a[href]")) {
            let href = node.attr("href").unwrap_or_default();
            if ![
                "/gems/",
                "/runes/",
                "/uniques/",
                "/base-items/",
                "/charms/",
                "/flasks/",
            ]
            .iter()
            .any(|part| href.contains(part))
            {
                continue;
            }
            if let Some(slug) = href
                .trim_end_matches('/')
                .rsplit('/')
                .next()
                .filter(|s| super::slug(s))
            {
                let label = node
                    .attr("aria-label")
                    .map(str::to_owned)
                    .unwrap_or_else(|| words(node));
                if !label.is_empty() && label.len() <= 150 {
                    names.insert(slug.to_owned(), label);
                }
            }
        }
        let mut known_bases = BTreeMap::new();
        let items = character["items"]
            .as_object()
            .into_iter()
            .flat_map(|m| m.values())
            .chain(
                character["flasks"]
                    .as_object()
                    .into_iter()
                    .flat_map(|m| m.values()),
            )
            .chain(array(&character["charms"]));
        for item in items {
            if let (Some(name), Some(base)) = (string(&item["name"]), string(&item["base"])) {
                known_bases.insert(name.to_owned(), base.to_owned());
            }
        }
        Self {
            labels: names,
            known_bases,
            network,
        }
    }
    fn lookup(&self, slug: &str) -> String {
        self.labels
            .get(slug)
            .cloned()
            .unwrap_or_else(|| super::super::mobalytics::display_slug(slug))
    }
}

#[cfg(test)]
fn parse(html: &str, url: &Url) -> Result<Guide> {
    parse_guide(html, url, false)
}

fn parse_guide(html: &str, url: &Url, network: bool) -> Result<Guide> {
    let doc = Html::parse_document(html);
    let config = embedded(&doc, "script#poe2-export-cfg")?;
    let sheet = embedded(&doc, "script#p2-build-data").unwrap_or(Value::Null);
    let title = string(&config["title"])
        .or_else(|| string(&sheet["name"]))
        .context("RaidDex did not publish a build title.")?;
    let setup = &config["setups"];
    let supplied = array(&setup["variants"]);
    let variants = if supplied.is_empty() {
        std::slice::from_ref(setup)
    } else {
        supplied
    };
    ensure!(
        variants.len() <= 64,
        "This RaidDex guide has too many setups."
    );
    let selected = config["variant"].as_u64().unwrap_or(0) as usize;
    ensure!(
        selected < variants.len(),
        "RaidDex’s selected setup is unavailable."
    );
    let names = Names::from_page(&doc, &sheet["character"], network);
    let mut shared = url.as_str().to_owned();
    let mut rows = Vec::new();
    const GUIDE_PROSE:&str = ".p2bv-lead, .p2bv-notes, [aria-labelledby=build-profile-h] h2, [aria-labelledby=build-profile-h] h3, [aria-labelledby=build-profile-h] li, [aria-labelledby=build-profile-h] .chip";
    for element in doc.select(&selector(GUIDE_PROSE)) {
        let text = words(element);
        if !text.is_empty() {
            rows.push(text);
        }
    }
    section(&mut shared, "", &rows.join("\n"));
    if !supplied.is_empty() {
        for key in ["description", "notes", "note"] {
            section(&mut shared, "", &description(&setup[key]));
        }
    }
    let mut stages = Vec::new();
    let mut used = BTreeSet::new();
    for (index, setup) in variants.iter().enumerate() {
        let label = setup_name(setup).map(str::to_owned).unwrap_or_else(|| {
            if variants.len() == 1 {
                title.to_owned()
            } else {
                format!("Setup {}", index + 1)
            }
        });
        let mut name = label.clone();
        for n in 2.. {
            if used.insert(name.to_lowercase()) {
                break;
            }
            name = format!("{label} ({n})");
        }
        let sheet = if index == selected {
            &sheet["character"]
        } else {
            &Value::Null
        };
        let id = if supplied.is_empty() {
            "main".to_owned()
        } else {
            super::member_id(setup, variants, setup_name)
        };
        let mut stage = stage(setup, sheet, id, name, &names)?;
        if index == selected {
            let timeline = doc
                .select(&selector("#sec-plan .p2bv-tl__row"))
                .map(words)
                .collect::<Vec<_>>()
                .join("\n");
            section(&mut stage.notes, "Leveling schedule", &timeline);
        }
        stages.push(stage);
    }
    from_stages(title, &shared, &stages, selected)
}

fn node(value: &Value) -> Option<u32> {
    value
        .as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .or_else(|| value.as_str()?.parse().ok())
        .filter(|n| *n > 0)
}
fn node_set(value: &Value) -> Result<BTreeSet<u32>> {
    ensure!(
        value.is_null() || value.is_array(),
        "Invalid RaidDex passive allocation."
    );
    array(value)
        .iter()
        .map(|v| node(v).context("Invalid RaidDex passive node ID."))
        .collect()
}
fn ids(set: &BTreeSet<u32>) -> String {
    set.iter().map(u32::to_string).collect::<Vec<_>>().join(",")
}

fn stage(setup: &Value, sheet: &Value, id: String, name: String, names: &Names) -> Result<Stage> {
    let tree = &setup["tree"];
    let class =
        string(&tree["class"]).context("RaidDex did not publish a class for this setup.")?;
    let ascendancy = string(&tree["ascendancy"]).map(|s| s.replace('-', " "));
    let version = string(&tree["version"]).and_then(|v| {
        let mut p = v.split('.');
        Some((
            p.next()?.parse::<u16>().ok()?,
            p.next()?.parse::<u16>().ok()?,
        ))
    });
    let (mut build_attributes, class_spec) =
        class_attributes(class, ascendancy.as_deref(), version)?;
    let level = setup["level"]
        .as_u64()
        .or_else(|| sheet["level"].as_u64())
        .filter(|n| (1..=100).contains(n));
    let mut notes = String::new();
    if let Some(n) = level {
        write!(build_attributes, " level=\"{n}\"")?;
        writeln!(notes, "Level {n}")?;
    }
    for (key, title) in [
        ("description", "Build description"),
        ("notes", "Build notes"),
        ("note", "Build notes"),
        ("leveling", "Leveling"),
        ("stat_priority", "Stat priority"),
    ] {
        section(&mut notes, title, &description(&setup[key]));
    }
    for (v, title) in [
        (&tree["notes"], "Passive tree"),
        (&setup["atlas"]["nodes"], "Atlas nodes"),
        (&setup["campaign"]["picks"], "Campaign choices"),
        (&sheet["camp"], "Campaign rewards"),
    ] {
        section(&mut notes, title, &description(v));
    }
    let mut nodes = node_set(&tree["nodes"])?;
    let one = node_set(&tree["set1"])?;
    let two = node_set(&tree["set2"])?;
    nodes.extend(&one);
    nodes.extend(&two);
    let mut spec = format!(" {class_spec} nodes=\"{}\"", ids(&nodes));
    if let Some((major, minor)) = version {
        write!(spec, " treeVersion=\"{major}_{minor}\"")?;
    }
    spec.push('>');
    for (i, (a, b)) in [(&one, &two), (&two, &one)].into_iter().enumerate() {
        if !a.is_empty() {
            write!(
                spec,
                "<WeaponSet{} nodes=\"{}\"/>",
                i + 1,
                ids(&a.difference(b).copied().collect())
            )?;
        }
    }
    if let Some(attrs) = tree["attrs"].as_object() {
        let mut sets = BTreeMap::<&str, BTreeSet<u32>>::new();
        for (id, attr) in attrs {
            if let (Ok(n), Some(stat @ ("int" | "str" | "dex"))) = (id.parse(), string(attr)) {
                sets.entry(stat).or_default().insert(n);
            }
        }
        if !sets.is_empty() {
            spec.push_str("<Overrides><AttributeOverride");
            for (stat, list) in sets {
                write!(spec, " {stat}Nodes=\"{}\"", ids(&list))?;
            }
            spec.push_str("/></Overrides>");
        }
    }
    spec.push_str("</Spec>");
    let mut out = Stage {
        id,
        name,
        build_attributes,
        spec,
        notes,
        skill_groups: String::new(),
        items: Vec::new(),
        jewels: Vec::new(),
        extra_items: Vec::new(),
        has_build_data: !nodes.is_empty(),
    };
    write_skills(&mut out, setup, names)?;
    write_equipment(&mut out, setup, sheet, names)?;
    out.has_build_data |=
        !out.items.is_empty() || !out.jewels.is_empty() || !out.skill_groups.is_empty();
    Ok(out)
}

fn write_skills(out: &mut Stage, setup: &Value, names: &Names) -> Result<()> {
    let groups = array(&setup["skills"]);
    ensure!(
        groups.len() <= 128,
        "This RaidDex setup has too many skill groups."
    );
    for group in groups {
        let Some(slug) = string(&group["gem"]) else {
            continue;
        };
        let gem = names.lookup(slug);
        let label = string(&group["label"]).unwrap_or(&gem);
        let set = group
            .get("weaponSet")
            .or_else(|| group.get("set"))
            .map(description)
            .unwrap_or_default();
        write!(out.skill_groups,"<Skill enabled=\"true\" mainActiveSkill=\"1\" label=\"{}\" set1=\"{}\" set2=\"{}\"><Gem enabled=\"true\" nameSpec=\"{}\"",escape(label),!matches!(set.as_str(),"2"|"set2"),!matches!(set.as_str(),"1"|"set1"),escape(&gem))?;
        for key in ["level", "quality"] {
            if let Some(n) = group[key].as_u64().filter(|n| *n <= 100) {
                write!(out.skill_groups, " {key}=\"{n}\"")?;
            }
        }
        out.skill_groups.push_str("/>");
        for sup in array(&group["supports"]) {
            if let Some(id) = string(sup).or_else(|| string(&sup["gem"])) {
                write!(
                    out.skill_groups,
                    "<Gem enabled=\"true\" nameSpec=\"{}\"",
                    escape(&names.lookup(id))
                )?;
                for key in ["level", "quality"] {
                    if let Some(n) = sup[key].as_u64().filter(|n| *n <= 100) {
                        write!(out.skill_groups, " {key}=\"{n}\"")?;
                    }
                }
                out.skill_groups.push_str("/>");
            }
        }
        out.skill_groups.push_str("</Skill>");
        section(&mut out.notes, label, &description(&group["note"]));
    }
    Ok(())
}

const SLOTS: &[(&str, &str)] = &[
    ("weapon1", "Weapon 1"),
    ("offhand", "Weapon 2"),
    ("weapon1_swap", "Weapon 1 Swap"),
    ("offhand_swap", "Weapon 2 Swap"),
    ("helmet", "Helmet"),
    ("body", "Body Armour"),
    ("gloves", "Gloves"),
    ("boots", "Boots"),
    ("amulet", "Amulet"),
    ("ring1", "Ring 1"),
    ("ring2", "Ring 2"),
    ("ring3", "Ring 3"),
    ("belt", "Belt"),
];
fn modifiers(v: &Value) -> Vec<String> {
    array(v)
        .iter()
        .filter_map(string)
        .flat_map(str::lines)
        .map(|s| s.trim().replace('–', "-"))
        .filter(|s| !s.is_empty())
        .collect()
}
fn resolved_lines(source: &Value, resolved: &Value, field: &str) -> Vec<String> {
    let published = modifiers(&resolved[field]);
    if published.is_empty() {
        modifiers(&source[field])
    } else {
        published
    }
}

fn raw_item(
    source: &Value,
    resolved: &Value,
    names: &Names,
    notes: &mut String,
    slot: &str,
) -> Result<Option<String>> {
    let rare = string(&resolved["rarity"])
        .or_else(|| string(&source["rarity"]))
        .unwrap_or("rare");
    let unique = rare.eq_ignore_ascii_case("unique")
        || string(&source["unique"]).is_some()
        || string(&source["uniqueName"]).is_some();
    let label = string(&resolved["name"])
        .or_else(|| string(&source["uniqueName"]))
        .or_else(|| string(&source["name"]))
        .map(str::to_owned)
        .or_else(|| string(&source["unique"]).map(|slug| names.lookup(slug)))
        .or_else(|| string(&source["baseName"]).map(str::to_owned))
        .or_else(|| {
            string(&source["base"])
                .or_else(|| string(&source["slug"]))
                .map(|slug| names.lookup(slug))
        });
    let Some(name) = label else { return Ok(None) };
    let base = string(&resolved["base"])
        .or_else(|| string(&source["baseName"]))
        .map(str::to_owned)
        .or_else(|| string(&source["base"]).map(|s| names.lookup(s)))
        .or_else(|| names.known_bases.get(&name).cloned())
        .or_else(|| {
            (unique && names.network)
                .then(|| {
                    super::super::mobalytics::unique_base(
                        string(&source["itemClass"]).unwrap_or(slot),
                        &name,
                    )
                })
                .flatten()
        });
    let runes: Vec<_> = array(&source["runes"])
        .iter()
        .filter_map(|r| string(r).or_else(|| string(&r["slug"])))
        .map(|slug| names.lookup(slug))
        .collect();
    let mut implicit = Vec::new();
    for roll in modifiers(&resolved["runes"]) {
        if !runes.contains(&roll) {
            implicit.push(format!("{{rune}}{roll}"));
        }
    }
    let enchant = string(&resolved["anoint"])
        .map(str::to_owned)
        .or_else(|| string(&source["anoint"]["name"]).map(|s| format!("Allocates {s}")));
    if let Some(enchant) = enchant {
        implicit.push(format!("{{enchant}}{enchant}"));
    }
    implicit.extend(resolved_lines(source, resolved, "implicit"));
    let explicit = resolved_lines(source, resolved, "mods");
    let mut detail = Vec::new();
    for (val, key) in [
        (source, "note"),
        (resolved, "note"),
        (resolved, "req"),
        (resolved, "flask"),
        (source, "anoint"),
    ] {
        let body = description(&val[key]);
        if !body.is_empty() && !detail.contains(&body) {
            detail.push(body);
        }
    }
    if let Some(props) = string(&resolved["props"]).or_else(|| string(&source["props"])) {
        detail.push(props.to_owned());
    }
    let raw = if unique {
        match base {
            Some(base) => format!("Rarity: UNIQUE\n{name}\n{base}\n"),
            None => {
                detail.extend(runes.iter().map(|r| format!("Rune: {r}")));
                detail.extend(implicit);
                detail.extend(explicit);
                section(
                    notes,
                    &format!("{slot} — unique item"),
                    &format!("{name}\n{}", detail.join("\n")),
                );
                return Ok(None);
            }
        }
    } else if rare.eq_ignore_ascii_case("magic") || rare.eq_ignore_ascii_case("normal") {
        format!(
            "Rarity: {}\n{}\n",
            rare.to_ascii_uppercase(),
            base.as_deref().unwrap_or(&name)
        )
    } else {
        format!(
            "Rarity: RARE\n{name}\n{}\n",
            base.as_deref().unwrap_or(&name)
        )
    };
    let mut raw = raw;
    if !runes.is_empty() {
        writeln!(raw, "Sockets: {}", vec!["S"; runes.len()].join(" "))?;
        for rune in runes {
            writeln!(raw, "Rune: {rune}")?;
        }
    }
    writeln!(raw, "Implicits: {}", implicit.len())?;
    for text in implicit.iter().chain(&explicit) {
        writeln!(raw, "{text}")?;
    }
    section(notes, &format!("{slot} — {name}"), &detail.join("\n"));
    Ok(Some(raw.trim_end().to_owned()))
}

fn write_equipment(out: &mut Stage, setup: &Value, sheet: &Value, names: &Names) -> Result<()> {
    for &(key, slot) in SLOTS {
        if let Some(raw) = raw_item(
            &setup["gear"][key],
            &sheet["items"][key],
            names,
            &mut out.notes,
            slot,
        )? {
            out.items.push((slot, raw));
        }
    }
    let flasks = &setup["flasks"];
    for (key, slot) in [("life", "Flask 1"), ("mana", "Flask 2")] {
        let raw = serde_json::json!({"base":flasks[key],"unique":flasks[format!("{key}_unique")],"mods":flasks[format!("{key}_mods")],"rarity":"magic"});
        if let Some(item) = raw_item(&raw, &sheet["flasks"][key], names, &mut out.notes, slot)? {
            out.items.push((slot, item));
        }
    }
    for (i, slot) in ["Charm 1", "Charm 2", "Charm 3"].into_iter().enumerate() {
        let source = &flasks["charms"][i];
        let raw = serde_json::json!({"base":source["slug"],"unique":source["unique"],"mods":source["mods"],"rarity":"magic"});
        if let Some(item) = raw_item(&raw, &sheet["charms"][i], names, &mut out.notes, slot)? {
            out.items.push((slot, item));
        }
    }
    if let Some(jewels) = setup["tree"]["jewels"].as_object() {
        for (node, source) in jewels {
            if let Some(raw) = raw_item(source, &Value::Null, names, &mut out.notes, "Jewel")? {
                match node.parse::<u32>().ok().filter(|n| *n > 0) {
                    Some(node) => out.jewels.push((node, raw)),
                    None => out.extra_items.push(raw),
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn page(config: Value, character: Value) -> String {
        format!(
            r#"<script id="poe2-export-cfg" type="application/json">{config}</script>
        <script id="p2-build-data" type="application/json">{{"character":{character}}}</script>
        <p class="p2bv-lead">A summoner’s field notes</p>
        <section aria-labelledby="build-profile-h"><h3>Strengths</h3><li>Minions guard you.</li></section>
        <section id="sec-skills"><a class="p2skills-row__name" href="/en/path-of-exile-2/gems/spark">Spark</a>
        <div class="p2skills-item__sups"><a href="/en/path-of-exile-2/gems/amanamus-tithe">Amanamu's Tithe</a></div></section>
        <a href="/en/path-of-exile-2/runes/greater-iron-rune">Greater Iron Rune</a>
        <div id="sec-plan"><li class="p2bv-tl__row"><b>Level 22</b> Equip an Oak Wand.</li></div>"#
        )
    }
    fn early() -> Value {
        json!({"name":"Early","level":22,"tree":{"class":"sorceress","ascendancy":"stormweaver","version":"0.5.5","nodes":[17,18],"attrs":{"17":"int"},"set1":[18],"jewels":{"18":{"name":"Ruby","rarity":"rare","mods":[{"en":"+6 to Strength"}]}}},
        "skills":[{"gem":"spark","level":8,"quality":12,"supports":["amanamus-tithe"],"note":"Link these."}],
        "gear":{"weapon1":{"baseName":"Oak Wand","mods":[{"en":"20% increased Spell Damage"}],"runes":["greater-iron-rune"]}},
        "leveling":[{"level":12,"note":"Use your early wand."}]})
    }

    #[test]
    fn repeated_setup_names_keep_their_publisher_identity_after_a_reorder() {
        let url = Url::parse("https://raiddex.com/en/path-of-exile-2/builds/example").unwrap();
        let mut first = early();
        first["id"] = json!("first");
        let mut second = early();
        second["id"] = json!("second");
        let read = |variants| {
            parse(
                &page(
                    json!({"title":"Guide","setups":{"variants":variants}}),
                    Value::Null,
                ),
                &url,
            )
            .unwrap()
        };
        let before = read(vec![first.clone(), second.clone()]);
        second["level"] = json!(75);
        let after = read(vec![second, first]);
        assert_ne!(before.variants[0].id, before.variants[1].id);
        assert_eq!(before.variants[0].id, after.variants[1].id);
        assert_eq!(before.variants[1].id, after.variants[0].id);
    }
    #[test]
    fn retains_real_setup_names_selected_stage_level_gems_and_resolved_flasks() {
        let mut late = early();
        late["name"] = json!("Late");
        late["level"] = json!(94);
        late["gear"] = json!({"boots":{"uniqueName":"Example Boots","unique":"example-boots","mods":[{"en":"+10 to Life"}]}});
        late["flasks"] = json!({"mana":"great-mana-flask","mana_unique":"bottle-unique","charms":[{"slug":"stone-charm"}]});
        let c = json!({"items":{"boots":{"name":"Example Boots","base":"Stone Greaves","rarity":"unique","mods":["+10 to Life"]}},
            "flasks":{"mana":{"name":"Bottle Unique","base":"Great Mana Flask","rarity":"unique","mods":["10% increased Duration"]}},
            "charms":[{"name":"Stone Charm","rarity":"magic","implicit":["Used when Stunned"],"mods":["Gains 1 Charge"]}]});
        let html = page(
            json!({"title":"Guide","variant":1,"setups":{"variants":[early(),late]}}),
            c,
        );
        let url = Url::parse("https://raiddex.com/en/path-of-exile-2/builds/example").unwrap();
        let guide = parse(&html, &url).unwrap();
        assert_eq!(
            guide
                .variants
                .iter()
                .map(|v| v.name.as_str())
                .collect::<Vec<_>>(),
            ["Early", "Late"]
        );
        assert_eq!(guide.selected, 1);
        let root =
            super::super::super::mobalytics::author::document(&guide.full_guide.unwrap().code)
                .unwrap();
        assert_eq!(root.get_child("Build").unwrap().attributes["level"], "94");
        let notes = root.get_child("Notes").unwrap().get_text().unwrap();
        for words in [
            "Minions guard you.",
            "Level 22",
            "Link these.",
            "Use your early wand.",
        ] {
            assert!(notes.contains(words), "{words}");
        }
        let mut b = Vec::new();
        root.write(&mut b).unwrap();
        let xml = String::from_utf8(b).unwrap();
        for words in [
            "Amanamu",
            "nameSpec=\"Spark\"",
            "quality=\"12\"",
            "Stone Greaves",
            "Great Mana Flask",
            "Stone Charm",
            "Rune: Greater Iron Rune",
            "20% increased Spell Damage",
            "nodeId=\"18\"",
            "intNodes=\"17\"",
            "name=\"Flask 2\"",
            "name=\"Charm 1\"",
        ] {
            assert!(xml.contains(words), "{words}");
        }
    }
    #[test]
    fn ignores_listing_pages_and_keeps_unknown_base_with_source_notes() {
        let u = Url::parse("https://raiddex.com/en/path-of-exile-2/builds/example").unwrap();
        assert!(parse("<h1>Many builds</h1>", &u).is_err());
        let mut setup = early();
        setup["gear"] =
            json!({"boots":{"uniqueName":"Uncatalogued Relic","mods":[{"en":"+19 to Strength"}]}});
        let result = parse(
            &page(json!({"title":"Guide","setups":setup}), Value::Null),
            &u,
        )
        .unwrap();
        let root =
            super::super::super::mobalytics::author::document(&result.full_guide.unwrap().code)
                .unwrap();
        assert!(root
            .get_child("Notes")
            .unwrap()
            .get_text()
            .unwrap()
            .contains("Uncatalogued Relic"));
        assert!(root
            .get_child("Notes")
            .unwrap()
            .get_text()
            .unwrap()
            .contains("+19 to Strength"));
    }
}
