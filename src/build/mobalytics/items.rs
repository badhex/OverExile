//! Publish exactly the available base, modifiers, socketed runes and item properties.
use super::*;

fn properties(slot: &Value, item: &Value, raw: &mut String, extra: &mut Vec<String>) -> Result<()> {
    for stat in list(&item["stats"]) {
        let Some(name) = title(&stat["name"]) else {
            continue;
        };
        let value = text(&stat["value"]).unwrap_or_default();
        let property = match name {
            "Item Level" | "Armour" | "Energy Shield" | "Spirit" | "Quality" => Some(name),
            "Evasion Rating" => Some("Evasion"),
            _ => None,
        };
        if let Some((key, number)) = property.zip(
            value
                .trim_start_matches('+')
                .trim_end_matches('%')
                .parse::<u32>()
                .ok(),
        ) {
            writeln!(raw, "{key}: {number}")?;
        } else {
            extra.push(if value.is_empty() {
                name.to_owned()
            } else {
                format!("{name}: {value}")
            });
        }
    }
    for req in list(&item["requirements"]) {
        let Some(name) = title(&req["name"]) else {
            continue;
        };
        let value = text(&req["value"]).unwrap_or_default();
        if name.eq_ignore_ascii_case("level") && value.parse::<u32>().is_ok() {
            writeln!(raw, "LevelReq: {value}")?;
        }
        extra.push(format!("Requires {name} {value}"));
    }
    let runes: Vec<_> = list(&slot["runes"])
        .iter()
        .filter_map(|r| text(&r["slug"]))
        .map(|slug| {
            // Older published guides use game IDs for the four basic runes.
            match slug {
                "soulcore-runeenhance" => "Iron Rune".to_owned(),
                "soulcore-runelightning" => "Storm Rune".to_owned(),
                "soulcore-runefire" => "Desert Rune".to_owned(),
                "soulcore-runecold" => "Glacial Rune".to_owned(),
                other => {
                    if !other.ends_with("-rune") {
                        extra.push(format!("Socketed rune: {other}"));
                    }
                    display_slug(other)
                }
            }
        })
        .collect();
    if !runes.is_empty() {
        writeln!(raw, "Sockets: {}", vec!["S"; runes.len()].join(" "))?;
        for rune in runes {
            writeln!(raw, "Rune: {rune}")?;
        }
    }
    for (field, label) in [("prefixes", "Prefix"), ("suffixes", "Suffix")] {
        for affix in list(&item[field]) {
            if let Some(id) = text(&affix["slug"]) {
                let required = if affix["mustHave"] == true {
                    " (required)"
                } else {
                    ""
                };
                extra.push(format!("{label}: {id}{required}"));
            }
        }
    }
    for field in ["implicitDescriptions", "explicitDescriptions"] {
        for line in list(&item[field])
            .iter()
            .filter(|line| line["mustHave"] == true)
        {
            if let Some(description) = text(&line["description"]) {
                extra.push(format!("Required: {description}"));
            }
        }
    }
    if let Some(skill) =
        title(&slot["providedSkill"]["name"]).or_else(|| text(&slot["providedSkill"]["gemSlug"]))
    {
        extra.push(format!("Grants {skill}"));
    }
    if let Some(anoint) = text(&slot["anointment"]["slug"]) {
        extra.push(format!("Anointment: {}", display_slug(anoint)));
    }
    Ok(())
}

pub(super) fn read(
    equipment: &Value,
    notes: &mut String,
    bases: Option<&UniqueBases>,
) -> Result<Vec<(&'static str, String)>> {
    let mut items = Vec::new();
    // A publisher can order the flask widgets either way. PoB has fixed
    // slots for life (1) and mana (2), so a reversed pair loses both.
    let reversed_flasks = equipment["flask1"]["commonItem"]["itemClassSlug"] == "manaflask"
        && equipment["flask2"]["commonItem"]["itemClassSlug"] == "lifeflask";
    for &(path, slot_name) in SLOTS {
        let path = match (reversed_flasks, path) {
            (true, "/flask1") => "/flask2",
            (true, "/flask2") => "/flask1",
            _ => path,
        };
        let Some(slot) = equipment.pointer(path) else {
            continue;
        };
        let item = &slot["commonItem"];
        let Some(name) = title(&item["name"]) else {
            continue;
        };
        // Older guides can keep the previous base name alongside its current slug.
        let name = match (name, text(&item["slug"])) {
            ("Coral Circlet", Some("vermeil-circlet")) => "Vermeil Circlet",
            ("Gladiatoral Helm", Some("cassis-helm")) => "Cassis Helm",
            _ => name,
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
        let mut metadata = String::new();
        let mut extra = Vec::new();
        properties(slot, item, &mut metadata, &mut extra)?;
        let mut raw = if item["isUnique"] == true {
            let base = published_base(item).or_else(|| {
                let options = bases?.get(name)?;
                (options.len() == 1)
                    .then(|| options.first().cloned())
                    .flatten()
            });
            let Some(base) = base else {
                writeln!(notes, "\n{slot_name} — {name} (unique)")?;
                for line in implicit.iter().chain(&explicit) {
                    writeln!(notes, "{line}")?;
                }
                notes.push_str(&metadata);
                for line in extra {
                    writeln!(notes, "{line}")?;
                }
                continue;
            };
            format!("Rarity: UNIQUE\n{name}\n{base}\n")
        } else if explicit.is_empty() {
            format!("Rarity: NORMAL\n{name}\n")
        } else {
            // The guide publishes its rare base and rolls without a generated rare name.
            format!("Rarity: RARE\n{name}\n{name}\n")
        };
        raw.push_str(&metadata);
        writeln!(raw, "Implicits: {}", implicit.len())?;
        for line in implicit.iter().chain(&explicit) {
            writeln!(raw, "{line}")?;
        }
        if !extra.is_empty() {
            write!(notes, "\n\n{slot_name} — {name}\n{}", extra.join("\n"))?;
        }
        items.push((slot_name, raw.trim_end().to_owned()));
    }
    Ok(items)
}

pub(super) fn jewels(tree: &Value, extra_items: &mut Vec<String>) -> Result<Vec<(u32, String)>> {
    let mut items = Vec::new();
    for entry in list(&tree["jewels"]) {
        // The editor also publishes recommendations with an empty "node-" placeholder.
        // All recommendations and their original affix IDs appear in the variant's notes.
        let node = node_id(&entry["nodeSlug"]).ok();
        let Some(slug @ ("ruby" | "sapphire" | "emerald" | "diamond")) = text(&entry["jewelSlug"])
        else {
            continue;
        };
        let name = display_slug(slug);
        let mut raw = format!("Rarity: RARE\n{name}\n{name}\nCrafted: true\n");
        for (key, prefix) in [("prefixSlugs", "Prefix"), ("suffixSlugs", "Suffix")] {
            for id in list(&entry[key])
                .iter()
                .filter_map(text)
                .filter(|s| s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_'))
            {
                writeln!(raw, "{prefix}: {id}")?;
            }
        }
        raw.push_str("Implicits: 0");
        match node {
            Some(id) => items.push((id, raw)),
            None => extra_items.push(raw),
        }
    }
    Ok(items)
}
