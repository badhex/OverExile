//! Resolve historical PoE2 support names for every guide publisher and loadout.
use serde::Deserialize;
use std::{collections::HashMap, sync::OnceLock};
use xmltree::{Element, XMLNode};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Support {
    name: &'static str,
    former_names: Vec<&'static str>,
    gem_id: &'static str,
    skill_id: &'static str,
    pob_ids: Vec<&'static str>,
    #[serde(default)]
    former_skill_ids: Vec<&'static str>,
}

struct Catalogue {
    supports: Vec<Support>,
    by_name: HashMap<String, usize>,
    by_id: HashMap<&'static str, usize>,
}

fn name_key(name: &str) -> String {
    let mut words: Vec<_> = name.split_whitespace().collect();
    if words
        .last()
        .is_some_and(|s| s.eq_ignore_ascii_case("support"))
    {
        words.pop();
    }
    if let Some(tier) = words.last_mut() {
        *tier = match *tier {
            "1" => "I",
            "2" => "II",
            "3" => "III",
            other => other,
        };
    }
    words.join(" ").to_ascii_lowercase().replace('’', "'")
}

fn catalogue() -> &'static Catalogue {
    static CATALOGUE: OnceLock<Catalogue> = OnceLock::new();
    CATALOGUE.get_or_init(|| {
        let supports: Vec<Support> =
            serde_json::from_str(include_str!("../../../assets/poe2-support-aliases.json"))
                .expect("bundled PoE2 support aliases");
        let mut by_name = HashMap::new();
        let mut by_id = HashMap::new();
        for (i, gem) in supports.iter().enumerate() {
            for name in std::iter::once(&gem.name).chain(&gem.former_names) {
                by_name.insert(name_key(name), i);
            }
            for id in std::iter::once(&gem.gem_id).chain(&gem.pob_ids) {
                by_id.insert(*id, i);
            }
        }
        Catalogue {
            supports,
            by_name,
            by_id,
        }
    })
}

pub(super) fn name_for_id(id: &str) -> Option<&'static str> {
    let data = catalogue();
    Some(data.supports[*data.by_id.get(id)?].name)
}

fn identify_gem(node: &mut Element) {
    let data = catalogue();
    let attrs = &mut node.attributes;
    let gem_id = attrs
        .get("gemId")
        .map(String::as_str)
        .filter(|s| !s.is_empty());
    let name = attrs
        .get("nameSpec")
        .map(String::as_str)
        .unwrap_or("")
        .trim();
    let index = if name.is_empty() {
        gem_id.and_then(|id| data.by_id.get(id))
    } else if name.len() <= 160 {
        data.by_name.get(&name_key(name))
    } else {
        None
    };
    let Some(&index) = index else { return };
    let gem = &data.supports[index];
    if gem_id.is_some_and(|id| data.by_id.get(id) != Some(&index)) {
        return;
    }
    // Some older PoB exports shared an effect between tiers. Only migrate
    // an explicit old effect when the source's item ID confirms the tier.
    if let Some(effect) = attrs.get("skillId").filter(|s| !s.is_empty()) {
        if effect != gem.skill_id
            && !(gem_id.is_some() && gem.former_skill_ids.contains(&effect.as_str()))
        {
            return;
        }
    }
    attrs.insert("nameSpec".into(), gem.name.into());
    attrs.insert("gemId".into(), gem.gem_id.into());
    attrs.insert("skillId".into(), gem.skill_id.into());
}

pub(super) fn identify(skills: &mut Element) {
    for node in skills
        .children
        .iter_mut()
        .filter_map(XMLNode::as_mut_element)
    {
        match node.name.as_str() {
            "SkillSet" | "Skill" => identify(node),
            "Gem" => identify_gem(node),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_historical_name_and_id_resolves_to_one_current_support() {
        let data = catalogue();
        for (index, gem) in data.supports.iter().enumerate() {
            for id in std::iter::once(&gem.gem_id).chain(&gem.pob_ids) {
                assert_eq!(data.by_id.get(id), Some(&index), "{id}");
            }
            for name in std::iter::once(&gem.name).chain(&gem.former_names) {
                let mut socket = Element::new("Gem");
                socket
                    .attributes
                    .insert("nameSpec".into(), name.to_string());
                identify_gem(&mut socket);
                assert_eq!(socket.attributes["nameSpec"], gem.name, "{name}");
                assert_eq!(socket.attributes["gemId"], gem.gem_id, "{name}");
                assert_eq!(socket.attributes["skillId"], gem.skill_id, "{name}");
                let migrated = socket.clone();
                identify_gem(&mut socket);
                assert_eq!(socket, migrated);
            }
        }
    }
}
