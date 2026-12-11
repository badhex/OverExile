//! Retain only the selected public planner realm across relaunches. Build
//! data and account state remain in the site's own browser profile.
use std::{
    fs::File,
    io::{Read, Write},
    path::{Path, PathBuf},
};

use overexile::game::Game;

const LIVE_URL: &str = "https://app.solvedexile.com/poe2";
const PTR_URL: &str = "https://app.solvedexile.com/poe2/ptr";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Realm {
    Live,
    Ptr,
}

impl Realm {
    pub(super) fn parse(text: &str) -> Option<Self> {
        match text {
            "live" => Some(Self::Live),
            "ptr" => Some(Self::Ptr),
            _ => None,
        }
    }
    fn name(self) -> &'static str {
        match self {
            Self::Live => "live",
            Self::Ptr => "ptr",
        }
    }
}

pub(super) struct RealmPreference {
    file: PathBuf,
    current: Realm,
    recorded: Option<Realm>,
}

impl RealmPreference {
    pub(super) fn new(dir: &Path, initial: Option<Realm>) -> Self {
        let file = dir.join("planner-realm");
        let mut text = String::new();
        let recorded = File::open(&file)
            .and_then(|file| file.take(16).read_to_string(&mut text))
            .ok()
            .and_then(|_| Realm::parse(text.trim()));
        Self {
            file,
            current: initial.or(recorded).unwrap_or(Realm::Live),
            recorded,
        }
    }

    pub(super) fn is_ptr(&self) -> bool {
        self.current == Realm::Ptr
    }

    pub(super) fn url_for(&self, game: Game) -> &'static str {
        match game {
            Game::Poe1 => "https://app.solvedexile.com/poe1",
            Game::Poe2 => self.url(),
        }
    }

    fn url(&self) -> &'static str {
        match self.current {
            Realm::Live => LIVE_URL,
            Realm::Ptr => PTR_URL,
        }
    }

    pub(super) fn observe(&mut self, ptr: Option<bool>) {
        let Some(ptr) = ptr else { return };
        self.current = if ptr { Realm::Ptr } else { Realm::Live };
        if self.recorded == Some(self.current) {
            return;
        }
        self.recorded = Some(self.current);
        let result = (|| -> anyhow::Result<()> {
            let mut file = tempfile::NamedTempFile::new_in(
                self.file
                    .parent()
                    .expect("realm preference has a profile directory"),
            )?;
            writeln!(file, "{}", self.current.name())?;
            file.flush()?;
            file.persist(&self.file)?;
            Ok(())
        })();
        if let Err(error) = result {
            eprintln!("Cannot save planner realm preference: {error:#}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_relaunch_starts_in_the_last_selected_planner_realm() {
        let dir = tempfile::tempdir().unwrap();
        let mut first = RealmPreference::new(dir.path(), None);
        assert_eq!(first.url(), LIVE_URL);
        assert_eq!(
            first.url_for(Game::Poe1),
            "https://app.solvedexile.com/poe1"
        );
        first.observe(Some(true));
        let mut next = RealmPreference::new(dir.path(), None);
        assert_eq!(next.url(), PTR_URL);
        assert_eq!(next.url_for(Game::Poe1), "https://app.solvedexile.com/poe1");
        next.observe(None);
        assert_eq!(next.url(), PTR_URL);
        next.observe(Some(false));
        assert_eq!(RealmPreference::new(dir.path(), None).url(), LIVE_URL);
    }

    #[test]
    fn explicit_initial_realm_overrides_a_previous_choice() {
        let dir = tempfile::tempdir().unwrap();
        let mut realm = RealmPreference::new(dir.path(), Some(Realm::Ptr));
        assert_eq!(realm.url(), PTR_URL);
        realm.observe(Some(true));
        assert_eq!(
            RealmPreference::new(dir.path(), Some(Realm::Live)).url(),
            LIVE_URL
        );
        assert_eq!(RealmPreference::new(dir.path(), None).url(), PTR_URL);
    }
}
