//! Write a PoB2 loadout from the matching tree, equipment, skill and config sets.
//! Solved Exile matches their titles and restores the four active set selectors together.
use super::*;

pub(crate) fn skill_weapon_set(set: u32) -> &'static str {
    match set {
        1 => r#"set1="true" set2="false""#,
        2 => r#"set1="false" set2="true""#,
        3 => r#"set1="false" set2="false" set3="true""#,
        _ => r#"set1="true" set2="true""#,
    }
}

#[derive(Debug)]
pub(crate) struct Stage {
    pub id: String,
    pub name: String,
    pub build_attributes: String,
    pub spec: String,
    pub skill_groups: String,
    pub items: Vec<(&'static str, String)>,
    pub extra_items: Vec<String>,
    pub jewels: Vec<(u32, String)>,
    pub notes: String,
    pub has_build_data: bool,
}

pub(super) fn build_xml(
    stages: &[Stage],
    selected: usize,
    display: &str,
    notes: &str,
) -> Result<String> {
    let active = selected + 1;
    let mut xml = format!("<PathOfBuilding2><Build targetVersion=\"0_1\" buildName=\"{}\" {}/><Tree activeSpec=\"{active}\">", escape(display), stages[selected].build_attributes);
    let mut item_ids = BTreeMap::<&str, usize>::new();
    let mut definitions = String::new();
    // Inventory items and tree jewels share one global item-ID namespace.
    for stage in stages {
        for raw in stage
            .items
            .iter()
            .map(|(_, raw)| raw)
            .chain(&stage.extra_items)
            .chain(stage.jewels.iter().map(|(_, raw)| raw))
        {
            let next = item_ids.len() + 1;
            if let std::collections::btree_map::Entry::Vacant(entry) = item_ids.entry(raw.as_str())
            {
                entry.insert(next);
                write!(definitions, "<Item id=\"{next}\">{}</Item>", escape(raw))?;
            }
        }
    }
    for stage in stages {
        let label = &stage.name;
        let spec = stage
            .spec
            .strip_suffix("</Spec>")
            .context("Incomplete passive tree set.")?;
        write!(xml, "<Spec title=\"{}\"{spec}", escape(label))?;
        if !stage.jewels.is_empty() {
            xml.push_str("<Sockets>");
            for (node, raw) in &stage.jewels {
                write!(
                    xml,
                    "<Socket nodeId=\"{node}\" itemId=\"{}\"/>",
                    item_ids[raw.as_str()]
                )?;
            }
            xml.push_str("</Sockets>");
        }
        xml.push_str("</Spec>");
    }
    write!(
        xml,
        "</Tree><Items activeItemSet=\"{active}\">{definitions}"
    )?;
    let mut sets = String::new();
    for (index, stage) in stages.iter().enumerate() {
        write!(
            sets,
            "<ItemSet id=\"{}\" title=\"{}\">",
            index + 1,
            escape(&stage.name)
        )?;
        for (slot, raw) in &stage.items {
            let id = item_ids[raw.as_str()];
            write!(sets, "<Slot name=\"{slot}\" itemId=\"{id}\"/>")?;
        }
        sets.push_str("</ItemSet>");
    }
    write!(xml, "{sets}</Items><Skills activeSkillSet=\"{active}\">")?;
    for (index, stage) in stages.iter().enumerate() {
        write!(
            xml,
            "<SkillSet id=\"{}\" title=\"{}\">{}</SkillSet>",
            index + 1,
            escape(&stage.name),
            stage.skill_groups
        )?;
    }
    write!(xml, "</Skills><Config activeConfigSet=\"{active}\">")?;
    for (index, stage) in stages.iter().enumerate() {
        write!(
            xml,
            "<ConfigSet id=\"{}\" title=\"{}\"/>",
            index + 1,
            escape(&stage.name)
        )?;
    }
    write!(
        xml,
        "</Config><Notes>{}</Notes></PathOfBuilding2>",
        escape(notes.trim())
    )?;
    Ok(xml)
}

pub(crate) fn from_stages(
    title: &str,
    shared_notes: &str,
    stages: &[Stage],
    selected: usize,
) -> Result<Guide> {
    from_stages_with_author(title, shared_notes, stages, selected, None)
}

pub(super) fn from_stages_with_author(
    name: &str,
    shared_notes: &str,
    stages: &[Stage],
    selected: usize,
    authored: Option<&str>,
) -> Result<Guide> {
    ensure!(
        !stages.is_empty() && selected < stages.len() && stages.len() <= MAX_VARIANTS,
        "The guide has no selectable stage or too many variants."
    );
    let author_single = authored.filter(|_| stages.len() == 1);
    let mut variants = Vec::new();
    let mut single_selected = 0;
    let mut total = 0;
    let any_build_data = stages.iter().any(|s| s.has_build_data);
    for (index, stage) in stages.iter().enumerate() {
        if !stage.has_build_data && any_build_data && author_single.is_none() {
            continue;
        }
        let display = if stages.len() == 1 || name == stage.name {
            name.to_owned()
        } else {
            format!("{name} — {}", stage.name)
        };
        let code = if let Some(author) = author_single {
            author.to_owned()
        } else {
            let prose = format!("{shared_notes}\n\n{}", stage.notes);
            let xml = build_xml(std::slice::from_ref(stage), 0, &display, &prose)?;
            match compress(&xml) {
                Ok(code) if total + code.len() + stage.name.len() <= MAX_CODES => code,
                _ => {
                    // A single-stage file repeats the shared article. Keep its core
                    // build when the full text would put its export over the budget.
                    let end = prose
                        .char_indices()
                        .nth(8192)
                        .map(|(index, _)| index)
                        .unwrap_or(prose.len());
                    let shorter = format!(
                        "{}\n\nFurther notes are in the published guide.",
                        &prose[..end]
                    );
                    compress(&build_xml(
                        std::slice::from_ref(stage),
                        0,
                        &display,
                        &shorter,
                    )?)?
                }
            }
        };
        total += code.len() + stage.name.len();
        ensure!(
            total <= MAX_CODES,
            "This guide has too much build data to import."
        );
        if index == selected {
            single_selected = variants.len();
        }
        variants.push(Variant {
            id: Some(stage.id.clone()),
            name: stage.name.clone(),
            code,
        });
    }
    let mut full_notes = shared_notes.to_owned();
    for stage in stages {
        if !stage.notes.trim().is_empty() {
            write!(full_notes, "\n\n{}\n{}", stage.name, stage.notes.trim())?;
        }
    }
    let full = build_xml(stages, selected, name, &full_notes).and_then(|xml| match authored {
        Some(code) => author::combine(code, &xml, "Author’s main build"),
        None => full_code(&xml),
    });
    Ok(make_guide(name, full, variants, single_selected))
}
