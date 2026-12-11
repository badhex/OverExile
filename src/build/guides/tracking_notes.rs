use super::{is_shared_pob, linked, mobalytics, raiddex, slug, source, vault};
use crate::game::Game;
use anyhow::{ensure, Context, Result};
use url::Url;
use xmltree::{Element, XMLNode};

pub(super) fn bare_guide(game: Game, value: &str) -> bool {
    if value.len() > 4096
        || !value
            .get(..8)
            .is_some_and(|s| s.eq_ignore_ascii_case("https://"))
        || value.chars().any(|c| {
            c.is_whitespace()
                || c.is_control()
                || matches!(c, '\\' | '"' | '<' | '>' | '\u{fffe}' | '\u{ffff}')
        })
    {
        return false;
    }
    let Ok(url) = Url::parse(value) else {
        return false;
    };
    let Ok(publisher) = source(game, &url) else {
        return false;
    };
    match publisher.id {
        "mobalytics" => mobalytics::is_guide_url(value),
        "pobb" | "ninja" => is_shared_pob(game, &url),
        "maxroll" => {
            let path: Vec<_> = url.path().trim_matches('/').split('/').collect();
            matches!(path.as_slice(), ["poe2", "planner" | "build-guides", id] if slug(id) && !matches!(*id, "maxroll-builds" | "community" | "community-builds"))
                || is_shared_pob(game, &url)
        }
        "vault" => vault::detail_url(&url),
        "raid" => raiddex::detail_url(&url),
        "poevault" | "poebuilds" => linked::detail_url(game, publisher.id, &url),
        _ => false,
    }
}

fn prefix_len(game: Game, notes: &str) -> usize {
    let (first, rest) = notes.split_once('\n').unwrap_or((notes, ""));
    if !bare_guide(game, first.strip_suffix('\r').unwrap_or(first)) {
        return 0;
    }
    let separator = if rest.starts_with("\r\n") {
        2
    } else {
        usize::from(rest.starts_with('\n'))
    };
    notes.len() - rest.len() + separator
}

fn notes_element(element: &Element) -> bool {
    matches!(element.name.as_str(), "Notes" | "NotesMarkdown")
}

fn set_body(notes: &mut Element, body: String) {
    // Solved Exile's PoE2 editor reads the last direct Text child. Consolidate
    // all original text and CDATA so earlier paragraphs reach the editor too.
    let text_node = |node: &XMLNode| matches!(node, XMLNode::Text(_) | XMLNode::CData(_));
    let index = notes.children.iter().position(text_node).unwrap_or(0);
    notes.children.retain(|node| !text_node(node));
    if !body.is_empty() {
        let node = if notes.name == "NotesMarkdown" {
            XMLNode::CData(body)
        } else {
            XMLNode::Text(body)
        };
        notes.children.insert(index, node);
    }
}

pub(super) fn remove(game: Game, root: &mut Element) {
    root.children.retain_mut(|node| {
        let Some(notes) = node.as_mut_element().filter(|n| notes_element(n)) else {
            return true;
        };
        let body = notes.get_text().unwrap_or_default();
        let body = body[prefix_len(game, &body)..].to_owned();
        set_body(notes, body);
        notes.name != "Notes" || !notes.children.is_empty() || !notes.attributes.is_empty()
    });
    if root.get_child("Notes").is_none() {
        if let Some(markdown) = root.get_child("NotesMarkdown").and_then(Element::get_text) {
            // Keep Markdown-only documents readable in planners that display just PoB Notes.
            let mut plain = Element::new("Notes");
            set_body(&mut plain, markdown.into_owned());
            root.children.push(XMLNode::Element(plain));
        }
    }
}

pub(super) fn prepend(game: Game, root: &mut Element, input: &str) -> Result<()> {
    let input = input.trim();
    let url = if bare_guide(game, input) {
        input.to_owned()
    } else {
        // Browsers accept spaces in a query. Write their URL-encoded equivalent
        // so the entire first line remains a single usable link.
        let url = Url::parse(input).context("Invalid guide URL in build Notes.")?;
        ensure!(
            bare_guide(game, url.as_str()),
            "The guide source cannot be written to the build's Notes."
        );
        url.to_string()
    };
    if root.get_child("Notes").is_none() {
        root.children.push(XMLNode::Element(Element::new("Notes")));
    }
    let prefix = format!("{url}\n\n");
    for notes in root
        .children
        .iter_mut()
        .filter_map(XMLNode::as_mut_element)
        .filter(|n| notes_element(n))
    {
        let text = notes.children.iter_mut().find_map(|n| match n {
            XMLNode::Text(value) | XMLNode::CData(value) => Some(value),
            _ => None,
        });
        match text {
            Some(body) => body.insert_str(0, &prefix),
            None => set_body(notes, url.clone()),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build::guides::Variant;
    use base64::{engine::general_purpose::URL_SAFE, Engine};
    use flate2::{write::ZlibEncoder, Compression};
    use std::io::Write;

    fn published(root: &str, notes: &str) -> Variant {
        let xml = format!(
            r#"<{root}><Build/><Tree><Spec title="Acts" nodes="2,5"/></Tree>{notes}</{root}>"#
        );
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::fast());
        encoder.write_all(xml.as_bytes()).unwrap();
        Variant {
            id: None,
            name: "Acts".into(),
            code: URL_SAFE.encode(encoder.finish().unwrap()),
        }
    }

    #[test]
    fn only_a_supported_bare_first_line_belongs_to_tracking() {
        let url = "https://pobb.in/build-one";
        for text in [
            "Use this guide\nhttps://pobb.in/build-one",
            "# https://pobb.in/build-one",
            "[Guide](https://pobb.in/build-one)",
            "<https://pobb.in/build-one>",
            " https://pobb.in/build-one",
            "https://pobb.in/build?start=1 (for leveling)",
            "https://pobb.in/",
            "https://example.org/guide",
            "https://user@pobb.in/build",
            "https://pobb.in:444/build",
            "https://poe.ninja/poe2/pob/other",
        ] {
            assert_eq!(prefix_len(Game::Poe1, text), 0, "{text}");
        }
        for (text, expected) in [
            (url.to_string(), ""),
            (format!("{url}\nBody"), "Body"),
            (format!("{url}\r\n\r\nBody"), "Body"),
            (
                format!("{url}\n\n\nBody\n{url}"),
                "\nBody\nhttps://pobb.in/build-one",
            ),
        ] {
            assert_eq!(&text[prefix_len(Game::Poe1, &text)..], expected);
        }
    }

    #[test]
    fn both_games_keep_the_author_text_markdown_and_loadouts_across_repeated_updates() {
        let notes = "<Notes source=\"author\">https://pobb.in/<![CDATA[old]]>\n\n<![CDATA[First & <notes>]]><!--keep-->\n\n<![CDATA[  Second]]>\nhttps://pobb.in/later</Notes>\
            <NotesMarkdown><![CDATA[https://pobb.in/old\n\n# Gear\n\nKeep ]]]]><![CDATA[> here.]]></NotesMarkdown>";
        let source = "https://pobb.in/current?variant=start&tab=tree#skills";
        for (game, root) in [
            (Game::Poe1, "PathOfBuilding"),
            (Game::Poe2, "PathOfBuilding2"),
        ] {
            let mut build = published(root, notes);
            let before = build.revision(game, "Guide").unwrap();
            let (revision, code) = build.export_with_source(game, "Guide", source).unwrap();
            assert_eq!(before, revision);
            let doc = mobalytics::author::document_for(game, &code).unwrap();
            let plain = doc.get_child("Notes").unwrap();
            assert_eq!(plain.attributes["source"], "author");
            assert_eq!(
                plain.get_text().unwrap(),
                format!("{source}\n\nFirst & <notes>\n\n  Second\nhttps://pobb.in/later")
            );
            assert_eq!(
                plain
                    .children
                    .iter()
                    .filter(|n| n.as_text().is_some())
                    .count(),
                1
            );
            assert!(plain
                .children
                .iter()
                .any(|n| matches!(n, XMLNode::Comment(_))));
            assert_eq!(
                doc.get_child("NotesMarkdown").unwrap().get_text().unwrap(),
                format!("{source}\n\n# Gear\n\nKeep ]]> here.")
            );
            assert_eq!(
                doc.get_child("Tree")
                    .unwrap()
                    .get_child("Spec")
                    .unwrap()
                    .attributes["nodes"],
                "2,5"
            );
            build.code = code.clone();
            assert_eq!(
                build.export_with_source(game, "Guide", source).unwrap(),
                (revision.clone(), code)
            );
            let (same, changed_link) = build
                .export_with_source(game, "Guide", "https://pobb.in/new")
                .unwrap();
            assert_eq!(same, revision);
            let notes = mobalytics::author::document_for(game, &changed_link).unwrap();
            let text = notes.get_child("Notes").unwrap().get_text().unwrap();
            assert!(text.starts_with("https://pobb.in/new\n\nFirst") && !text.contains(source));
        }
    }

    #[test]
    fn empty_and_markdown_only_builds_have_a_readable_first_line() {
        let source = "https://pobb.in/source";
        for (xml, expected) in [
            ("", source),
            ("<Notes/>", source),
            (
                "<NotesMarkdown><![CDATA[# Keep this]]></NotesMarkdown>",
                "https://pobb.in/source\n\n# Keep this",
            ),
        ] {
            let mut build = published("PathOfBuilding", xml);
            let (revision, code) = build
                .export_with_source(Game::Poe1, "Guide", source)
                .unwrap();
            let doc = mobalytics::author::document_for(Game::Poe1, &code).unwrap();
            assert_eq!(
                doc.get_child("Notes").unwrap().get_text().unwrap(),
                expected
            );
            build.code = code;
            assert_eq!(build.revision(Game::Poe1, "Guide").unwrap(), revision);
        }
    }

    #[test]
    fn raw_shares_do_not_append_a_second_copy_of_the_new_url() {
        let game = Game::Poe1;
        let source = "https://pobb.in/current";
        let build = published(
            "PathOfBuilding",
            "<Notes>Wands.\nhttps://pobb.in/later</Notes>",
        );
        let guide = super::super::pob::from_code(game, "Guide", &build.code, source).unwrap();
        for variant in guide.variants.iter().chain(guide.full_guide.as_ref()) {
            let (_, code) = variant
                .export_with_source(game, &guide.title, source)
                .unwrap();
            let doc = mobalytics::author::document_for(game, &code).unwrap();
            assert_eq!(
                doc.get_child("Notes").unwrap().get_text().unwrap(),
                "https://pobb.in/current\n\nWands.\nhttps://pobb.in/later"
            );
        }
    }
}
