//! Resolve only the build sources attached to the requested article or video.
use super::{get_text, slug, source, Guide, Variant};
use crate::build::mobalytics::author;
use anyhow::{bail, ensure, Context, Result};
use scraper::{ElementRef, Html, Selector};
use std::fmt::Write as _;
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

fn read(url: &Url, html: &str, publisher: &str) -> Result<Article> {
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
            .select(&css(
                "main article [class*='ArticleContent_article_content']",
            ))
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
        let Ok(provider) = source(&link_url) else {
            continue;
        };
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
    ensure!(
        !links.is_empty(),
        "This guide does not publish a supported PoE2 build or planner link."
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

pub(super) fn load(url: &Url) -> Result<Guide> {
    let publisher = source(url)?;
    let path: Vec<_> = url.path().trim_matches('/').split('/').collect();
    let valid = if publisher.id == "poebuilds" {
        matches!(path.as_slice(),["poe2","build",id] if slug(id))
    } else {
        path.len() >= 3 && path[0] == "poe2" && path.iter().all(|p| slug(p))
    };
    ensure!(valid, "Choose an individual PoE2 build detail page.");
    let article = read(url, &get_text(url, &publisher.hosts)?, publisher.id)?;
    let mut targets = article.links;
    // Index detail cards often link the same author's article and its PoB mirror.
    // Prefer the article, which also carries all its notes and progression.
    if publisher.id == "poebuilds" {
        targets.sort_by_key(|(_, u)| {
            source(u).map_or(2, |s| usize::from(matches!(s.id, "ninja" | "pobb")))
        });
        let mut errors = Vec::new();
        for (_, target) in targets {
            match super::load(target.as_str()) {
                Ok(mut guide) => {
                    append(&mut guide, &article.title, &article.notes)?;
                    return Ok(guide);
                }
                Err(e) => errors.push(e.to_string()),
            }
        }
        bail!(
            "The links on this PoEBuilds.cc page could not be imported. {}",
            errors.join(" ")
        );
    }
    let mut builds = Vec::new();
    for (label, target) in targets {
        let guide = super::load(target.as_str())
            .with_context(|| format!("Could not import the linked build {label}."))?;
        builds.push((label, guide));
    }
    let mut entries = builds.into_iter();
    let (first_label, mut guide) = entries.next().context("No published build links.")?;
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
        let mut doc = author::document(&other.code)?;
        // A lone, unnamed setup still needs a visible name in the loadout chooser.
        for (section, set) in [
            ("Tree", "Spec"),
            ("Items", "ItemSet"),
            ("Skills", "SkillSet"),
            ("Config", "ConfigSet"),
        ] {
            if let Some(section) = doc.get_mut_child(section) {
                let mut rows: Vec<_> = section
                    .children
                    .iter_mut()
                    .filter_map(xmltree::XMLNode::as_mut_element)
                    .filter(|e| e.name == set)
                    .collect();
                if let [one] = rows.as_mut_slice() {
                    one.attributes.insert("title".into(), label.clone());
                }
            }
        }
        let mut xml = Vec::new();
        doc.write(&mut xml)?;
        first.code = author::combine(&first.code, std::str::from_utf8(&xml)?)?;
        if guide.variants.len() == 1 && first_label != label {
            guide.variants[0].name = first_label.clone();
        }
        let one = linked.variants.len() == 1;
        guide
            .variants
            .extend(linked.variants.into_iter().map(|v| Variant {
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
    append(&mut guide, &article.title, &article.notes)?;
    Ok(guide)
}

fn append(guide: &mut Guide, title: &str, notes: &str) -> Result<()> {
    guide.title = title.to_owned();
    if let Some(full) = &mut guide.full_guide {
        full.name = title.to_owned();
        full.code = author::append_notes(&full.code, notes)?;
    }
    for v in &mut guide.variants {
        v.code = author::append_notes(&v.code, notes)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn detail_links_belong_to_the_requested_video() {
        let page = r#"<main><h1>Chosen build</h1><div class="build-card"><a class="build-card-title" href="https://www.youtube.com/watch?v=chosen">Chosen</a><a class="build-card-tag--ext" href="https://pobb.in/current">PoB</a></div>
        <div class="build-card"><a class="build-card-title" href="https://www.youtube.com/watch?v=related">Related</a><a class="build-card-tag--ext" href="https://pobb.in/different">PoB</a></div></main>"#;
        let u = Url::parse("https://poebuilds.cc/poe2/build/chosen").unwrap();
        let article = read(&u, page, "poebuilds").unwrap();
        assert_eq!(article.links.len(), 1);
        assert_eq!(article.links[0].1.path(), "/current");
        assert!(read(
            &u,
            &page.replace("https://pobb.in/current", "https://example.net/current"),
            "poebuilds"
        )
        .is_err());
    }
}
