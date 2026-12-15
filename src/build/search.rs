//! Passive search when Solved Exile renders its results on a canvas without publishing node IDs.
use fancy_regex::{Regex as Expression, RegexBuilder};
use regex::Regex;
use std::sync::LazyLock;
use unicode_normalization::UnicodeNormalization;

static SEPARATORS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^\p{L}\p{N}\p{M}]+").unwrap());
static TOKENS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"!?"(?:\\"|[^"])*"?|[^\s"]+"#).unwrap());
static OPERATORS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:^|\s)![^\s!]|[|\\^$*?\[\]()]|(?:^|[^0-9])\.|\.(?:[^0-9]|$)").unwrap()
});
static NESTED_REPEAT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\([^)]*[+*][^)]*\)[+*{]").unwrap());

fn normalize(value: &str) -> String {
    let lower = value.nfc().collect::<String>().to_lowercase();
    SEPARATORS.replace_all(&lower, " ").trim().to_owned()
}

pub(super) fn node_text(name: &str, stats: &[String], kind: &str) -> String {
    std::iter::once(name)
        .chain(stats.iter().map(String::as_str))
        .chain(std::iter::once(kind))
        .map(normalize)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

pub(super) enum NodeQuery {
    Id(u32),
    Words { terms: Vec<String>, id: Option<u32> },
    Filters(Vec<(bool, Matcher)>),
}

pub(super) enum Matcher {
    Literal(String),
    Regex(Expression),
}

impl NodeQuery {
    pub(super) fn parse(query: &str) -> Option<Self> {
        if query.len() > 256 {
            return None;
        }
        let composed = query.trim().nfc().collect::<String>();
        let query = composed.as_str();
        let numeric_id = |s: &str| s.parse::<u32>().ok().filter(|n| n.to_string() == s);
        if let Some(id) = query.strip_prefix('#') {
            return numeric_id(id.trim()).map(Self::Id);
        }
        let normalized = normalize(query);
        if normalized.chars().filter(|ch| *ch != ' ').take(2).count() < 2 {
            return None;
        }
        let advanced = OPERATORS.is_match(query)
            || (query.contains('+')
                && !query
                    .strip_prefix('+')
                    .is_some_and(|s| s.starts_with(|c: char| c.is_ascii_digit())));
        if !advanced {
            let mut terms = Vec::new();
            for token in TOKENS.find_iter(query) {
                let raw = token.as_str();
                let text = normalize(raw);
                if raw.starts_with('"') {
                    if !text.is_empty() {
                        terms.push(text);
                    }
                } else {
                    terms.extend(text.split_whitespace().map(str::to_owned));
                }
            }
            return Some(Self::Words {
                terms,
                id: numeric_id(query),
            });
        }
        let mut terms = Vec::<(bool, String)>::new();
        let mut join = false;
        for token in TOKENS.find_iter(query) {
            let token = token.as_str();
            if token == "|" {
                join = true;
                continue;
            }
            let (negated, text) = token
                .strip_prefix('!')
                .map_or((false, token), |t| (true, t));
            let text = text.trim_matches('"').replace(r#"\""#, "\"");
            if text.is_empty() {
                continue;
            }
            if join {
                join = false;
                if let Some((_, previous)) = terms.last_mut() {
                    previous.push('|');
                    previous.push_str(&text);
                    continue;
                }
            }
            terms.push((negated, text));
        }
        let filters = terms
            .into_iter()
            .map(|(negated, text)| {
                let pattern = alternatives(&text);
                let matcher = if pattern.is_empty() || NESTED_REPEAT.is_match(&pattern) {
                    None
                } else {
                    RegexBuilder::new(&pattern)
                        .case_insensitive(true)
                        .multi_line(true)
                        .backtrack_limit(10_000)
                        .delegate_size_limit(512 * 1024)
                        .build()
                        .ok()
                };
                (
                    negated,
                    matcher.map_or_else(|| Matcher::Literal(text.to_lowercase()), Matcher::Regex),
                )
            })
            .collect();
        Some(Self::Filters(filters))
    }

    // Stop the whole search on a regex resource limit, before scanning further nodes.
    pub(super) fn matches(&self, id: u32, text: &str) -> Option<bool> {
        match self {
            Self::Id(wanted) => Some(*wanted == id),
            Self::Words {
                terms,
                id: numeric_id,
            } => Some(*numeric_id == Some(id) || terms.iter().all(|word| text.contains(word))),
            Self::Filters(filters) => {
                for (negated, matcher) in filters {
                    let matched = match matcher {
                        Matcher::Literal(term) => text.contains(term),
                        Matcher::Regex(expr) => expr.is_match(text).ok()?,
                    };
                    if matched == *negated {
                        return Some(false);
                    }
                }
                Some(true)
            }
        }
    }
}

// Empty top-level alternatives are ignored. Pipes within a group or character class
// and escaped pipes retain their regex meaning. A leading + on a roll is literal.
fn alternatives(term: &str) -> String {
    let mut branches = Vec::new();
    let mut start = 0;
    let mut escaped = false;
    let mut in_class = false;
    let mut depth = 0usize;
    for (index, ch) in term.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' => escaped = true,
            '[' => in_class = true,
            ']' => in_class = false,
            '(' if !in_class => depth += 1,
            ')' if !in_class => depth = depth.saturating_sub(1),
            '|' if !in_class && depth == 0 => {
                branches.push(&term[start..index]);
                start = index + 1;
            }
            _ => (),
        }
    }
    branches.push(&term[start..]);
    branches
        .into_iter()
        .filter(|s| !s.is_empty())
        .map(|s| {
            if s.strip_prefix('+').is_some_and(|rest| {
                rest.is_empty() || rest.starts_with(|c: char| c.is_ascii_digit())
            }) {
                format!(r"\{s}")
            } else {
                s.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join("|")
}
