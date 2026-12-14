use serde::{Deserialize, Serialize};

pub const RELOAD_TARGET: &str = "OVEREXILE_RELOAD_TARGET";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameWindow {
    pub id: u64,
    pub game: Game,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Game {
    Poe1,
    Poe2,
}

impl std::fmt::Display for Game {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Poe1 => "PoE1",
            Self::Poe2 => "PoE2",
        })
    }
}

impl Game {
    /// SolvedExile uses its original, unqualified namespace for the classic planner.
    pub const fn storage_prefix(self) -> &'static str {
        match self {
            Self::Poe1 => "solved_exile_",
            Self::Poe2 => "solved_exile_poe2_",
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Poe1 => "poe1",
            Self::Poe2 => "poe2",
        }
    }

    /// Match the native caption, optionally followed by one parenthesized variant.
    pub fn from_window_title(title: &str) -> Option<Self> {
        let title = title.trim();
        let base = if let Some((base, suffix)) = title.split_once(" (") {
            let variant = suffix.strip_suffix(')')?;
            if variant.is_empty() || variant.contains(['(', ')', '\r', '\n']) {
                return None;
            }
            base
        } else {
            title
        };
        match base {
            "Path of Exile" | "流放之路" | "流亡黯道" | "패스 오브 엑자일" => {
                Some(Self::Poe1)
            }
            "Path of Exile 2"
            | "流放之路：降临"
            | "流放之路: 降临"
            | "流放之路:降临"
            | "《流亡黯道2》"
            | "패스 오브 엑자일 2" => Some(Self::Poe2),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_both_game_captions_without_matching_browser_or_launcher_titles() {
        for (title, expected) in [
            ("Path of Exile", Some(Game::Poe1)),
            ("Path of Exile (Vulkan)", Some(Game::Poe1)),
            ("Path of Exile 2", Some(Game::Poe2)),
            ("Path of Exile 2 (64-bit)", Some(Game::Poe2)),
            ("流放之路", Some(Game::Poe1)),
            ("流放之路：降临", Some(Game::Poe2)),
            ("流放之路: 降临 (Vulkan)", Some(Game::Poe2)),
            ("流亡黯道", Some(Game::Poe1)),
            ("《流亡黯道2》", Some(Game::Poe2)),
            ("패스 오브 엑자일", Some(Game::Poe1)),
            ("패스 오브 엑자일 2 (Vulkan)", Some(Game::Poe2)),
            ("《流亡黯道2》 - Chrome", None),
            ("流放之路：降临 — Firefox", None),
            ("流放之路：降临 启动器", None),
            ("  Path of Exile 2  ", Some(Game::Poe2)),
            ("Path of Exile 2 (Vulkan) — Firefox", None),
            ("Path of Exile 2 (Vulkan) - Solved Exile (Firefox)", None),
            ("Path of Exile 2 (Vulkan", None),
            ("Path of Exile ()", None),
            ("Path of Exile 2 Wiki", None),
            ("Path of Exile Launcher", None),
            ("Path of Exile 20", None),
        ] {
            assert_eq!(Game::from_window_title(title), expected, "{title}");
        }
    }
}
