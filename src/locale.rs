//! Solved Exile's application language, shared by the overlay's native hosts.
use serde::{Deserialize, Deserializer};
use std::{collections::BTreeMap, sync::LazyLock};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Locale(&'static str);

impl Default for Locale {
    fn default() -> Self {
        Self("en")
    }
}

impl Locale {
    pub fn parse(code: &str) -> Option<Self> {
        const SUPPORTED: [&str; 12] = [
            "en", "de", "fr", "es", "pt-BR", "ru", "ko", "ja", "th", "tr", "zh-CN", "zh-TW",
        ];
        SUPPORTED.into_iter().find(|&item| item == code).map(Self)
    }

    pub(crate) fn deserialize_optional<'de, D>(raw: D) -> Result<Option<Self>, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = serde_json::Value::deserialize(raw)?;
        Ok(value.as_str().and_then(Self::parse))
    }

    /// A loading or older document may omit the language during navigation.
    pub fn observe(&mut self, next: Option<Self>) -> bool {
        if let Some(next) = next {
            if *self != next {
                *self = next;
                return true;
            }
        }
        false
    }

    pub fn messages(self) -> &'static BTreeMap<String, String> {
        static EMPTY: BTreeMap<String, String> = BTreeMap::new();
        static CATALOG: LazyLock<BTreeMap<String, BTreeMap<String, String>>> =
            LazyLock::new(|| {
                serde_json::from_str(include_str!("../assets/overlay-locales.json"))
                    .expect("valid bundled overlay translations")
            });
        if self == Self::default() {
            return &EMPTY;
        }
        CATALOG.get(self.0).unwrap_or(&EMPTY)
    }

    pub fn text(self, source: &str) -> &str {
        self.messages().get(source).map_or(source, String::as_str)
    }
}
