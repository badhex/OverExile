//! PoE2 Vault publishes a skill setup, equipment recommendations and prose routing advice.
use super::{from_stages, get_text, slug, Guide, Stage};
use crate::build::mobalytics::{class_attributes, escape};
use anyhow::{ensure, Context, Result};
use scraper::{ElementRef, Html, Selector};
use std::collections::BTreeSet;
use std::fmt::Write;
use url::Url;

fn select(s: &str) -> Selector {
    Selector::parse(s).expect("fixed Vault selector")
}
fn text(e: ElementRef<'_>) -> String {
    e.text()
        .flat_map(str::split_whitespace)
        .collect::<Vec<_>>()
        .join(" ")
}

pub(super) fn detail_url(url: &Url) -> bool {
    let path: Vec<_> = url.path().trim_matches('/').split('/').collect();
    matches!(path.as_slice(),["builds",id]|["poe2","builds",id] if slug(id))
}

pub(super) fn load(url: &Url) -> Result<Guide> {
    ensure!(
        detail_url(url),
        "Choose an individual PoE2 Vault build page."
    );
    parse(
        url.as_str(),
        &get_text(url, &["www.poe2vault.com", "poe2vault.com"])?,
    )
}

fn item_slot(label: &str) -> Option<&'static str> {
    Some(match label.to_lowercase().as_str() {
        "weapon" | "main hand" | "wand" | "sceptre" | "spear" | "bow" | "crossbow" | "staff"
        | "quarterstaff" | "mace" | "dagger" | "talisman" | "flail" => "Weapon 1",
        "off hand" | "off-hand" | "shield" | "focus" | "quiver" => "Weapon 2",
        "helmet" | "helm" => "Helmet",
        "body armour" | "body armor" | "chest" => "Body Armour",
        "boots" => "Boots",
        "gloves" => "Gloves",
        "amulet" => "Amulet",
        "belt" => "Belt",
        "ring" | "left ring" | "ring 1" => "Ring 1",
        "right ring" | "ring 2" => "Ring 2",
        "life flask" => "Flask 1",
        "mana flask" => "Flask 2",
        "charm" => "Charm 1",
        _ => return None,
    })
}

fn parse(source: &str, html: &str) -> Result<Guide> {
    let doc = Html::parse_document(html);
    let heading = doc
        .select(&select("main h1"))
        .next()
        .context("This Vault page has no build title.")?;
    let title = text(heading);
    let header = heading
        .parent()
        .and_then(ElementRef::wrap)
        .context("Missing build header.")?;
    let ascendancy = header
        .select(&select("a[href*='/ascendancies/']"))
        .next()
        .map(text);
    let (build_attributes, spec_class) = header
        .select(&select(".data-chip"))
        .map(text)
        .find_map(|name| class_attributes(&name, ascendancy.as_deref(), None).ok())
        .context("This Vault guide does not identify a supported character class.")?;
    let article = doc
        .select(&select("main article.guide-prose"))
        .next()
        .context("The published page has no build guide.")?;
    let mut notes = source.to_owned();
    for block in article.select(&select("h2,h3,p,li")) {
        write!(notes, "\n\n{}", text(block))?;
    }
    let mut skill_groups = String::new();
    let mut items = Vec::new();
    let mut extra_items = Vec::new();
    let mut used = BTreeSet::new();
    for section in doc.select(&select("main section")) {
        let Some(header) = section.select(&select(":scope > h2")).next() else {
            continue;
        };
        let title = text(header).to_lowercase();
        if title.contains("skill links") || title == "skill setup" {
            for name in section.select(&select(".panel h3")) {
                let active = text(name);
                let supports = name
                    .parent()
                    .and_then(ElementRef::wrap)
                    .context("Missing skill group.")?;
                write!(skill_groups,"<Skill enabled=\"true\" mainActiveSkill=\"1\" label=\"{}\"><Gem enabled=\"true\" nameSpec=\"{}\"/>",escape(&active),escape(&active))?;
                for support in supports.select(&select(".data-chip")).map(text) {
                    write!(
                        skill_groups,
                        "<Gem enabled=\"true\" nameSpec=\"{}\"/>",
                        escape(&support)
                    )?;
                }
                skill_groups.push_str("</Skill>");
            }
        } else if title == "equipment slots" {
            notes.push_str("\n\nEquipment recommendations");
            for link in section.select(&select("a[href*='/items/']")) {
                let Some(name) = link.select(&select("h3")).next().map(text) else {
                    continue;
                };
                let label = link
                    .select(&select("p"))
                    .next()
                    .map(text)
                    .unwrap_or_default();
                write!(notes, "\n{label} — {name}")?;
                let Some(detail) = link.next_siblings().find_map(ElementRef::wrap) else {
                    continue;
                };
                let Some(base) = detail.select(&select("h3 + div > span")).nth(1).map(text) else {
                    write!(notes, "\n{}", text(detail))?;
                    continue;
                };
                let rarity = detail
                    .select(&select("p"))
                    .next()
                    .map(text)
                    .unwrap_or_default();
                let mut implicit = Vec::new();
                let mut explicit = Vec::new();
                for caption in detail.select(&select("p")) {
                    let Some(list) = caption
                        .next_siblings()
                        .find_map(ElementRef::wrap)
                        .filter(|el| el.value().name() == "ul")
                    else {
                        continue;
                    };
                    let lines: Vec<_> = list.select(&select("li")).map(text).collect();
                    if text(caption).to_lowercase().contains("implicit") {
                        implicit.extend(lines);
                    } else {
                        explicit.extend(lines);
                    }
                }
                let mut raw = if rarity.to_lowercase().contains("unique") {
                    format!("Rarity: UNIQUE\n{name}\n{base}")
                } else if name != base {
                    format!("Rarity: RARE\n{name}\n{base}")
                } else {
                    format!("Rarity: NORMAL\n{base}")
                };
                write!(raw, "\nImplicits: {}", implicit.len())?;
                for line in implicit.iter().chain(&explicit) {
                    write!(raw, "\n{line}")?;
                }
                let slot = item_slot(&label);
                if let Some(slot) = slot.filter(|s| used.insert(*s)) {
                    items.push((slot, raw));
                } else {
                    extra_items.push(raw);
                }
            }
        }
    }
    ensure!(
        !skill_groups.is_empty() || !items.is_empty() || !extra_items.is_empty(),
        "This Vault guide has no published skill or equipment setup."
    );
    // The article labels its passive-node links as routing recommendations.
    // Keep those names in Notes. They do not identify a connected, allocated tree.
    let stage = Stage {
        id: "guide".into(),
        name: title.clone(),
        build_attributes,
        spec: format!(" {spec_class} nodes=\"\"></Spec>"),
        skill_groups,
        items,
        extra_items,
        jewels: Vec::new(),
        notes: String::new(),
        has_build_data: true,
    };
    from_stages(&title, &notes, &[stage], 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keeps_competing_items_and_published_skills_without_allocating_suggested_passives() {
        let html = r#"<main><section><h1>Oracle guide</h1><span class="data-chip">Druid</span><a href="/ascendancies/oracle">Oracle</a></section>
        <article class="guide-prose"><h2>Routing</h2><p>Consider a <a href="/passives/choice-123">later notable</a>.</p></article>
        <section><h2>Main Skill Links and Build Evidence</h2><div class="panel"><h3>Spark</h3><span class="data-chip">Arcane Tempo</span></div></section>
        <section><h2>Equipment Slots</h2><div><a href="/items/a"><p>Boots</p><h3>Early boots</h3></a><span><p>unique item</p><h3>Early boots</h3><div><span>Boots</span><span>Rawhide Boots</span></div></span></div>
        <div><a href="/items/b"><p>Boots</p><h3>Later boots</h3></a><span><p>unique item</p><h3>Later boots</h3><div><span>Boots</span><span>Iron Greaves</span></div></span></div></section></main>"#;
        let guide = parse("https://www.poe2vault.com/builds/oracle", html).unwrap();
        let doc =
            crate::build::mobalytics::author::document(&guide.full_guide.unwrap().code).unwrap();
        assert_eq!(
            doc.get_child("Items")
                .unwrap()
                .children
                .iter()
                .filter_map(xmltree::XMLNode::as_element)
                .filter(|e| e.name == "Item")
                .count(),
            2
        );
        assert_eq!(
            doc.get_child("Tree")
                .unwrap()
                .get_child("Spec")
                .unwrap()
                .attributes["nodes"],
            ""
        );
        assert!(doc
            .get_child("Notes")
            .unwrap()
            .get_text()
            .unwrap()
            .contains("later notable"));
        assert!(doc
            .get_child("Skills")
            .unwrap()
            .get_child("SkillSet")
            .unwrap()
            .get_child("Skill")
            .is_some());
    }
}
