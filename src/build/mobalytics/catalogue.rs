//! Resolve a published unique name to a base usable by the native PoB item reader.
use super::*;
use std::sync::Mutex;

const CATEGORIES: &[&str] = &[
    "amulet", "axe", "belt", "body", "boots", "bow", "claw", "crossbow", "dagger", "flail",
    "flask", "focus", "gloves", "helmet", "jewel", "mace", "quiver", "ring", "sceptre", "shield",
    "spear", "staff", "sword", "talisman", "wand",
];

fn category(class: &str) -> Option<&'static str> {
    let key = match class {
        "body-armour" => "body",
        "life-flask" | "mana-flask" => "flask",
        "one-hand-mace" | "two-hand-mace" => "mace",
        "quarterstaff" => "staff",
        other => other,
    };
    CATEGORIES.iter().copied().find(|&name| name == key)
}

fn parse_lua(source: &str) -> UniqueBases {
    // PoB's category files contain a Lua array of long-string item descriptions.
    // Each description starts with the exact unique name then its base item.
    let mut bases = UniqueBases::new();
    for block in source.split("[[").skip(1) {
        let Some((body, _)) = block.split_once("]]") else {
            continue;
        };
        let mut lines = body.trim().lines().map(str::trim);
        let Some(name) = lines.next().filter(|s| !s.is_empty() && s.len() <= 256) else {
            continue;
        };
        // A few entries put patch metadata before the base, or list multiple
        // bases tagged by patch. Keep distinct bases ambiguous without a published type.
        let mut tagged = false;
        for line in lines.filter(|s| !s.is_empty()) {
            let variant = line.starts_with("{variant:");
            if tagged && !variant {
                break;
            }
            tagged = variant;
            let candidate = if variant {
                line.split_once('}')
                    .map(|(_, base)| base)
                    .unwrap_or_default()
            } else {
                line
            };
            if candidate.contains(':') {
                continue;
            }
            if candidate.len() > 256
                || !candidate.starts_with(char::is_alphabetic)
                || candidate.contains(['[', ']', '{', '}', '%', '+'])
            {
                break;
            }
            bases
                .entry(name.to_owned())
                .or_default()
                .insert(candidate.to_owned());
            if !variant {
                break;
            }
        }
    }
    bases
}

fn fetch_category(category: &'static str) -> Result<UniqueBases> {
    static CACHE: OnceLock<Mutex<BTreeMap<&'static str, UniqueBases>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Mutex::default);
    if let Some(hit) = cache
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .get(category)
    {
        return Ok(hit.clone());
    }
    let url=Url::parse(&format!("https://raw.githubusercontent.com/PathOfBuildingCommunity/PathOfBuilding-PoE2/dev/src/Data/Uniques/{category}.lua"))?;
    let body = super::super::guides::download(
        &url,
        &["raw.githubusercontent.com"],
        None,
        1024 * 1024,
        "4",
    )?;
    let data = parse_lua(&body);
    ensure!(
        !data.is_empty(),
        "The unique item category was unavailable."
    );
    cache
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .insert(category, data.clone());
    Ok(data)
}

pub(super) fn resolve(doc: &Value) -> UniqueBases {
    let mut needed = BTreeMap::<&str, Option<&str>>::new();
    if doc["status"] == "PUBLISHED" && doc["type"] == "builds" {
        for row in list(&doc["data"]["buildVariants"]["values"]) {
            for (path, _) in SLOTS {
                let Some(item) = row["equipment"]
                    .pointer(path)
                    .and_then(|e| e.get("commonItem"))
                else {
                    continue;
                };
                if item["isUnique"] == true && published_base(item).is_none() {
                    if let Some(name) = title(&item["name"]) {
                        needed.insert(name, text(&item["itemClassSlug"]).and_then(category));
                    }
                }
            }
        }
    }
    if needed.is_empty() {
        return UniqueBases::new();
    }
    static TRADE: OnceLock<UniqueBases> = OnceLock::new();
    if TRADE.get().is_none() {
        if let Ok(data) = public_json(ITEM_CATALOGUE, None, "3") {
            let found = unique_bases(&data);
            if !found.is_empty() {
                let _ = TRADE.set(found);
            }
        }
    }
    let mut result = UniqueBases::new();
    let mut unresolved = BTreeMap::<&str, Vec<&str>>::new();
    for (name, category) in needed {
        if let Some(bases) = TRADE
            .get()
            .and_then(|all| all.get(name))
            .filter(|b| b.len() == 1)
        {
            result.insert(name.to_owned(), bases.clone());
        } else if let Some(category) = category {
            unresolved.entry(category).or_default().push(name);
        }
    }
    // Only request categories needed by this guide. Bound the number of simultaneous transfers.
    let requests: Vec<_> = unresolved.into_iter().collect();
    for batch in requests.chunks(4) {
        std::thread::scope(|scope| {
            let jobs: Vec<_> = batch
                .iter()
                .map(|(category, names)| (names, scope.spawn(|| fetch_category(category))))
                .collect();
            for (names, job) in jobs {
                if let Ok(Ok(category)) = job.join() {
                    for name in names {
                        if let Some(bases) = category.get(*name).filter(|b| b.len() == 1) {
                            result.insert((*name).to_owned(), bases.clone());
                        }
                    }
                }
            }
        });
    }
    result
}

/// Resolve an exact published unique used in a build with no first-party base field.
pub(crate) fn unique_base(class: &str, name: &str) -> Option<String> {
    let class = class.to_lowercase().replace(' ', "-");
    let category = category(&class)?;
    let known = fetch_category(category).ok()?;
    let bases = known.get(name)?;
    (bases.len() == 1).then(|| bases.first().cloned()).flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reads_item_bases_without_executing_pob_lua() {
        let data=parse_lua("return { [[\nExample\nRose Boots\n+5 to Strength\n]], [[\nExample\nAncient Rose Boots\n]], [[\nOther\nStone Boots\n]], }");
        assert_eq!(
            data["Example"],
            BTreeSet::from(["Rose Boots".into(), "Ancient Rose Boots".into()])
        );
        assert_eq!(data["Other"].first().unwrap(), "Stone Boots");
        assert_eq!(category("body-armour"), Some("body"));
        assert_eq!(category("../"), None);
        let patch=parse_lua("[[Oaksworn\nVariant: Early\nVariant: Current\nSigil Crest Shield\nImplicits: 1]] [[Other\n{variant:1}Old Bow\n{variant:2}New Bow\nVariant: Current\nGrants Skill: Bow Shot]]");
        assert_eq!(patch["Oaksworn"].first().unwrap(), "Sigil Crest Shield");
        assert_eq!(
            patch["Other"],
            BTreeSet::from(["Old Bow".into(), "New Bow".into()])
        );
    }
}
