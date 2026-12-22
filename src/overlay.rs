//! Pure overlay visibility and IPC policy shared by all desktop hosts.
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

pub const SITE: &str = "https://app.solvedexile.com";
pub const MAX_MESSAGE: usize = 256 * 1024;
const MAX_REGIONS: usize = 96;
const MAX_SEARCH_QUERY_BYTES: usize = 256;
const MAX_SEARCH_IDS: usize = 6000;
pub const FRAME_TTL: Duration = Duration::from_millis(1800);
const VISIBILITY_TTL: Duration = Duration::from_millis(3200);

pub fn is_site_url(url: &str) -> bool {
    url.strip_prefix(SITE).is_some_and(|tail| {
        tail.is_empty() || tail.starts_with('/') || tail.starts_with('?') || tail.starts_with('#')
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Rect {
    pub fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.width && y < self.y + self.height
    }

    pub fn clipped(self, width: f64, height: f64) -> Option<Self> {
        if ![self.x, self.y, self.width, self.height, width, height]
            .iter()
            .all(|n| n.is_finite())
            || self.width <= 0.0
            || self.height <= 0.0
            || width <= 0.0
            || height <= 0.0
        {
            return None;
        }
        let x = self.x.clamp(0.0, width);
        let y = self.y.clamp(0.0, height);
        let right = (self.x + self.width).clamp(0.0, width);
        let bottom = (self.y + self.height).clamp(0.0, height);
        if right <= x || bottom <= y {
            return None;
        }
        Some(Self {
            x,
            y,
            width: right - x,
            height: bottom - y,
        })
    }
}

impl From<[f64; 4]> for Rect {
    fn from([x, y, width, height]: [f64; 4]) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }
}

impl From<Rect> for [f64; 4] {
    fn from(r: Rect) -> Self {
        [r.x, r.y, r.width, r.height]
    }
}

impl Rect {
    /// Four disjoint bands of the original rectangle can remain around a cutout.
    pub fn without(self, cut: Self) -> impl Iterator<Item = Self> {
        let right = self.x + self.width;
        let bottom = self.y + self.height;
        let left_edge = self.x.max(cut.x);
        let right_edge = right.min(cut.x + cut.width);
        let top_edge = self.y.max(cut.y);
        let bottom_edge = bottom.min(cut.y + cut.height);
        let pieces = if left_edge >= right_edge || top_edge >= bottom_edge {
            [self.into(), [0.; 4], [0.; 4], [0.; 4]]
        } else {
            [
                [self.x, self.y, self.width, top_edge - self.y],
                [self.x, bottom_edge, self.width, bottom - bottom_edge],
                [self.x, top_edge, left_edge - self.x, bottom_edge - top_edge],
                [
                    right_edge,
                    top_edge,
                    right - right_edge,
                    bottom_edge - top_edge,
                ],
            ]
        };
        pieces
            .into_iter()
            .filter(|r| r[2] > 0. && r[3] > 0.)
            .map(Self::from)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Game,
    Planning,
    Planner,
    Collapsed,
    Guide,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum GuideKind {
    Inventory,
    Skills,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(from = "serde_json::Value")]
pub struct HighlightColors {
    pub missing: String,
    pub incorrect: String,
    pub completed: String,
    pub search: String,
}

impl Default for HighlightColors {
    fn default() -> Self {
        Self::from(serde_json::Value::Null)
    }
}

impl From<serde_json::Value> for HighlightColors {
    fn from(value: serde_json::Value) -> Self {
        let color = |kind: &str, default: &str| {
            value
                .get(kind)
                .and_then(|v| v.as_str())
                .filter(|s| {
                    s.len() == 7
                        && s.starts_with('#')
                        && s.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit)
                })
                .unwrap_or(default)
                .to_ascii_lowercase()
        };
        Self {
            missing: color("missing", "#00e5ff"),
            incorrect: color("incorrect", "#ff3545"),
            completed: color("completed", "#68b8c4"),
            search: color("search", "#ff6767"),
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(default)]
pub struct NodeTooltips {
    pub allocated_planned: bool,
    pub unallocated_unplanned: bool,
    pub unallocated_planned: bool,
    pub allocated_unplanned: bool,
}

impl Default for NodeTooltips {
    fn default() -> Self {
        Self {
            allocated_planned: true,
            unallocated_unplanned: false,
            unallocated_planned: true,
            allocated_unplanned: true,
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
pub struct WheelChoice {
    pub session: String,
    pub name: String,
}

/// The live PoE2 roster's last-played tree. Session changes retire visual
/// corrections without transmitting a player name or a stable account ID.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PlayerPassives {
    pub session: u64,
    pub tree_version: u32,
    pub nodes: Vec<u32>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Snapshot {
    #[serde(default = "crate::build::legacy_planner_game")]
    pub planner_game: crate::game::Game,
    /// The language selected in Solved Exile's Appearance settings.
    #[serde(
        default,
        deserialize_with = "crate::locale::Locale::deserialize_optional"
    )]
    pub locale: Option<crate::locale::Locale>,
    pub mode: Mode,
    pub tree: bool,
    /// Native game panel whose launcher and guide own these rectangles.
    #[serde(default)]
    pub game_panel: Option<GuideKind>,
    /// Host-supplied generation of the native panel set measured by this layout.
    #[serde(default)]
    pub guide_context: u64,
    /// Pointer-only launchers accompanying the foreground passive tree or its planner.
    #[serde(default)]
    pub guide_buttons: Option<[Rect; 2]>,
    /// Visual-only background beneath the guide's browser controls.
    #[serde(default)]
    pub guide_frame: Option<Rect>,
    /// Resolved sRGB fill and border for hosts that composite the game guide themselves.
    #[serde(default)]
    pub guide_colors: Option<[[u8; 3]; 2]>,
    /// A user selected a visible guide field that accepts keyboard input.
    #[serde(default)]
    pub guide_editing: bool,
    /// A usable site-owned dialog or non-tree pane, as opposed to a
    /// loading skeleton. It can establish a fresh browser surface.
    #[serde(default)]
    pub interactive: bool,
    /// The website's own Save indicator reports unsaved planner changes.
    #[serde(default)]
    pub planner_dirty: bool,
    /// Only the site's public Live/PTR route, not a build or account ID.
    #[serde(default)]
    pub planner_ptr: Option<bool>,
    #[serde(default)]
    pub show_allocated: bool,
    #[serde(default)]
    pub wheel_choice: Option<WheelChoice>,
    /// Request the guide's next-point choices for the PoE2 Guidance tab.
    #[serde(default)]
    pub guidance_open: bool,
    #[serde(default)]
    pub player_passives: Option<PlayerPassives>,
    /// Allow suggestions outside the guide only when explicitly selected.
    #[serde(default)]
    pub passive_off_build: bool,
    /// A requested notable. Only the current verified plan supplies routes.
    #[serde(default)]
    pub next_passive_target: Option<u32>,
    /// Draw OverExile's missing nodes and connections alongside PoE2's native guide.
    #[serde(default)]
    pub highlight_poe2_planned_path: bool,
    #[serde(default)]
    pub omit_allocated_passives: bool,
    #[serde(default)]
    pub node_tooltips: NodeTooltips,
    #[serde(default)]
    pub highlight_colors: HighlightColors,
    #[serde(default)]
    pub node_power: bool,
    #[serde(default)]
    pub node_power_loading: bool,
    #[serde(default)]
    pub node_power_key: Option<String>,
    /// Search belongs to the visible tree, not to a linked saved build.
    /// Some("") explicitly clears the query from older selection fields.
    #[serde(default)]
    pub search_query: Option<String>,
    #[serde(default)]
    pub search_ids: Vec<u32>,
    /// One explicit mode-switch camera alignment request. It does not
    /// change the renderer revision or authorize any game input.
    #[serde(default)]
    pub camera_sync: Option<u64>,
    #[serde(default)]
    pub rects: Vec<Rect>,
    #[serde(default)]
    pub panel_rects: Vec<Rect>,
    /// Final opacity of measured panel pixels, independent of input and tree registration.
    #[serde(default)]
    pub panel_opacities: Vec<PanelOpacity>,
    #[serde(default = "full_opacity")]
    pub projection_opacity: u8,
    #[serde(default)]
    pub build: Option<serde_json::Value>,
    #[serde(default)]
    pub viewport: Option<[f64; 2]>,
    #[serde(default)]
    pub revision: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
pub struct PanelOpacity {
    #[serde(flatten)]
    pub rect: Rect,
    pub percent: u8,
}

const fn full_opacity() -> u8 {
    100
}

impl Snapshot {
    pub fn transparent(&self) -> bool {
        self.tree && matches!(self.mode, Mode::Game | Mode::Planning)
    }
    pub fn visual_rects(&self) -> &[Rect] {
        // Visual crops are independent of input regions. A held Planning
        // handoff has an input-only shield; a tooltip can be visual-only.
        // Older bridge messages without visual rectangles use rects.
        if self.mode == Mode::Planning || !self.panel_rects.is_empty() {
            &self.panel_rects
        } else {
            &self.rects
        }
    }
    pub fn panel_regions(&self, width: f64, height: f64) -> Vec<Rect> {
        self.visual_rects()
            .iter()
            .take(MAX_REGIONS)
            .filter_map(|r| r.clipped(width, height))
            .collect()
    }
    pub fn regions(&self, width: f64, height: f64) -> Vec<Rect> {
        self.rects
            .iter()
            .take(MAX_REGIONS)
            .filter_map(|r| r.clipped(width, height))
            .collect()
    }
}

/// Allow the real site to establish its tree layout before revealing the
/// web surface. Initial skeleton/loading snapshots are not usable panels.
/// Once the tree exists, intentional non-tree tabs and dialogs remain usable.
#[derive(Default)]
pub struct SiteLayoutGate {
    established: bool,
    refresh_requested: bool,
}

impl SiteLayoutGate {
    pub fn observe(&mut self, snapshot: &Snapshot) -> bool {
        self.refresh_requested = false;
        self.established |= snapshot.tree
            || snapshot.mode == Mode::Collapsed
            || (matches!(snapshot.mode, Mode::Planner | Mode::Guide) && snapshot.interactive);
        self.established
    }

    pub fn established(&self) -> bool {
        self.established
    }

    /// Ask the browser to measure the current layout when its one-second heartbeat
    /// is late. Keep only one outstanding request, even if the renderer is busy.
    pub fn request_refresh(&mut self, age: Duration) -> bool {
        if !self.established || self.refresh_requested || age < Duration::from_secs(2) {
            return false;
        }
        self.refresh_requested = true;
        true
    }

    pub fn heartbeat_fresh(&self, age: Duration, already_visible: bool) -> bool {
        // A new layout still needs a recent measurement. A matching, visible
        // layout can stay on screen through a slow SolvedExile recalculation.
        age < Duration::from_secs(5)
            || (already_visible && self.refresh_requested && age < Duration::from_secs(20))
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

/// Only public version identifiers may enter the native bug report.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct BugReportVersions {
    pub solved_version: Option<String>,
    pub published_version: Option<String>,
    pub web_build: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Message {
    Snapshot(Snapshot),
    Hide,
    Close,
    Reload,
    #[serde(rename = "input-release")]
    InputRelease {
        #[serde(default)]
        wheel: bool,
    },
    #[serde(rename = "tree-drag")]
    TreeDrag {
        active: bool,
    },
    #[serde(rename = "pan-edge", alias = "pan-corner")]
    PanEdge,
    #[serde(rename = "report-bug")]
    ReportBug(BugReportVersions),
    #[serde(rename = "item-trade")]
    ItemTrade {
        game: crate::game::Game,
        request: u32,
        item: crate::build::trade::ItemSearch,
    },
    #[serde(rename = "mobalytics-load")]
    MobalyticsLoad {
        request: String,
        url: String,
        tracking: Option<crate::build::guides::TrackingRequest>,
        #[serde(default = "crate::build::legacy_planner_game")]
        game: crate::game::Game,
    },
    #[serde(rename = "install-update")]
    InstallUpdate {
        token: String,
    },
    #[serde(rename = "plan-node")]
    PlanNode {
        id: u32,
        x: f64,
        y: f64,
        revision: u64,
        frame_generation: u64,
    },
}

pub fn valid_node_search(query: Option<&str>, ids: &[u32]) -> bool {
    query.is_none_or(|q| q.len() <= MAX_SEARCH_QUERY_BYTES)
        && ids.len() <= MAX_SEARCH_IDS
        && !ids.contains(&0)
}

pub fn parse_message(url: &str, body: &str) -> Option<Message> {
    if !is_site_url(url) || body.len() > MAX_MESSAGE {
        return None;
    }
    decode_message(body)
}

fn decode_message(body: &str) -> Option<Message> {
    let message: Message = serde_json::from_str(body).ok()?;
    if matches!(&message, Message::ItemTrade { request, item, .. } if *request == 0 || !item.valid())
    {
        return None;
    }
    if let Message::MobalyticsLoad { request, url, .. } = &message {
        if request.len() != 32
            || !request.bytes().all(|c| c.is_ascii_hexdigit())
            || url.is_empty()
            || url.len() > 4096
        {
            return None;
        }
    }
    if let Message::Snapshot(s) = &message {
        if s.player_passives.as_ref().is_some_and(|p| {
            s.planner_game != crate::game::Game::Poe2
                || s.planner_ptr != Some(false)
                || !(1..=9_007_199_254_740_991).contains(&p.session)
                || p.tree_version == 0
                || p.nodes.len() > 512
                || p.nodes.first() == Some(&0)
                || p.nodes.windows(2).any(|w| w[0] >= w[1])
        }) {
            return None;
        }
        if s.wheel_choice
            .as_ref()
            .is_some_and(|c| c.session.len() > 96 || c.name.len() > 160)
        {
            return None;
        }
        if let Some(buttons) = s.guide_buttons {
            let [w, h] = s.viewport?;
            if !matches!(s.mode, Mode::Game | Mode::Planning | Mode::Planner)
                || buttons.iter().any(|r| {
                    r.clipped(w, h) != Some(*r) || (r.width >= w * 0.8 && r.height >= h * 0.8)
                })
            {
                return None;
            }
        }
        if (s.mode == Mode::Guide) != s.game_panel.is_some()
            || (s.guide_editing && (s.mode != Mode::Guide || s.guide_frame.is_none()))
        {
            return None;
        }
        if s.mode == Mode::Guide {
            let [w, h] = s.viewport?;
            if s.tree
                || !s.interactive
                || !w.is_finite()
                || !h.is_finite()
                || w <= 0.
                || h <= 0.
                || s.rects
                    .iter()
                    .chain(&s.panel_rects)
                    .any(|r| r.width >= 0.8 * w && r.height >= 0.8 * h)
            {
                return None;
            }
        }
        if s.camera_sync.is_some_and(|id| {
            id == 0
                || id > 9_007_199_254_740_991
                || s.mode != Mode::Game
                || !s.tree
                || s.revision
                    .is_none_or(|r| r == 0 || r > 9_007_199_254_740_991)
        }) {
            return None;
        }
        if s.node_power_key.as_ref().is_some_and(|key| key.len() > 512) {
            return None;
        }
        if !valid_node_search(s.search_query.as_deref(), &s.search_ids) {
            return None;
        }
        if s.rects.len() > MAX_REGIONS
            || s.panel_rects.len() > MAX_REGIONS
            || s.projection_opacity > 100
            || s.panel_opacities.len() > MAX_REGIONS
            || s.panel_opacities.iter().any(|p| p.percent > 100)
        {
            return None;
        }
        if s.rects
            .iter()
            .chain(s.panel_rects.iter())
            .chain(s.panel_opacities.iter().map(|p| &p.rect))
            .chain(s.guide_frame.iter())
            .any(|r| ![r.x, r.y, r.width, r.height].iter().all(|n| n.is_finite()))
        {
            return None;
        }
    }
    if let Message::InstallUpdate { token } = &message {
        if token.len() != 64
            || !token
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return None;
        }
    }
    if let Message::PlanNode {
        id,
        x,
        y,
        revision,
        frame_generation,
    } = message
    {
        if id == 0
            || !x.is_finite()
            || !y.is_finite()
            || x < 0.
            || y < 0.
            || revision > 9_007_199_254_740_991
            || frame_generation > 9_007_199_254_740_991
        {
            return None;
        }
        return Some(Message::PlanNode {
            id,
            x,
            y,
            revision,
            frame_generation,
        });
    }
    Some(message)
}

pub fn parse_authenticated_message(url: &str, body: &str, channel: &str) -> Option<Message> {
    if channel.len() != 64 || !is_site_url(url) || body.len() > MAX_MESSAGE {
        return None;
    }
    // Skip the snapshot payload while checking its channel. Only the typed
    // decode below needs to allocate the build, rectangles and search results.
    #[derive(Deserialize)]
    struct Header<'a> {
        #[serde(borrow)]
        channel: std::borrow::Cow<'a, str>,
    }
    let header: Header<'_> = serde_json::from_str(body).ok()?;
    if header.channel != channel {
        return None;
    }
    decode_message(body)
}

pub fn viewport_matches(snapshot: &Snapshot, actual: (f64, f64)) -> bool {
    let Some([w, h]) = snapshot.viewport else {
        return false;
    };
    [w, h, actual.0, actual.1]
        .iter()
        .all(|v| v.is_finite() && *v > 0.0)
        && (w - actual.0).abs() <= 2.0
        && (h - actual.1).abs() <= 2.0
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Viewport {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

#[derive(Default, Debug)]
pub struct Visibility {
    hidden_for_tree: bool,
    paused: bool,
}

impl Visibility {
    pub fn hide_until_next_tree(&mut self) {
        self.hidden_for_tree = true;
    }
    /// A tray pause persists across changes of game screen.
    pub fn pause(&mut self) {
        self.paused = true;
    }
    pub fn resume(&mut self) {
        self.paused = false;
        self.hidden_for_tree = false;
    }
    pub fn paused(&self) -> bool {
        self.paused
    }
    pub fn update(
        &mut self,
        captured_at: impl Into<Option<Instant>>,
        target_present: bool,
        screen_visible: bool,
        target_focused: bool,
        overlay_focused: bool,
        locked: bool,
    ) -> bool {
        if !screen_visible || !target_present {
            self.hidden_for_tree = false;
        }
        // A release-driven snapshot remains current until the next gesture or a target change.
        captured_at
            .into()
            .is_none_or(|at| at.elapsed() < VISIBILITY_TTL)
            && target_present
            && screen_visible
            && (target_focused || overlay_focused)
            && !self.hidden_for_tree
            && !self.paused
            && !locked
    }
    pub fn hidden_for_tree(&self) -> bool {
        self.hidden_for_tree
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Marker {
    pub x: f64,
    pub y: f64,
    pub r: f64,
    pub color: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn panel_opacity_reaches_the_renderer_without_changing_input_regions() {
        let mut msg = serde_json::json!({
            "type":"snapshot","mode":"planner","tree":false,"viewport":[900,600],
            "rects":[{"x":0,"y":0,"width":900,"height":600}],
            "panel_opacities":[{"x":0,"y":40,"width":180,"height":560,"percent":50}]
        });
        let Some(Message::Snapshot(s)) = parse_message(SITE, &msg.to_string()) else {
            panic!("valid planner opacity");
        };
        assert_eq!(
            s.panel_opacities.as_slice(),
            &[PanelOpacity {
                rect: Rect::from([0., 40., 180., 560.]),
                percent: 50
            }]
        );
        assert!(s.regions(900., 600.)[0].contains(700., 300.));
        msg["panel_opacities"][0]["percent"] = 101.into();
        assert!(parse_message(SITE, &msg.to_string()).is_none());
    }

    #[test]
    fn game_guides_establish_their_own_layout_and_cannot_claim_the_entire_window() {
        let mut message = serde_json::json!({
            "type":"snapshot", "mode":"guide", "game_panel":"inventory", "tree":false,
            "interactive":true, "viewport":[1280,720],
            "rects":[{"x":850,"y":365,"width":64,"height":24}]
        });
        let Some(Message::Snapshot(snapshot)) = parse_message(SITE, &message.to_string()) else {
            panic!("standalone inventory launcher");
        };
        assert!(SiteLayoutGate::default().observe(&snapshot));
        assert_eq!(snapshot.game_panel, Some(GuideKind::Inventory));
        assert!(
            !snapshot.transparent(),
            "a guide must not request native tree marks"
        );
        assert!(snapshot.regions(1280., 720.)[0].contains(875., 375.));
        assert!(!snapshot.regions(1280., 720.)[0].contains(780., 420.));
        assert!(!snapshot.guide_editing);
        message["guide_editing"] = true.into();
        assert!(parse_message(SITE, &message.to_string()).is_none());
        message["guide_frame"] = serde_json::json!({"x":400,"y":100,"width":480,"height":400});
        message["guide_colors"] = serde_json::json!([[248, 244, 240], [75, 85, 96]]);
        assert!(
            matches!(parse_message(SITE, &message.to_string()), Some(Message::Snapshot(s))
                if s.guide_editing && s.guide_colors == Some([[248,244,240],[75,85,96]]))
        );
        message["panel_rects"] = serde_json::json!([{"x":0,"y":0,"width":1280,"height":720}]);
        assert!(parse_message(SITE, &message.to_string()).is_none());
        message["panel_rects"] = serde_json::json!([]);
        message["mode"] = "planner".into();
        assert!(parse_message(SITE, &message.to_string()).is_none());
    }

    #[test]
    fn guide_load_requests_are_authenticated_and_bounded() {
        let channel = "a".repeat(64);
        let body = |request: &str, url: &str| {
            serde_json::json!({
                "type":"mobalytics-load", "channel":channel, "request":request, "url":url
            })
            .to_string()
        };
        let request = "01234567abcd456789ab0123456789ab";
        let url = "https://mobalytics.gg/poe-2/profile/p4wnyhof/builds/plant-druid-perfected";
        assert!(parse_authenticated_message(SITE, &body(request, url), &channel).is_some());
        assert!(parse_authenticated_message(SITE, &body(request, url), &"b".repeat(64)).is_none());
        assert!(parse_authenticated_message(
            "https://mobalytics.gg",
            &body(request, url),
            &channel
        )
        .is_none());
        assert!(parse_message(SITE, &body("invalid", url)).is_none());
        assert!(parse_message(SITE, &body(request, &"x".repeat(4097))).is_none());
        let mut message: serde_json::Value = serde_json::from_str(&body(request, url)).unwrap();
        assert!(matches!(
            parse_message(SITE, &message.to_string()),
            Some(Message::MobalyticsLoad {
                game: crate::game::Game::Poe2,
                tracking: None,
                ..
            })
        ));
        message["game"] = "poe1".into();
        assert!(matches!(
            parse_message(SITE, &message.to_string()),
            Some(Message::MobalyticsLoad {
                game: crate::game::Game::Poe1,
                ..
            })
        ));
        message["game"] = "poe3".into();
        assert!(parse_message(SITE, &message.to_string()).is_none());
    }

    #[test]
    fn metadata_requests_default_to_no_code_and_apply_requires_an_explicit_boolean() {
        let mut body = serde_json::json!({"type":"mobalytics-load","request":"01234567abcd456789ab0123456789ab",
            "game":"poe1","url":"https://pobb.in/example","tracking":{"target":{"kind":"variant","id":"early"}}});
        let parse = |v: &serde_json::Value| match parse_message(SITE, &v.to_string()) {
            Some(Message::MobalyticsLoad { tracking, .. }) => tracking,
            _ => None,
        };
        assert!(!parse(&body).unwrap().include_code);
        body["tracking"]["includeCode"] = true.into();
        assert!(parse(&body).unwrap().include_code);
        body["tracking"]["includeCode"] = "true".into();
        assert!(parse(&body).is_none());
        body["tracking"] = serde_json::json!({"target":{"kind":"unknown"}});
        assert!(parse(&body).is_none());
    }

    #[test]
    fn snapshot_search_input_is_bounded_before_projection() {
        let snapshot = |query: String, ids: Vec<u32>| {
            serde_json::json!({
                "type":"snapshot", "mode":"game", "tree":true,
                "search_query":query, "search_ids":ids
            })
            .to_string()
        };
        assert!(parse_message(SITE, &snapshot("life".into(), vec![1, 2])).is_some());
        assert!(parse_message(SITE, &snapshot(String::new(), vec![])).is_some());
        assert!(parse_message(SITE, &snapshot("x".repeat(257), vec![])).is_none());
        assert!(parse_message(SITE, &snapshot("life".into(), vec![1; 6001])).is_none());
        assert!(parse_message(SITE, &snapshot("life".into(), vec![0])).is_none());
    }

    #[test]
    fn reload_button_uses_the_current_planner_channel() {
        let channel = "a".repeat(64);
        let body = serde_json::json!({"type":"reload","channel":channel}).to_string();
        assert!(matches!(
            parse_authenticated_message(SITE, &body, &channel),
            Some(Message::Reload)
        ));
        assert!(parse_authenticated_message(SITE, &body, &"b".repeat(64)).is_none());
        assert!(parse_authenticated_message("https://example.com/", &body, &channel).is_none());
    }

    #[test]
    fn toolbar_install_request_requires_private_channel_and_bounded_capability() {
        let channel = "a".repeat(64);
        let token = "b".repeat(64);
        let body = serde_json::json!({"type":"install-update","channel":channel,"token":token});
        assert!(
            matches!(parse_authenticated_message(SITE, &body.to_string(), &channel),
            Some(Message::InstallUpdate { token: actual }) if actual == token)
        );
        assert!(parse_authenticated_message(SITE, &body.to_string(), &"c".repeat(64)).is_none());
        for invalid in ["", "abc", &"B".repeat(64), &"b".repeat(65)] {
            let wrong =
                serde_json::json!({"type":"install-update","channel":channel,"token":invalid});
            assert!(parse_authenticated_message(SITE, &wrong.to_string(), &channel).is_none());
        }
    }

    #[test]
    fn report_bug_request_requires_authenticated_site_channel() {
        let channel = "a".repeat(64);
        let body = serde_json::json!({"type":"report-bug","channel":channel}).to_string();
        for url in [SITE, "https://app.solvedexile.com/poe2/ptr"] {
            assert!(matches!(
                parse_authenticated_message(url, &body, &channel),
                Some(Message::ReportBug(_))
            ));
        }
        assert!(parse_authenticated_message(SITE, &body, &"b".repeat(64)).is_none());
        assert!(parse_authenticated_message(SITE, r#"{"type":"report-bug"}"#, &channel).is_none());
        assert!(parse_authenticated_message("https://example.com", &body, &channel).is_none());
    }

    #[test]
    fn tray_pause_survives_closing_and_reopening_the_tree() {
        let mut gate = Visibility::default();
        let now = Instant::now();
        assert!(gate.update(now, true, true, true, false, false));
        gate.pause();
        assert!(gate.paused());
        assert!(!gate.update(now, true, true, true, false, false));
        assert!(!gate.update(now, true, false, true, false, false));
        assert!(!gate.update(now, true, true, true, false, false));
        gate.resume();
        assert!(!gate.paused());
        assert!(gate.update(now, true, true, true, false, false));
    }

    #[test]
    fn tray_resume_clears_temporary_hide_but_respects_game_visibility() {
        let mut gate = Visibility::default();
        let now = Instant::now();
        gate.hide_until_next_tree();
        assert!(!gate.update(now, true, true, true, false, false));
        gate.resume();
        assert!(gate.update(now, true, true, true, false, false));
        assert!(!gate.update(now, true, false, true, false, false));
        assert!(!gate.update(now, true, true, true, false, true));
    }

    #[test]
    fn snapshots_keep_the_last_known_planner_language_through_navigation() {
        use crate::locale::Locale;
        fn read(field: &str) -> Option<Locale> {
            let body = format!(r#"{{"type":"snapshot","mode":"game","tree":true{field}}}"#);
            let Some(Message::Snapshot(snapshot)) = parse_message(SITE, &body) else {
                panic!("a language field must not suppress the rest of the snapshot")
            };
            snapshot.locale
        }
        let mut locale = Locale::default();
        assert!(locale.observe(read(r#","locale":"zh-TW""#)));
        for field in [
            "",
            r#","locale":null"#,
            r#","locale":"pt""#,
            r#","locale":{}"#,
        ] {
            assert!(!locale.observe(read(field)));
            assert_eq!(locale, Locale::parse("zh-TW").unwrap());
        }
        let oversized = format!(r#","locale":"{}""#, "x".repeat(1024));
        assert!(!locale.observe(read(&oversized)));
        assert!(locale.observe(read(r#","locale":"en""#)));
        assert_eq!(locale, Locale::default());
    }

    #[test]
    fn player_passives_require_a_bounded_live_poe2_tree() {
        let snapshot = serde_json::json!({
            "type":"snapshot","tree":true,"mode":"game","planner_game":"poe2","planner_ptr":false,
            "player_passives":{"session":1,"tree_version":100,"nodes":[11,19]}
        });
        assert!(parse_message(SITE, &snapshot.to_string()).is_some());
        for nodes in [vec![0], vec![7, 7], vec![4, 2], (1..=513).collect()] {
            let mut invalid = snapshot.clone();
            invalid["player_passives"]["nodes"] = serde_json::json!(nodes);
            assert!(parse_message(SITE, &invalid.to_string()).is_none());
        }
        for key in ["tree_version", "session"] {
            let mut invalid = snapshot.clone();
            invalid["player_passives"][key] = serde_json::json!(0);
            assert!(parse_message(SITE, &invalid.to_string()).is_none());
        }
        for (key, value) in [
            ("planner_game", serde_json::json!("poe1")),
            ("planner_ptr", serde_json::json!(true)),
        ] {
            let mut invalid = snapshot.clone();
            invalid[key] = value;
            assert!(parse_message(SITE, &invalid.to_string()).is_none());
        }
    }

    #[test]
    fn camera_sync_requests_are_bounded_and_require_a_transparent_tree() {
        let valid =
            r#"{"type":"snapshot","mode":"game","tree":true,"revision":10,"camera_sync":20}"#;
        let Some(Message::Snapshot(snapshot)) = parse_message(SITE, valid) else {
            panic!("valid camera sync")
        };
        assert_eq!(snapshot.camera_sync, Some(20));
        for invalid in [
            valid.replace("\"camera_sync\":20", "\"camera_sync\":0"),
            valid.replace("\"camera_sync\":20", "\"camera_sync\":9007199254740992"),
            valid.replace("\"mode\":\"game\"", "\"mode\":\"planner\""),
            valid.replace("\"tree\":true", "\"tree\":false"),
        ] {
            assert!(parse_message(SITE, &invalid).is_none());
        }
    }

    #[test]
    fn held_camera_switch_blocks_game_input_without_covering_the_rendered_tree() {
        let message = r#"{"type":"snapshot","mode":"game","tree":true,"revision":10,"camera_sync":20,
            "rects":[{"x":0,"y":0,"width":800,"height":600}],
            "panel_rects":[{"x":0,"y":0,"width":100,"height":600}]}"#;
        let Some(Message::Snapshot(s)) = parse_message(SITE, message) else {
            panic!("camera switch")
        };
        assert!(s.regions(800., 600.).iter().any(|r| r.contains(400., 300.)));
        assert!(!s
            .panel_regions(800., 600.)
            .iter()
            .any(|r| r.contains(400., 300.)));
    }

    #[test]
    fn tooltip_visual_crop_does_not_capture_the_game_under_it() {
        let message = r#"{"type":"snapshot","mode":"game","tree":true,"revision":11,
            "rects":[{"x":0,"y":0,"width":800,"height":40}],
            "panel_rects":[{"x":0,"y":0,"width":800,"height":40},{"x":300,"y":40,"width":190,"height":70}]}"#;
        let Some(Message::Snapshot(s)) = parse_message(SITE, message) else {
            panic!("tooltip snapshot")
        };
        assert!(s
            .panel_regions(800., 600.)
            .iter()
            .any(|r| r.contains(350., 80.)));
        assert!(!s.regions(800., 600.).iter().any(|r| r.contains(350., 80.)));
    }

    #[test]
    fn ipc_requires_the_current_private_channel_even_with_a_valid_top_level_url() {
        let token = "a".repeat(64);
        let ok = format!(r#"{{"type":"hide","channel":"{token}"}}"#);
        assert!(parse_authenticated_message(SITE, &ok, &token).is_some());
        assert!(parse_authenticated_message(SITE, r#"{"type":"hide"}"#, &token).is_none());
        assert!(parse_authenticated_message(SITE, &ok, &"b".repeat(64)).is_none());
        assert!(parse_authenticated_message("https://other.example/", &ok, &token).is_none());
        let escaped = ok.replace(&token, &format!(r"\u0061{}", "a".repeat(63)));
        assert!(parse_authenticated_message(SITE, &escaped, &token).is_some());
        let ambiguous = format!(
            r#"{{"channel":"{}","type":"hide","channel":"{token}"}}"#,
            "b".repeat(64)
        );
        assert!(parse_authenticated_message(SITE, &ambiguous, &token).is_none());
    }
    #[test]
    fn old_layout_is_rejected_after_a_native_viewport_resize() {
        let message =
            r#"{"type":"snapshot","mode":"game","tree":true,"viewport":[1200,800],"rects":[]}"#;
        let Message::Snapshot(s) = parse_message(SITE, message).unwrap() else {
            panic!()
        };
        assert!(viewport_matches(&s, (1200., 800.)));
        assert!(!viewport_matches(&s, (1440., 900.)));
    }
    #[test]
    fn only_the_exact_secure_site_can_send_messages() {
        assert!(is_site_url("https://app.solvedexile.com/poe2"));
        assert!(!is_site_url("https://app.solvedexile.com.evil.test/"));
        assert!(!is_site_url("https://app.solvedexile.com@evil.test/"));
        assert!(!is_site_url("http://app.solvedexile.com/poe2"));
    }

    #[test]
    fn input_regions_leave_game_center_and_clip_outside_viewport() {
        let message = r#"{"type":"snapshot","mode":"game","tree":true,"rects":[{"x":-8.0,"y":10.0,"width":108.0,"height":700.0},{"x":900.0,"y":0.0,"width":200.0,"height":720.0}],"build":null}"#;
        let Message::Snapshot(snapshot) =
            parse_message("https://app.solvedexile.com/poe2", message).unwrap()
        else {
            panic!("expected snapshot");
        };
        let regions = snapshot.regions(1000.0, 680.0);
        assert!(regions.iter().any(|r| r.contains(50.0, 50.0)));
        assert!(regions.iter().any(|r| r.contains(990.0, 50.0)));
        assert!(!regions.iter().any(|r| r.contains(500.0, 300.0)));
        assert!(regions.iter().all(|r| r.x >= 0.0
            && r.y >= 0.0
            && r.x + r.width <= 1000.0
            && r.y + r.height <= 680.0));
    }

    #[test]
    fn collapsed_overlay_keeps_only_the_restore_button_interactive() {
        let message = r#"{"type":"snapshot","mode":"collapsed","tree":true,"revision":3,"viewport":[2560,1440],"rects":[{"x":12,"y":12,"width":158,"height":36}],"panel_rects":[{"x":12,"y":12,"width":158,"height":36}]}"#;
        let Message::Snapshot(snapshot) = parse_message(SITE, message).unwrap() else {
            panic!("expected collapsed snapshot");
        };
        assert!(
            !snapshot.transparent(),
            "collapsed mode must not project or intercept tree nodes"
        );
        assert_eq!(snapshot.regions(2560., 1440.).len(), 1);
        assert!(snapshot.regions(2560., 1440.)[0].contains(40., 24.));
        assert!(!snapshot.regions(2560., 1440.)[0].contains(1280., 720.));
        assert_eq!(
            snapshot.panel_regions(2560., 1440.),
            snapshot.regions(2560., 1440.)
        );
    }

    #[test]
    fn initial_loading_frame_cannot_become_an_opaque_overlay() {
        let snapshot = |mode, tree| Snapshot {
            planner_game: crate::game::Game::Poe2,
            locale: None,
            game_panel: None,
            guide_context: 0,
            guide_buttons: None,
            mode,
            tree,
            interactive: false,
            planner_dirty: false,
            planner_ptr: None,
            show_allocated: false,
            wheel_choice: None,
            next_passive_target: None,
            guidance_open: false,
            player_passives: None,
            passive_off_build: false,
            highlight_poe2_planned_path: false,
            omit_allocated_passives: false,
            node_tooltips: NodeTooltips::default(),
            highlight_colors: HighlightColors::default(),
            node_power: false,
            node_power_loading: false,
            node_power_key: None,
            search_query: None,
            search_ids: vec![],
            camera_sync: None,
            rects: vec![],
            panel_rects: vec![],
            panel_opacities: vec![],
            projection_opacity: 100,
            guide_frame: None,
            guide_colors: None,
            guide_editing: false,
            build: None,
            viewport: Some([2560., 1440.]),
            revision: Some(1),
        };
        let mut gate = SiteLayoutGate::default();
        assert!(!gate.observe(&snapshot(Mode::Planner, false)));
        assert!(gate.observe(&snapshot(Mode::Game, true)));
        assert!(gate.observe(&snapshot(Mode::Collapsed, false)));
        assert!(
            gate.observe(&snapshot(Mode::Planner, false)),
            "user-selected non-tree tabs remain usable"
        );
        gate.reset();
        assert!(!gate.observe(&snapshot(Mode::Planner, false)));
    }

    #[test]
    fn an_open_panel_survives_a_slow_reply_and_requests_only_one_refresh() {
        let skills: Snapshot = serde_json::from_value(serde_json::json!({
            "mode":"guide", "game_panel":"skills", "tree":false, "interactive":true
        }))
        .unwrap();
        let seconds = Duration::from_secs;
        let mut gate = SiteLayoutGate::default();
        assert!(!gate.request_refresh(seconds(7)));
        assert!(gate.observe(&skills));
        assert!(!gate.request_refresh(seconds(1)));
        assert!(gate.request_refresh(seconds(2)));
        assert!(!gate.request_refresh(seconds(7)));
        assert!(gate.heartbeat_fresh(seconds(8), true));
        assert!(!gate.heartbeat_fresh(seconds(8), false));
        assert!(!gate.heartbeat_fresh(seconds(20), true));
        gate.observe(&skills);
        assert!(gate.heartbeat_fresh(Duration::ZERO, false));
        assert!(gate.request_refresh(seconds(2)));
        gate.reset();
        assert!(!gate.heartbeat_fresh(seconds(8), true));
        assert!(!gate.request_refresh(seconds(2)));
    }

    #[test]
    fn a_ready_login_dialog_can_reestablish_the_overlay_after_navigation() {
        let Message::Snapshot(login) = parse_message(
            SITE,
            r#"{"type":"snapshot","mode":"planner","tree":false,"interactive":true,"viewport":[1280,720],"rects":[{"x":0,"y":0,"width":1280,"height":720}]}"#,
        ).unwrap() else { panic!("site login snapshot") };
        let mut gate = SiteLayoutGate::default();
        gate.reset();
        assert!(
            gate.observe(&login),
            "a real interactive sign-in sheet must not be hidden while waiting for the tree canvas"
        );
    }

    #[test]
    fn invalid_or_wrong_origin_ipc_is_rejected() {
        assert!(parse_message("https://other.test/", r#"{"type":"hide"}"#).is_none());
        assert!(parse_message(
            "https://app.solvedexile.com/poe2",
            r#"{"type":"snapshot","mode":"bad","tree":true,"rects":[]}"#
        )
        .is_none());
        assert!(parse_message(
            "https://app.solvedexile.com/poe2",
            &"x".repeat(MAX_MESSAGE + 1)
        )
        .is_none());
    }

    #[test]
    fn overlay_requires_fresh_tree_frame_and_relevant_focus() {
        let now = Instant::now();
        let mut gate = Visibility::default();
        assert!(!gate.update(now, false, true, true, false, false));
        assert!(!gate.update(now, true, false, true, false, false));
        assert!(!gate.update(now, true, true, false, false, false));
        assert!(gate.update(now, true, true, true, false, false));
        assert!(gate.update(now, true, true, false, true, false));
        assert!(!gate.update(now - Duration::from_secs(5), true, true, true, false, false));
        assert!(!gate.update(now, true, true, true, true, true));
    }

    #[test]
    fn hide_control_resets_only_after_leaving_tree() {
        let now = Instant::now();
        let mut gate = Visibility::default();
        assert!(gate.update(now, true, true, true, false, false));
        gate.hide_until_next_tree();
        assert!(!gate.update(now, true, true, true, false, false));
        assert!(!gate.update(now, true, false, true, false, false));
        assert!(gate.update(now, true, true, true, false, false));
    }
}
