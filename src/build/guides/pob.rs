use super::{Guide, Variant};
use crate::build::mobalytics::author;
use crate::game::Game;
use anyhow::Result;
use sha2::{Digest, Sha256};
use xmltree::XMLNode;

pub(super) fn from_code(
    game: Game,
    fallback_title: &str,
    code: &str,
    notes: &str,
) -> Result<Guide> {
    let mut root = author::document_for(game, code)?;
    let title = root
        .get_child("Build")
        .and_then(|b| b.attributes.get("buildName"))
        .filter(|n| !n.trim().is_empty())
        .map_or(fallback_title, String::as_str)
        .to_owned();
    if super::tracking_notes::bare_guide(game, notes) {
        // Keep a raw share's source with the live guide when constructing a linked export.
        super::tracking_notes::remove(game, &mut root);
        super::tracking_notes::prepend(game, &mut root, notes)?;
    } else {
        author::add_notes(&mut root, notes);
    }
    let full = Variant {
        id: None,
        name: title.clone(),
        code: author::write_code(&root)?,
    };
    // Match the site's native exact-name loadouts. Unrelated gear or gem sets
    // stay intact in the full export, including those with their own names.
    let tree = root.get_child("Tree");
    let active = tree
        .and_then(|t| t.attributes.get("activeSpec"))
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(1);
    let specs: Vec<_> = tree
        .into_iter()
        .flat_map(|t| t.children.iter().filter_map(XMLNode::as_element))
        .filter(|n| n.name == "Spec")
        .collect();
    let mut variants = Vec::new();
    let mut selected = 0;
    if specs.len() > 1 && specs.len() <= 64 {
        for (i, spec) in specs.iter().enumerate() {
            let Some(name) = spec
                .attributes
                .get("title")
                .filter(|v| !v.trim().is_empty())
            else {
                continue;
            };
            let mut one = root.clone();
            let tree = one.get_mut_child("Tree").unwrap();
            tree.children
                .retain(|e| e.as_element().is_none_or(|t| t.name != "Spec"));
            tree.children.push(XMLNode::Element((*spec).clone()));
            tree.attributes.insert("activeSpec".into(), "1".into());
            for (block, set, attribute) in [
                ("Items", "ItemSet", "activeItemSet"),
                ("Skills", "SkillSet", "activeSkillSet"),
                ("Config", "ConfigSet", "activeConfigSet"),
            ] {
                if let Some(section) = one.get_mut_child(block) {
                    let id = section
                        .children
                        .iter()
                        .filter_map(XMLNode::as_element)
                        .find(|s| s.name == set && s.attributes.get("title") == Some(name))
                        .and_then(|s| s.attributes.get("id"))
                        .cloned();
                    if let Some(id) = id {
                        section.children.retain(|n| {
                            n.as_element().is_none_or(|s| {
                                s.name != set || s.attributes.get("id") == Some(&id)
                            })
                        });
                        section.attributes.insert(attribute.into(), id);
                    }
                }
            }
            if i + 1 == active {
                selected = variants.len();
            }
            // A repeated title cannot distinguish author loadouts after a reorder.
            let id = if specs
                .iter()
                .filter(|s| s.attributes.get("title") == Some(name))
                .count()
                > 1
            {
                let mut hash = Sha256::new();
                spec.write(&mut hash)?;
                Some(format!("{:x}", hash.finalize()))
            } else {
                None
            };
            variants.push(Variant {
                id,
                name: name.clone(),
                code: author::write_code(&one)?,
            });
            // Large authors' builds can have many shared items. Keep the original
            // complete file usable if copying all of it per stage would exceed IPC.
            if variants.iter().map(|v| v.code.len()).sum::<usize>() > 2 * 1024 * 1024 {
                variants.clear();
                selected = 0;
                break;
            }
        }
    }
    if variants.is_empty() {
        variants.push(Variant {
            id: Some("pob:main".into()),
            name: title.clone(),
            code: full.code.clone(),
        });
    }
    Ok(Guide {
        title,
        variants,
        selected,
        full_guide: Some(full),
        full_guide_error: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identically_named_specs_keep_their_own_identity_after_a_reorder() {
        use super::super::GuideTarget;
        let read = |nodes: &[u32], notes: &str| {
            let specs = nodes
                .iter()
                .map(|n| format!(r#"<Spec title="Acts" nodes="{n}"/>"#))
                .collect::<String>();
            let xml = format!("<PathOfBuilding><Build/><Tree>{specs}</Tree></PathOfBuilding>");
            let doc = xmltree::Element::parse(xml.as_bytes()).unwrap();
            from_code(
                Game::Poe1,
                "Guide",
                &author::write_code(&doc).unwrap(),
                notes,
            )
            .unwrap()
        };
        let first = read(&[11, 22], "");
        let target = GuideTarget::Variant {
            id: first.variants[1].id.clone(),
            name: Some("Acts".into()),
        };
        let reordered = read(&[22, 11], "");
        assert_ne!(first.variants[0].id, first.variants[1].id);
        assert_eq!(
            target.resolve(&reordered).unwrap().1.code,
            first.variants[1].code
        );
        let edited = read(&[22, 11], "New guide notes.");
        assert_ne!(
            target.resolve(&edited).unwrap().1.code,
            first.variants[1].code
        );
        assert!(target.resolve(&read(&[11], "")).is_err());
    }

    #[test]
    fn imports_the_original_games_tree_gems_and_author_notes() {
        let xml = r#"<PathOfBuilding><Build targetVersion="3_0" className="Duelist" buildName="Lacerate starter"/>
          <Tree activeSpec="1"><Spec treeVersion="3_30" classId="4" nodes="123,456"/></Tree>
          <Skills><Skill label="Lacerate"><Gem nameSpec="Lacerate"/></Skill></Skills>
          <Notes>Level with axes.</Notes></PathOfBuilding>"#;
        let doc = xmltree::Element::parse(xml.as_bytes()).unwrap();
        let code = author::write_code(&doc).unwrap();
        let guide = from_code(Game::Poe1, "Untitled", &code, "Source guide").unwrap();
        assert_eq!(guide.title, "Lacerate starter");
        assert_eq!(guide.variants.len(), 1);
        let out = author::document_for(Game::Poe1, &guide.full_guide.unwrap().code).unwrap();
        assert_eq!(out.name, "PathOfBuilding");
        assert_eq!(
            out.get_child("Tree")
                .unwrap()
                .get_child("Spec")
                .unwrap()
                .attributes["nodes"],
            "123,456"
        );
        assert!(out
            .get_child("Skills")
            .unwrap()
            .get_child("Skill")
            .unwrap()
            .get_child("Gem")
            .is_some());
        assert_eq!(
            out.get_child("Notes").unwrap().get_text().unwrap(),
            "Level with axes.\n\nSource guide"
        );
        assert!(from_code(Game::Poe2, "Untitled", &code, "").is_err());
    }

    #[test]
    fn keeps_the_authors_complete_build_and_links_each_individual_loadout() {
        let fixture = include_str!("../../../tests/fixtures/full-guide.xml");
        let root = xmltree::Element::parse(fixture.as_bytes()).unwrap();
        let code = author::write_code(&root).unwrap();
        assert!(from_code(Game::Poe1, "Fallback", &code, "").is_err());
        let g = from_code(Game::Poe2, "Fallback", &code, "Source guide").unwrap();
        assert_eq!(g.title, "Campaign guide");
        assert_eq!(g.selected, 1);
        assert_eq!(
            g.variants
                .iter()
                .map(|v| v.name.as_str())
                .collect::<Vec<_>>(),
            ["Early Gear", "Late Gear"]
        );
        for (i, v) in g.variants.iter().enumerate() {
            let doc = author::document(&v.code).unwrap();
            for (parent, child) in [
                ("Tree", "Spec"),
                ("Items", "ItemSet"),
                ("Skills", "SkillSet"),
                ("Config", "ConfigSet"),
            ] {
                let sets: Vec<_> = doc
                    .get_child(parent)
                    .unwrap()
                    .children
                    .iter()
                    .filter_map(XMLNode::as_element)
                    .filter(|e| e.name == child)
                    .collect();
                assert_eq!(sets.len(), 1);
                assert_eq!(sets[0].attributes["title"], v.name);
            }
            assert_eq!(
                doc.get_child("Skills")
                    .unwrap()
                    .get_child("SkillSet")
                    .unwrap()
                    .get_child("Skill")
                    .unwrap()
                    .attributes["label"],
                ["Lightning Arrow", "Spark"][i]
            );
        }
        let doc = author::document(&g.full_guide.unwrap().code).unwrap();
        let notes = doc.get_child("Notes").unwrap().get_text().unwrap();
        assert!(notes.contains("Bright Stride") && notes.contains("Source guide"));
    }
}
