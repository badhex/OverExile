use super::{escape, label, list, notes, Catalogue, Planner, Stage, MAX_STAGES};
use crate::build::mobalytics::class_attributes;
use anyhow::{ensure, Context, Result};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

pub(super) struct Part {
    pub(super) stages: Vec<Stage>,
    pub(super) selected: usize,
    pub(super) notes: String,
}

pub(super) fn stages(
    planner: &Planner,
    game: &Catalogue,
    requested: Option<&str>,
    prefix: Option<&str>,
) -> Result<Part> {
    let data: Value = serde_json::from_str(&planner.data)?;
    let profiles = if let Some(profiles) = data["profiles"].as_array() {
        profiles.as_slice()
    } else if data["planner"].is_object() {
        std::slice::from_ref(&data["planner"])
    } else {
        anyhow::bail!("Maxroll did not publish any character profiles.")
    };
    ensure!(
        !profiles.is_empty() && profiles.len() <= MAX_STAGES,
        "The Maxroll planner has no profiles or too many profiles."
    );
    let active = if let Some(id) = requested {
        profiles
            .iter()
            .position(|p| p["id"] == id)
            .context("The selected Maxroll variant was not found.")?
    } else {
        data["activeProfile"]
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .filter(|n| profiles.get(*n).is_some_and(|p| p["hidden"] != true))
            .or_else(|| profiles.iter().position(|p| p["hidden"] != true))
            .context("Maxroll has no visible character profiles.")?
    };
    let mut stages = Vec::new();
    let mut selected = 0;
    for (i, profile) in profiles.iter().enumerate() {
        // The public viewer hides draft profiles unless the share URL selects one by ID.
        if profile["hidden"] == true && i != active {
            continue;
        }
        if i == active {
            selected = stages.len();
        }
        let profile_name = label(&profile["name"]).unwrap_or(&planner.name);
        let name = prefix.map_or_else(
            || profile_name.to_owned(),
            |base| format!("{base} — {profile_name}"),
        );
        let widgets = [
            list(&profile["equipment"]["variants"]),
            list(&profile["skills"]["steps"]),
            list(&profile["passives"]["variants"]),
        ];
        let mut active = [0; 3];
        for (i, value) in [
            &profile["equipment"]["active"],
            &profile["skills"]["step"],
            &profile["passives"]["active"],
        ]
        .iter()
        .enumerate()
        {
            active[i] = value
                .as_u64()
                .and_then(|v| usize::try_from(v).ok())
                .filter(|v| *v < widgets[i].len())
                .unwrap_or(0);
        }
        let mut sets = vec![(name.clone(), active)];
        let mut other_names = Vec::<(String, [usize; 3])>::new();
        for (k, widget) in widgets.iter().enumerate() {
            ensure!(
                widget.len() <= MAX_STAGES,
                "The Maxroll profile contains too many steps."
            );
            for (n, choice) in widget.iter().enumerate() {
                if n == active[k] {
                    continue;
                }
                let title = label(&choice["name"])
                    .map(str::to_owned)
                    .unwrap_or_else(|| format!("{} {}", ["Equipment", "Skills", "Tree"][k], n + 1));
                if let Some((_, indices)) = other_names
                    .iter_mut()
                    .find(|(s, idx)| s.eq_ignore_ascii_case(&title) && idx[k] == active[k])
                {
                    indices[k] = n;
                } else {
                    let mut indices = active;
                    indices[k] = n;
                    other_names.push((title, indices));
                }
            }
        }
        sets.extend(
            other_names
                .into_iter()
                .map(|(sub, indices)| (format!("{name} — {sub}"), indices)),
        );
        ensure!(
            stages.len() + sets.len() <= MAX_STAGES,
            "This Maxroll guide has too many named loadouts."
        );
        let profile_notes = notes::for_profile(profile, game);
        let profile_id = super::super::member_id(profile, profiles, |p| label(&p["name"]));
        for (title, indices) in sets {
            let [eq, skill, tree] =
                std::array::from_fn(|k| widgets[k].get(indices[k]).unwrap_or(&Value::Null));
            // The profile's main loadout follows its active selections. Other loadouts
            // follow their named or published widget choices, independent of their order.
            let choices: [String; 3] = std::array::from_fn(|k| {
                if indices[k] == active[k] {
                    String::new()
                } else {
                    super::super::member_id(&widgets[k][indices[k]], widgets[k], |c| {
                        label(&c["name"])
                    })
                }
            });
            let id =
                super::super::variant_id(&[&profile_id, &choices[0], &choices[1], &choices[2]]);
            let stage = stage(
                &id,
                title,
                game,
                &data["items"],
                profile,
                eq,
                skill,
                tree,
                &profile_notes,
            )?;
            stages.push(stage);
        }
    }
    // The planner shares one item pool between its named profiles. Preserve authored stash
    // items that no equipment or jewel slot references once on the selected profile.
    if let Some(pool) = data["items"].as_object() {
        let mut assigned = BTreeSet::new();
        for p in profiles {
            for (section, field) in [("equipment", "items"), ("passives", "jewels")] {
                for choice in list(&p[section]["variants"]) {
                    if let Some(slots) = choice[field].as_object() {
                        for key in slots.values() {
                            if let Some(n) = number(key) {
                                assigned.insert(n.to_string());
                            }
                        }
                    }
                }
            }
        }
        let active = &mut stages[selected];
        for (_, item) in pool.iter().filter(|(id, _)| !assigned.contains(*id)) {
            if let Some(raw) = raw_item(item, game, &mut active.notes) {
                active.extra_items.push(raw);
            }
        }
    }
    Ok(Part {
        stages,
        selected,
        notes: notes::global(&data),
    })
}

fn number(v: &Value) -> Option<u32> {
    v.as_u64()
        .and_then(|x| u32::try_from(x).ok())
        .or_else(|| v.as_str()?.parse::<u32>().ok())
}

pub(super) fn allocation(history: &Value) -> BTreeMap<u32, u8> {
    fn add(v: &Value, nodes: &mut BTreeMap<u32, u8>) {
        if let Some(list) = v.as_array() {
            for ent in list {
                add(ent, nodes)
            }
            return;
        }
        if let Some(id) = number(v).or_else(|| number(&v["id"])) {
            let set = number(&v["set"]).filter(|&n| n == 1 || n == 2).unwrap_or(0) as u8;
            nodes.insert(id, set);
        } else {
            if let Some(added) = v.get("add") {
                add(added, nodes);
            }
            for entry in super::list(&v["remove"]) {
                if let Some(id) = number(entry).or_else(|| number(&entry["id"])) {
                    nodes.remove(&id);
                }
            }
        }
    }
    let mut nodes = BTreeMap::new();
    add(history, &mut nodes);
    nodes
}

fn ids(values: impl Iterator<Item = u32>) -> String {
    values.map(|v| v.to_string()).collect::<Vec<_>>().join(",")
}

#[allow(clippy::too_many_arguments)]
fn stage(
    id: &str,
    name: String,
    game: &Catalogue,
    items: &Value,
    profile: &Value,
    eq: &Value,
    skill: &Value,
    tree: &Value,
    common_notes: &str,
) -> Result<Stage> {
    let mut notes = common_notes.to_owned();
    notes::for_loadout(eq, skill, tree, game, &mut notes);
    let character = &game.characters[label(&profile["class"]).unwrap_or_default()];
    let class = label(&character["name"])
        .context("Maxroll did not publish a recognized character class.")?;
    // Planner profiles carry the game's stable ascendancy ID. Display names
    // in Maxroll's shared catalogue can still be pre-release placeholders.
    let asc = label(&profile["ascendancy"]).and_then(|id| {
        let name = label(&character["ascendancies"][id]["name"])?;
        Some(if name.starts_with("[DNT-") { id } else { name })
    });
    // These are Maxroll's planner version identifiers, not game minor versions.
    let tree_version = match number(&profile["version"]) {
        Some(400) => Some((0, 1)),
        Some(401) => Some((0, 2)),
        Some(402) => Some((0, 3)),
        Some(403) => Some((0, 4)),
        Some(404) => Some((0, 5)),
        Some(405 | 1001) => Some((1, 0)),
        _ => None,
    };
    let (mut build_attributes, spec_class) = class_attributes(class, asc, tree_version)?;
    if let Some(level) = number(&profile["level"]).filter(|l| (1..=100).contains(l)) {
        write!(build_attributes, " level=\"{level}\"")?;
    }
    let nodes = allocation(&tree["history"]);
    let mut spec = format!(" {spec_class} nodes=\"{}\"", ids(nodes.keys().copied()));
    if let Some((major, minor)) = tree_version {
        write!(spec, " treeVersion=\"{major}_{minor}\"")?;
    }
    spec.push('>');
    for set in [1, 2] {
        let nodes = ids(nodes
            .iter()
            .filter_map(|(&id, v)| (*v == set).then_some(id)));
        if !nodes.is_empty() {
            write!(spec, "<WeaponSet{set} nodes=\"{nodes}\"/>")?;
        }
    }
    if let Some(attrs) = tree["attributes"].as_object() {
        let mut attrs_by_stat = [BTreeSet::new(), BTreeSet::new(), BTreeSet::new()];
        for (node, attr) in attrs {
            if let (Ok(node), Some(stat)) = (node.parse::<u32>(), number(attr)) {
                if nodes.contains_key(&node) && stat <= 2 {
                    attrs_by_stat[stat as usize].insert(node);
                }
            }
        }
        if attrs_by_stat.iter().any(|s| !s.is_empty()) {
            spec.push_str("<Overrides><AttributeOverride");
            for (k, label) in ["str", "dex", "int"].iter().enumerate() {
                if !attrs_by_stat[k].is_empty() {
                    write!(
                        spec,
                        " {label}Nodes=\"{}\"",
                        ids(attrs_by_stat[k].iter().copied())
                    )?;
                }
            }
            spec.push_str("/></Overrides>");
        }
    }
    spec.push_str("</Spec>");
    let mut equipment = Vec::new();
    for &(mr, pob) in SLOTS {
        if let Some(item) = resolve(items, &eq["items"][mr]) {
            if let Some(raw) = raw_item(item, game, &mut notes) {
                equipment.push((pob, raw));
            }
        }
    }
    let mut jewels = Vec::new();
    if let Some(rows) = tree["jewels"].as_object() {
        for (node, key) in rows {
            if let (Ok(node), Some(item)) = (node.parse::<u32>(), resolve(items, key)) {
                if let Some(raw) = raw_item(item, game, &mut notes) {
                    jewels.push((node, raw));
                }
            }
        }
    }
    let mut skill_groups = String::new();
    for group in list(&skill["skills"]) {
        let mut gems = String::new();
        let mut group_name = None;
        for gem in list(&group["gems"]) {
            let Some(id) = label(&gem["id"]) else {
                continue;
            };
            let Some(display) = super::super::supports::name_for_id(id).or_else(|| game.name(id))
            else {
                notes::section(&mut notes, "Unresolved gem", id);
                continue;
            };
            group_name.get_or_insert(display);
            write!(
                gems,
                "<Gem enabled=\"true\" nameSpec=\"{}\"",
                escape(display)
            )?;
            for k in ["level", "quality"] {
                if let Some(n) = number(&gem[k]).filter(|v| *v <= 100) {
                    write!(gems, " {k}=\"{n}\"")?;
                }
            }
            if gem["corrupted"] == true {
                gems.push_str(" corrupted=\"true\"");
            }
            gems.push_str("/>");
        }
        if let Some(name) = group_name {
            write!(
                skill_groups,
                "<Skill enabled=\"true\" mainActiveSkill=\"1\" label=\"{}\">{gems}</Skill>",
                escape(name)
            )?;
        }
    }
    let has_build_data = !nodes.is_empty()
        || !equipment.is_empty()
        || !skill_groups.is_empty()
        || !jewels.is_empty();
    Ok(Stage {
        id: id.into(),
        name,
        build_attributes,
        spec,
        items: equipment,
        skill_groups,
        notes,
        jewels,
        extra_items: Vec::new(),
        has_build_data,
    })
}

const SLOTS: &[(&str, &str)] = &[
    ("Weapon", "Weapon 1"),
    ("Offhand", "Weapon 2"),
    ("Weapon2", "Weapon 1 Swap"),
    ("Offhand2", "Weapon 2 Swap"),
    ("Helm", "Helmet"),
    ("BodyArmour", "Body Armour"),
    ("Gloves", "Gloves"),
    ("Boots", "Boots"),
    ("Amulet", "Amulet"),
    ("Belt", "Belt"),
    ("Ring", "Ring 1"),
    ("Ring2", "Ring 2"),
    ("Ring3", "Ring 3"),
    ("Flask1", "Flask 1"),
    ("Flask2", "Flask 2"),
    ("Charm1", "Charm 1"),
    ("Charm2", "Charm 2"),
    ("Charm3", "Charm 3"),
];

fn resolve<'a>(items: &'a Value, key: &Value) -> Option<&'a Value> {
    if let Some(id) = key.as_str() {
        return items.get(id);
    }
    items.get(key.as_u64()?.to_string())
}

fn raw_item(item: &Value, game: &Catalogue, notes: &mut String) -> Option<String> {
    let id = label(&item["base"])?;
    let Some(base) = game.name(id) else {
        notes::section(
            notes,
            "Unresolved equipment",
            &format!("{} ({id})", label(&item["name"]).unwrap_or("Item")),
        );
        return None;
    };
    let rarity = label(&item["rarity"]).unwrap_or("normal");
    let name = label(&item["name"]);
    let mut lines = vec![format!("Rarity: {}", rarity.to_ascii_uppercase())];
    if matches!(rarity, "rare" | "unique") {
        lines.push(name.unwrap_or(base).to_owned());
    }
    lines.push(base.to_owned());
    if let Some(level) = number(&item["ilvl"]) {
        lines.push(format!("Item Level: {level}"));
    }
    if let Some(q) = number(&item["quality"]).filter(|n| *n > 0) {
        lines.push(format!("Quality: +{q}%"));
    }
    if let Some(radius) = game.radius(&item["stats"]["explicit"]["local_jewel_effect_base_radius"])
    {
        lines.push(format!("Radius: {radius}"));
    }
    let mut sockets = Vec::new();
    for entry in list(&item["sockets"]) {
        let id = entry.as_str().unwrap_or_default();
        let display = game.name(id).unwrap_or(id);
        if game
            .item_class(id)
            .is_some_and(|class| class.ends_with("Skill Gem"))
        {
            notes::section(
                notes,
                name.unwrap_or(base),
                &format!("Granted skill: {display}"),
            );
        } else {
            sockets.push(if display.is_empty() { "None" } else { display });
        }
    }
    for rune in &sockets {
        lines.push(format!("Rune: {rune}"));
    }
    if !sockets.is_empty() {
        lines.push(format!("Sockets: {}", vec!["J"; sockets.len()].join(" ")));
    }
    let mut unresolved = Vec::new();
    let mut implicit = Vec::new();
    let mut explicit = Vec::new();
    for k in [
        "rune",
        "enchant",
        "implicit",
        "explicit",
        "fractured",
        "crafted",
    ] {
        let (mut translated, mut other) = game.stat_lines(&item["stats"][k]);
        if k == "explicit"
            && game
                .radius(&item["stats"][k]["local_jewel_effect_base_radius"])
                .is_some()
        {
            other.retain(|s| !s.starts_with("local_jewel_effect_base_radius:"));
        }
        for extra in list(&item["importText"][k]).iter().filter_map(label) {
            if !translated
                .iter()
                .any(|line| line.lines().any(|part| part == extra))
            {
                translated.push(extra.to_owned());
            }
        }
        unresolved.extend(other);
        let target = if matches!(k, "rune" | "enchant" | "implicit") {
            &mut implicit
        } else {
            &mut explicit
        };
        for line in translated {
            target.push(if matches!(k, "explicit" | "implicit") {
                line
            } else {
                format!("{{{k}}}{line}")
            });
        }
    }
    lines.push(format!("Implicits: {}", implicit.len()));
    lines.extend(implicit);
    lines.extend(explicit);
    if !unresolved.is_empty() {
        notes::section(
            notes,
            &format!("{} — additional published stats", name.unwrap_or(base)),
            &unresolved.join("\n"),
        );
    }
    notes::section(
        notes,
        name.unwrap_or(base),
        &notes::rich(&item["buildMetadata"]["notes"]),
    );
    if number(&item["flags"]).is_some_and(|f| f & 1 != 0) {
        lines.push("Corrupted".into());
    }
    Some(lines.join("\n"))
}

#[cfg(test)]
mod tracking_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn named_widget_steps_keep_their_identity_when_reordered_or_edited() {
        let catalog = Catalogue::new(
            &json!({"characters":{"Caster":{"name":"Witch"}},"items":{"staff":{"name":"Staff"}},
            "translations":[{"name":"global","data":[{"ids":["mana"]}]}]})
            .to_string(),
        )
        .unwrap();
        let read = |choices| {
            let data = json!({"profiles":[{"id":"profile-A","name":"Campaign","class":"Caster","passives":{"active":0,"variants":choices}}]});
            stages(
                &Planner {
                    name: "Guide".into(),
                    data: data.to_string(),
                },
                &catalog,
                None,
                None,
            )
            .unwrap()
            .stages
        };
        let main = json!({"name":"Start","history":[1]});
        let acts = json!({"name":"Acts","history":[2]});
        let maps = json!({"name":"Maps","history":[3]});
        let before = read(vec![main.clone(), acts, maps.clone()]);
        let after = read(vec![main, maps, json!({"name":"Acts","history":[2,4]})]);
        assert_eq!(before[0].id, after[0].id);
        assert_eq!(before[1].id, after[2].id);
        assert_eq!(before[2].id, after[1].id);
        assert_ne!(before[1].id, before[2].id);
        assert_ne!(before[1].spec, after[2].spec);
    }
}
