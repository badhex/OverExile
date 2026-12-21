//! Preserve an author's PoB document, including configuration and stash items,
//! while adding the guide's own named loadouts to its native set containers.
use super::*;
use crate::game::Game;
use xmltree::{Element, EmitterConfig, XMLNode};

pub(crate) fn document(code: &str) -> Result<Element> {
    document_for(Game::Poe2, code)
}

pub(crate) fn document_for(game: Game, code: &str) -> Result<Element> {
    let code = code.trim();
    ensure!(
        code.len() <= MAX_CODES,
        "This build exceeds the 2 MiB compressed import limit."
    );
    let data = decode_base64(code).context("Choose a valid Path of Building export.")?;
    let mut xml = String::new();
    ZlibDecoder::new(data.as_slice())
        .take(MAX_BODY + 1)
        .read_to_string(&mut xml)?;
    ensure!(
        xml.len() <= MAX_BODY as usize && !xml.contains("<!DOCTYPE") && !xml.contains("<!ENTITY"),
        "Unsupported Path of Building document."
    );
    // xmltree constructs nested elements recursively. Check the bounded input
    // with the same streaming XML parser before allocating a mutable tree.
    let mut depth = 0usize;
    for event in xml::reader::EventReader::new(xml.as_bytes()) {
        match event? {
            xml::reader::XmlEvent::StartElement { .. } => {
                depth += 1;
                ensure!(depth <= 96, "The build contains deeply nested XML.");
            }
            xml::reader::XmlEvent::EndElement { .. } => depth -= 1,
            _ => {}
        }
    }
    // Whitespace between CDATA sections is authored text in Notes. xmltree's default
    // parser drops it along with markup indentation, which would join distinct paragraphs.
    let mut root = Element::parse_with_config(
        xml.as_bytes(),
        xmltree::ParserConfig::new()
            .ignore_comments(false)
            .whitespace_to_characters(true),
    )?;
    discard_indentation(&mut root);
    let expected_root = match game {
        Game::Poe1 => "PathOfBuilding",
        Game::Poe2 => "PathOfBuilding2",
    };
    ensure!(
        root.name == expected_root && root.get_child("Build").is_some(),
        "The selected planner requires a {game} Path of Building export."
    );
    Ok(root)
}

fn discard_indentation(element: &mut Element) {
    if !matches!(element.name.as_str(), "Notes" | "NotesMarkdown") {
        element.children.retain_mut(|node| match node {
            XMLNode::Text(s) => !s.bytes().all(|b| matches!(b, b' ' | b'\t' | b'\n' | b'\r')),
            XMLNode::Element(e) => {
                discard_indentation(e);
                true
            }
            _ => true,
        });
    }
}

fn children<'a>(root: &'a Element, name: &'a str) -> impl Iterator<Item = &'a Element> {
    root.children
        .iter()
        .filter_map(XMLNode::as_element)
        .filter(move |e| e.name == name)
}

fn child<'a>(root: &'a mut Element, name: &str) -> &'a mut Element {
    if root.get_child(name).is_none() {
        root.children.push(XMLNode::Element(Element::new(name)));
    }
    root.get_mut_child(name).unwrap()
}

pub(crate) fn write_code(root: &Element) -> Result<String> {
    let mut xml = Vec::new();
    root.write_with_config(
        &mut xml,
        EmitterConfig::new().write_document_declaration(false),
    )?;
    full_code(std::str::from_utf8(&xml)?)
}

pub(crate) fn add_notes(root: &mut Element, text: &str) {
    if text.trim().is_empty() {
        return;
    }
    let notes = child(root, "Notes");
    if notes.get_text().is_some_and(|s| !s.trim().is_empty()) {
        notes.children.push(XMLNode::Text("\n\n".into()));
    } else {
        // Empty PoB exports can contain indentation. Keep the guide URL on
        // the first line so source tracking recognizes it on the next save.
        notes
            .children
            .retain(|node| !matches!(node, XMLNode::Text(_) | XMLNode::CData(_)));
    }
    notes.children.push(XMLNode::Text(text.trim().to_owned()));
}

pub(crate) fn append_notes(code: &str, notes: &str) -> Result<String> {
    append_notes_for(Game::Poe2, code, notes)
}

pub(crate) fn append_notes_for(game: Game, code: &str, notes: &str) -> Result<String> {
    let mut root = document_for(game, code)?;
    add_notes(&mut root, notes);
    write_code(&root)
}

fn number(element: &Element, key: &str) -> usize {
    element
        .attributes
        .get(key)
        .and_then(|v| v.parse().ok())
        .unwrap_or(0)
}

fn offset(element: &mut Element, key: &str, delta: usize) -> Result<()> {
    if let Some(value) = element.attributes.get_mut(key) {
        let id = value
            .parse::<usize>()
            .context("Invalid PoB set or item reference.")?;
        if id != 0 {
            *value = id
                .checked_add(delta)
                .context("A PoB reference is too large.")?
                .to_string();
        }
    }
    Ok(())
}

/// Normalize legacy rows before the linked importer labels and offsets sets.
pub(crate) fn ensure_set(target: &mut Element, set: &str, allow_empty: bool) {
    if children(target, set).next().is_none() {
        let mut default = Element::new(set);
        if set != "Spec" {
            default.attributes.insert("id".into(), "1".into());
        }
        // Old PoB versions placed their active slots, gem groups and options
        // directly in the container. They belong to the author's original set.
        let legacy = match target.name.as_str() {
            "Items" => "Slot",
            "Skills" => "Skill",
            "Config" => "Input",
            _ => "",
        };
        let mut kept = Vec::new();
        for e in target.children.drain(..) {
            if e.as_element().is_some_and(|n| n.name == legacy) {
                default.children.push(e);
            } else {
                kept.push(e);
            }
        }
        target.children = kept;
        if allow_empty || !default.children.is_empty() {
            target.children.push(XMLNode::Element(default));
        }
    }
}

pub(crate) fn combine(code: &str, published: &str, base_label: &str) -> Result<String> {
    combine_for(Game::Poe2, code, published, base_label)
}

pub(crate) fn combine_for(
    game: Game,
    code: &str,
    published: &str,
    base_label: &str,
) -> Result<String> {
    let mut main = document_for(game, code)?;
    let guide = Element::parse(published.as_bytes())?;
    ensure!(
        guide.name == main.name,
        "Both linked builds must be for {game}."
    );
    if let Some(name) = guide
        .get_child("Build")
        .and_then(|b| b.attributes.get("buildName"))
    {
        child(&mut main, "Build")
            .attributes
            .insert("buildName".into(), name.clone());
    }
    let source_sets = [
        ("Tree", "Spec", "activeSpec"),
        ("Skills", "SkillSet", "activeSkillSet"),
        ("Items", "ItemSet", "activeItemSet"),
        ("Config", "ConfigSet", "activeConfigSet"),
    ];
    let one_loadout = source_sets.iter().all(|(section, set, _)| {
        main.get_child(*section)
            .is_none_or(|s| children(s, set).count() <= 1)
    });
    let reserved: BTreeSet<_> = guide
        .get_child("Tree")
        .into_iter()
        .flat_map(|tree| children(tree, "Spec"))
        .filter_map(|s| s.attributes.get("title"))
        .map(|s| s.to_lowercase())
        .collect();
    let mut main_name = base_label.to_owned();
    for number in 2.. {
        if !reserved.contains(&main_name.to_lowercase()) {
            break;
        }
        main_name = format!("{base_label} ({number})");
    }
    let max_item = main
        .get_child("Items")
        .into_iter()
        .flat_map(|s| children(s, "Item"))
        .map(|e| number(e, "id"))
        .max()
        .unwrap_or(0);
    for (section, set, active) in source_sets {
        let Some(add) = guide.get_child(section) else {
            continue;
        };
        let target = child(&mut main, section);
        // An author can supply a tree with no equipment, gems or options. Give
        // that loadout empty counterparts so it remains selectable as a whole.
        ensure_set(target, set, one_loadout);
        for existing in target
            .children
            .iter_mut()
            .filter_map(XMLNode::as_mut_element)
            .filter(|e| e.name == set)
        {
            if one_loadout {
                existing
                    .attributes
                    .insert("title".into(), main_name.clone());
            } else if let Some(label) = existing.attributes.get_mut("title") {
                if reserved.contains(&label.to_lowercase()) {
                    *label = format!("Author — {label}");
                }
            }
        }
        let shift = if set == "Spec" {
            children(target, set).count()
        } else {
            children(target, set)
                .map(|s| number(s, "id"))
                .max()
                .unwrap_or(0)
        };
        for entry in add.children.iter().filter_map(XMLNode::as_element) {
            let mut entry = entry.clone();
            match entry.name.as_str() {
                "Item" => offset(&mut entry, "id", max_item)?,
                "Spec" => {
                    if let Some(sockets) = entry.get_mut_child("Sockets") {
                        for socket in sockets
                            .children
                            .iter_mut()
                            .filter_map(XMLNode::as_mut_element)
                        {
                            offset(socket, "itemId", max_item)?;
                        }
                    }
                }
                "ItemSet" => {
                    offset(&mut entry, "id", shift)?;
                    for slot in entry
                        .children
                        .iter_mut()
                        .filter_map(XMLNode::as_mut_element)
                    {
                        offset(slot, "itemId", max_item)?;
                    }
                }
                "SkillSet" | "ConfigSet" => offset(&mut entry, "id", shift)?,
                _ => {}
            }
            target.children.push(XMLNode::Element(entry));
        }
        target.attributes.insert(
            active.into(),
            number(add, active)
                .checked_add(shift)
                .context("A PoB set index is too large.")?
                .to_string(),
        );
    }
    if let Some(text) = guide.get_child("Notes").and_then(Element::get_text) {
        add_notes(&mut main, &text);
    }
    write_code(&main)
}
