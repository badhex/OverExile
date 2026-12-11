//! The per-character Active Build saved by PoE2 when the client exits.

use super::{existing_guide, read_limited, GUIDE_FILENAME, GUIDE_NAME, MAX_CONFIG_BYTES};
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use std::{
    fs,
    io::Write,
    ops::Range,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime},
};
use tempfile::NamedTempFile;

const CONFIG_NAME: &str = "poe2_production_Config.ini";

// The game uses file:C:/... even when the host path is inside a Proton prefix.
fn game_directory(directory: &Path) -> Option<String> {
    let path = directory.to_str()?.replace('\\', "/");
    let path = path.strip_prefix("//?/").unwrap_or(&path);
    if let Some((_, drive_path)) = path.rsplit_once("/pfx/drive_c/") {
        return Some(format!("file:C:/{drive_path}"));
    }
    if path.as_bytes().get(1..3) == Some(b":/") && path.as_bytes()[0].is_ascii_alphabetic() {
        return Some(format!("file:{path}"));
    }
    None
}

fn local_parent(entry: &Value) -> Option<&str> {
    let (parent, name) = entry.get("path")?.as_str()?.rsplit_once('/')?;
    (parent.starts_with("file:")
        && parent
            .rsplit('/')
            .next()?
            .eq_ignore_ascii_case("BuildPlanner")
        && name.to_ascii_lowercase().ends_with(".build"))
    .then_some(parent)
}

// Keep the framing of the INI intact, including its BOM, line endings and unrelated sections.
fn preference_line(text: &str) -> Result<Option<(Range<usize>, bool)>> {
    let mut position = 0;
    let mut in_ui = false;
    let mut insert_at = None;
    let mut value = None;
    for line in text.split_inclusive('\n') {
        let content = line.trim_end_matches(['\r', '\n']);
        let trimmed = content.trim_start_matches('\u{feff}').trim();
        if trimmed.starts_with('[') {
            in_ui = trimmed.eq_ignore_ascii_case("[UI]");
            if in_ui {
                ensure!(insert_at.is_none(), "Duplicate UI sections in PoE2 config");
                insert_at = Some(position + line.len());
            }
        } else if in_ui {
            if let Some((key, _)) = content.split_once('=') {
                if key.trim().eq_ignore_ascii_case("active_builds") {
                    ensure!(value.is_none(), "Duplicate active_builds in PoE2 config");
                    value = Some(position + key.len() + 1..position + content.len());
                }
            }
        }
        position += line.len();
    }
    Ok(value
        .map(|r| (r, true))
        .or_else(|| insert_at.map(|i| (i..i, false))))
}

fn updated(text: &str, directory: &Path, character: Option<&str>) -> Result<Option<String>> {
    let Some((range, existing)) = preference_line(text)? else {
        return Ok(None);
    };
    let mut entries: Vec<Value> = if existing {
        serde_json::from_str(&text[range.clone()])
            .context("Unrecognized PoE2 active_builds format")?
    } else {
        Vec::new()
    };
    ensure!(
        entries
            .iter()
            .all(|e| e["character"].as_str().is_some_and(|s| !s.is_empty())
                && (e["path"].is_string() || e["path"].is_null())),
        "Unrecognized PoE2 character guide entry"
    );
    let index = match character {
        Some(name) => {
            ensure!(
                !name.trim().is_empty() && !name.chars().any(char::is_control),
                "Invalid PoE2 character name"
            );
            let mut matches = entries.iter().enumerate().filter(|(_, e)| {
                e["character"]
                    .as_str()
                    .is_some_and(|c| c.eq_ignore_ascii_case(name))
            });
            let first = matches.next().map(|(i, _)| i);
            ensure!(
                matches.next().is_none(),
                "Ambiguous character in PoE2 config"
            );
            first.unwrap_or(entries.len())
        }
        None if entries.len() == 1 => 0,
        None => return Ok(None),
    };
    let derived = game_directory(directory);
    let mut recorded = entries.iter().filter_map(local_parent);
    let parent = if let Some(native) = derived.as_deref() {
        recorded
            .find(|p| p.eq_ignore_ascii_case(native))
            .unwrap_or(native)
    } else if let Some(previous) = entries.get(index).and_then(local_parent) {
        previous
    } else {
        let Some(first) = recorded.next() else {
            return Ok(None);
        };
        if !recorded.all(|p| p == first) {
            return Ok(None);
        }
        first
    };
    let reference = format!("{parent}/{GUIDE_FILENAME}");
    if index == entries.len() {
        entries.push(json!({"character":character, "path":reference}));
    } else {
        if entries[index]["path"].as_str() == Some(&reference) {
            return Ok(None);
        }
        entries[index]["path"] = Value::String(reference);
    }
    let json = serde_json::to_string(&entries)?;
    let mut out = text.to_owned();
    if existing {
        out.replace_range(range, &json);
    } else {
        let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
        let start = if text[..range.start].ends_with('\n') {
            ""
        } else {
            newline
        };
        out.replace_range(range, &format!("{start}active_builds={json}{newline}"));
    }
    Ok(Some(out))
}

fn select(directory: &Path, config: &Path, character: Option<&str>) -> Result<bool> {
    let meta = fs::symlink_metadata(config)?;
    ensure!(meta.is_file(), "PoE2 config is not a regular file");
    let original = read_limited(config, MAX_CONFIG_BYTES)?;
    let Some(replacement) = updated(std::str::from_utf8(&original)?, directory, character)? else {
        return Ok(false);
    };
    let Some(bytes) = existing_guide(&directory.join(GUIDE_FILENAME))? else {
        return Ok(false);
    };
    if serde_json::from_slice::<Value>(&bytes)?["name"] != GUIDE_NAME {
        return Ok(false);
    }
    let mut temp = NamedTempFile::new_in(config.parent().context("PoE2 config parent")?)?;
    temp.as_file().set_permissions(meta.permissions())?;
    temp.write_all(replacement.as_bytes())?;
    temp.as_file().sync_all()?;
    ensure!(
        fs::symlink_metadata(config)?.is_file()
            && read_limited(config, MAX_CONFIG_BYTES)? == original,
        "PoE2 settings changed during guide selection"
    );
    temp.persist(config).map_err(|e| e.error)?;
    Ok(true)
}

type Stamp = (SystemTime, u64);
fn stamp(path: &Path) -> Option<Stamp> {
    let meta = fs::symlink_metadata(path).ok()?;
    meta.is_file()
        .then_some((meta.modified().ok()?, meta.len()))
}

/// Called by the existing window monitor while waiting for PoE2. Its settings
/// can be rewritten after its window closes. Wait for a stable save before editing.
pub struct GuidePreference {
    directory: PathBuf,
    config: PathBuf,
    character: Option<String>,
    next: Instant,
    observed: Option<(Stamp, Stamp)>,
    settled: bool,
}
impl GuidePreference {
    pub fn new(directory: Option<&Path>, character: Option<&str>) -> Option<Self> {
        let directory = directory?;
        if !directory
            .file_name()?
            .to_str()?
            .eq_ignore_ascii_case("BuildPlanner")
        {
            return None;
        }
        Some(Self {
            directory: directory.to_owned(),
            config: directory.parent()?.join(CONFIG_NAME),
            character: character.map(str::to_owned),
            next: Instant::now(),
            observed: None,
            settled: false,
        })
    }
    pub fn poll(&mut self, game_open: bool, now: Instant) {
        if game_open {
            self.observed = None;
            self.settled = false;
            self.next = now + Duration::from_secs(1);
            return;
        }
        if now < self.next {
            return;
        }
        self.next = now + Duration::from_secs(1);
        let versions = stamp(&self.config).zip(stamp(&self.directory.join(GUIDE_FILENAME)));
        if self.observed != versions {
            self.observed = versions;
            self.settled = false;
            return;
        }
        if versions.is_none() || self.settled {
            return;
        }
        match select(&self.directory, &self.config, self.character.as_deref()) {
            Ok(changed) => {
                self.settled = true;
                if changed {
                    eprintln!("Selected OverExile in the saved PoE2 character config.");
                }
            }
            Err(error) => {
                eprintln!("PoE2 saved guide selection is waiting: {error}");
                self.next = now + Duration::from_secs(30);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tempfile::tempdir;

    const LOCAL: &str = "file:C:/users/Player/Documents/My Games/Path of Exile 2/BuildPlanner/";

    fn fixture() -> (tempfile::TempDir, PathBuf) {
        let temp = tempdir().unwrap();
        let dir = temp
            .path()
            .join("pfx/drive_c/users/Player/Documents/My Games/Path of Exile 2/BuildPlanner");
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join(GUIDE_FILENAME),
            serde_json::to_vec(&super::super::guide_document(None, vec![])).unwrap(),
        )
        .unwrap();
        (temp, dir)
    }
    fn rows(text: &str) -> Value {
        serde_json::from_str(
            text.lines()
                .find_map(|l| l.strip_prefix("active_builds="))
                .unwrap(),
        )
        .unwrap()
    }

    #[test]
    fn selects_the_sole_saved_character_and_preserves_the_rest_of_the_ini() {
        let (_temp, dir) = fixture();
        let path = dir.parent().unwrap().join(CONFIG_NAME);
        let prefix = "\u{feff}[UI]\r\nother=keep\r\nactive_builds=";
        let suffix = "\r\n[DISPLAY]\r\nvalue=é\r\n";
        let before = format!(
            "{prefix}[{{\"character\":\"Ranger\",\"path\":\"{LOCAL}test.build\"}}]{suffix}"
        );
        fs::write(&path, &before).unwrap();
        assert!(select(&dir, &path, None).unwrap());
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            before.replace("test.build", GUIDE_FILENAME)
        );
        assert!(!select(&dir, &path, None).unwrap());
    }

    #[test]
    fn uses_an_explicit_character_for_multiple_or_new_entries() {
        let (_temp, dir) = fixture();
        let path = dir.parent().unwrap().join(CONFIG_NAME);
        let entries = json!([{"character":"A","path":"web:other","extra":12},{"character":"B","path":"web:second"}]);
        let before = format!("[UI]\nactive_builds={entries}\n");
        fs::write(&path, &before).unwrap();
        assert!(!select(&dir, &path, None).unwrap());
        assert_eq!(fs::read_to_string(&path).unwrap(), before);
        assert!(select(&dir, &path, Some("B")).unwrap());
        let after = rows(&fs::read_to_string(&path).unwrap());
        assert_eq!(after[0], entries[0]);
        assert_eq!(after[1]["path"], format!("{LOCAL}{GUIDE_FILENAME}"));
        assert!(select(&dir, &path, Some("New")).unwrap());
        let added = rows(&fs::read_to_string(&path).unwrap());
        assert_eq!(added[0], entries[0]);
        assert_eq!(added[1], after[1]);
        assert_eq!(added[2]["character"], "New");
    }

    #[test]
    fn adds_a_missing_preference_only_for_a_named_character() {
        let (_temp, dir) = fixture();
        let path = dir.parent().unwrap().join(CONFIG_NAME);
        fs::write(
            &path,
            "[UI]\r\ncolour=bright\r\n[DISPLAY]\r\nactive_builds=unrelated",
        )
        .unwrap();
        assert!(!select(&dir, &path, None).unwrap());
        assert!(select(&dir, &path, Some("Witch")).unwrap());
        let after = fs::read_to_string(&path).unwrap();
        assert!(after.ends_with("colour=bright\r\n[DISPLAY]\r\nactive_builds=unrelated"));
        assert_eq!(
            rows(&after)[0],
            json!({"character":"Witch","path":format!("{LOCAL}{GUIDE_FILENAME}")})
        );
    }

    #[test]
    fn preserves_unrecognized_settings_and_unmanaged_guide_files() {
        let (_temp, dir) = fixture();
        let path = dir.parent().unwrap().join(CONFIG_NAME);
        for original in [
            "[UI]\nactive_builds=bad",
            "[UI]\nactive_builds=[]\nactive_builds=[]",
            "[UI]\n[UI]\n",
        ] {
            fs::write(&path, original).unwrap();
            assert!(select(&dir, &path, Some("Witch")).is_err());
            assert_eq!(fs::read_to_string(&path).unwrap(), original);
        }
        fs::write(&path, "[UI]\n").unwrap();
        fs::write(
            dir.join(GUIDE_FILENAME),
            r#"{"name":"OverExile","author":"Someone else"}"#,
        )
        .unwrap();
        assert!(select(&dir, &path, Some("Witch")).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "[UI]\n");
    }

    #[test]
    fn waits_for_game_exit_and_reconciles_late_config_saves() {
        let (_temp, dir) = fixture();
        let path = dir.parent().unwrap().join(CONFIG_NAME);
        let before = "[UI]\nactive_builds=[{\"character\":\"Ranger\",\"path\":null}]\n";
        fs::write(&path, before).unwrap();
        let mut preference = GuidePreference::new(Some(&dir), None).unwrap();
        let now = Instant::now();
        let at = |s| now + Duration::from_secs(s);
        preference.poll(true, at(0));
        preference.poll(false, at(1));
        assert_eq!(fs::read_to_string(&path).unwrap(), before);
        preference.poll(false, at(2));
        assert_eq!(
            rows(&fs::read_to_string(&path).unwrap())[0]["path"],
            format!("{LOCAL}{GUIDE_FILENAME}")
        );
        preference.poll(false, at(3));
        preference.poll(false, at(4));
        fs::write(&path, before).unwrap();
        preference.poll(false, at(5));
        preference.poll(false, at(6));
        assert_eq!(
            rows(&fs::read_to_string(&path).unwrap())[0]["path"],
            format!("{LOCAL}{GUIDE_FILENAME}")
        );
    }

    #[test]
    fn uses_the_recorded_game_path_for_a_redirected_documents_directory() {
        let text = format!(
            "[UI]\nactive_builds=[{{\"character\":\"A\",\"path\":\"{LOCAL}other.build\"}}]"
        );
        let updated = updated(&text, Path::new("/mounted/Documents/BuildPlanner"), None)
            .unwrap()
            .unwrap();
        assert_eq!(
            rows(&updated)[0]["path"],
            format!("{LOCAL}{GUIDE_FILENAME}")
        );
        assert!(GuidePreference::new(Some(Path::new("/unrelated/export")), Some("A")).is_none());
        assert!(GuidePreference::new(None, Some("A")).is_none());
    }
}
