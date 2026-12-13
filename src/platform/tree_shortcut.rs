//! Only the foreground game's configured passive-tree shortcut and Escape produce a presentation hint.
use overexile::{build::game_settings_directories, game::Game};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime},
};

pub(crate) const SHIFT: u8 = 1;
pub(crate) const CTRL: u8 = 2;
pub(crate) const ALT: u8 = 4;
pub(crate) const SUPER: u8 = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Binding {
    pub key: u16,
    pub modifiers: u8,
}

impl Default for Binding {
    fn default() -> Self {
        Self {
            key: u16::from(b'P'),
            modifiers: 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TreeAction {
    Toggle,
    Open,
    Close,
}

impl TreeAction {
    pub(crate) fn apply(self, open: bool) -> bool {
        match self {
            Self::Toggle => !open,
            Self::Open => true,
            Self::Close => false,
        }
    }
    pub(crate) fn record(
        slot: &mut Option<Self>,
        key: u16,
        modifiers: u8,
        binding: Option<Binding>,
    ) {
        if key == 27 && modifiers == 0 {
            *slot = Some(Self::Close);
        } else if binding == Some(Binding { key, modifiers }) {
            *slot = match *slot {
                None => Some(Self::Toggle),
                Some(Self::Toggle) => None,
                Some(Self::Close) => Some(Self::Open),
                Some(Self::Open) => Some(Self::Close),
            };
        }
    }
}

fn parse_binding(value: &str) -> Option<Binding> {
    let mut words = value.split_whitespace();
    let key = words.next()?.parse().ok()?;
    let modifiers = match words.next() {
        None | Some("0") => 0,
        Some("1") => SHIFT,
        Some("2") => CTRL,
        Some("3") => ALT,
        _ => return None,
    };
    ((8..=254).contains(&key) && words.next().is_none()).then_some(Binding { key, modifiers })
}

fn parse(text: &str) -> Option<Binding> {
    let mut section = "";
    let mut standard = Some(Binding::default());
    let mut wasd = None;
    let mut input_mode = "";
    let mut last_keyboard_mode = "";
    let mut legacy_wasd = false;
    for line in text.trim_start_matches('\u{feff}').lines().map(str::trim) {
        if line.starts_with('[') {
            section = line;
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let (key, value) = (key.trim(), value.trim());
        if key.eq_ignore_ascii_case("open_passive_skills_panel") {
            if section.eq_ignore_ascii_case("[ACTION_KEYS]") {
                standard = parse_binding(value);
            } else if section.eq_ignore_ascii_case("[WASD_ACTION_KEYS]") {
                wasd = Some(parse_binding(value));
            }
        } else if section.eq_ignore_ascii_case("[GENERAL]") {
            if key.eq_ignore_ascii_case("user_input_mode") {
                input_mode = value;
            } else if key.eq_ignore_ascii_case("last_selected_KBM_input_mode") {
                last_keyboard_mode = value;
            }
        } else if section.eq_ignore_ascii_case("[UI]")
            && key.eq_ignore_ascii_case("use_wasd_to_move")
        {
            legacy_wasd = value.eq_ignore_ascii_case("true");
        }
    }
    // Controller/automatic input can return to the last keyboard scheme on a key press.
    let keyboard_mode = if input_mode.is_empty()
        || input_mode.eq_ignore_ascii_case("controller")
        || input_mode.eq_ignore_ascii_case("gamepad")
        || input_mode.eq_ignore_ascii_case("auto")
    {
        last_keyboard_mode
    } else {
        input_mode
    };
    if keyboard_mode.eq_ignore_ascii_case("wasd") || (keyboard_mode.is_empty() && legacy_wasd) {
        wasd.unwrap_or(standard)
    } else {
        standard
    }
}

pub(crate) struct BindingSettings {
    paths: Vec<PathBuf>,
    stamp: Option<(usize, Option<SystemTime>, u64)>,
    next: Instant,
    binding: Option<Binding>,
}

impl BindingSettings {
    pub(crate) fn new(game: Game, planner_dir: Option<&Path>) -> Self {
        let filename = match game {
            Game::Poe1 => "production_Config.ini",
            Game::Poe2 => "poe2_production_Config.ini",
        };
        let paths = planner_dir
            .filter(|_| game == Game::Poe2)
            .and_then(Path::parent)
            .map(Path::to_owned)
            .into_iter()
            .chain(game_settings_directories(game))
            .map(|dir| dir.join(filename))
            .collect();
        Self {
            paths,
            stamp: None,
            next: Instant::now(),
            binding: Some(Binding::default()),
        }
    }
    pub(crate) fn current(&mut self, now: Instant) -> Option<Binding> {
        if now >= self.next {
            self.next = now + Duration::from_secs(2);
            let stamp = self.paths.iter().enumerate().find_map(|(i, p)| {
                let m = fs::metadata(p).ok()?;
                m.is_file().then(|| (i, m.modified().ok(), m.len()))
            });
            if stamp != self.stamp {
                self.binding = match stamp {
                    None => Some(Binding::default()),
                    Some((i, _, len)) if len <= 2 * 1024 * 1024 => {
                        let mut contents = String::new();
                        fs::File::open(&self.paths[i])
                            .and_then(|f| f.take(2 * 1024 * 1024 + 1).read_to_string(&mut contents))
                            .ok()
                            .filter(|&len| len <= 2 * 1024 * 1024)
                            .and_then(|_| parse(&contents))
                    }
                    _ => None,
                };
                self.stamp = stamp;
            }
        }
        self.binding
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn poe2_uses_the_active_keyboard_scheme_including_its_own_unbound_setting() {
        let settings = "[ACTION_KEYS]\nopen_passive_skills_panel=80\n[WASD_ACTION_KEYS]\nopen_passive_skills_panel=118 2\n";
        let read = |mode| {
            parse(&format!(
                "{settings}[GENERAL]\nuser_input_mode={mode}\nlast_selected_KBM_input_mode=wasd"
            ))
        };
        let f7 = Some(Binding {
            key: 118,
            modifiers: CTRL,
        });
        assert_eq!(read("wasd"), f7);
        assert_eq!(read("controller"), f7);
        assert_eq!(read("mouse"), Some(Binding::default()));
        assert_eq!(parse(&format!("{settings}[UI]\nuse_wasd_to_move=true")), f7);
        assert_eq!(
            parse(&format!(
                "{}[GENERAL]\nuser_input_mode=wasd",
                settings.replace("118 2", "0")
            )),
            None
        );
    }
    #[test]
    fn reloads_a_changed_binding_and_keeps_order_when_escape_and_toggle_share_a_poll() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("poe2_production_Config.ini");
        fs::write(&path, "[ACTION_KEYS]\nopen_passive_skills_panel=80\n").unwrap();
        let now = Instant::now();
        let mut settings = BindingSettings {
            paths: vec![path.clone()],
            stamp: None,
            next: now,
            binding: None,
        };
        assert_eq!(settings.current(now), Some(Binding::default()));
        fs::write(&path, "[ACTION_KEYS]\nopen_passive_skills_panel=118 2\n").unwrap();
        let binding = settings.current(now + Duration::from_secs(3));
        let mut action = None;
        TreeAction::record(&mut action, 80, 0, binding);
        TreeAction::record(&mut action, 118, 0, binding);
        assert_eq!(action, None);
        TreeAction::record(&mut action, 27, 0, binding);
        TreeAction::record(&mut action, 118, CTRL, binding);
        assert_eq!(action, Some(TreeAction::Open));
        TreeAction::record(&mut action, 27, 0, binding);
        assert_eq!(action, Some(TreeAction::Close));
    }
    #[test]
    fn reads_game_binding_in_its_section_and_honors_an_unbound_or_unknown_chord() {
        let read = |value| {
            parse(&format!("\u{feff}[UI]\r\nopen_passive_skills_panel=65\r\n[ACTION_KEYS]\r\nopen_passive_skills_panel={value}\r\n"))
        };
        assert_eq!(read("80"), Some(Binding::default()));
        assert_eq!(
            read("118 2"),
            Some(Binding {
                key: 118,
                modifiers: CTRL
            })
        );
        assert_eq!(
            read("75 3"),
            Some(Binding {
                key: 75,
                modifiers: ALT
            })
        );
        assert_eq!(
            read("75 1"),
            Some(Binding {
                key: 75,
                modifiers: SHIFT
            })
        );
        assert_eq!(read("0"), None);
        assert_eq!(read("80 7"), None);
        assert_eq!(read("80 2 3"), None);
    }
}
