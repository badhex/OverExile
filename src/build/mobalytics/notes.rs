//! Collect the author’s shared article and the widgets owned by each published variant.
use super::*;

pub(super) struct Sections<'a> {
    widgets: BTreeMap<&'a str, &'a Value>,
    content: &'a [Value],
}

impl<'a> Sections<'a> {
    pub fn new(doc: &'a Value) -> Self {
        let content = list(&doc["content"]);
        let widgets = content
            .iter()
            .filter_map(|w| Some((text(&w["id"])?, w)))
            .collect();
        Self { widgets, content }
    }

    fn children(&self, metadata: &Value) -> Vec<&'a Value> {
        let mut result = Vec::new();
        let mut seen = BTreeSet::new();
        let mut pending: Vec<_> = list(&metadata["childrenIds"])
            .iter()
            .filter_map(text)
            .rev()
            .collect();
        while let Some(id) = pending.pop() {
            if let Some(&widget) = self.widgets.get(id) {
                if seen.insert(id) {
                    result.push(widget);
                    pending.extend(
                        list(&widget["data"]["childrenIds"])
                            .iter()
                            .filter_map(text)
                            .rev(),
                    );
                }
            }
        }
        result
    }

    pub fn shared(&self, doc: &Value, metadata: &BTreeMap<&str, &Value>, source: &str) -> String {
        let assigned: BTreeSet<_> = metadata
            .values()
            .flat_map(|v| self.children(v))
            .filter_map(|w| text(&w["id"]))
            .collect();
        let mut notes = source.to_owned();
        for w in self.content {
            if !text(&w["id"]).is_some_and(|id| assigned.contains(id)) {
                widget_notes(&mut notes, &w["data"]);
            }
        }
        if let Some(link) = text(&doc["data"]["pobCode"])
            .filter(|s| s.starts_with("https://") || s.starts_with("http://"))
        {
            section(&mut notes, "Author’s Path of Building link", link);
        }
        if let Some(filter) = text(&doc["data"]["lootFilter"]) {
            section(&mut notes, "Loot filter", filter);
        }
        notes
    }

    pub fn variant(&self, info: &Value, row: &Value) -> String {
        let mut notes = lexical_text(&info["description"]["value"]);
        for w in self.children(info) {
            widget_notes(&mut notes, &w["data"]);
        }
        let mut gear = Vec::new();
        for entry in list(&row["equipment"]["priorityList"]) {
            if entry["isExcluded"] == true {
                continue;
            }
            if let Some(name) = text(&entry["name"]).or_else(|| text(&entry["slug"])) {
                let mut detail = lexical_text(&entry["description"]);
                section(&mut detail, "", &lexical_text(&entry["notes"]["value"]));
                gear.push(if detail.is_empty() {
                    name.to_owned()
                } else {
                    format!("{name} — {detail}")
                });
            }
        }
        section(&mut notes, "Equipment priority", &gear.join("\n"));
        let mut gems = Vec::new();
        for gem in list(&row["skillGems"]["priorityGems"]) {
            if let Some(name) = text(&gem["name"]).or_else(|| text(&gem["gemSlug"])) {
                let mut line = name.to_owned();
                if let Some(parent) = text(&gem["parentActiveSkillGemSlug"]) {
                    write!(line, " ({parent})").unwrap();
                }
                let description = lexical_text(&gem["description"]);
                if !description.is_empty() {
                    write!(line, " — {description}").unwrap();
                }
                gems.push(line);
            }
        }
        section(&mut notes, "Gem priority", &gems.join("\n"));
        for (key, label) in [
            ("mainTree", "Passive priority"),
            ("ascendancyTree", "Ascendancy priority"),
        ] {
            let names: Vec<_> = list(&row["passiveTree"][key]["priorityList"])
                .iter()
                .filter_map(|n| {
                    let name = text(&n["name"]).or_else(|| text(&n["slug"]))?;
                    let detail = lexical_text(&n["description"]);
                    Some(if detail.is_empty() {
                        name.to_owned()
                    } else {
                        format!("{name} — {detail}")
                    })
                })
                .collect();
            section(&mut notes, label, &names.join("\n"));
        }
        for jewel in list(&row["passiveTree"]["jewels"]) {
            let Some(name) = text(&jewel["jewelSlug"]) else {
                continue;
            };
            let mut detail = name.to_owned();
            if let Ok(id) = node_id(&jewel["nodeSlug"]) {
                write!(detail, " (socket {id})").unwrap();
            }
            for field in ["prefixSlugs", "suffixSlugs"] {
                for roll in list(&jewel[field]).iter().filter_map(text) {
                    write!(detail, "\n{roll}").unwrap();
                }
            }
            section(&mut notes, "Recommended jewel", &detail);
        }
        if let Some(trees) = row["atlasTree"].as_object() {
            for (tree, body) in trees {
                let nodes: Vec<_> = list(&body["selectedSlugs"])
                    .iter()
                    .filter_map(text)
                    .collect();
                section(&mut notes, &format!("Atlas — {tree}"), &nodes.join(", "));
            }
        }
        notes
    }
}

fn widget_notes(notes: &mut String, data: &Value) {
    let mut parts = Vec::new();
    for field in [
        "subTitle",
        "equipmentSubtitle",
        "skillSubtitle",
        "passiveSubtitle",
        "atlasSubtitle",
        "richText",
        "legacyText",
        "equipmentNotes",
        "skillNotes",
        "passiveNotes",
        "atlasNotes",
        "strengths",
        "weaknesses",
        "videoUrl",
    ] {
        let value = &data[field];
        let body = lexical_text(value.get("value").unwrap_or(value));
        if !body.is_empty() {
            parts.push(match field {
                "strengths" => format!("Strengths\n{body}"),
                "weaknesses" => format!("Weaknesses\n{body}"),
                _ => body,
            });
        }
    }
    section(
        notes,
        title(&data["title"]).unwrap_or_default(),
        &parts.join("\n"),
    );
}

fn section(notes: &mut String, title: &str, body: &str) {
    let body = body.trim();
    if body.is_empty() {
        return;
    }
    if !notes.trim_end().is_empty() {
        notes.push_str("\n\n");
    }
    if !title.is_empty() {
        notes.push_str(title);
        notes.push('\n');
    }
    notes.push_str(body);
}
