use super::{label, list, selector, Catalogue};
use scraper::ElementRef;
use serde_json::Value;
use std::fmt::Write;
use url::Url;

pub(super) fn paragraph(out: &mut String, text: &str) {
    if !text.trim().is_empty() {
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        out.push_str(text.trim());
    }
}

pub(super) fn section(out: &mut String, title: &str, body: &str) {
    if !body.trim().is_empty() {
        paragraph(out, &format!("{title}\n{}", body.trim()));
    }
}

pub(super) fn rich(v: &Value) -> String {
    fn visit(v: &Value, out: &mut String) {
        if let Some(text) = v.as_str() {
            out.push_str(text);
            return;
        }
        if let Some(root) = v.get("root") {
            visit(root, out);
            return;
        }
        if let Some(text) = v["text"].as_str() {
            out.push_str(text);
        }
        for child in list(&v["children"]) {
            visit(child, out)
        }
        if let Some(url) = v["url"]
            .as_str()
            .filter(|s| s.starts_with("https://") || s.starts_with("http://"))
        {
            if !out.ends_with(url) {
                let _ = write!(out, " ({url})");
            }
        }
        if matches!(
            v["type"].as_str(),
            Some("heading" | "linebreak" | "paragraph" | "listitem")
        ) && !out.ends_with('\n')
        {
            out.push('\n');
        }
    }
    let mut out = String::new();
    visit(v, &mut out);
    out.trim().to_owned()
}

pub(super) fn article(body: ElementRef<'_>, url: &Url) -> String {
    let mut out = String::new();
    for elem in body.select(&selector(
        "h1,h2,h3,h4,h5,h6,p,li,blockquote,figcaption,pre",
    )) {
        if elem
            .ancestors()
            .filter_map(ElementRef::wrap)
            .take_while(|n| *n != body)
            .any(|n| {
                matches!(
                    n.value().name(),
                    "p" | "li" | "blockquote" | "pre" | "nav" | "aside"
                )
            })
        {
            continue;
        }
        let words = elem.text().collect::<String>();
        let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
        if words.is_empty() {
            continue;
        }
        let mut line = words;
        for a in elem.select(&selector("a[href]")) {
            if let Some(target) = a
                .attr("href")
                .and_then(|s| url.join(s).ok())
                .filter(|u| matches!(u.scheme(), "http" | "https"))
            {
                if !line.contains(target.as_str()) {
                    let _ = write!(line, " ({target})");
                }
            }
        }
        for embed in elem.select(&selector("[data-poe2-profile]")) {
            if let Some(id) = embed
                .attr("data-poe2-profile")
                .filter(|id| super::token(id))
            {
                let target = format!("https://maxroll.gg/poe2/planner/{id}");
                if !line.contains(&target) {
                    let _ = write!(line, " ({target})");
                }
            }
        }
        paragraph(&mut out, &line);
    }
    out
}

pub(super) fn global(data: &Value) -> String {
    let mut out = String::new();
    if let Some(notes) = data["globalNotes"].as_object() {
        for (key, body) in notes {
            section(&mut out, key, &rich(body));
        }
    }
    for key in ["strengths", "weaknesses"] {
        let values = list(&data["strAndWeak"][key])
            .iter()
            .filter_map(label)
            .collect::<Vec<_>>()
            .join("\n");
        section(&mut out, key, &values);
    }
    if let Some(grouped) = data["noteLists"].as_object() {
        for (section_name, entries) in grouped {
            for entry in list(entries) {
                let title = label(&entry["title"]).unwrap_or(section_name);
                section(&mut out, title, &rich(&entry["text"]));
            }
        }
    }
    if let Some(video) = label(&data["showcaseVideo"]) {
        if video.len() == 11 && super::token(video) {
            section(&mut out, "Video", &format!("https://youtu.be/{video}"));
        } else {
            section(&mut out, "Video", video);
        }
    }
    if let Some(id) = label(&data["relatedBuild"]).filter(|s| super::token(s)) {
        section(
            &mut out,
            "Related build",
            &format!("https://maxroll.gg/poe2/planner/{id}"),
        );
    }
    out
}

fn read_values(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Array(a) => a
            .iter()
            .map(read_values)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(", "),
        Value::Object(o) if o.contains_key("root") => rich(value),
        Value::Object(o) => o
            .iter()
            .filter_map(|(k, v)| {
                let text = read_values(v);
                (!text.is_empty()).then(|| format!("{k}: {text}"))
            })
            .collect::<Vec<_>>()
            .join("\n"),
        v => v.to_string(),
    }
}

pub(super) fn for_profile(profile: &Value, game: &Catalogue) -> String {
    let mut out = String::new();
    if let Some(widgets) = profile["widgetNotes"].as_object() {
        for (key, body) in widgets {
            section(&mut out, key, &rich(body));
        }
    }
    fn group(g: &Value, game: &Catalogue) -> String {
        let gems = list(&g["gems"])
            .iter()
            .filter_map(|v| {
                let id = label(&v["id"])?;
                Some(game.name(id).unwrap_or(id))
            })
            .collect::<Vec<_>>()
            .join(" + ");
        [label(&g["text"]).unwrap_or(""), &gems]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" — ")
    }
    if let Some(priorities) = profile["skillPriorities"].as_object() {
        for (k, entries) in priorities {
            section(
                &mut out,
                &format!("{k} gem priority"),
                &list(entries)
                    .iter()
                    .map(|g| group(g, game))
                    .collect::<Vec<_>>()
                    .join("\n"),
            );
        }
    }
    for rotation in list(&profile["skillRotations"]) {
        let groups = list(&rotation["groups"])
            .iter()
            .map(|g| group(g, game))
            .collect::<Vec<_>>()
            .join("\n");
        section(
            &mut out,
            label(&rotation["name"]).unwrap_or("Skill rotation"),
            &groups,
        );
    }
    if let Some(level) = profile["buildMetadata"]["minLevel"].as_u64() {
        section(&mut out, "Minimum profile level", &level.to_string());
    }
    section(
        &mut out,
        "Profile notes",
        &rich(&profile["buildMetadata"]["notes"]),
    );
    paragraph(&mut out, &global(profile));
    if let Some(choices) = profile["questMods"].as_object() {
        let mut rewards = Vec::new();
        for (id, pick) in choices {
            let (name, options) = story_options(id);
            let choice = pick
                .as_u64()
                .and_then(|n| usize::try_from(n).ok())
                .and_then(|n| options.get(n));
            rewards.push(choice.map_or_else(
                || format!("{name} — choice {pick}"),
                |text| format!("{name} — {text}"),
            ));
        }
        section(&mut out, "Story rewards", &rewards.join("\n"));
    }
    section(
        &mut out,
        "Build ratings",
        &read_values(&profile["buildRating"]),
    );
    for (k, title) in [("atlas", "Atlas"), ("genesis", "Genesis")] {
        for tree in list(&profile[k]["variants"]) {
            let nodes = super::profile::allocation(&tree["history"]);
            if !nodes.is_empty() {
                let display = nodes
                    .keys()
                    .map(u32::to_string)
                    .collect::<Vec<_>>()
                    .join(", ");
                section(
                    &mut out,
                    &format!("{title} — {}", label(&tree["name"]).unwrap_or("Tree")),
                    &display,
                );
            }
            section(&mut out, title, &read_values(&tree["notes"]));
        }
    }
    out
}

pub(super) fn for_loadout(
    eq: &Value,
    skill: &Value,
    tree: &Value,
    game: &Catalogue,
    out: &mut String,
) {
    if let Some(rows) = eq["slotMetadata"].as_object() {
        for (slot, entry) in rows {
            section(out, slot, &rich(&entry["notes"]));
        }
    }
    if let Some(priority) = eq["priority"].as_object() {
        for (slot, groups) in priority {
            for k in ["required", "optional"] {
                let stats = list(&groups[k])
                    .iter()
                    .filter_map(|row| {
                        let id = label(&row["id"])?;
                        let stat = game.stat_label(id);
                        Some(match row["rank"].as_u64().filter(|&rank| rank > 0) {
                            Some(rank) => format!("{stat} (rank {rank})"),
                            None => stat,
                        })
                    })
                    .collect::<Vec<_>>();
                if !stats.is_empty() {
                    section(out, &format!("{slot} — {k} stats"), &stats.join(", "));
                }
            }
        }
    }
    for group in list(&skill["skills"]) {
        for gem in list(&group["gems"]) {
            if let Some(id) = label(&gem["id"]) {
                section(
                    out,
                    game.name(id).unwrap_or(id),
                    &rich(&gem["buildMetadata"]["notes"]),
                );
            }
        }
    }
    for (title, v) in [("Equipment", eq), ("Skills", skill), ("Passives", tree)] {
        if let Some(level) = v["buildMetadata"]["minLevel"].as_u64().filter(|v| *v > 0) {
            section(out, title, &format!("Minimum level {level}"));
        }
        section(out, title, &rich(&v["buildMetadata"]["notes"]));
    }
    section(out, "Tree notes", &read_values(&tree["notes"]));
}

// The source stores these published choices by index. Keep unfamiliar choices readable.
fn story_options(key: &str) -> (&str, &[&str]) {
    for (name,choices) in [
        ("Medallion", &["30% increased charm charges gained and +1 charm slot","30% increased charm duration and +1 charm slot"][..]),
        ("Venom Draught", &["25% increased stun threshold","30% increased elemental ailment threshold","25% increased mana regeneration rate"][..]),
        ("Tawhoa's Test", &["+5 Dexterity","+5% lightning resistance"][..]),
        ("Tasalio's Test", &["+5 Intelligence","+5% cold resistance"][..]),
        ("Ngamahu's Test", &["+5 Strength","+5% fire resistance"][..]),
        ("Goddess of Justice", &["30% increased life recovery from flasks","30% increased mana recovery from flasks"][..]),
        ("Great White One", &["30% increased armour, evasion and energy shield","15% of armour applies to elemental damage, deflection equal to 12% of evasion, and 12% faster start of energy shield recharge"][..]),
        ("Seven Pillars", &["+5% elemental resistances","3% increased movement speed","15% increased global defences","20% increased presence area","12% increased cooldown recovery rate","+5 to all attributes","5% increased experience gained"][..]),
    ]{if key.ends_with(name){return(name,choices)}}
    (key, &[])
}
