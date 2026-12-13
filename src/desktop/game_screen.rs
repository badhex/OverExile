use overexile::{
    game::Game,
    overlay::{GuideKind, Mode, Snapshot},
    vision::{GemcuttingPanel, GuidePanels},
};
use serde::Serialize;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub(super) struct GamePanel {
    pub kind: GuideKind,
    /// Top corner of the launcher nearest the game center, in normalized game-window coordinates.
    pub anchor: [f64; 2],
    /// Inner edge of the game panel, in the same horizontal coordinates.
    pub edge: f64,
    /// Inner edge of the other side panel, while both are visible.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub opposite_edge: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub opposite_anchor: Option<[f64; 2]>,
    /// PoE1 places both guide launchers in the Inventory window.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub inventory_skills: bool,
    /// Free horizontal interval beside the centered Gemcutting window.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gemcutting_space: Option<[f64; 2]>,
    /// Both launchers remain available over a foreground passive tree.
    pub tree: bool,
}

impl GamePanel {
    fn for_gemcutting(gems: GemcuttingPanel, panels: GuidePanels) -> Self {
        let inventory = panels.inventory;
        let mut left = [panels.skills.map_or(0., |p| p.edge), gems.left];
        let mut right = [gems.right, inventory.map_or(1., |p| p.edge)];
        // With a side panel on both sides the picker can overlap both.
        // Still keep the whole category list and gem grid accessible.
        if left[0] >= left[1] && right[0] >= right[1] {
            left[0] = 0.;
            right[1] = 1.;
        }
        let (space, edge) = if right[1] - right[0] >= left[1] - left[0] {
            (right, gems.right)
        } else {
            (left, gems.left)
        };
        Self {
            kind: GuideKind::Skills,
            // Anchor to the outside edge, leaving the gem grid and filter free.
            anchor: [edge, gems.top],
            edge,
            opposite_edge: None,
            opposite_anchor: inventory.map(|p| [p.anchor[0].max(gems.right), p.anchor[1]]),
            inventory_skills: false,
            gemcutting_space: Some(space),
            tree: false,
        }
    }

    fn moved_from(self, previous: Self, viewport: [f64; 2]) -> bool {
        // The animated Skills border can move the measured inner edge by up
        // to 12 px at 1440p while the launcher remains in the same place.
        let [width, height] = viewport;
        let moved = |a: [f64; 2], b: [f64; 2]| {
            (a[0] - b[0]).abs() * width > 4. || (a[1] - b[1]).abs() * height > 4.
        };
        moved(self.anchor, previous.anchor)
            || self
                .opposite_anchor
                .zip(previous.opposite_anchor)
                .is_some_and(|(a, b)| moved(a, b))
            || (self.edge - previous.edge).abs() * width > 12.
            || self
                .gemcutting_space
                .zip(previous.gemcutting_space)
                .is_some_and(|(a, b)| {
                    a.into_iter()
                        .zip(b)
                        .any(|(x, y)| (x - y).abs() * width > 4.)
                })
            || match (self.opposite_edge, previous.opposite_edge) {
                (Some(a), Some(b)) => (a - b).abs() * width > 12.,
                (a, b) => a != b,
            }
    }

    pub fn status(self) -> &'static str {
        if self.inventory_skills || self.opposite_anchor.is_some() {
            return "Items and Skills guides";
        }
        match self.kind {
            GuideKind::Inventory => "Inventory · Items guide",
            GuideKind::Skills => "Skills guide",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Screen {
    Passives,
    Guide(GuideKind),
}

/// Remember opening order on the capture thread, before the latest-frame
/// mailbox can coalesce an intermediate frame seen by the game.
pub(super) struct ScreenHistory {
    game: Game,
    open: Vec<Screen>,
    tree_opening: u64,
    passives_open: bool,
}

impl ScreenHistory {
    pub fn new(game: Game) -> Self {
        Self {
            game,
            open: Vec::new(),
            tree_opening: 0,
            passives_open: false,
        }
    }

    pub fn reset_window(&mut self) {
        self.open.clear();
        self.passives_open = false;
    }

    // A close and reopen can happen entirely between two authorized samples.
    // Require a new header match and give it the requested opening identity.
    pub fn expect_opening(&mut self, opening: u64) {
        if opening > self.tree_opening {
            self.tree_opening = opening - 1;
            self.close_passives();
        }
    }

    pub fn close_passives(&mut self) {
        self.open.retain(|screen| *screen != Screen::Passives);
        self.passives_open = false;
    }

    pub fn foreground_tree_opening(&self) -> Option<u64> {
        (self.open.last() == Some(&Screen::Passives)).then_some(self.tree_opening)
    }

    pub fn observe(&mut self, passives: bool, panels: GuidePanels) -> (bool, Option<GamePanel>) {
        use GuideKind::{Inventory, Skills};
        use Screen::{Guide, Passives};
        if passives && !self.passives_open {
            self.tree_opening += 1;
            self.passives_open = true;
        } else if !passives && panels == GuidePanels::default() {
            // A side panel can hide the passive chrome without closing the tree.
            self.passives_open = false;
        }
        let visible = |screen: Screen| match screen {
            Passives => passives,
            Guide(Inventory) => panels.inventory.is_some(),
            Guide(Skills) => panels.skills.is_some(),
        };
        self.open.retain(|screen| visible(*screen));
        // If the first capture already contains several screens there is no
        // observed opening order. Prefer a side panel in that one case.
        for screen in [Passives, Guide(Inventory), Guide(Skills)] {
            if visible(screen) && !self.open.contains(&screen) {
                self.open.push(screen);
            }
        }
        if let Some(gems) = panels.gemcutting {
            return (false, Some(GamePanel::for_gemcutting(gems, panels)));
        }
        let tree = self.open.last() == Some(&Passives);
        let classic = self.game == Game::Poe1;
        let screen = if classic {
            // Character still bounds the canvas and participates in opening
            // order. Only Inventory owns guide buttons in the classic UI.
            panels.inventory.map(|_| Guide(Inventory))
        } else if tree && panels.inventory.is_some() && panels.skills.is_some() {
            self.open
                .iter()
                .rev()
                .find(|s| matches!(s, Guide(_)))
                .copied()
        } else {
            self.open.last().copied()
        };
        let game_panel = if let Some(Guide(kind)) = screen {
            let (position, opposite) = match kind {
                Inventory => (panels.inventory, panels.skills),
                Skills => (panels.skills, panels.inventory),
            };
            position.map(|position| GamePanel {
                kind,
                anchor: position.anchor,
                edge: position.edge,
                opposite_edge: opposite.map(|p| p.edge),
                opposite_anchor: opposite.filter(|_| !classic).map(|p| p.anchor),
                inventory_skills: classic,
                gemcutting_space: None,
                tree,
            })
        } else {
            None
        };
        (tree, game_panel)
    }
}

/// Wait for a fresh matching browser layout before installing its native
/// input mask. A full planner snapshot can arrive while a side panel opens.
#[derive(Default)]
pub(super) struct GuidePresentation {
    panel: Option<GamePanel>,
    tree_opening: Option<u64>,
    context: u64,
    changed_at: Option<Instant>,
    last_sent: Option<Instant>,
}

impl GuidePresentation {
    pub fn synchronize(
        &mut self,
        panel: Option<GamePanel>,
        tree_opening: Option<u64>,
        snapshot: Option<&Snapshot>,
        received_at: Instant,
        now: Instant,
    ) -> (Option<String>, bool) {
        let layout = |p: GamePanel| {
            (
                p.kind,
                p.opposite_anchor.is_some(),
                p.inventory_skills,
                p.gemcutting_space.map(|space| p.edge == space[0]),
                p.tree,
            )
        };
        let changed =
            panel.map(layout) != self.panel.map(layout) || tree_opening != self.tree_opening;
        let moved = self.panel.zip(panel).is_some_and(|(previous, current)| {
            let viewport = snapshot.and_then(|s| s.viewport).unwrap_or([1920., 1080.]);
            current.moved_from(previous, viewport)
        });
        // Opening an already prepared Game tree only changes its opening ID.
        // Its measured input regions are valid while the browser receives that ID.
        let prepared_tree = changed
            && tree_opening.is_some()
            && self.panel.is_none()
            && panel.is_none()
            && snapshot.is_some_and(|s| {
                s.mode == Mode::Game
                    && s.tree
                    && s.game_panel.is_none()
                    && s.guide_buttons.is_none()
                    && s.guide_context == self.context
            });
        if changed {
            self.tree_opening = tree_opening;
            if !prepared_tree {
                self.changed_at = Some(now);
                self.context += 1;
            }
        }
        if changed || moved {
            self.panel = panel;
        }
        let matches = snapshot.is_some_and(|s| {
            s.guide_context == self.context
                && match (panel, s.game_panel) {
                    (Some(p), Some(kind)) => {
                        s.mode == Mode::Guide
                            && (kind == p.kind || p.inventory_skills || p.opposite_anchor.is_some())
                    }
                    (Some(p), None) => {
                        p.tree
                            && s.guide_buttons.is_some()
                            && (s.transparent() || (s.mode == Mode::Planner && s.interactive))
                    }
                    (None, None) => s.mode != Mode::Guide && s.guide_buttons.is_none(),
                    (None, Some(_)) => false,
                }
        }) && self.changed_at.is_none_or(|at| received_at >= at);
        let retry = !matches
            && snapshot.is_some()
            && self
                .last_sent
                .is_none_or(|at| now.duration_since(at) >= Duration::from_millis(500));
        if changed || moved || retry {
            self.last_sent = Some(now);
            let argument = serde_json::json!(self.panel);
            let opening = serde_json::json!(tree_opening);
            return (
                Some(format!(
                    "window.__overexile?.setGamePanel({argument},{},{opening})",
                    self.context
                )),
                matches && (!changed || prepared_tree),
            );
        }
        (None, matches)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gemcutting_shows_skills_beside_the_picker_and_preserves_visible_inventory() {
        use overexile::vision::{GemcuttingPanel, GuidePanelPosition};
        let gemcutting = Some(GemcuttingPanel {
            left: 0.19,
            right: 0.72,
            top: 0.055,
        });
        let mut history = ScreenHistory::new(Game::Poe2);
        let picker = GuidePanels {
            gemcutting,
            ..Default::default()
        };
        let skills = GuidePanels {
            skills: Some(GuidePanelPosition {
                anchor: [0.34, 0.84],
                edge: 0.35,
            }),
            ..Default::default()
        };
        assert_eq!(
            history.observe(true, picker).1.unwrap().kind,
            GuideKind::Skills
        );
        let skills_guide = history.observe(false, skills);
        assert_eq!(skills_guide.1.unwrap().kind, GuideKind::Skills);
        assert_eq!(
            history
                .observe(
                    false,
                    GuidePanels {
                        gemcutting,
                        ..skills
                    }
                )
                .1
                .unwrap()
                .kind,
            GuideKind::Skills
        );
        assert_eq!(history.observe(false, skills), skills_guide);

        let inventory = Some(GuidePanelPosition {
            anchor: [0.66, 0.84],
            edge: 0.65,
        });
        let panels = GuidePanels {
            gemcutting,
            inventory,
            skills: None,
        };
        let guide = history.observe(false, panels).1.unwrap();
        assert_eq!(guide.kind, GuideKind::Skills);
        assert_eq!(guide.gemcutting_space, Some([0., 0.19]));
        assert_eq!(guide.anchor, [0.19, 0.055]);
        assert_eq!(guide.opposite_anchor, Some([0.72, 0.84]));
        let both = GuidePanels {
            inventory,
            gemcutting,
            ..skills
        };
        let guide = history.observe(true, both).1.unwrap();
        assert_eq!(guide.kind, GuideKind::Skills);
        assert_eq!(guide.opposite_anchor, Some([0.72, 0.84]));

        let inventory_only = GuidePanels {
            inventory,
            ..Default::default()
        };
        let guide = history.observe(false, inventory_only).1.unwrap();
        assert_eq!(guide.kind, GuideKind::Inventory);
        assert_eq!(guide.gemcutting_space, None);
        assert!(history.observe(false, GuidePanels::default()).1.is_none());
    }

    #[test]
    fn prepared_game_tree_is_ready_during_the_opening_notification() {
        let now = Instant::now();
        let ready: Snapshot = serde_json::from_value(serde_json::json!({
            "mode":"game", "tree":true, "guide_context":0
        }))
        .unwrap();
        let mut host = GuidePresentation::default();
        let (notify, matching) = host.synchronize(None, Some(1), Some(&ready), now, now);
        assert!(notify.unwrap().contains("setGamePanel(null,0,1)"));
        assert!(matching);
        assert_eq!(
            host.synchronize(None, Some(1), Some(&ready), now, now),
            (None, true)
        );
    }

    #[test]
    fn native_tree_tab_requests_identify_openings_even_across_coalesced_frames() {
        use overexile::vision::GuidePanelPosition;
        let inventory = GuidePanels {
            gemcutting: None,
            inventory: Some(GuidePanelPosition {
                anchor: [0.66, 0.83],
                edge: 0.65,
            }),
            skills: None,
        };
        let now = Instant::now();
        for game in [Game::Poe1, Game::Poe2] {
            let mut history = ScreenHistory::new(game);
            let mut host = GuidePresentation::default();
            let (_, panel) = history.observe(true, GuidePanels::default());
            let first = history
                .foreground_tree_opening()
                .expect("first attachment to an open tree");
            let initial = host
                .synchronize(panel, Some(first), None, now, now)
                .0
                .unwrap();
            assert!(initial.contains(&format!("setGamePanel(null,1,{first})")));
            history.observe(true, inventory);
            assert_eq!(
                history.foreground_tree_opening(),
                None,
                "the side panel takes precedence"
            );
            history.observe(false, inventory);
            history.observe(true, GuidePanels::default());
            assert_eq!(
                history.foreground_tree_opening(),
                Some(first),
                "a side panel may have covered the tree"
            );
            let ack = serde_json::from_value(
                serde_json::json!({"mode":"planner","tree":false,"guide_context":1}),
            )
            .unwrap();
            assert_eq!(
                host.synchronize(None, Some(first), Some(&ack), now, now),
                (None, true)
            );
            // The UI mailbox can deliver just the last of these two captures.
            history.observe(false, GuidePanels::default());
            history.observe(true, GuidePanels::default());
            let reopened = history.foreground_tree_opening().unwrap();
            assert!(reopened > first);
            let next = host
                .synchronize(None, Some(reopened), Some(&ack), now, now)
                .0
                .unwrap();
            assert!(next.contains(&format!("setGamePanel(null,2,{reopened})")));
            history.reset_window();
            history.observe(true, GuidePanels::default());
            assert!(history.foreground_tree_opening().unwrap() > reopened);
        }
    }

    #[test]
    fn an_open_tree_reaches_a_planner_that_mounts_after_capture_starts() {
        let now = Instant::now();
        let mut host = GuidePresentation::default();
        let (first, _) = host.synchronize(None, Some(12), None, now, now);
        let stale: Snapshot =
            serde_json::from_value(serde_json::json!({"mode":"planner","tree":false})).unwrap();
        let mounted = now + Duration::from_secs(1);
        let (replayed, ready) = host.synchronize(None, Some(12), Some(&stale), mounted, mounted);
        assert!(first.is_some() && !ready);
        assert_eq!(replayed, first);
        let ack = Snapshot {
            guide_context: 1,
            ..stale
        };
        assert_eq!(
            host.synchronize(None, Some(12), Some(&ack), mounted, mounted),
            (None, true)
        );
    }

    #[test]
    fn classic_inventory_owns_both_guides_and_character_only_bounds_them() {
        use overexile::vision::GuidePanelPosition;
        let inventory = Some(GuidePanelPosition {
            anchor: [0.66, 0.88],
            edge: 0.65,
        });
        let skills = Some(GuidePanelPosition {
            anchor: [0.34, 0.86],
            edge: 0.35,
        });
        let mut history = ScreenHistory::new(Game::Poe1);
        let character = GuidePanels {
            gemcutting: None,
            inventory: None,
            skills,
        };
        let backpack = GuidePanels {
            gemcutting: None,
            inventory,
            skills: None,
        };
        assert_eq!(history.observe(false, character), (false, None));
        for (panels, tree) in [
            (backpack, false),
            (backpack, true),
            (
                GuidePanels {
                    inventory,
                    skills,
                    ..Default::default()
                },
                false,
            ),
        ] {
            let (foreground, guide) = history.observe(tree, panels);
            assert_eq!(foreground, tree);
            let payload =
                serde_json::to_value(guide.expect("Inventory launches both guides")).unwrap();
            assert_eq!(payload["kind"], "inventory");
            assert_eq!(payload["inventory_skills"], true);
            assert_eq!(
                payload["opposite_edge"].as_f64(),
                panels.skills.map(|p| p.edge)
            );
            assert!(payload.get("opposite_anchor").is_none());
        }
        assert_eq!(history.observe(false, character), (false, None));
    }

    #[test]
    fn a_classic_skills_snapshot_matches_an_inventory_without_character() {
        use overexile::vision::GuidePanelPosition;
        let panels = GuidePanels {
            gemcutting: None,
            inventory: Some(GuidePanelPosition {
                anchor: [0.66, 0.88],
                edge: 0.65,
            }),
            skills: None,
        };
        let (_, panel) = ScreenHistory::new(Game::Poe1).observe(false, panels);
        let mut host = GuidePresentation::default();
        let now = Instant::now();
        assert!(!host.synchronize(panel, None, None, now, now).1);
        let skills: Snapshot = serde_json::from_value(serde_json::json!({
            "mode":"guide","game_panel":"skills","guide_context":1,"tree":false
        }))
        .unwrap();
        assert!(host.synchronize(panel, None, Some(&skills), now, now).1);
    }

    #[test]
    fn an_open_guide_receives_both_measured_panel_edges_and_loses_the_closed_edge() {
        use overexile::vision::GuidePanelPosition;
        let inventory = Some(GuidePanelPosition {
            anchor: [0.70, 0.54],
            edge: 0.68,
        });
        let skills = Some(GuidePanelPosition {
            anchor: [0.03, 0.16],
            edge: 0.32,
        });
        let inventory_only = GuidePanels {
            gemcutting: None,
            inventory,
            skills: None,
        };
        let skills_only = GuidePanels {
            gemcutting: None,
            inventory: None,
            skills,
        };
        for (first, remaining, expected_kind, active, opposite) in [
            (inventory_only, skills_only, "skills", 0.32, 0.68),
            (skills_only, inventory_only, "inventory", 0.68, 0.32),
        ] {
            let mut history = ScreenHistory::new(Game::Poe2);
            history.observe(false, first);
            let (_, guide) = history.observe(
                false,
                GuidePanels {
                    inventory,
                    skills,
                    ..Default::default()
                },
            );
            let payload = serde_json::to_value(guide.unwrap()).unwrap();
            assert_eq!(payload["kind"], expected_kind);
            assert_eq!(payload["edge"], active);
            assert_eq!(payload["opposite_edge"], opposite);
            let other = if expected_kind == "skills" {
                inventory
            } else {
                skills
            };
            assert_eq!(
                payload["opposite_anchor"],
                serde_json::json!(other.unwrap().anchor)
            );
            let (_, guide) = history.observe(false, remaining);
            let payload = serde_json::to_value(guide.unwrap()).unwrap();
            assert_eq!(payload["kind"], expected_kind);
            assert!(payload.get("opposite_edge").is_none());
            assert!(payload.get("opposite_anchor").is_none());
        }
    }

    #[test]
    fn reopening_a_game_screen_takes_precedence_and_closing_it_restores_the_previous_one() {
        let mut history = ScreenHistory::new(Game::Poe2);
        use overexile::vision::GuidePanelPosition;
        let inventory = Some(GuidePanelPosition {
            anchor: [0.66, 0.54],
            edge: 0.65,
        });
        let skills = Some(GuidePanelPosition {
            anchor: [0.03, 0.16],
            edge: 0.35,
        });
        let mut observe = |passives, inventory, skills| {
            let (tree, guide) = history.observe(
                passives,
                GuidePanels {
                    inventory,
                    skills,
                    ..Default::default()
                },
            );
            (tree, guide.map(|p| p.kind))
        };
        use GuideKind::{Inventory, Skills};
        assert_eq!(observe(true, None, None), (true, None));
        assert_eq!(observe(true, inventory, None), (false, Some(Inventory)));
        assert_eq!(observe(true, inventory, skills), (false, Some(Skills)));
        assert_eq!(observe(false, inventory, skills), (false, Some(Skills)));
        assert_eq!(observe(true, inventory, skills), (true, Some(Skills)));
        assert_eq!(observe(true, inventory, None), (true, None));
        assert_eq!(observe(true, inventory, skills), (false, Some(Skills)));
        assert_eq!(observe(false, inventory, skills), (false, Some(Skills)));
        assert_eq!(observe(false, inventory, None), (false, Some(Inventory)));
        assert_eq!(observe(false, None, None), (false, None));
        assert_eq!(observe(false, None, skills), (false, Some(Skills)));
    }

    #[test]
    fn a_moving_panel_keeps_its_live_input_mask_and_filters_capture_jitter() {
        let now = Instant::now();
        let later = now + Duration::from_millis(50);
        let skills: Snapshot = serde_json::from_value(serde_json::json!({
            "mode":"guide","game_panel":"skills","guide_context":1,"tree":false,"viewport":[2560,1440]
        }))
        .unwrap();
        let first = GamePanel {
            kind: GuideKind::Skills,
            anchor: [0.026709375, 0.14444444444444443],
            edge: 0.346875,
            opposite_edge: None,
            opposite_anchor: None,
            inventory_skills: false,
            gemcutting_space: None,
            tree: false,
        };
        let mut state = GuidePresentation::default();
        assert!(!state.synchronize(Some(first), None, None, now, now).1);
        let jitter = GamePanel {
            anchor: [0.02646875, 0.14305555555555555],
            edge: 0.34375,
            ..first
        };
        assert_eq!(
            state.synchronize(Some(jitter), None, Some(&skills), later, later),
            (None, true)
        );
        let moved = GamePanel {
            anchor: [0.04, 0.18],
            ..first
        };
        let (update, ready) = state.synchronize(Some(moved), None, Some(&skills), later, later);
        assert!(update.is_some() && ready);
        assert_eq!(
            state.synchronize(Some(moved), None, Some(&skills), later, later),
            (None, true)
        );
        for (edge, changed) in [
            (Some(0.68), true),
            (Some(0.681), false),
            (Some(0.64), true),
            (None, true),
        ] {
            let panel = GamePanel {
                opposite_edge: edge,
                ..moved
            };
            let (update, ready) = state.synchronize(Some(panel), None, Some(&skills), later, later);
            assert!(ready);
            assert_eq!(update.is_some(), changed);
        }
    }

    #[test]
    fn stale_full_window_or_outgoing_guide_masks_are_never_reused() {
        let now = Instant::now();
        let later = |ms| now + Duration::from_millis(ms);
        let standard: Snapshot =
            serde_json::from_value(serde_json::json!({"mode":"planner","tree":false})).unwrap();
        let skills: Snapshot = serde_json::from_value(
            serde_json::json!({"mode":"guide","game_panel":"skills","guide_context":1,"tree":false}),
        )
        .unwrap();
        let panel = Some(GamePanel {
            kind: GuideKind::Skills,
            anchor: [0.03, 0.16],
            edge: 0.35,
            opposite_edge: None,
            opposite_anchor: None,
            inventory_skills: false,
            gemcutting_space: None,
            tree: false,
        });
        let mut presentation = GuidePresentation::default();
        assert_eq!(
            presentation.synchronize(None, None, Some(&standard), now, now),
            (None, true)
        );
        let (command, ready) =
            presentation.synchronize(panel, None, Some(&standard), now, later(10));
        assert!(command.unwrap().contains(r#""kind":"skills""#) && !ready);
        assert_eq!(
            presentation.synchronize(panel, None, Some(&standard), later(15), later(20)),
            (None, false)
        );
        assert_eq!(
            presentation.synchronize(panel, None, Some(&skills), later(25), later(30)),
            (None, true)
        );
        assert!(
            !presentation
                .synchronize(None, None, Some(&skills), later(25), later(40))
                .1
        );
        assert!(
            !presentation
                .synchronize(None, None, Some(&standard), now, later(45))
                .1
        );
        let cleared = Snapshot {
            guide_context: 2,
            ..standard
        };
        assert!(
            presentation
                .synchronize(None, None, Some(&cleared), later(50), later(55))
                .1
        );
    }

    #[test]
    fn either_selected_guide_is_ready_only_for_the_current_set_of_launchers() {
        use overexile::vision::GuidePanelPosition;
        let inventory = Some(GuidePanelPosition {
            anchor: [0.67, 0.83],
            edge: 0.65,
        });
        let skills = Some(GuidePanelPosition {
            anchor: [0.34, 0.71],
            edge: 0.35,
        });
        let mut history = ScreenHistory::new(Game::Poe2);
        let mut host = GuidePresentation::default();
        let now = Instant::now();
        let guide = |kind: &str, context: u64| {
            serde_json::from_value(serde_json::json!({
                "mode":"guide", "game_panel":kind, "tree":false, "guide_context":context
            }))
            .unwrap()
        };
        let mut sync = |panels, snapshot: Option<&Snapshot>| {
            host.synchronize(panels, None, snapshot, now, now).1
        };
        let (_, one) = history.observe(
            false,
            GuidePanels {
                gemcutting: None,
                skills,
                inventory: None,
            },
        );
        assert!(!sync(one, None));
        assert!(sync(one, Some(&guide("skills", 1))));
        let (_, both) = history.observe(
            false,
            GuidePanels {
                skills,
                inventory,
                ..Default::default()
            },
        );
        assert!(!sync(both, Some(&guide("skills", 1))));
        assert!(sync(both, Some(&guide("inventory", 2))));
        assert!(sync(both, Some(&guide("skills", 2))));
        let (_, foreground) = history.observe(
            true,
            GuidePanels {
                skills,
                inventory,
                ..Default::default()
            },
        );
        assert!(!sync(foreground, Some(&guide("skills", 2))));
        let mut tree: Snapshot = serde_json::from_value(serde_json::json!({
            "mode":"game", "tree":true, "guide_context":3
        }))
        .unwrap();
        assert!(!sync(foreground, Some(&tree)));
        tree.guide_buttons = Some(
            serde_json::from_value(serde_json::json!([
                {"x":250,"y":400,"width":90,"height":28}, {"x":660,"y":412,"width":90,"height":28}
            ]))
            .unwrap(),
        );
        assert!(sync(foreground, Some(&tree)));
        tree.mode = Mode::Planner;
        tree.interactive = true;
        assert!(sync(foreground, Some(&tree)));
        let (_, one) = history.observe(
            false,
            GuidePanels {
                gemcutting: None,
                inventory: None,
                skills,
            },
        );
        assert!(!sync(one, Some(&guide("skills", 2))));
        assert!(!sync(one, Some(&guide("inventory", 4))));
        assert!(sync(one, Some(&guide("skills", 4))));
    }
}
