//! Resolve Maxroll's game metadata IDs and rolled stat values with its published English catalogue.
use anyhow::{ensure, Result};
use serde::Deserialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Deserialize)]
struct Named {
    name: String,
    #[serde(default)]
    item_class: String,
}

#[derive(Deserialize)]
struct RawCatalogue {
    items: BTreeMap<String, Named>,
    #[serde(default)]
    characters: Value,
    translations: Vec<TranslationGroup>,
    #[serde(default, rename = "defaultVersion")]
    default_version: Option<u32>,
    #[serde(default)]
    jewel_radii: Vec<Radius>,
}

#[derive(Deserialize)]
struct Radius {
    radius: u32,
    name: String,
}

#[derive(Deserialize)]
struct TranslationGroup {
    name: String,
    data: Vec<Rule>,
}

#[derive(Deserialize)]
struct Rule {
    ids: Vec<String>,
    #[serde(default, rename = "English")]
    english: Vec<Phrase>,
}

#[derive(Deserialize)]
struct Phrase {
    string: String,
    #[serde(default)]
    condition: Vec<Condition>,
    #[serde(default)]
    format: Vec<String>,
    #[serde(default)]
    index_handlers: Vec<Vec<String>>,
}

#[derive(Deserialize)]
struct Condition {
    min: Option<f64>,
    max: Option<f64>,
    #[serde(default)]
    negated: bool,
}

pub(super) struct Catalogue {
    names: BTreeMap<String, Named>,
    pub(super) characters: Value,
    rules: Vec<Rule>,
    phrases: BTreeMap<String, Vec<usize>>,
    pub(super) default_version: Option<u32>,
    passives: BTreeMap<u32, String>,
    radii: BTreeMap<u32, String>,
}

impl Catalogue {
    pub(super) fn new(data: &str) -> Result<Self> {
        let raw: RawCatalogue = serde_json::from_str(data)?;
        let rules: Vec<_> = raw
            .translations
            .into_iter()
            .filter(|g| g.name == "global")
            .flat_map(|g| g.data)
            .collect();
        let mut phrases = BTreeMap::<String, Vec<usize>>::new();
        for (index, rule) in rules.iter().enumerate() {
            for id in &rule.ids {
                phrases.entry(id.clone()).or_default().push(index);
            }
        }
        ensure!(
            !raw.items.is_empty() && !phrases.is_empty(),
            "The Maxroll item catalogue is unavailable."
        );
        for candidates in phrases.values_mut() {
            candidates.sort_by_key(|&i| std::cmp::Reverse(rules[i].ids.len()));
        }
        Ok(Self {
            names: raw.items,
            characters: raw.characters,
            default_version: raw.default_version,
            rules,
            phrases,
            radii: raw
                .jewel_radii
                .into_iter()
                .map(|r| (r.radius, r.name))
                .collect(),
            passives: BTreeMap::new(),
        })
    }

    pub(super) fn add_tree(&mut self, source: &str) -> Result<()> {
        let tree: Value = serde_json::from_str(source)?;
        if let Some(nodes) = tree["passive_tree"]["nodes"].as_object() {
            for (id, node) in nodes {
                let Some(skill) = node["skill_id"].as_str() else {
                    continue;
                };
                if let (Ok(id), Some(name)) = (
                    id.parse::<u32>(),
                    tree["passive_skills"][skill]["name"].as_str(),
                ) {
                    self.passives.insert(id, name.to_owned());
                }
            }
        }
        Ok(())
    }

    pub(super) fn radius(&self, value: &Value) -> Option<&str> {
        self.radii
            .get(&u32::try_from(value.as_u64()?).ok()?)
            .map(String::as_str)
    }

    pub(super) fn name(&self, id: &str) -> Option<&str> {
        self.names.get(id).map(|n| n.name.as_str())
    }

    pub(super) fn item_class(&self, id: &str) -> Option<&str> {
        self.names.get(id).map(|n| n.item_class.as_str())
    }

    pub(super) fn stat_label(&self, id: &str) -> String {
        for &index in self.phrases.get(id).into_iter().flatten() {
            let rule = &self.rules[index];
            let values: Vec<_> = rule
                .ids
                .iter()
                .map(|k| if k == id { 1. } else { 0. })
                .collect();
            if let Some(phrase) = rule.english.iter().find(|f| f.matches(&values)) {
                let mut label = phrase.string.clone();
                for (i, format) in phrase.format.iter().enumerate() {
                    label =
                        label.replace(&format!("{{{i}}}"), if format == "+#" { "+#" } else { "#" });
                }
                return display_text(&label);
            }
        }
        id.to_owned()
    }

    pub(super) fn stat_lines(&self, stats: &Value) -> (Vec<String>, Vec<String>) {
        let mut lines = Vec::new();
        let mut used = BTreeSet::new();
        let Some(stats) = stats.as_object() else {
            return (lines, Vec::new());
        };
        for key in stats.keys() {
            if used.contains(key.as_str()) {
                continue;
            }
            for &index in self.phrases.get(key).into_iter().flatten() {
                let rule = &self.rules[index];
                if rule.ids.iter().any(|id| used.contains(id.as_str())) {
                    continue;
                }
                let values = rule
                    .ids
                    .iter()
                    .map(|id| stats.get(id).and_then(Value::as_f64).unwrap_or(0.))
                    .collect::<Vec<_>>();
                if let Some(line) = rule
                    .english
                    .iter()
                    .find_map(|f| f.render(&values, &self.passives))
                {
                    lines.push(line);
                    used.extend(rule.ids.iter().map(String::as_str));
                    break;
                }
            }
        }
        let unknown = stats
            .iter()
            .filter(|(key, _)| !used.contains(key.as_str()))
            .map(|(k, v)| format!("{k}: {v}"))
            .collect();
        (lines, unknown)
    }
}

impl Phrase {
    fn matches(&self, values: &[f64]) -> bool {
        self.condition.iter().zip(values).all(|(c, v)| {
            (c.min.is_none_or(|n| *v >= n) && c.max.is_none_or(|n| *v <= n)) != c.negated
        })
    }
    fn render(&self, values: &[f64], passives: &BTreeMap<u32, String>) -> Option<String> {
        if !self.matches(values) {
            return None;
        }
        let mut line = self.string.clone();
        for (idx, &value) in values.iter().enumerate() {
            if self
                .index_handlers
                .get(idx)
                .is_some_and(|h| h.iter().any(|s| s == "passive_hash"))
            {
                let label = passives.get(&(value as u32))?;
                line = line.replace(&format!("{{{idx}}}"), label);
                continue;
            }
            let mut value = value;
            for f in self.index_handlers.get(idx).into_iter().flatten() {
                value = match f.as_str() {
                    "negate" => -value,
                    "double" => value * 2.,
                    "negate_and_double" => -value * 2.,
                    "times_twenty" => value * 20.,
                    "add_one" => value + 1.,
                    "subtract_one" => value - 1.,
                    "plus_two_hundred" => value + 200.,
                    "divide_by_five" => value / 5.,
                    "divide_by_fifty" => value / 50.,
                    "divide_by_three" => value / 3.,
                    "divide_by_four" => value / 4.,
                    "divide_by_one_hundred_and_negate" => -value / 100.,
                    s if s.starts_with("milliseconds_to_seconds") => value / 1000.,
                    s if s.starts_with("per_minute_to_per_second") => value / 60.,
                    s if s.starts_with("divide_by_one_hundred") => value / 100.,
                    s if s.starts_with("divide_by_ten") || s == "deciseconds_to_seconds" => {
                        value / 10.
                    }
                    "divide_by_two_0dp" => value / 2.,
                    "divide_by_fifteen_0dp" => value / 15.,
                    "divide_by_twenty_then_double_0dp" => value / 10.,
                    // Game indices such as passive_hash need the matching tree, not a numeric roll.
                    _ => return None,
                };
                if f.ends_with("_0dp") {
                    value = value.round();
                }
            }
            let rendered = (value * 100.).round() / 100.;
            let formatted = match self.format.get(idx).map(String::as_str).unwrap_or("#") {
                "+#" if rendered >= 0. => format!("+{rendered}"),
                "ignore" => String::new(),
                "#" | "+#" => rendered.to_string(),
                _ => return None,
            };
            line = line.replace(&format!("{{{idx}}}"), &formatted);
        }
        Some(display_text(&line))
    }
}
fn display_text(line: &str) -> String {
    let mut out = String::new();
    let mut tail = line;
    while let Some((before, rest)) = tail.split_once('[') {
        out.push_str(before);
        let Some((parts, after)) = rest.split_once(']') else {
            out.push('[');
            out.push_str(rest);
            return out;
        };
        out.push_str(parts.rsplit('|').next().unwrap_or(parts));
        tail = after;
    }
    out.push_str(tail);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn translates_exact_bases_and_paired_rolled_stats() {
        let data = json!({
            "items": {"Metadata/Items/Example": {"name":"Elegant Plate"}},
            "translations": [{"name":"global","data":[
                {"ids":["fire_min","fire_max"], "English":[{"condition":[{},{}],"format":["#","#"],
                    "index_handlers":[[],[]],"string":"Adds {0} to {1} [Fire|Fire] Damage"}]},
                {"ids":["damage","disabled"], "English":[
                   {"condition":[{},{"min":1}],"format":["ignore","ignore"],"string":"No damage"},
                   {"condition":[{"min":1},{"min":0,"max":0}],"format":["#","ignore"],"string":"{0}% increased Physical Damage"}]},
                {"ids":["resist"], "English":[{"condition":[{}],"format":["+#"],"index_handlers":[[]],
                   "string":"{0}% to [Resistances|Fire Resistance]"}]}
            ]}]
        });
        let catalogue = Catalogue::new(&data.to_string()).unwrap();
        assert_eq!(
            catalogue.name("Metadata/Items/Example"),
            Some("Elegant Plate")
        );
        assert_eq!(catalogue.stat_label("resist"), "+#% to Fire Resistance");
        let (lines, unmatched) = catalogue.stat_lines(
            &json!({"damage":87,"resist":12,"fire_min":3,"fire_max":6,"future_roll":8}),
        );
        assert_eq!(
            lines,
            [
                "87% increased Physical Damage",
                "Adds 3 to 6 Fire Damage",
                "+12% to Fire Resistance"
            ]
        );
        assert_eq!(unmatched, ["future_roll: 8"]);
    }
}
