//! Resolve only the build sources attached to the requested article or video.
use super::{get_text, is_shared_pob, share_endpoint, slug, source, Guide, Variant};
use crate::build::mobalytics::author;
use crate::game::Game;
use anyhow::{bail, ensure, Context, Result};
use scraper::{ElementRef, Html, Selector};
use std::{collections::HashSet, fmt::Write as _};
use url::Url;

fn css(s: &str) -> Selector {
    Selector::parse(s).expect("fixed guide selector")
}
fn text(node: ElementRef<'_>) -> String {
    node.text()
        .flat_map(str::split_whitespace)
        .collect::<Vec<_>>()
        .join(" ")
}
struct Article {
    title: String,
    notes: String,
    links: Vec<(String, Url)>,
}

fn read(game: Game, url: &Url, html: &str, publisher: &str) -> Result<Article> {
    let doc = Html::parse_document(html);
    let title = doc
        .select(&css("main h1"))
        .next()
        .map(text)
        .context("The publisher did not return an individual build.")?;
    let mut notes = format!("{title}\n{url}");
    let content = if publisher == "poebuilds" {
        let id = url
            .path()
            .trim_end_matches('/')
            .rsplit('/')
            .next()
            .unwrap_or_default();
        let card = doc
            .select(&css("main .build-card"))
            .find(|card| {
                card.select(&css("a.build-card-title"))
                    .next()
                    .and_then(|a| Url::parse(a.attr("href")?).ok())
                    .is_some_and(|video| video.query_pairs().any(|(k, v)| k == "v" && v == id))
            })
            .context("This page has no video record matching that PoEBuilds.cc guide.")?;
        for a in card.select(&css("a.build-card-title,a.build-card-tag--author")) {
            write!(notes, "\n{}", text(a))?;
        }
        card
    } else {
        let article = doc
            .select(&css(match game {
                Game::Poe1 => "main article.textile-content",
                Game::Poe2 => "main article [class*='ArticleContent_article_content']",
            }))
            .next()
            .context("This PoE Vault page has no published build guide.")?;
        for block in article.select(&css("h2,h3,h4,p,li")) {
            if block
                .ancestors()
                .filter_map(ElementRef::wrap)
                .any(|p| p.value().name() == "li")
            {
                continue;
            }
            let line = text(block);
            if !line.is_empty() {
                write!(notes, "\n\n{line}")?;
            }
        }
        article
    };
    let mut links = Vec::new();
    for link in content.select(&css("a[href]")) {
        let Some(link_url) = link.attr("href").and_then(|h| url.join(h).ok()) else {
            continue;
        };
        let Ok(provider) = source(game, &link_url) else {
            continue;
        };
        if matches!(provider.id, "pobb" | "ninja")
            && share_endpoint(game, provider.id, &link_url).is_err()
        {
            continue;
        }
        if provider.id == "poebuilds" || (provider.id == "poevault" && publisher != "poebuilds") {
            continue;
        }
        if publisher == "poebuilds" && !link.value().classes().any(|c| c == "build-card-tag--ext") {
            continue;
        }
        if !links.iter().any(|(_, u)| u == &link_url) {
            links.push((text(link), link_url));
        }
    }
    if links.is_empty()
        && publisher == "poevault"
        && game == Game::Poe2
        && doc
            .select(&css("[class*='PoeTwoBuildPlanner_']"))
            .next()
            .is_some()
    {
        bail!("This article has an embedded PoE Vault planner. Use its exported build file in Solved Exile’s file importer, or choose an article with a public PoB link to track it.");
    }
    ensure!(
        !links.is_empty(),
        "Open a guide article or PoB chapter that publishes a supported {game} build link."
    );
    ensure!(
        links.len() <= 16,
        "This article links too many separate builds."
    );
    for (label, url) in &links {
        write!(notes, "\n{label} — {url}")?;
    }
    Ok(Article {
        title,
        notes,
        links,
    })
}

pub(super) fn detail_url(game: Game, publisher: &str, url: &Url) -> bool {
    let path: Vec<_> = url.path().trim_matches('/').split('/').collect();
    if publisher == "poebuilds" {
        matches!(path.as_slice(),[realm,"build",id] if *realm == game.as_str() && slug(id))
    } else if game == Game::Poe1 {
        matches!(path.as_slice(), ["guides", id] if slug(id))
    } else {
        path.len() >= 3 && path[0] == "poe2" && path.iter().all(|p| slug(p))
    }
}

pub(super) fn load(game: Game, url: &Url, require_linked: bool) -> Result<Guide> {
    let publisher = source(game, url)?;
    ensure!(
        detail_url(game, publisher.id, url),
        "Choose an individual {game} build detail page."
    );
    let article = read(game, url, &get_text(url, &publisher.hosts)?, publisher.id)?;
    resolve(game, article, publisher.id, require_linked, |url| {
        super::load_source(game, url.as_str(), require_linked)
    })
}

fn resolve(
    game: Game,
    article: Article,
    publisher: &str,
    require_linked: bool,
    mut load: impl FnMut(&Url) -> Result<Guide>,
) -> Result<Guide> {
    let mut targets = article.links;
    if publisher == "poebuilds" {
        // An index card often links both an article and that article's raw PoB.
        targets.sort_by_key(|(_, u)| is_shared_pob(game, u));
    }
    let mut cited_shares = HashSet::new();
    let mut names = HashSet::new();
    let mut builds = Vec::new();
    let mut errors = Vec::new();
    for (label, target) in targets {
        if cited_shares.contains(&target) {
            continue;
        }
        let mut guide = match load(&target) {
            Ok(guide) => guide,
            Err(error) if publisher == "poebuilds" && !require_linked => {
                errors.push(format!("{label} ({target}): {error}"));
                continue;
            }
            Err(error) => {
                return Err(error)
                    .with_context(|| format!("Could not import the linked build {label}."))
            }
        };
        if publisher == "poebuilds" && !is_shared_pob(game, &target) {
            if let Some(full) = &guide.full_guide {
                let document = author::document_for(game, &full.code)?;
                if let Some(notes) = document
                    .get_child("Notes")
                    .and_then(xmltree::Element::get_text)
                {
                    for url in notes
                        .split_whitespace()
                        .filter_map(|t| Url::parse(t).ok())
                        .filter(|u| is_shared_pob(game, u))
                    {
                        cited_shares.insert(url);
                    }
                }
            }
        }
        // Index cards label their shares by host. Give each setup the source
        // build name or share ID so two links to the same host stay selectable.
        let label = if label.is_empty() || source(game, &target)?.hosts.contains(&label.as_str()) {
            guide.title.clone()
        } else {
            label
        };
        let base = label;
        let mut label = base.clone();
        for suffix in 2.. {
            if names.insert(label.to_lowercase()) {
                break;
            }
            label = format!("{base} ({suffix})");
        }
        // The same variant name or publisher ID may occur in several linked builds.
        // Keep the identity of the source even when an article reorders its links.
        for variant in &mut guide.variants {
            let (kind, key) = match &variant.id {
                Some(id) => ("id", id.as_str()),
                None => ("name", variant.name.as_str()),
            };
            variant.id = Some(super::variant_id(&[target.as_str(), kind, key]));
        }
        builds.push((label, guide));
    }
    let mut entries = builds.into_iter();
    let Some((first_label, mut guide)) = entries.next() else {
        bail!(
            "The links on this page could not be imported. {}",
            errors.join(" ")
        );
    };
    for (label, linked) in entries {
        let first = guide
            .full_guide
            .as_mut()
            .context("A linked export is too large to combine.")?;
        let other = linked
            .full_guide
            .as_ref()
            .context("A linked export is too large to combine.")?;
        if first.code == other.code {
            continue;
        }
        let mut doc = author::document_for(game, &other.code)?;
        // A lone, unnamed setup still needs a visible name in the loadout chooser.
        for (section, set) in [
            ("Tree", "Spec"),
            ("Items", "ItemSet"),
            ("Skills", "SkillSet"),
            ("Config", "ConfigSet"),
        ] {
            if let Some(section) = doc.get_mut_child(section) {
                author::ensure_set(section, set, false);
                let mut rows: Vec<_> = section
                    .children
                    .iter_mut()
                    .filter_map(xmltree::XMLNode::as_mut_element)
                    .filter(|e| e.name == set)
                    .collect();
                if let [one] = rows.as_mut_slice() {
                    one.attributes.insert("title".into(), label.clone());
                    let id = one
                        .attributes
                        .get("id")
                        .cloned()
                        .unwrap_or_else(|| "1".into());
                    section
                        .attributes
                        .entry(format!("active{set}"))
                        .or_insert(id);
                }
            }
        }
        let mut xml = Vec::new();
        doc.write(&mut xml)?;
        first.code =
            author::combine_for(game, &first.code, std::str::from_utf8(&xml)?, &first_label)?;
        if guide.variants.len() == 1 && first_label != label {
            guide.variants[0].name = first_label.clone();
        }
        let one = linked.variants.len() == 1;
        guide
            .variants
            .extend(linked.variants.into_iter().map(|v| Variant {
                id: v.id,
                name: if one {
                    label.clone()
                } else {
                    format!("{label} — {}", v.name)
                },
                code: v.code,
            }));
        ensure!(
            guide.variants.len() <= 64
                && guide.variants.iter().map(|v| v.code.len()).sum::<usize>() <= 2 * 1024 * 1024,
            "The linked guide exports exceed the import limit."
        );
    }
    let mut notes = article.notes;
    if !errors.is_empty() {
        write!(notes, "\n\nUnavailable build links\n{}", errors.join("\n"))?;
    }
    append(game, &mut guide, &article.title, &notes)?;
    Ok(guide)
}

fn append(game: Game, guide: &mut Guide, title: &str, notes: &str) -> Result<()> {
    guide.title = title.to_owned();
    if let Some(full) = &mut guide.full_guide {
        full.name = title.to_owned();
        let mut document = author::document_for(game, &full.code)?;
        if let Some(build) = document.get_mut_child("Build") {
            build
                .attributes
                .insert("buildName".into(), title.to_owned());
        }
        author::add_notes(&mut document, notes);
        full.code = author::write_code(&document)?;
    }
    for v in &mut guide.variants {
        v.code = author::append_notes_for(game, &v.code, notes)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reads_the_poe1_vault_article_without_related_or_sidebar_builds() {
        let url =
            Url::parse("https://www.poe-vault.com/guides/lacerate-gladiator-build-guide").unwrap();
        let html = r#"<main><article class="article | chapternumber | textile-content">
        <header><h1>Lacerate Gladiator</h1></header><h2>Path of Building</h2>
        <p>Equip axes. <a href="https://pobb.in/gladiator">Complete PoB</a></p>
        </article><aside><a href="https://pobb.in/other">Another build</a></aside></main>"#;
        let article = read(Game::Poe1, &url, html, "poevault").unwrap();
        assert_eq!(article.links.len(), 1);
        assert_eq!(article.links[0].1.path(), "/gladiator");
        assert!(article.notes.contains("Equip axes."));
    }

    #[test]
    fn linked_legacy_pob_sets_keep_their_own_items_skills_and_config() {
        let article = Article {
            title: "Leveling".into(),
            notes: String::new(),
            links: ["First", "Second"]
                .map(|label| {
                    (
                        label.into(),
                        Url::parse(&format!("https://pobb.in/{label}")).unwrap(),
                    )
                })
                .into(),
        };
        let guide = resolve(Game::Poe1, article, "poebuilds", true, |url| {
            let n = if url.path()=="/First" { 1 } else { 2 };
            let xml = format!(r#"<PathOfBuilding><Build level="{n}"/><Tree><Spec nodes="{n}"/></Tree>
                <Items><Item id="1">Boots {n}</Item><Slot name="Boots" itemId="1"/></Items>
                <Skills><Skill label="Gems {n}"/></Skills><Config><Input name="stage" number="{n}"/></Config>
                </PathOfBuilding>"#);
            let doc = xmltree::Element::parse(xml.as_bytes())?;
            super::super::pob::from_code(Game::Poe1, "PoB", &author::write_code(&doc)?, "")
        }).unwrap();
        let doc = author::document_for(Game::Poe1, &guide.full_guide.unwrap().code).unwrap();
        for (section, set, child, active) in [
            ("Items", "ItemSet", "Slot", "activeItemSet"),
            ("Skills", "SkillSet", "Skill", "activeSkillSet"),
            ("Config", "ConfigSet", "Input", "activeConfigSet"),
        ] {
            let section = doc.get_child(section).unwrap();
            let sets: Vec<_> = section
                .children
                .iter()
                .filter_map(xmltree::XMLNode::as_element)
                .filter(|e| e.name == set)
                .collect();
            assert_eq!(sets.len(), 2, "{set}");
            assert!(section.get_child(child).is_none());
            assert_eq!(section.attributes[active], "2");
            for (i, row) in sets.iter().enumerate() {
                assert_eq!(row.attributes["title"], ["First", "Second"][i]);
                let entry = row.get_child(child).unwrap();
                if child == "Slot" {
                    assert_eq!(entry.attributes["itemId"], (i + 1).to_string());
                }
            }
        }
    }

    #[test]
    fn linked_variants_follow_their_source_and_tracking_rejects_partial_downloads() {
        let a = "https://pobb.in/first";
        let b = "https://pobb.in/second";
        let read = |links: &[&str], require_linked: bool, missing: Option<&str>| {
            let article = Article {
                title: "Campaign".into(),
                notes: "Use axes.".into(),
                links: links
                    .iter()
                    .map(|s| ("PoB".into(), Url::parse(s).unwrap()))
                    .collect(),
            };
            resolve(Game::Poe1, article, "poebuilds", require_linked, |u| {
                ensure!(Some(u.as_str()) != missing, "Link unavailable");
                let level = if u.as_str() == a { 5 } else { 25 };
                let xml = format!(
                    r#"<PathOfBuilding><Build level="{level}"/><Tree><Spec nodes="{level}"/></Tree></PathOfBuilding>"#
                );
                let doc = xmltree::Element::parse(xml.as_bytes())?;
                super::super::pob::from_code(Game::Poe1, "PoB", &author::write_code(&doc)?, "")
            })
        };
        let before = read(&[a, b], true, None).unwrap();
        let after = read(&[b, a], true, None).unwrap();
        assert_ne!(before.variants[0].id, before.variants[1].id);
        assert_eq!(before.variants[0].id, after.variants[1].id);
        assert_eq!(before.variants[1].id, after.variants[0].id);
        assert!(read(&[a, b], false, Some(b)).is_ok());
        assert!(read(&[a, b], true, Some(b)).is_err());
    }

    #[test]
    fn retains_distinct_video_shares_and_skips_a_raw_mirror_already_in_the_article() {
        let mirror = "https://pobb.in/first";
        let planner = "https://maxroll.gg/poe2/planner/example";
        let other = "https://pobb.in/other";
        let page = Article {
            title: "Campaign progression".into(),
            notes: "Author's video notes".into(),
            links: vec![
                ("pobb.in".into(), Url::parse(mirror).unwrap()),
                ("Maxroll".into(), Url::parse(planner).unwrap()),
                ("pobb.in".into(), Url::parse(other).unwrap()),
            ],
        };
        let mut loaded = Vec::new();
        let combined = resolve(Game::Poe2, page, "poebuilds", false, |u| {
            loaded.push(u.as_str().to_owned());
            let (name, id, note) = if u.as_str() == planner {
                ("Starter", "12", mirror)
            } else {
                ("Mapping", "45", other)
            };
            let xml = format!(r#"<PathOfBuilding2><Build buildName="{name}"/><Tree activeSpec="1"><Spec nodes="{id}"/></Tree><Items activeItemSet="1"><Item id="1">{name} boots</Item><ItemSet id="1"><Slot name="Boots" itemId="1"/></ItemSet></Items><Skills activeSkillSet="1"><SkillSet id="1"/></Skills><Config activeConfigSet="1"><ConfigSet id="1"/></Config></PathOfBuilding2>"#);
            let doc = xmltree::Element::parse(xml.as_bytes())?;
            super::super::pob::from_code(Game::Poe2, name, &author::write_code(&doc)?, note)
        }).unwrap();
        assert_eq!(loaded, [planner, other]);
        assert_eq!(
            combined
                .variants
                .iter()
                .map(|v| v.name.as_str())
                .collect::<Vec<_>>(),
            ["Maxroll", "Mapping"]
        );
        let xml = author::document(&combined.full_guide.unwrap().code).unwrap();
        assert_eq!(
            xml.get_child("Build").unwrap().attributes["buildName"],
            "Campaign progression"
        );
        for (section, kind) in [
            ("Tree", "Spec"),
            ("Items", "ItemSet"),
            ("Skills", "SkillSet"),
            ("Config", "ConfigSet"),
        ] {
            let sets = xml
                .get_child(section)
                .unwrap()
                .children
                .iter()
                .filter_map(xmltree::XMLNode::as_element)
                .filter(|e| e.name == kind)
                .collect::<Vec<_>>();
            assert_eq!(
                sets.iter()
                    .map(|e| e.attributes["title"].as_str())
                    .collect::<Vec<_>>(),
                ["Maxroll", "Mapping"]
            );
            if section == "Items" {
                assert_eq!(sets[0].get_child("Slot").unwrap().attributes["itemId"], "1");
                assert_eq!(sets[1].get_child("Slot").unwrap().attributes["itemId"], "2");
            }
        }
        assert!(xml
            .get_child("Notes")
            .unwrap()
            .get_text()
            .unwrap()
            .contains("Author's video notes"));
    }

    #[test]
    fn detail_links_belong_to_the_requested_video() {
        let page = r#"<main><h1>Chosen build</h1><div class="build-card"><a class="build-card-title" href="https://www.youtube.com/watch?v=chosen">Chosen</a><a class="build-card-tag--ext" href="https://pobb.in/current">PoB</a></div>
        <div class="build-card"><a class="build-card-title" href="https://www.youtube.com/watch?v=related">Related</a><a class="build-card-tag--ext" href="https://pobb.in/different">PoB</a></div></main>"#;
        let u = Url::parse("https://poebuilds.cc/poe2/build/chosen").unwrap();
        let article = read(Game::Poe2, &u, page, "poebuilds").unwrap();
        assert_eq!(article.links.len(), 1);
        assert_eq!(article.links[0].1.path(), "/current");
        assert!(read(
            Game::Poe2,
            &u,
            &page.replace("https://pobb.in/current", "https://example.net/current"),
            "poebuilds"
        )
        .is_err());
    }
}
