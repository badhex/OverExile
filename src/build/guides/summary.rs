//! A small, displayable description of a publisher revision. Resolve local XML
//! references here so renumbering an item does not look like an equipment change.
use serde::Serialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use xmltree::{Element, XMLNode};

#[derive(Default, Serialize)]
struct Stage {
    name: String,
    sections: Vec<&'static str>,
    nodes: BTreeSet<u32>,
    groups: Vec<Vec<String>>,
    slots: BTreeMap<String, String>,
}

fn children<'a>(parent: &'a Element, name: &'a str) -> impl Iterator<Item = &'a Element> {
    parent
        .children
        .iter()
        .filter_map(XMLNode::as_element)
        .filter(move |n| n.name == name)
}

fn attr<'a>(node: &'a Element, key: &str) -> &'a str {
    node.attributes
        .get(key)
        .map(|s| s.trim())
        .unwrap_or_default()
}

fn digest(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))
}

fn short(s: &str) -> Option<&str> {
    (s.len() <= 240).then_some(s)
}

fn stages(doc: &Element) -> Option<Vec<Stage>> {
    let mut stages = Vec::<Stage>::new();
    let mut items = BTreeMap::new();
    if let Some(equipment) = doc.get_child("Items") {
        for item in children(equipment, "Item") {
            let id = short(attr(item, "id"))?;
            if items.len() >= 4096 || items.insert(id, digest(item.get_text()?.trim())).is_some() {
                return None;
            }
        }
    }
    for (section, kind, direct) in [
        ("Tree", "Spec", ""),
        ("Skills", "SkillSet", "Skill"),
        ("Items", "ItemSet", "Slot"),
    ] {
        let Some(parent) = doc.get_child(section) else {
            continue;
        };
        // Old PoB files may keep slots and skill groups directly under the section.
        let flat = parent.get_child(direct).map(|_| parent);
        let mut seen = BTreeSet::new();
        for set in children(parent, kind).chain(flat) {
            let name = short(attr(set, "title"))?;
            if !seen.insert(name) {
                // Duplicate stage names have no reliable cross-revision pairing.
                return None;
            }
            let index = stages
                .iter()
                .position(|stage| stage.name == name)
                .unwrap_or(stages.len());
            if index == stages.len() {
                if index >= 64 {
                    return None;
                }
                stages.push(Stage {
                    name: name.to_owned(),
                    ..Stage::default()
                });
            }
            let stage = &mut stages[index];
            stage.sections.push(kind);
            match kind {
                "Spec" => {
                    for id in attr(set, "nodes")
                        .split(',')
                        .map(str::trim)
                        .filter(|id| !id.is_empty())
                    {
                        if stage.nodes.len() >= 1024 {
                            return None;
                        }
                        stage.nodes.insert(id.parse().ok()?);
                    }
                }
                "SkillSet" => {
                    for group in children(set, "Skill") {
                        if stage.groups.len() >= 96 {
                            return None;
                        }
                        let mut gems = Vec::new();
                        for gem in children(group, "Gem") {
                            if gems.len() >= 32 {
                                return None;
                            }
                            let label = ["nameSpec", "skillId", "gemId"]
                                .into_iter()
                                .map(|key| attr(gem, key))
                                .find(|v| !v.is_empty());
                            let Some(label) = label else { continue };
                            let mut display = short(label)?.to_string();
                            for (key, default, suffix) in [
                                ("level", "1", ""),
                                ("quality", "0", "%"),
                                ("enabled", "true", ""),
                            ] {
                                let v = short(attr(gem, key))?;
                                if !v.is_empty() && v != default {
                                    display += &format!(" ({v}{suffix})");
                                }
                            }
                            gems.push(display);
                        }
                        if !gems.is_empty() {
                            stage.groups.push(gems)
                        }
                    }
                    stage.groups.sort();
                }
                _ => {
                    for slot in children(set, "Slot") {
                        let id = attr(slot, "itemId");
                        if id.is_empty() || id == "0" {
                            continue;
                        }
                        let name = short(attr(slot, "name"))?;
                        if stage.slots.len() >= 96
                            || stage
                                .slots
                                .insert(name.into(), items.get(id)?.clone())
                                .is_some()
                        {
                            return None;
                        }
                    }
                }
            }
        }
    }
    Some(stages)
}

pub(super) fn describe(doc: &Element, title: &str, variant: &str) -> Value {
    let notes = ["Notes", "NotesMarkdown"].map(|tag| {
        doc.get_child(tag)
            .and_then(Element::get_text)
            .map(|s| digest(&s))
    });
    let mut result =
        json!({"version":1,"title":short(title),"variant":short(variant),"notes":notes});
    let data =
        stages(doc).filter(|data| serde_json::to_vec(data).is_ok_and(|s| s.len() <= 96 * 1024));
    result["stages"] = json!(data);
    result
}
