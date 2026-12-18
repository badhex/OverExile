//! Explicit, portable local-build import. No source browser databases,
//! auth state, or other-origin data are involved.

use super::{read_limited, Game, MAX_LOCAL_BUILDS};
use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

const FORMAT: &str = "overexile-local-builds-v1";
const ORIGIN: &str = "https://app.solvedexile.com";
const MAX_FILE: usize = 8 * 1024 * 1024;
// The live bridge deliberately bounds the local library decoder to 2 MiB.
const MAX_LIBRARY: usize = 2 * 1024 * 1024;
const MAX_NAME: usize = 1024;
const MAX_NOTE: usize = 64 * 1024;
const MAX_JS_INTEGER: u64 = (1u64 << 53) - 1;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Bundle {
    format: String,
    #[serde(default = "super::legacy_planner_game")]
    game: Game,
    origin: String,
    builds: Vec<LocalBuild>,
    #[serde(default)]
    active: Option<LocalActive>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct LocalBuild {
    id: String,
    name: String,
    code: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    created_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    saved_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    summary: Option<Summary>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    auto_named: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    notes: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tags: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pinned: Option<bool>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Summary {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    class_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ascendancy: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    level: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    main_skill: Option<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct LocalActive {
    id: String,
    name: String,
    scope: String,
    library_code: String,
    source_value: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    auto_named: Option<bool>,
}

fn valid_id(id: &str) -> bool {
    id.starts_with("b_")
        && (3..=120).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn code_text(value: &str, prefix: &str) -> bool {
    value.starts_with(prefix)
        && value.len() > prefix.len()
        && value.len() <= MAX_LIBRARY
        && value.bytes().all(|b| b.is_ascii_graphic())
}

/// SolvedExile stores both its versioned share strings and URL-safe or
/// standard base64 zlib PoB codes. Treat them as opaque build data here.
pub(super) fn saved_code(value: &str) -> bool {
    if code_text(value, "SEB1:") || code_text(value, "SEJ1:") {
        return true;
    }
    if !(16..=MAX_LIBRARY).contains(&value.len()) {
        return false;
    }
    let bytes = value.trim_end_matches('=').as_bytes();
    value.len() - bytes.len() <= 2
        && matches!(bytes, [b'e', b'A' | b'F' | b'J' | b'N', ..])
        && bytes[2..]
            .iter()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'+' | b'/' | b'_' | b'-'))
}

fn build_valid(build: &LocalBuild) -> bool {
    valid_id(&build.id)
        && !build.name.trim().is_empty()
        && build.name.len() <= MAX_NAME
        && saved_code(&build.code)
        && [build.created_at, build.saved_at]
            .into_iter()
            .flatten()
            .all(|v| v <= MAX_JS_INTEGER)
        && build.notes.as_ref().is_none_or(|v| v.len() <= MAX_NOTE)
        && build
            .tags
            .as_ref()
            .is_none_or(|tags| tags.len() <= 128 && tags.iter().all(|t| t.len() <= 128))
        && build.summary.as_ref().is_none_or(|s| {
            [&s.class_name, &s.ascendancy, &s.main_skill]
                .into_iter()
                .filter_map(|v| v.as_ref())
                .all(|v| v.len() <= MAX_NAME)
                && s.level.is_none_or(|level| level <= 255)
        })
}

/// Import only the companion's explicitly exported, typed build data.
/// Every other field is rejected, including opaque model state.
pub fn import_browser_bundle(path: &Path) -> Result<BTreeMap<String, String>> {
    let bytes = read_limited(path, MAX_FILE)?;
    let bundle: Bundle = serde_json::from_slice(&bytes)
        .map_err(|_| anyhow::anyhow!("Invalid OverExile browser build file"))?;
    ensure!(
        bundle.format == FORMAT && bundle.origin == ORIGIN,
        "Unsupported browser build file"
    );
    ensure!(
        !bundle.builds.is_empty() && bundle.builds.len() <= MAX_LOCAL_BUILDS,
        "Invalid saved build count"
    );
    let mut ids = BTreeSet::new();
    for build in &bundle.builds {
        ensure!(
            build_valid(build) && ids.insert(&build.id),
            "Invalid or duplicate saved build"
        );
    }
    let library = serde_json::to_string(&bundle.builds)?;
    ensure!(
        library.len() <= MAX_LIBRARY,
        "Saved build library exceeds the overlay size limit"
    );
    let prefix = bundle.game.storage_prefix();
    let mut map = BTreeMap::from([(format!("{prefix}builds_v1"), library)]);
    if let Some(active) = bundle.active.filter(|active| {
        active.scope == "local"
            && valid_id(&active.id)
            && !active.name.trim().is_empty()
            && active.name.len() <= MAX_NAME
            && (code_text(&active.source_value, "code:")
                || (saved_code(&active.library_code) && active.source_value == active.library_code))
            && bundle
                .builds
                .iter()
                .any(|row| row.id == active.id && row.code == active.library_code)
    }) {
        map.insert(
            format!("{prefix}active_build"),
            serde_json::to_string(&active)?,
        );
    }
    Ok(map)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};
    use std::io::Write;
    use tempfile::NamedTempFile;

    fn fixture() -> Value {
        serde_json::from_str(include_str!(
            "../../tests/fixtures/browser-build-bundle.json"
        ))
        .unwrap()
    }

    fn load(value: &Value) -> anyhow::Result<std::collections::BTreeMap<String, String>> {
        let mut file = NamedTempFile::new().unwrap();
        serde_json::to_writer(&mut file, value).unwrap();
        file.flush().unwrap();
        import_browser_bundle(file.path())
    }

    #[test]
    fn classic_bundle_restores_only_the_classic_library_and_active_row() {
        let mut source = fixture();
        source["game"] = json!("poe1");
        let compressed = json!("eNrtTUvDMBDB7_oqBg");
        source["builds"][0]["code"] = compressed.clone();
        source["active"]["libraryCode"] = compressed.clone();
        source["active"]["sourceValue"] = compressed;
        let map = load(&source).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&map["solved_exile_builds_v1"]).unwrap(),
            source["builds"]
        );
        assert_eq!(
            serde_json::from_str::<Value>(&map["solved_exile_active_build"]).unwrap(),
            source["active"]
        );
        assert_eq!(map.len(), 2);
    }

    #[test]
    fn portable_file_preserves_code_backed_builds_and_linked_selection() {
        let source = fixture();
        let map = load(&source).unwrap();
        assert_eq!(map.len(), 2);
        assert_eq!(
            serde_json::from_str::<Value>(&map["solved_exile_poe2_builds_v1"]).unwrap(),
            source["builds"]
        );
        assert_eq!(
            serde_json::from_str::<Value>(&map["solved_exile_poe2_active_build"]).unwrap(),
            source["active"]
        );
    }

    #[test]
    fn updated_guide_keeps_its_sej1_library_code_and_selection() {
        let mut source = fixture();
        let code = "SEJ1:H4sIAAAAAAAAA81VUW_b";
        source["builds"][0]["code"] = json!(code);
        source["active"]["libraryCode"] = json!(code);
        let map = load(&source).unwrap();
        let active: Value = serde_json::from_str(&map["solved_exile_poe2_active_build"]).unwrap();
        assert_eq!(active["libraryCode"], code);
        source["builds"][0]["code"] = json!("SEJ1:");
        assert!(load(&source).is_err());
    }

    #[test]
    fn stale_or_account_selection_never_becomes_the_imported_active_build() {
        for change in [
            ("scope", json!("cloud")),
            ("id", json!("b_absent")),
            ("libraryCode", json!("SEB1:old")),
            ("sourceValue", json!("opaque-model")),
        ] {
            let mut source = fixture();
            source["active"][change.0] = change.1;
            let map = load(&source).unwrap();
            assert_eq!(map.len(), 1);
            assert!(map.contains_key("solved_exile_poe2_builds_v1"));
        }
    }

    #[test]
    fn rejects_foreign_malformed_or_credential_containing_bundles() {
        let edits: Vec<Box<dyn Fn(&mut Value)>> = vec![
            Box::new(|v| v["origin"] = json!("https://other.invalid")),
            Box::new(|v| v["format"] = json!("unknown")),
            Box::new(|v| v["builds"][0]["code"] = json!("not-a-build")),
            Box::new(|v| v["builds"][0]["id"] = json!("../other")),
            Box::new(|v| v["builds"][1]["id"] = json!("b_fixture")),
            Box::new(|v| v["builds"] = json!([])),
            Box::new(|v| v["auth"] = json!("placeholder")),
            Box::new(|v| v["builds"][0]["authToken"] = json!("placeholder")),
            Box::new(|v| v["builds"][0]["summary"]["access_token"] = json!("placeholder")),
            Box::new(|v| v["active"]["token"] = json!("placeholder")),
        ];
        for edit in edits {
            let mut value = fixture();
            edit(&mut value);
            assert!(load(&value).is_err());
        }
    }

    #[test]
    fn rejects_oversized_file_or_library() {
        let mut source = fixture();
        source["builds"][0]["code"] = json!(format!("SEB1:{}", "x".repeat(2 * 1024 * 1024)));
        assert!(load(&source).is_err());
        let mut file = NamedTempFile::new().unwrap();
        file.as_file_mut().set_len(8 * 1024 * 1024 + 1).unwrap();
        assert!(import_browser_bundle(file.path()).is_err());
    }
}
