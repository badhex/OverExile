use crate::platform::{self, Capture, GameTarget, GameWindow, NativeSurface};
use anyhow::{bail, ensure, Context, Result};
use overexile::{
    build::{self, BuildSelection, TreeGraph},
    game::{Game, RELOAD_TARGET},
    locale::Locale,
    overlay::{self, Message, Mode, Rect, Snapshot, Viewport, Visibility},
    update::{latest, StartupAck},
    vision::{self, Allocation, Registration, TreeSurface, VisibleNode, WorldEdge, WorldNode},
};
use serde_json::Value;
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
    process::Command,
    rc::Rc,
    sync::{mpsc, Arc, Condvar, Mutex},
    thread,
    time::{Duration, Instant},
};
use tao::{
    dpi::PhysicalSize,
    event::{Event, StartCause, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy},
    window::{Window, WindowBuilder},
};
use wry::{NewWindowResponse, WebContext, WebView, WebViewBuilder};

mod auth_window;
mod bug_report;
mod camera;
mod game_screen;
mod guide_import;
mod motion;
mod native_guide_scan;
mod planning;
#[cfg(target_os = "linux")]
mod qt_backend;
mod realm;
mod release_capture;
mod search_hotkey;
mod tray;
mod tree_data;
mod update_manager;
use game_screen::{GamePanel, GuidePresentation, ScreenHistory};
use guide_import::GuideImport;
use native_guide_scan::{GuideEvidence, NativeGuideScan};
use planning::{HostCommand, PlanningState};
use realm::{Realm, RealmPreference};
use release_capture::{CaptureStep, ReleaseCapture};
use tray::{Tray, TrayAction, TrayState};
use tree_data::{PlannerTrees, TreeGeometry};
use update_manager::{update_button_script, Activity, UpdateManager, UpdateOffer, RELEASES_URL};

const PLANNER_BRIDGE: &str = concat!(
    "(() => {\n",
    "const guideSources = ",
    include_str!("../assets/guide-sources.json"),
    ";\nconst poe2SupportAliases = ",
    include_str!("../assets/poe2-support-aliases.json"),
    ";\nconst overlayLocales = ",
    include_str!("../assets/overlay-locales.json"),
    ";\nconst overexileIcon = `",
    include_str!("../assets/overexile-icon.svg"),
    "`;\n",
    include_str!("../assets/guide-history.js"),
    "\n",
    include_str!("../assets/guide-tracking.js"),
    "\n",
    include_str!("../browser-import/device-library.js"),
    "\n",
    include_str!("../assets/character-tooltip.js"),
    "\n",
    include_str!("../assets/missing-gems.js"),
    "\n",
    include_str!("../assets/character-profile.js"),
    "\n",
    include_str!("../assets/passive-scoring.js"),
    "\n",
    include_str!("../assets/guidance.js"),
    "\n",
    include_str!("../assets/character-comparison.js"),
    "\n",
    include_str!("../assets/mobalytics.js"),
    "\n",
    include_str!("../assets/bridge.js"),
    "\n})();"
);
const BUG_REPORT_URL: &str = concat!(
    env!("CARGO_PKG_REPOSITORY"),
    "/issues/new?template=bug_report.md"
);

#[derive(Default)]
struct Options {
    profile: Option<PathBuf>,
    browser_bundle: Option<PathBuf>,
    planner_dir: Option<PathBuf>,
    guide_character: Option<String>,
    tree_data: Option<PathBuf>,
    poe1_tree_data: Option<PathBuf>,
    data_dir: Option<PathBuf>,
    no_native_guide: bool,
    reimport: bool,
    preview: bool,
    focus_only: bool,
    planner_only: bool,
    capture: Option<PathBuf>,
    inspect: bool,
    no_auto_update: bool,
    start_paused: bool,
    planner_realm: Option<Realm>,
    backend: Option<String>,
}
impl Options {
    fn parse(raw_args: impl Iterator<Item = OsString>) -> Result<Self> {
        let mut args = raw_args
            .map(|arg| {
                arg.into_string()
                    .map_err(|_| anyhow::anyhow!("this version expects Unicode launch arguments"))
            })
            .collect::<Result<Vec<_>>>()?
            .into_iter();
        let mut o = Self::default();
        while let Some(arg) = args.next() {
            let value = |args: &mut std::vec::IntoIter<String>| -> Result<PathBuf> {
                Ok(PathBuf::from(
                    args.next().with_context(|| format!("{arg} needs a path"))?,
                ))
            };
            match arg.as_str() {
                "--firefox-profile" => o.profile = Some(value(&mut args)?),
                "--import-builds" => {
                    o.browser_bundle = Some(value(&mut args)?);
                    o.reimport = true;
                }
                "--build-planner" => o.planner_dir = Some(value(&mut args)?),
                "--guide-character" => {
                    let name = args
                        .next()
                        .context("--guide-character needs a PoE2 character name")?;
                    ensure!(
                        !name.trim().is_empty() && !name.chars().any(char::is_control),
                        "Invalid PoE2 character name"
                    );
                    o.guide_character = Some(name.trim().to_owned());
                }
                "--poe1-tree-data" => o.poe1_tree_data = Some(value(&mut args)?),
                "--tree-data" => o.tree_data = Some(value(&mut args)?),
                "--data-dir" => o.data_dir = Some(value(&mut args)?),
                "--capture" => o.capture = Some(value(&mut args)?),
                "--no-native-guide" => o.no_native_guide = true,
                "--reimport" => o.reimport = true,
                "--preview" => o.preview = true,
                "--focus-only" => o.focus_only = true,
                "--safe" => {} // Compatibility with existing launchers. All overlays use input-triggered capture.
                "--planner-only" => o.planner_only = true,
                "--inspect" => o.inspect = true,
                "--no-auto-update" => o.no_auto_update = true,
                "--start-paused" => o.start_paused = true,
                "--planner-realm" => {
                    let realm = args.next().context("--planner-realm needs live or ptr")?;
                    o.planner_realm = Some(Realm::parse(&realm).context("unknown planner realm")?);
                }
                "--backend" => {
                    let b = args.next().context("--backend needs auto, qt or gtk")?;
                    if !matches!(b.as_str(), "auto" | "qt" | "gtk") {
                        bail!("unknown backend");
                    }
                    o.backend = Some(b);
                }
                "-h" | "--help" => {
                    println!("OverExile — Solved Exile over the Path of Exile 1 and 2 passive trees\n\
                        --firefox-profile PATH    Import from this Firefox profile\n\
                        --reimport                Refresh local library from Firefox\n\
                        --import-builds FILE      Merge a local browser build export (Chrome, Chromium, Edge, Firefox, Opera)\n\
                        --build-planner PATH      Override PoE2 BuildPlanner directory\n\
                        --guide-character NAME    Set the saved PoE2 guide for this character\n\
                        --no-native-guide         Draw planned PoE2 passives on the overlay\n\
                        --tree-data PATH          Override public PoE2 tree metadata\n\
                        --poe1-tree-data PATH     Override public PoE1 tree metadata\n\
                        --data-dir PATH           Isolated WebView data directory\n\
                        --planner-only            Open the complete planner in a normal window\n\
                        --capture PATH            Save a game-window diagnostic screenshot\n\
                        --inspect                 Report import/target status and exit\n\
                        --version                 Print the installed app version\n\
                        --no-auto-update          Disable automatic checks/restarts for this run\n\
                        --start-paused            Start hidden until resumed from the tray\n\
                        --planner-realm live|ptr  Override the last opened planner realm\n\
                        --backend auto|qt|gtk     Linux native overlay backend\n\
                        --focus-only              Hide when game and overlay lose focus\n\
                        --safe                    Compatibility flag; input-triggered capture is always enabled\n\
                        --preview                 Compatibility alias for focus-independent overlay");
                    std::process::exit(0);
                }
                _ => bail!("unknown option {arg}; use --help"),
            }
        }
        if o.profile.is_some() && o.browser_bundle.is_some() {
            bail!("Choose either --firefox-profile or --import-builds");
        }
        Ok(o)
    }
}

#[derive(Clone, Debug)]
struct FrameUpdate {
    target: Option<GameTarget>,
    tree: bool,
    tree_opening: Option<u64>,
    game_panel: Option<GamePanel>,
    guide_panels: vision::GuidePanels,
    // Normalized rectangles measured on this game frame, independent of the website layout.
    guide_cutouts: Vec<Rect>,
    captured_at: Instant,
    release_generation: Option<u64>,
    // The game can continue panning while the pointer rests here after a release.
    pan_edge: bool,
    size: (u32, u32),
    surface: TreeSurface,
    // Fraction of the game window, sampled only while a native tree tooltip is visible.
    tooltip_pointer: Option<[f64; 2]>,
    // PoE2 hover proof comes from this captured image, independent of cached marks.
    tooltip_node: Option<VisibleNode>,
    registration: Option<Registration>,
    nodes: Vec<VisibleNode>,
    ascendancy: Option<Arc<vision::ascendancy::ObservedWheel>>,
    guide_evidence: Option<Arc<GuideEvidence>>,
    // Confirmed allocation endpoints retained beyond the visible icon
    // area. They are comparison geometry only, never input targets.
    known_endpoints: Vec<VisibleNode>,
    // Native paths observed lit, independent of node allocation evidence.
    active_links: BTreeSet<(u32, u32)>,
    locked: bool,
}
impl FrameUpdate {
    fn absent(locked: bool) -> Self {
        Self {
            target: None,
            tree: false,
            tree_opening: None,
            game_panel: None,
            guide_panels: Default::default(),
            guide_cutouts: Vec::new(),
            captured_at: Instant::now(),
            release_generation: None,
            pan_edge: false,
            size: (0, 0),
            surface: TreeSurface::default(),
            tooltip_pointer: None,
            tooltip_node: None,
            registration: None,
            nodes: Vec::new(),
            ascendancy: None,
            guide_evidence: None,
            known_endpoints: Vec::new(),
            active_links: BTreeSet::new(),
            locked,
        }
    }

    fn wheel_graph<'a>(&'a self, planner: &'a TreeGraph) -> &'a TreeGraph {
        self.guide_evidence
            .as_ref()
            .and_then(|e| e.alternate_layout.as_deref())
            .unwrap_or(planner)
    }

    fn clear_tree_geometry(&mut self) {
        self.registration = None;
        self.ascendancy = None;
        self.nodes.clear();
        self.guide_evidence = None;
        self.known_endpoints.clear();
        self.active_links.clear();
        self.tooltip_pointer = None;
        self.tooltip_node = None;
    }

    fn guide_cutouts_at(&self, width: f64, height: f64) -> Vec<Rect> {
        self.guide_cutouts
            .iter()
            .map(|r| {
                let x = (r.x * width).floor();
                let y = (r.y * height).floor();
                Rect {
                    x,
                    y,
                    width: ((r.x + r.width) * width).ceil() - x,
                    height: ((r.y + r.height) * height).ceil() - y,
                }
            })
            .collect()
    }

    fn screen_open(&self) -> bool {
        self.tree || self.game_panel.is_some()
    }

    fn live_timestamp(&self) -> Option<Instant> {
        self.release_generation
            .is_none()
            .then_some(self.captured_at)
    }

    // An accepted input frame may itself take longer than the presentation
    // deadline to register. Process it once; cached frames still expire.
    fn guide_capture<'a>(new: Option<&'a Self>, cached: &'a Self) -> Option<&'a Self> {
        new.or_else(|| cached.fresh_for(overlay::FRAME_TTL).then_some(cached))
    }

    fn fresh_for(&self, ttl: Duration) -> bool {
        self.live_timestamp().is_none_or(|at| at.elapsed() <= ttl)
    }
}
#[derive(Default)]
struct FrameSlot {
    current: Option<FrameUpdate>,
    tree: TreeGeometry,
    guide_reference: Option<TreeGeometry>,
    filter_native_guide: bool,
    generation: u64,
}
#[derive(Default)]
struct LatestFrame {
    slot: Mutex<FrameSlot>,
    ready: Condvar,
}
type FrameMailbox = Arc<LatestFrame>;
impl LatestFrame {
    fn set_tree(&self, tree: TreeGeometry) {
        let mut slot = self.slot.lock().unwrap();
        slot.tree = tree;
        slot.guide_reference = None;
        slot.generation += 1;
        slot.current = None;
    }

    fn set_guide_reference(&self, reference: Option<&TreeGeometry>, enabled: bool) {
        let mut slot = self.slot.lock().unwrap();
        slot.filter_native_guide = enabled;
        if reference.map(|t| Arc::as_ptr(&t.world))
            != slot.guide_reference.as_ref().map(|t| Arc::as_ptr(&t.world))
        {
            slot.guide_reference = reference.cloned();
            slot.generation += 1;
            slot.current = None;
        }
    }

    fn tree(&self) -> (u64, TreeGeometry, bool) {
        let slot = self.slot.lock().unwrap();
        (slot.generation, slot.tree.clone(), slot.filter_native_guide)
    }
}
fn new_frames(tree: TreeGeometry) -> FrameMailbox {
    Arc::new(LatestFrame {
        slot: Mutex::new(FrameSlot {
            tree,
            ..Default::default()
        }),
        ..Default::default()
    })
}
fn publish_frame(mailbox: &FrameMailbox, generation: u64, frame: FrameUpdate) -> bool {
    if let Ok(mut slot) = mailbox.slot.lock() {
        if slot.generation != generation {
            return false;
        }
        let was_empty = slot.current.is_none();
        slot.current = Some(frame);
        mailbox.ready.notify_one();
        return was_empty;
    }
    false
}
fn take_frame(mailbox: &FrameMailbox) -> Option<FrameUpdate> {
    mailbox.slot.lock().ok()?.current.take()
}
#[cfg(any(target_os = "linux", test))]
fn wait_for_frame(mailbox: &FrameMailbox, timeout: Duration) {
    if let Ok(slot) = mailbox.slot.lock() {
        let _ = mailbox
            .ready
            .wait_timeout_while(slot, timeout, |s| s.current.is_none());
    }
}

#[derive(Clone)]
struct TargetObservation {
    target: Option<GameTarget>,
    locked: bool,
    observed_at: Instant,
}
type TargetMonitor = Arc<Mutex<TargetObservation>>;
fn start_target_monitor(
    previous: Option<GameWindow>,
    mut guide: Option<build::native_selection::GuidePreference>,
) -> TargetMonitor {
    let monitor = Arc::new(Mutex::new(TargetObservation {
        target: None,
        locked: false,
        observed_at: Instant::now(),
    }));
    let output = Arc::clone(&monitor);
    thread::spawn(move || {
        let mut capture = None;
        let mut last_lock = Instant::now() - Duration::from_secs(2);
        let mut locked = false;
        while Arc::strong_count(&output) > 1 {
            if last_lock.elapsed() > Duration::from_secs(1) {
                locked = platform::screen_locked();
                last_lock = Instant::now();
            }
            if capture.is_none() {
                capture = Capture::following(previous).ok();
            }
            let target = match capture.as_ref().map(|c| c.target()) {
                Some(Ok(target)) => {
                    if !locked {
                        if let Some(preference) = guide.as_mut() {
                            preference.poll(target.is_some(), Instant::now());
                        }
                    }
                    target
                }
                _ => {
                    capture = None;
                    None
                }
            };
            if let Ok(mut current) = output.lock() {
                *current = TargetObservation {
                    target,
                    locked,
                    observed_at: Instant::now(),
                };
            }
            thread::sleep(Duration::from_millis(90));
        }
    });
    monitor
}
// Game window metadata is available for planner preload and character tracking
// before the first input-triggered capture.
fn preload_target(monitor: &TargetMonitor, game: Game) -> Option<GameTarget> {
    let state = monitor.lock().ok()?;
    if state.locked || state.observed_at.elapsed() >= Duration::from_millis(550) {
        return None;
    }
    state.target.as_ref().filter(|t| t.game == game).cloned()
}

fn current_target(monitor: &TargetMonitor, frame: &FrameUpdate) -> (bool, bool, bool) {
    let Ok(observation) = monitor.lock() else {
        return (false, false, true);
    };
    let matches = observation.observed_at.elapsed() < Duration::from_millis(550)
        && observation
            .target
            .as_ref()
            .zip(frame.target.as_ref())
            .is_some_and(|(a, b)| a.id == b.id && a.game == b.game && a.viewport == b.viewport);
    (
        matches,
        matches && observation.target.as_ref().is_some_and(|t| t.focused),
        observation.locked || frame.locked,
    )
}

/// Layout heartbeats can carry the same build while controls move around it.
fn update_build_selection(
    previous: Option<&Snapshot>,
    next: &Snapshot,
    selection: &mut Option<BuildSelection>,
) -> bool {
    use serde::Deserialize;
    if previous.is_some_and(|s| s.planner_game == next.planner_game && s.build == next.build) {
        return false;
    }
    *selection = next
        .build
        .as_ref()
        .and_then(|value| BuildSelection::deserialize(value).ok())
        .filter(|s| {
            s.game == next.planner_game
                && s.nodes.len() <= 6000
                && s.id.len() <= 256
                && s.name.len() <= 512
        });
    true
}
#[derive(Default)]
struct GameSwitch {
    offered: Option<GameWindow>,
}

impl GameSwitch {
    /// Ask the browser once per new game window. Staying in an editor keeps that
    /// document alive until the user switches games again or requests a reload.
    fn should_request(&mut self, monitor: &TargetMonitor, game: Game, blocked: bool) -> bool {
        let Ok(seen) = monitor.lock() else {
            return false;
        };
        if blocked || seen.locked || seen.observed_at.elapsed() >= Duration::from_millis(550) {
            return false;
        }
        let Some(target) = seen.target.as_ref() else {
            return false;
        };
        if target.game == game {
            self.offered = None;
            return false;
        }
        let window = target.window();
        if self.offered == Some(window) {
            return false;
        }
        self.offered = Some(window);
        true
    }
}

enum UserEvent {
    Website(Message),
    PageReset,
    ReloadAccepted(ReloadAction),
    Authentication(String),
    Evaluation(u64, Value),
    FrameReady,
    SearchHotkey(u32),
}

/// Register the one requested shortcut only in the active game/overlay
/// context. A focus-independent visible overlay must not take Ctrl+K
/// away from a different application or while collapsed.
fn search_shortcut_active(
    visible: bool,
    ready: bool,
    mode: Option<Mode>,
    game_focused: bool,
    overlay_focused: bool,
) -> bool {
    visible
        && ready
        && matches!(mode, Some(Mode::Game | Mode::Planning | Mode::Planner))
        && (game_focused || overlay_focused)
}
fn data_dir(options: &Options) -> Result<PathBuf> {
    let dir = options
        .data_dir
        .clone()
        .or_else(|| dirs::data_local_dir().map(|p| p.join("overexile")))
        .context("cannot determine local application data directory")?;
    let existed = dir.exists();
    fs::create_dir_all(&dir)?;
    #[cfg(unix)]
    if !existed || options.data_dir.is_none() {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))?;
    }
    Ok(dir)
}

/// Seed only the explicitly imported build data into a newly isolated
/// origin store. Never overwrite the browser's original store.
fn import_script(
    game: Game,
    storage: &BTreeMap<String, String>,
    force: bool,
    preserve_active: bool,
) -> Result<String> {
    if storage.is_empty() {
        return Ok(String::new());
    }
    let run = format!(
        "{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    );
    let options =
        serde_json::json!({"game":game,"force":force,"preserveActive":preserve_active,"run":run});
    let data = serde_json::to_string(storage)?;
    Ok(format!(
        "(() => {{\n{}\n{}\nimportPlannerBuilds({options},{data});\n}})();",
        include_str!("../browser-import/device-library.js"),
        include_str!("../assets/import-builds.js")
    ))
}

fn private_channel() -> Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| anyhow::anyhow!("generate IPC channel: {e}"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}
fn channel_script(channel: &str, camera_sync: bool, planner_url: &str) -> String {
    let game = if planner_url == "https://app.solvedexile.com/poe1" {
        Game::Poe1
    } else {
        Game::Poe2
    };
    let planner_url = serde_json::json!(planner_url);
    let game = serde_json::json!(game);
    let channel = serde_json::json!(channel);
    let version = serde_json::json!(env!("CARGO_PKG_VERSION"));
    format!(
        "if (location.origin === 'https://app.solvedexile.com' && window.top === window) {{
            window.__overexileChannel = {channel};
            window.__overexileGame = {game};
            window.__overexilePlannerUrl = {planner_url};
            window.__overexileVersion = {version};
            window.__overexileCameraSyncEnabled = {camera_sync};
            window.__overexileReleaseCapture = {camera_sync};
        }}"
    )
}
#[derive(Default)]
struct TradeSearch {
    pending: Option<(u32, mpsc::Receiver<Result<url::Url>>)>,
}
impl TradeSearch {
    fn start(&mut self, request: u32, game: Game, item: build::trade::ItemSearch) {
        let (sender, result) = mpsc::channel();
        self.pending = Some((request, result));
        thread::spawn(move || {
            let _ = sender.send(item.url(game));
        });
    }

    fn finish(&mut self) -> Option<String> {
        let (id, receiver) = self.pending.as_ref()?;
        let result = match receiver.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(_) => Err(anyhow::anyhow!("Trade search was interrupted.")),
        };
        let id = *id;
        self.pending = None;
        let error = result
            .and_then(|url| launch_external(url.as_str()))
            .err()
            .map(|e| e.to_string());
        Some(format!(
            "window.__overexile?.tradeFinished({id},{})",
            serde_json::json!(error)
        ))
    }
}

fn open_external(url: &str) {
    if let Err(error) = launch_external(url) {
        eprintln!("Could not open external page: {error}");
    }
}

fn launch_external(url: &str) -> Result<()> {
    ensure!(
        (url.starts_with("https://") || url.starts_with("http://")) && url.len() <= 4096,
        "Invalid browser URL"
    );
    // Open external pages in the user's browser, not the planner profile.
    #[cfg(target_os = "linux")]
    let mut command = Command::new("xdg-open");
    #[cfg(target_os = "macos")]
    let mut command = Command::new("open");
    #[cfg(target_os = "windows")]
    let mut command = {
        let mut launcher = Command::new("rundll32.exe");
        launcher.arg("url.dll,FileProtocolHandler");
        launcher
    };
    command
        .arg(url)
        .spawn()
        .context("Could not launch the default browser")?;
    Ok(())
}

fn create_tray() -> Option<Tray> {
    match Tray::new() {
        Ok(tray) => {
            eprintln!("OverExile tray icon ready.");
            Some(tray)
        }
        Err(error) => {
            eprintln!("Native tray unavailable: {error:#}. The overlay will continue normally.");
            None
        }
    }
}

fn tray_state(
    updates: &UpdateManager,
    activity: Activity,
    gate: &Visibility,
    mode: Option<Mode>,
    ready: bool,
    locale: Locale,
) -> TrayState {
    let overlay_status = if gate.paused() {
        "Paused"
    } else if activity.authenticating {
        "Sign-in window open"
    } else if activity.native_dialog {
        "Native dialog open"
    } else if activity.planner_only {
        "Standalone planner"
    } else if activity.overlay_visible && mode == Some(Mode::Collapsed) {
        "Collapsed · Show / resume to restore"
    } else if activity.overlay_visible && ready {
        "Active"
    } else if activity.overlay_visible {
        "Loading planner"
    } else {
        "Waiting for Passives, Inventory or Skills"
    };
    TrayState {
        locale,
        paused: gate.paused(),
        overlay_status: overlay_status.into(),
        update_status: updates.status(locale),
        update_ready: updates.is_ready(),
        auto_update: updates.automatic(),
        auto_supported: updates.automatic_supported(),
        can_check: updates.can_check(),
        can_install: updates.can_install(activity),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TrayControl {
    None,
    Resume,
    Pause,
    ResetOpacity,
    Quit(SessionEnd),
}

fn handle_tray_action(
    action: TrayAction,
    updates: &mut UpdateManager,
    activity: Activity,
) -> TrayControl {
    match action {
        TrayAction::Resume => TrayControl::Resume,
        TrayAction::ResetOpacity => TrayControl::ResetOpacity,
        TrayAction::Pause => TrayControl::Pause,
        TrayAction::Quit => TrayControl::Quit(SessionEnd::Quit),
        TrayAction::CheckUpdates => {
            updates.check_now();
            TrayControl::None
        }
        TrayAction::ToggleAutoUpdate => {
            updates.toggle_automatic();
            TrayControl::None
        }
        TrayAction::InstallUpdate => updates
            .restart(true, activity)
            .map_or(TrayControl::None, TrayControl::Quit),
        TrayAction::OpenReleases => {
            open_external(RELEASES_URL);
            TrayControl::None
        }
    }
}

// Wry has no cross-platform request-close action. Leaving for a local page
// lets the browser run the planner's beforeunload prompt, even offline.
const RELOAD_PAGE: &str = "about:blank#overexile-reload";

#[derive(Debug, Default, PartialEq, Eq)]
enum ReloadAction {
    #[default]
    Reopen,
    Update(String),
}

impl ReloadAction {
    fn finish(
        self,
        updates: &mut UpdateManager,
        activity: Activity,
        target: Option<GameWindow>,
    ) -> SessionEnd {
        if let Self::Update(token) = self {
            if let Some(end) = updates.install_on_reload(&token, activity, target) {
                return end;
            }
        }
        SessionEnd::Reload {
            target,
            paused: activity.paused,
        }
    }
}

#[derive(Default)]
enum ReloadNavigation {
    #[default]
    Idle,
    Requested(ReloadAction),
    Leaving(ReloadAction),
}

impl ReloadNavigation {
    fn begin(&mut self) -> bool {
        let Self::Requested(action) = self else {
            return false;
        };
        *self = Self::Leaving(std::mem::take(action));
        true
    }

    fn accepted(&mut self) -> Option<ReloadAction> {
        let Self::Leaving(action) = self else {
            return None;
        };
        let action = std::mem::take(action);
        *self = Self::Idle;
        Some(action)
    }
}

fn request_browser_reload(
    view: &WebView,
    reload: &RefCell<ReloadNavigation>,
    action: ReloadAction,
) {
    *reload.borrow_mut() = ReloadNavigation::Requested(action);
    if let Err(error) = view.load_url(RELOAD_PAGE) {
        *reload.borrow_mut() = ReloadNavigation::Idle;
        eprintln!("Could not reload OverExile: {error}");
    }
}

fn webview(
    window: &Window,
    context: &mut WebContext,
    proxy: EventLoopProxy<UserEvent>,
    import: String,
    planner_only: bool,
    planner_url: &str,
    reload: Rc<RefCell<ReloadNavigation>>,
) -> Result<WebView> {
    let planner_init = if planner_only {
        "window.__overexileStartMode='planner';"
    } else {
        "window.__overexileStartMode='game';"
    };
    let channel = private_channel()?;
    let script = format!(
        "{import}\n{planner_init}\n{}\n{}",
        channel_script(&channel, !planner_only, planner_url),
        PLANNER_BRIDGE
    );
    let reload_finished = Rc::clone(&reload);
    let reset_proxy = proxy.clone();
    let auth_proxy = proxy.clone();
    let auth_popup_proxy = proxy.clone();
    let builder = WebViewBuilder::new_with_web_context(context)
        .with_url(planner_url)
        .with_transparent(!planner_only)
        .with_background_color(if planner_only {
            (12, 15, 21, 255)
        } else {
            (0, 0, 0, 0)
        })
        .with_clipboard(true)
        .with_initialization_script_for_main_only(script, true)
        .with_on_page_load_handler(move |event, url| {
            if url == RELOAD_PAGE && matches!(event, wry::PageLoadEvent::Finished) {
                if let Some(action) = reload_finished.borrow_mut().accepted() {
                    let _ = reset_proxy.send_event(UserEvent::ReloadAccepted(action));
                }
            } else if overlay::is_site_url(&url) {
                let label = match event {
                    wry::PageLoadEvent::Started => {
                        *reload_finished.borrow_mut() = ReloadNavigation::Idle;
                        let _ = reset_proxy.send_event(UserEvent::PageReset);
                        "loading"
                    }
                    wry::PageLoadEvent::Finished => "loaded",
                };
                eprintln!("Live planner page: {label}");
            }
        })
        .with_ipc_handler(move |request| {
            let uri = request.uri().to_string();
            if let Some(message) =
                overlay::parse_authenticated_message(&uri, request.body(), &channel)
            {
                let _ = proxy.send_event(UserEvent::Website(message));
            }
        })
        .with_navigation_handler(move |url| {
            if url == RELOAD_PAGE {
                return reload.borrow_mut().begin();
            }
            if overlay::is_site_url(&url) {
                true
            } else {
                if overexile::auth::starts_site_authentication(&url) {
                    let _ = auth_proxy.send_event(UserEvent::Authentication(url));
                } else {
                    open_external(&url);
                }
                false
            }
        })
        .with_new_window_req_handler(move |url, _| {
            if overexile::auth::starts_site_authentication(&url) {
                let _ = auth_popup_proxy.send_event(UserEvent::Authentication(url));
            } else {
                open_external(&url);
            }
            NewWindowResponse::Deny
        });
    #[cfg(target_os = "linux")]
    let built = {
        use tao::platform::unix::WindowExtUnix;
        use wry::WebViewBuilderExtUnix;
        builder.build_gtk(
            window
                .default_vbox()
                .context("GTK overlay container unavailable")?,
        )?
    };
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    let built = builder.build(window)?;
    Ok(built)
}

fn overlay_focusable(window: &Window, focusable: bool) {
    #[cfg(target_os = "windows")]
    if let Err(error) = platform::windows_overlay::focusable(window, focusable) {
        eprintln!("Could not change overlay keyboard focus: {error}");
    }
    #[cfg(not(target_os = "windows"))]
    window.set_focusable(focusable);
}

fn sample_game(
    c: &Capture,
    target: GameTarget,
    continuing_tree: bool,
    filter_native_guide: bool,
    screens: &mut ScreenHistory,
    panels: &mut vision::GuidePanelTracker,
    camera_epoch: u64,
) -> Result<(FrameUpdate, Arc<image::RgbImage>)> {
    let game = target.game;
    let sample = if target.viewport.width >= 1920 && target.viewport.height >= 1000 {
        2
    } else {
        1
    };
    // The manual input authorizes one game image. All detectors and
    // camera recovery operate on these same pixels, including zoom.
    let frame = c.capture_sampled(target, sample, filter_native_guide)?;
    let now = Instant::now();
    let detected_panels = panels.detect_presented(&frame.image, game);
    let detected = if continuing_tree {
        vision::passive_tree_surface_with_panels_for(&frame.image, detected_panels, game)
    } else {
        vision::passive_tree_opening_surface(&frame.image, detected_panels, game)
    };
    let (tree, game_panel) = screens.observe(detected.is_some(), detected_panels);
    let surface = detected.unwrap_or_default();
    let guide_cutouts = if game_panel.is_some() {
        vision::guide_tooltips_for(&frame.image, detected_panels, game)
    } else {
        Vec::new()
    };
    let pointer = tree.then(|| c.pointer_in_game(&frame.target)).flatten();
    let view = frame.target.viewport;
    let pan_edge = pointer.is_some_and(|[x, y]| {
        platform::at_pan_edge(
            view,
            f64::from(view.x) + x * f64::from(view.width),
            f64::from(view.y) + y * f64::from(view.height),
        )
    });
    let tooltip_pointer =
        pointer.filter(|_| frame.target.focused && surface.tooltip_bounds(1., 1.).is_some());
    let size = frame.image.dimensions();
    let update = FrameUpdate {
        target: Some(frame.target),
        tree,
        tree_opening: screens.foreground_tree_opening(),
        game_panel,
        guide_panels: detected_panels,
        guide_cutouts,
        captured_at: now,
        size,
        surface,
        tooltip_pointer,
        pan_edge,
        release_generation: Some(camera_epoch),
        ..FrameUpdate::absent(false)
    };
    Ok((update, Arc::new(frame.image)))
}

fn start_capture(
    game: Game,
    mailbox: FrameMailbox,
    monitor: TargetMonitor,
    releases: Arc<ReleaseCapture>,
    wake: Option<EventLoopProxy<UserEvent>>,
) {
    thread::spawn(move || {
        let mut capture = None;
        let mut tracker = None::<vision::QuickTracker>;
        let mut previous = None;
        let mut previous_target = None;
        let mut wheel_anchor = None;
        let mut presented_tree = None;
        let mut cached_tree: Option<(FrameUpdate, Arc<image::RgbImage>)> = None;
        let mut screens = ScreenHistory::new(game);
        let mut panels = vision::GuidePanelTracker::default();
        let mut guide_transitions = [0; 2];
        let workers = |tree: &TreeGeometry| {
            let positions: HashMap<_, _> = tree.world.iter().map(|n| (n.id, (n.x, n.y))).collect();
            let comparison = motion::ComparisonWorker::new(
                tree.world.clone(),
                tree.graph.clone(),
                mailbox.slot.lock().unwrap().guide_reference.clone(),
            );
            (positions, comparison)
        };
        let (mut generation, initial, _) = mailbox.tree();
        let (mut positions, mut comparison) = workers(&initial);
        let mut release_epoch = 0;
        let mut last_error = Instant::now() - Duration::from_secs(10);
        let debug = std::env::var_os("OVEREXILE_DEBUG_SURFACE").is_some();
        while Arc::strong_count(&mailbox) > 1 {
            let step = releases.next(&mut release_epoch);
            if step == CaptureStep::Closed {
                break;
            }
            let (requested, geometry, filter_native_guide) = mailbox.tree();
            if requested != generation {
                generation = requested;
                (positions, comparison) = workers(&geometry);
                wheel_anchor = None;
                previous = None;
                tracker = None;
            }
            let (target, locked) = monitor
                .lock()
                .ok()
                .filter(|m| m.observed_at.elapsed() < Duration::from_millis(550))
                .map(|m| (m.target.clone(), m.locked))
                .unwrap_or((None, true));
            if step == CaptureStep::Reproject
                && !cached_tree.as_ref().is_some_and(|(saved, _)| {
                    !locked
                        && !releases.hides_passives(saved)
                        && saved.target.as_ref().zip(target.as_ref()).is_some_and(
                            |(old, current)| {
                                old.id == current.id
                                    && old.viewport == current.viewport
                                    && current.game == game
                            },
                        )
                })
            {
                continue;
            }
            let result: Result<FrameUpdate> = (|| {
                let (mut update, image) = if step == CaptureStep::Reproject {
                    cached_tree.as_ref().unwrap().clone()
                } else {
                    cached_tree = None;
                    let CaptureStep::Sample {
                        target: expected,
                        camera_epoch,
                    } = step
                    else {
                        capture = None;
                        previous_target = None;
                        return Ok(FrameUpdate::absent(locked));
                    };
                    let Some(target) = target
                        .filter(|t| !locked && t.game == game && (t.id, t.viewport) == expected)
                    else {
                        return Ok(FrameUpdate::absent(locked));
                    };
                    if previous_target != Some(expected) {
                        if previous_target.map(|(id, _)| id) != Some(target.id) {
                            screens.reset_window();
                        }
                        panels = vision::GuidePanelTracker::default();
                        tracker = None;
                        previous = None;
                        comparison.reset();
                        wheel_anchor = None;
                        previous_target = Some(expected);
                    }
                    if capture.is_none() {
                        capture = Some(Capture::new()?);
                    }
                    let c = capture.as_ref().unwrap();
                    releases.reset_changed_guides(
                        camera_epoch,
                        &mut guide_transitions,
                        &mut panels,
                    );
                    let continuing = releases.continuing_tree(camera_epoch, &mut screens);
                    let sampled = sample_game(
                        c,
                        target,
                        continuing,
                        filter_native_guide,
                        &mut screens,
                        &mut panels,
                        camera_epoch,
                    )?;
                    if debug {
                        eprintln!("Safe mode sampled game frame");
                    }
                    cached_tree = sampled.0.tree.then(|| sampled.clone());
                    sampled
                };
                let surface = update.surface;
                let size = update.size;
                let now = update.captured_at;
                if !update.tree || geometry.world.is_empty() {
                    return Ok(update);
                }
                if !surface.can_project() {
                    comparison.reset();
                    return Ok(update);
                }
                let opening = update
                    .target
                    .as_ref()
                    .zip(update.tree_opening)
                    .map(|(target, id)| (target.id, id));
                if opening.is_some()
                    && opening != presented_tree
                    && releases.accept(release_epoch, &update)
                {
                    // The measured browser panels are ready before a cold global camera search.
                    if publish_frame(&mailbox, generation, update.clone()) {
                        if let Some(proxy) = &wake {
                            let _ = proxy.send_event(UserEvent::FrameReady);
                        }
                    }
                    presented_tree = opening;
                }
                let registration = tracker
                    .as_mut()
                    .and_then(|t| t.track_in(&image, surface))
                    .or_else(|| {
                        let (reg, next) = vision::register_passive_snapshot(
                            &image,
                            &geometry.world,
                            previous,
                            surface,
                        );
                        tracker = next;
                        reg
                    });
                if let Some(reg) = registration {
                    previous = Some(reg);
                    update.nodes = comparison.project_once(&image, &reg, surface, now, &positions);
                    update.guide_evidence = comparison.guide_evidence.clone();
                    update.known_endpoints =
                        comparison.known_endpoints(&positions, &reg, size, surface, now);
                    update.active_links = comparison.allocated_links(now);
                    update.tooltip_node = update.tooltip_pointer.and_then(|p| {
                        comparison.poe2_tooltip_node(&image, &geometry.world, &reg, surface, p)
                    });
                    update.ascendancy = geometry.graph.as_ref().and_then(|graph| {
                        vision::ascendancy::observe(
                            &image,
                            update.wheel_graph(graph),
                            reg,
                            surface,
                            &mut wheel_anchor,
                        )
                        .map(Arc::new)
                    });
                    update.registration = Some(reg);
                } else {
                    comparison.camera_lost(now);
                }
                Ok(update)
            })();
            let mut frame = result.unwrap_or_else(|error| {
                if last_error.elapsed() > Duration::from_secs(5) {
                    eprintln!("Game capture waiting: {error:#}");
                    last_error = Instant::now();
                }
                FrameUpdate::absent(locked)
            });
            if let CaptureStep::Sample { camera_epoch, .. } = step {
                if !frame.locked {
                    frame.release_generation = Some(camera_epoch);
                }
            }
            if !releases.accept(release_epoch, &frame) {
                continue;
            }
            if frame.target.is_none() {
                previous = None;
                previous_target = None;
            }
            if !frame.tree {
                wheel_anchor = None;
                presented_tree = None;
                tracker = None;
                comparison.reset();
            }
            if publish_frame(&mailbox, generation, frame) {
                if let Some(proxy) = &wake {
                    let _ = proxy.send_event(UserEvent::FrameReady);
                }
            }
        }
    });
}

// Only disagreements with the last accepted game state need confirmation.
// A cached capture can be replayed on a planner heartbeat or reprojection.
#[derive(Default)]
struct PendingGuideChanges {
    captured_at: Option<Instant>,
    allocations: BTreeMap<u32, Allocation>,
    links: BTreeMap<(u32, u32), vision::LinkEvidence>,
}

/// Reconcile only the app-owned guide. Desired state is not treated as
/// persisted state until the validated atomic write succeeds.
struct GuideSync {
    applied: Option<build::NativeGuide>,
    startup_plan: Option<build::NativeGuide>,
    filter_file: Option<PathBuf>,
    allocations: BTreeMap<u32, Allocation>,
    // Only spatial slot IDs outlive an opening. Never keep a screen position,
    // tooltip, or registration in the character's tree.
    player_seed: Option<overlay::PlayerPassives>,
    player_spent: Option<Arc<BTreeSet<u32>>>,
    // Guidance still tracks player changes when file filtering is off.
    tracking_only: bool,
    lit_guide_links: BTreeSet<(u32, u32)>,
    pending: PendingGuideChanges,
    allocation_window: Option<(u64, u32)>,
    observed_revision: Option<u32>,
    game_layout: Option<Arc<TreeGraph>>,
    tree_opening: Option<u64>,
    current: bool,
    initialized: bool,
    invalid_since: Option<Instant>,
    retry_after: Instant,
    next_file_check: Instant,
}
impl GuideSync {
    const STATUS: &'static str = "PoE2 Build Planner → Active Build → OverExile";
    const FILE_CHECK_INTERVAL: Duration = Duration::from_secs(3);

    fn with_data_dir(dir: &Path) -> Self {
        Self {
            filter_file: Some(dir.join("native-guide-filter-v1")),
            ..Self::new()
        }
    }

    fn new() -> Self {
        Self {
            applied: None,
            startup_plan: None,
            filter_file: None,
            allocations: BTreeMap::new(),
            player_seed: None,
            player_spent: None,
            tracking_only: false,
            lit_guide_links: BTreeSet::new(),
            pending: PendingGuideChanges::default(),
            allocation_window: None,
            observed_revision: None,
            game_layout: None,
            tree_opening: None,
            current: false,
            initialized: false,
            invalid_since: None,
            retry_after: Instant::now(),
            next_file_check: Instant::now(),
        }
    }
    fn file_check_due(&self) -> bool {
        self.current && Instant::now() >= self.next_file_check
    }

    fn needs_snapshot_update(
        &self,
        previous: Option<&Snapshot>,
        next: &Snapshot,
        build_changed: bool,
    ) -> bool {
        // A later heartbeat also completes a pending clear or retries a failed write.
        let settled = self.current
            || (self.initialized && self.applied.is_none() && self.invalid_since.is_some());
        !settled
            || build_changed
            || previous.is_none_or(|s| {
                s.omit_allocated_passives != next.omit_allocated_passives
                    || s.player_passives != next.player_passives
            })
    }

    fn reconcile(
        &mut self,
        path: Option<&Path>,
        selection: Option<&BuildSelection>,
        graph: Option<&TreeGraph>,
        frame: Option<&FrameUpdate>,
        snapshot: Option<&Snapshot>,
        planner_changed: bool,
    ) {
        let enabled = path.is_some() && snapshot.is_some_and(|s| s.omit_allocated_passives);
        self.tracking_only = !enabled;
        let mut changed = self.sync_player(snapshot, graph, frame);
        let track = enabled || snapshot.is_some_and(|s| s.player_passives.is_some());
        changed |= match frame {
            Some(frame) => self.observe_allocations(track, frame, graph),
            None if !track => self.reset_observations(None),
            None => false,
        };
        // During navigation the bridge can report no build for several
        // heartbeats. Start the stale-guide timer only on a usable page.
        if selection.is_none() && snapshot.is_none_or(|s| !s.tree && !s.interactive) {
            self.current = false;
            self.invalid_since = None;
            return;
        }
        if (changed && enabled) || planner_changed {
            self.update(
                path,
                selection,
                graph,
                enabled && self.tree_opening.is_none() && self.player_seed.is_none(),
            );
        } else if self.file_check_due() {
            // Recheck ownership and repair a deleted file using the exact
            // validated guide, including any restored allocation filter.
            self.next_file_check = Instant::now() + Self::FILE_CHECK_INTERVAL;
            if let Some((guide, dir)) = self.applied.as_ref().zip(path) {
                if let Err(error) = guide.write_if_changed(dir) {
                    eprintln!("Native guide synchronization waiting: {error:#}");
                    self.current = false;
                    self.retry_after = self.next_file_check;
                }
            }
        }
    }

    fn sync_player(
        &mut self,
        snapshot: Option<&Snapshot>,
        graph: Option<&TreeGraph>,
        frame: Option<&FrameUpdate>,
    ) -> bool {
        let window = frame
            .and_then(|f| f.target.as_ref())
            .map(|t| t.id)
            .or_else(|| self.allocation_window.map(|w| w.0));
        let player = snapshot
            .filter(|s| s.planner_game == Game::Poe2 && s.planner_ptr == Some(false))
            .and_then(|s| s.player_passives.as_ref());
        let revision = frame
            .filter(|f| f.tree && !f.locked && f.registration.is_some())
            .and_then(|f| f.guide_evidence.as_ref()?.revision)
            .or(self
                .observed_revision
                .filter(|_| window == self.allocation_window.map(|w| w.0)));
        let Some(((source, graph), window)) =
            player.zip(graph).zip(window).filter(|((s, g), _)| {
                g.game == Game::Poe2
                    && g.tree_version == s.tree_version
                    && revision.is_none_or(|v| v == s.tree_version)
                    && frame
                        .and_then(|f| f.target.as_ref())
                        .is_none_or(|t| t.game == Game::Poe2)
            })
        else {
            if self.player_seed.is_some() {
                self.reset_observations(None);
                return true;
            }
            return false;
        };
        let scope = Some((window, graph.tree_version));
        if self.allocation_window == scope && self.player_seed.as_ref() == Some(source) {
            return false;
        }
        let slots = |seed: &overlay::PlayerPassives| {
            seed.nodes
                .iter()
                .filter_map(|&id| graph.main_tree_slot(id))
                .collect::<BTreeSet<_>>()
        };
        let before = if let Some(old) = self
            .player_seed
            .as_ref()
            .filter(|old| self.allocation_window == scope && old.session == source.session)
        {
            slots(old)
        } else {
            let last = self.pending.captured_at;
            self.reset_observations(scope);
            // The last capture belongs to the former character. A roster
            // change can arrive before another game image is authorized.
            self.pending.captured_at = last;
            BTreeSet::new()
        };
        // Apply API deltas only. An unchanged server response can lag a
        // visible spend or refund by a refresh interval.
        let after = slots(source);
        eprintln!(
            "Using PoE2 character tree revision {} ({} allocated main-tree nodes).",
            source.tree_version,
            after.len()
        );
        let spent = Arc::make_mut(self.player_spent.get_or_insert_with(Arc::default));
        for &id in before.symmetric_difference(&after) {
            let state = if after.contains(&id) {
                spent.insert(id);
                Allocation::Allocated
            } else {
                spent.remove(&id);
                Allocation::Unallocated
            };
            self.allocations.insert(id, state);
            self.pending.allocations.remove(&id);
        }
        self.lit_guide_links.retain(|(a, b)| {
            [a, b]
                .iter()
                .all(|id| self.allocations.get(id) == Some(&Allocation::Allocated))
        });
        self.player_seed = Some(source.clone());
        true
    }

    fn reset_observations(&mut self, window: Option<(u64, u32)>) -> bool {
        let changed = !self.allocations.is_empty()
            || self.game_layout.is_some()
            || self.player_seed.is_some();
        self.player_seed = None;
        self.player_spent = None;
        self.allocations.clear();
        self.lit_guide_links.clear();
        self.pending = PendingGuideChanges::default();
        self.allocation_window = window;
        self.tree_opening = None;
        self.observed_revision = None;
        self.game_layout = None;
        changed
    }

    fn observe_allocations(
        &mut self,
        enabled: bool,
        frame: &FrameUpdate,
        graph: Option<&TreeGraph>,
    ) -> bool {
        // A missed capture must not replace the filtered guide with the full route.
        if enabled && (frame.locked || frame.target.is_none()) {
            return false;
        }
        let window = frame
            .target
            .as_ref()
            .zip(graph)
            .filter(|(target, graph)| {
                enabled && target.game == Game::Poe2 && graph.game == Game::Poe2
            })
            .map(|(target, graph)| (target.id, graph.tree_version));
        let opening = window.and(frame.tree_opening).filter(|_| frame.tree);
        let mut changed = false;
        if self.allocation_window != window {
            changed = self.reset_observations(window);
        }
        if opening.is_none() || frame.registration.is_none() || frame.pan_edge {
            return changed;
        }
        let evidence = frame.guide_evidence.as_deref();
        // A planner-only projection can arrive while the comparison worker
        // is reloading. It cannot overturn a verified different game layout.
        if evidence.is_none()
            && (frame.nodes.is_empty()
                || self.game_layout.is_some()
                || self
                    .observed_revision
                    .zip(graph)
                    .is_some_and(|(v, g)| v != g.tree_version))
        {
            return changed;
        }
        let revision = match evidence {
            Some(e) => e.revision,
            None => graph.map(|g| g.tree_version),
        };
        if let Some(revision) = revision {
            if self
                .observed_revision
                .is_some_and(|previous| previous != revision)
            {
                self.allocations.clear();
                self.lit_guide_links.clear();
                self.pending = PendingGuideChanges::default();
                changed = true;
            }
            if self.observed_revision != Some(revision) {
                self.game_layout = evidence.and_then(|e| e.alternate_layout.clone());
                changed |= self.game_layout.is_some();
            }
            self.observed_revision = Some(revision);
        }
        // An empty view may still have identified a different game layout.
        if evidence.is_some_and(|e| {
            e.states.is_empty() && (opening != self.tree_opening || e.links.is_empty())
        }) {
            return changed;
        }
        let observations = evidence
            .into_iter()
            .flat_map(|e| e.states.iter().copied())
            .chain(
                frame
                    .nodes
                    .iter()
                    .filter(|_| evidence.is_none())
                    .map(|n| (n.id, n.allocation)),
            );
        if opening != self.tree_opening && self.player_seed.is_some() {
            self.tree_opening = opening;
            self.pending.allocations.clear();
            self.pending.links.clear();
        } else if opening != self.tree_opening {
            self.pending = PendingGuideChanges::default();
            // Avoid writing the whole route between the opening and its first
            // registered image. Carry spent points over only when the new
            // view corroborates the previous tree, including a named passive.
            // Recheck unfinished branches before keeping a bridge between them.
            let mut matches = 0;
            let mut matched_named = false;
            let mut disagrees = false;
            for (id, state) in observations.clone() {
                if self.allocations.get(&id) == Some(&Allocation::Allocated) {
                    if state == Allocation::Unallocated {
                        disagrees = true;
                        break;
                    }
                    if state == Allocation::Allocated {
                        matches += 1;
                        matched_named |= graph
                            .and_then(|g| g.nodes.get(&id))
                            .is_some_and(|n| n.is_notable || n.is_keystone);
                    }
                }
            }
            let same_tree = matches >= 4 && matched_named && !disagrees;
            let before = self.allocations.len();
            self.allocations
                .retain(|_, s| same_tree && *s == Allocation::Allocated);
            changed |= before != self.allocations.len();
            if !same_tree {
                self.lit_guide_links.clear();
            }
            self.tree_opening = opening;
        }
        if self
            .pending
            .captured_at
            .is_some_and(|at| at >= frame.captured_at)
        {
            return changed;
        }
        // Guide highlights and hover effects can briefly change the sampled
        // icon or link. Keep first sightings immediate, but require a second
        // independent reading before reversing an established state.
        let previous = std::mem::take(&mut self.pending);
        self.pending.captured_at = Some(frame.captured_at);
        for (id, allocation) in observations {
            // The overlay follows a clear spend or refund immediately, even
            // when the tree closes before the file's confirmation capture.
            if allocation == Allocation::Unknown {
                continue;
            }
            if let Some(player) = self.player_spent.as_mut().filter(|p| {
                p.contains(&id) != (allocation == Allocation::Allocated)
                    && graph.is_some_and(|g| g.main_tree_slot(id) == Some(id))
            }) {
                if allocation == Allocation::Allocated {
                    Arc::make_mut(player).insert(id);
                } else {
                    Arc::make_mut(player).remove(&id);
                }
            }
            let known = self.allocations.get(&id);
            if known == Some(&allocation) {
                continue;
            }
            if known.is_some() && previous.allocations.get(&id) != Some(&allocation) {
                self.pending.allocations.insert(id, allocation);
                continue;
            }
            self.allocations.insert(id, allocation);
            changed = true;
        }
        let observed_links = evidence
            .into_iter()
            .flat_map(|e| e.links.iter().copied())
            .chain(
                frame
                    .active_links
                    .iter()
                    .filter(|_| evidence.is_none())
                    .map(|&edge| (edge, vision::LinkEvidence::Bright)),
            );
        let allocated = |id: u32| self.allocations.get(&id) == Some(&Allocation::Allocated);
        for (edge, state) in observed_links {
            let bright = state == vision::LinkEvidence::Bright;
            if state == vision::LinkEvidence::Unknown
                || self.lit_guide_links.contains(&edge) == bright
                || !allocated(edge.0)
                || !allocated(edge.1)
            {
                continue;
            }
            if previous.captured_at.is_some() && previous.links.get(&edge) != Some(&state) {
                self.pending.links.insert(edge, state);
                continue;
            }
            if bright {
                self.lit_guide_links.insert(edge);
            } else {
                self.lit_guide_links.remove(&edge);
            }
            changed = true;
        }
        self.lit_guide_links
            .retain(|&(a, b)| allocated(a) && allocated(b));
        changed
    }

    fn remember_filter(&self, guide: Option<&build::NativeGuide>) -> Result<()> {
        let Some(file) = self.filter_file.as_deref() else {
            return Ok(());
        };
        // Rechecking a restored file before a measured frame must keep its record.
        if self.startup_plan.is_some() || (self.initialized && self.applied.as_ref() == guide) {
            return Ok(());
        }
        if let Some(filtered) = guide.filter(|_| {
            !self.tracking_only
                && self
                    .allocations
                    .values()
                    .any(|state| *state == Allocation::Allocated)
        }) {
            filtered.record_filter(file)?;
        } else if file.is_file() {
            fs::remove_file(file)?;
        }
        Ok(())
    }

    fn update(
        &mut self,
        path: Option<&Path>,
        selection: Option<&BuildSelection>,
        graph: Option<&TreeGraph>,
        await_first_tree: bool,
    ) {
        self.current = false;
        let Some(path) = path else {
            return;
        };
        let now = Instant::now();
        self.next_file_check = now + Self::FILE_CHECK_INTERVAL;
        let unfiltered = BTreeMap::new();
        let allocations = if self.tracking_only {
            &unfiltered
        } else {
            &self.allocations
        };
        let mut wanted = selection.zip(graph).and_then(|(s, g)| {
            build::NativeGuide::on_game_layout(
                s,
                g,
                self.game_layout.as_deref(),
                allocations,
                &self.lit_guide_links,
            )
            .ok()
        });
        if await_first_tree && wanted.is_some() && self.startup_plan == wanted {
            // Recheck the filtered file too, without restoring spent points.
            wanted = self.applied.clone();
        } else {
            self.startup_plan = None;
            if await_first_tree && self.applied.is_none() {
                if let (Some(full), Some(file)) = (wanted.as_ref(), self.filter_file.as_deref()) {
                    if let Ok(Some(saved)) = full.filtered_copy_at(path, file) {
                        self.startup_plan = wanted;
                        self.applied = Some(saved);
                        self.initialized = true;
                        self.current = true;
                        self.invalid_since = None;
                        return;
                    }
                }
            }
        }
        if wanted.is_some() {
            self.invalid_since = None;
        } else {
            self.invalid_since.get_or_insert(now);
        }
        if now < self.retry_after {
            return;
        }
        // write_if_changed checks ownership and skips identical files. An
        // in-memory match alone cannot establish that the file still exists.
        if self.initialized && self.applied.is_none() && wanted.is_none() {
            return;
        }
        if wanted.is_none()
            && self
                .invalid_since
                .is_some_and(|t| now.duration_since(t) < Duration::from_millis(1500))
        {
            return;
        }
        let result = if let Some(guide) = &wanted {
            guide.write_if_changed(path)
        } else {
            build::clear_native_passives(path).map(|()| false)
        };
        match result {
            Ok(wrote_guide) => {
                if wrote_guide {
                    eprintln!(
                        "Updated native guide ({} planned graph nodes).",
                        selection.unwrap().nodes.len()
                    );
                }
                if let Err(error) = self.remember_filter(wanted.as_ref()) {
                    eprintln!("Could not update the native guide filter cache: {error:#}");
                }
                self.current = wanted.is_some();
                self.applied = wanted;
                self.initialized = true;
            }
            Err(error) => {
                eprintln!("Native guide synchronization waiting: {error:#}");
                self.retry_after = now + Duration::from_secs(3);
            }
        }
    }
}

fn set_status(view: &WebView, status: &str) {
    if let Ok(text) = serde_json::to_string(status) {
        let _ = view.evaluate_script(&format!("window.__overexile?.setStatus({text})"));
    }
}
fn clear_projection(view: &WebView) {
    let _ = view.evaluate_script(
        "window.__overexile?.setProjection(null);window.__overexile?.setPlanTargets([]);window.__overexile?.setObservedAscendancy?.(null)",
    );
}
fn invalidate_planning(view: &WebView, planning: &mut PlanningState, snapshot: Option<&Snapshot>) {
    if let Some(script) = planning.invalidate(snapshot.and_then(|s| s.camera_sync)) {
        let _ = view.evaluate_script(&script);
    }
    clear_projection(view);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SessionEnd {
    Quit,
    Reload {
        target: Option<GameWindow>,
        paused: bool,
    },
}

fn flatpak_install() -> bool {
    cfg!(target_os = "linux") && Path::new("/.flatpak-info").is_file()
}

fn should_follow_latest(options: &Result<Options>, updater_launch: bool) -> bool {
    // The worker needs the exact replacement or recovery executable to prove it starts.
    // Let a newer executable parse its own options if this one cannot recognize them.
    !updater_launch
        && !options
            .as_ref()
            .is_ok_and(|o| o.inspect || o.capture.is_some())
}

fn launch_controller(mut command: Command) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        // Keep the foreground PID for service managers and terminals.
        use std::os::unix::process::CommandExt;
        Err(command.exec())
    }
    #[cfg(windows)]
    {
        command.spawn().map(|_| ())
    }
}

pub fn run() -> Result<()> {
    // Capture the launch path now. A running dev binary can be replaced before reload.
    let executable = std::env::current_exe();
    // Consume the worker's private capability before launching any other process.
    let startup_ack = StartupAck::from_env();
    let options = Options::parse(std::env::args_os().skip(1));
    if !flatpak_install() && should_follow_latest(&options, startup_ack.is_some()) {
        if let Ok(exe) = &executable {
            let launched = latest::launch_newer(exe, env!("CARGO_PKG_VERSION"), |path| {
                eprintln!(
                    "Opening the newer OverExile installation at {}.",
                    path.display()
                );
                let mut command = Command::new(path);
                command.args(std::env::args_os().skip(1));
                launch_controller(command)
            });
            match launched {
                Ok(true) => return Ok(()),
                Ok(false) => {}
                Err(error) => eprintln!("Cannot look up installed OverExile versions: {error:#}"),
            }
        }
    }
    // Release the profile lock and browser before opening the new deployment.
    let SessionEnd::Reload { target, paused } = run_session(options?, startup_ack)? else {
        return Ok(());
    };
    let mut command = reload_command(executable, target)?;
    command.args(update_manager::relaunch_args(
        &std::env::args().skip(1).collect::<Vec<_>>(),
    ));
    if paused {
        command.arg("--start-paused");
    }
    eprintln!("Reopening OverExile.");
    launch_controller(command).context("reopen OverExile")
}

fn reload_command(
    executable: std::io::Result<PathBuf>,
    target: Option<GameWindow>,
) -> Result<Command> {
    #[cfg(target_os = "linux")]
    if update_manager::flatpak::is_stable_install(Path::new("/.flatpak-info")) {
        // The software center can update the deployment between in-app checks.
        return update_manager::flatpak::latest_command(target);
    }
    let mut command = Command::new(executable.context("locate OverExile for reload")?);
    if let Some(window) = target {
        command.env(RELOAD_TARGET, serde_json::to_string(&window)?);
    }
    Ok(command)
}

fn run_session(options: Options, mut startup_ack: Option<StartupAck>) -> Result<SessionEnd> {
    // The outgoing Leave dialog may still own focus. Use its game's identity
    // only as a fallback among the live windows on this new session's desktop.
    let preferred = std::env::var(RELOAD_TARGET)
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok());
    std::env::remove_var(RELOAD_TARGET);
    if let Some(output) = options.capture.as_ref() {
        let capture = Capture::new()?;
        let target = capture
            .target()?
            .context("Path of Exile window not found")?;
        let game = target.game;
        let frame = capture.capture(target)?;
        frame.image.save(output)?;
        let panels = vision::GuidePanelTracker::default().detect_presented(&frame.image, game);
        println!(
            "Captured {} {}×{}; passive tree: {}",
            game.as_str(),
            frame.image.width(),
            frame.image.height(),
            vision::passive_tree_opening_surface(&frame.image, panels, game).is_some()
        );

        println!(
            "Inventory: {} · Skills: {} · Gemcutting: {}",
            panels.inventory.is_some(),
            panels.skills.is_some(),
            panels.gemcutting.is_some()
        );
        return Ok(SessionEnd::Quit);
    }
    let dir = data_dir(&options)?;
    // Hold both the profile and managed-install locks before any slow
    // import/graph work. A release worker must not swap a bundle while a
    // new controller is still initializing from its old executable.
    let runtime = if options.inspect {
        None
    } else {
        let lock = fs::OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(dir.join("session.lock"))?;
        fs2::FileExt::try_lock_exclusive(&lock)
            .context("OverExile is already running for this profile")?;
        let updates = UpdateManager::new(&dir, options.no_auto_update)?;
        Some((lock, updates))
    };
    let detected_target = Capture::following(preferred)
        .ok()
        .and_then(|capture| capture.target().ok().flatten());
    let detected_window = detected_target.as_ref().map(GameTarget::window);
    let detected_game = detected_window.map(|w| w.game);
    let (source, imported) = if let Some(file) = options.browser_bundle.as_ref() {
        ("Browser build file", build::import_browser_bundle(file))
    } else {
        (
            "Firefox",
            build::import_firefox_for(
                detected_game.unwrap_or(Game::Poe2),
                options.profile.as_deref(),
            ),
        )
    };
    let import = match imported {
        Ok(storage) => {
            eprintln!(
                "{source} import: {} allowlisted values available (no credentials).",
                storage.len()
            );
            storage
        }
        Err(error) if options.browser_bundle.is_some() => {
            return Err(error.context("Cannot import the selected browser build file"));
        }
        Err(error) => {
            eprintln!("{source} import unavailable: {error:#}. The live site's own import controls remain available.");
            BTreeMap::new()
        }
    };
    let imported_game = if import.contains_key("solved_exile_builds_v1") {
        Game::Poe1
    } else {
        Game::Poe2
    };
    let game = detected_game.unwrap_or(imported_game);
    if options.browser_bundle.is_some() && imported_game != game {
        bail!("This export belongs to {imported_game}; the active game is {game}");
    }
    eprintln!("Planner game: {game}");
    let mut realm = RealmPreference::new(
        &dir,
        options.planner_realm.or_else(|| {
            (options.browser_bundle.is_some() || options.reimport).then_some(Realm::Live)
        }),
    );

    let guide_dir = if game == Game::Poe1 || options.no_native_guide || options.planner_only {
        None
    } else {
        match build::find_build_planner(options.planner_dir.as_deref()) {
            Ok(path) => {
                eprintln!("Native guidance: {}", path.display());
                Some(path)
            }
            Err(error) => {
                eprintln!("Native guide directory unavailable: {error:#}");
                None
            }
        }
    };
    // Observe the game while native metadata, the browser and the website load.
    // A first gesture during startup must survive until the host is ready.
    let input = (!options.inspect && !options.planner_only).then(|| {
        let monitor = start_target_monitor(
            detected_window,
            build::native_selection::GuidePreference::new(
                guide_dir.as_deref(),
                options.guide_character.as_deref(),
            ),
        );
        let releases = ReleaseCapture::start(
            game,
            monitor.clone(),
            platform::tree_shortcut::BindingSettings::new(
                game,
                options.planner_dir.as_deref().or(guide_dir.as_deref()),
            ),
        );
        (monitor, releases)
    });
    let mut trees = PlannerTrees::open(&options, &dir, game);
    if options.inspect {
        let capture = Capture::new()?;
        println!("Target: {:?}", capture.target()?);
        println!(
            "Local storage imported: {} keys; public graph: {}; native guide: {}.",
            import.len(),
            trees.active.graph.is_some(),
            guide_dir.is_some()
        );
        return Ok(SessionEnd::Quit);
    }

    let (instance_lock, mut updates) = runtime.context("missing desktop session")?;
    #[cfg(target_os = "linux")]
    if !options.planner_only
        && (options.backend.as_deref() == Some("qt")
            || (options.backend.as_deref() != Some("gtk")
                && std::env::var_os("WAYLAND_DISPLAY").is_some()
                && std::env::var("XDG_CURRENT_DESKTOP")
                    .unwrap_or_default()
                    .contains("KDE")))
    {
        if let Some(helper) = qt_backend::find_helper() {
            let result = qt_backend::run(
                game,
                input.expect("the Qt overlay observes game input"),
                &options,
                &dir,
                helper,
                &import,
                trees,
                guide_dir,
                &mut updates,
                &mut startup_ack,
                &mut realm,
            );
            // The Qt helper and tray have shut down when run() returns.
            // Let the next controller acquire the profile only after that,
            // then release the managed installation to the update worker.
            drop(instance_lock);
            drop(updates);
            return result;
        }
        if options.backend.as_deref() == Some("qt") {
            bail!("KDE host not built; run scripts/build-kde-overlay.sh");
        }
        eprintln!(
            "KDE host not built, trying GTK. On KDE build scripts/build-kde-overlay.sh instead."
        );
    }

    // Site data lives in a separate persistent profile. No source-browser
    // cookies/session credentials are copied.
    let mut event_builder = EventLoopBuilder::<UserEvent>::with_user_event();
    #[cfg(target_os = "linux")]
    {
        use tao::platform::unix::EventLoopBuilderExtUnix;
        if !options.planner_only {
            platform::prepare_gtk_overlay()?;
        }
        event_builder.with_app_id(if flatpak_install() {
            update_manager::flatpak::APP_ID
        } else {
            "com.overexile.desktop"
        });
    }
    let mut event_loop = event_builder.build();
    // Tao initializes GTK before WebKit creates its persistent context.
    let mut context = WebContext::new(Some(dir.join("webview")));
    let mut builder = WindowBuilder::new()
        .with_title("OverExile")
        .with_inner_size(PhysicalSize::new(1600, 900))
        .with_decorations(options.planner_only)
        .with_visible(options.planner_only && !options.start_paused)
        .with_transparent(!options.planner_only)
        .with_focused(false)
        // Let the controller own keyboard focus from the first frame. GTK
        // otherwise restores accept_focus on the first draw of an unfocused window.
        .with_focusable(options.planner_only)
        .with_resizable(options.planner_only || cfg!(target_os = "linux"));
    #[cfg(target_os = "linux")]
    {
        use tao::platform::unix::WindowBuilderExtUnix;
        builder = builder
            .with_skip_taskbar(!options.planner_only)
            .with_rgba_visual(!options.planner_only);
    }
    #[cfg(target_os = "windows")]
    let window = if options.planner_only {
        builder.build(&event_loop)?
    } else {
        if let Some(target) = &detected_target {
            let viewport = target.viewport;
            builder = builder
                .with_position(tao::dpi::PhysicalPosition::new(viewport.x, viewport.y))
                .with_inner_size(PhysicalSize::new(viewport.width, viewport.height));
        }
        platform::windows_overlay::build(builder, &event_loop)?
    };
    #[cfg(not(target_os = "windows"))]
    let window = builder.build(&event_loop)?;
    let surface = if options.planner_only {
        None
    } else {
        Some(NativeSurface::new(&window)?)
    };
    let eval_proxy = event_loop.create_proxy();
    let mut search_hotkey =
        search_hotkey::SearchHotkey::new(event_loop.create_proxy(), !options.planner_only);
    let reload = Rc::new(RefCell::new(ReloadNavigation::Idle));
    let view = webview(
        &window,
        &mut context,
        event_loop.create_proxy(),
        import_script(
            game,
            &import,
            options.reimport,
            options.browser_bundle.is_some(),
        )?,
        options.planner_only,
        realm.url_for(game),
        Rc::clone(&reload),
    )?;
    let frames = new_frames(trees.active.clone());
    let mut planning = PlanningState::new(trees.active.world.clone());
    let (target_monitor, releases) = input.unzip();
    let mut game_switch = GameSwitch::default();
    if let (Some(monitor), Some(releases)) = (&target_monitor, &releases) {
        start_capture(
            game,
            frames.clone(),
            monitor.clone(),
            Arc::clone(releases),
            Some(event_loop.create_proxy()),
        );
    }
    #[cfg(target_os = "windows")]
    if !options.planner_only {
        platform::windows_overlay::browser_visible(&view, true)?;
    }
    let mut frame = FrameUpdate::absent(false);
    let mut snapshot = None::<Snapshot>;
    let mut locale = Locale::default();
    let mut selection = None::<BuildSelection>;
    let mut visibility = Visibility::default();
    if options.start_paused {
        visibility.pause();
    }
    let mut configured = None::<(u64, Viewport)>;
    let mut configured_at = Instant::now();
    let mut visible = options.planner_only && !options.start_paused;
    let mut last_regions = Vec::<Rect>::new();
    let mut last_guide_cutouts = Vec::<Rect>::new();
    #[cfg(target_os = "windows")]
    let mut guide_clip = platform::windows_overlay::GuideClip::default();
    let mut accepts_keyboard = options.planner_only;
    let mut search_focus_request = None::<Instant>;
    let mut guide_sync = GuideSync::with_data_dir(&dir);
    let mut guide_needs_sync = false;
    let mut guide_import = GuideImport::default();
    let mut trade = TradeSearch::default();
    let mut guide_presentation = GuidePresentation::default();
    let mut last_status = String::new();

    let mut last_log = String::new();
    let mut last_snapshot_at = Instant::now();
    let mut frame_dirty = true;
    let mut page_ready = false;
    let mut site_layout = overlay::SiteLayoutGate::default();
    let mut authentication = None::<auth_window::AuthWindow>;
    let mut refresh_after_sign_in = false;
    let mut tray: Option<Tray> = None;
    let mut last_tray_refresh = Instant::now() - Duration::from_secs(1);
    let mut last_update_offer: Option<Option<UpdateOffer>> = None;
    let mut character_game_present = None;
    eprintln!("OverExile running. Open Passives, Inventory or Skills to show the overlay.");
    // Return once on shutdown so the browser/profile/native menu objects
    // are destroyed before the update worker acquires the install lock.
    use tao::platform::run_return::EventLoopExtRunReturn;
    let mut session_end = SessionEnd::Quit;
    let exit_code = event_loop.run_return(|event, target, flow| {
        *flow = ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(10));
        match event {
            Event::NewEvents(StartCause::Init) => {
                // AppKit requires the native main loop to have started
                // before creating a menu-bar status item.
                tray = create_tray();
                // Without a tray, starting paused would leave no way to
                // resume. Let the usual overlay controls remain available.
                if visibility.paused() && tray.is_none() {
                    visibility.resume();
                    if options.planner_only {
                        visible = true;
                        window.set_visible(true);
                    }
                }
                updates.native_ready(&mut startup_ack);
            }
            Event::WindowEvent {
                window_id,
                event: WindowEvent::CloseRequested,
                ..
            } => {
                if authentication.as_ref().is_some_and(|auth| auth.window.id() == window_id) {
                    authentication = None;
                    frame_dirty = true;
                    if options.planner_only {
                        visible = !visibility.paused();
                        window.set_visible(visible);
                    }
                } else if window_id == window.id() {
                    search_hotkey.set_active(false);
                    *flow = ControlFlow::Exit;
                }
            }
            Event::UserEvent(UserEvent::Authentication(url)) => {
                if let Some(auth) = authentication.as_ref() {
                    auth.window.set_focus();
                } else if let Ok(auth) = auth_window::AuthWindow::open(target, &mut context, &url, locale) {
                    search_hotkey.set_active(false);
                    if let Some(native) = surface.as_ref() {
                        native.apply_input(&window, &[]);
                        native.set_ready(&window, false);
                        native.show(&window, false);
                    } else {
                        window.set_visible(false);
                    }
                    visible=false;page_ready=false;last_regions.clear();
                    invalidate_planning(&view,&mut planning,snapshot.as_ref());
                    authentication=Some(auth);
                    eprintln!("Opened a separate Solved Exile sign-in window.");
                } else {
                    eprintln!("Could not open the sign-in window; the planner remains available.");
                }
            }
            Event::UserEvent(UserEvent::SearchHotkey(timestamp)) => {
                if authentication.is_some() { return; }
                let (_, game_focused, locked) = target_monitor.as_ref()
                    .map(|m| current_target(m, &frame))
                    .unwrap_or((false, false, true));
                let overlay_focused = surface.as_ref().is_some_and(|n| n.focused(&window));
                if !locked && search_shortcut_active(
                    visible, page_ready, snapshot.as_ref().map(|s| s.mode),
                    game_focused, overlay_focused,
                ) {
                    if !accepts_keyboard {
                        overlay_focusable(&window, true);
                        accepts_keyboard = true;
                    }
                    if !search_hotkey.focus(&window, frame.target.as_ref().map(|g| g.id), timestamp) { return; }
                    search_focus_request = Some(Instant::now());
                    let _ = view.focus();
                    let _ = view.evaluate_script("window.__overexile?.openSearch()");
                }
            }
            Event::UserEvent(UserEvent::PageReset) => {
                if let Some((gate, target)) = releases.as_ref().zip(frame.target.as_ref()) {
                    gate.planner_drag(target, false);
                }
                last_guide_cutouts.clear();
                search_hotkey.set_active(false);
                guide_presentation = GuidePresentation::default();
                updates.rotate_toolbar_offer();
                last_update_offer = None;
                character_game_present = None;
                site_layout.reset();
                invalidate_planning(&view,&mut planning,snapshot.as_ref());
                snapshot = None;
                selection = None;
                last_status.clear();
                if let Some(native) = surface.as_ref() {
                    native.apply_input(&window, &[]);
                    native.set_ready(&window, false);
                }
                last_regions.clear();
                page_ready = false;
                frame_dirty = true;
                last_snapshot_at = Instant::now();
            }
            Event::UserEvent(UserEvent::Evaluation(id,value))=>{
                planning.on_evaluation(id,value);frame_dirty=true;
            }
            Event::UserEvent(UserEvent::Website(Message::PlanNode{id,x,y,revision,frame_generation}))=>{
                let dims=platform::logical_size(&window);
                planning.queue_click(id,x,y,revision,frame_generation,snapshot.as_ref(),&frame,dims,selection.as_ref(),trees.active.graph.as_deref());
                frame_dirty=true;
            }
            Event::UserEvent(UserEvent::Website(Message::InputRelease { wheel })) => {
                if visible && authentication.is_none() {
                    if let Some((gate, target)) = releases.as_ref().zip(frame.target.as_ref()) {
                        gate.request(target, wheel);
                    }
                }
            }
            Event::UserEvent(UserEvent::Website(Message::TreeDrag { active })) => {
                if !active || (visible && authentication.is_none()) {
                    if let Some((gate, target)) = releases.as_ref().zip(frame.target.as_ref()) {
                        gate.planner_drag(target, active);
                    }
                }
            }
            Event::UserEvent(UserEvent::Website(Message::PanEdge)) => {
                if visible && authentication.is_none() {
                    if let Some((gate, target)) = releases.as_ref().zip(frame.target.as_ref()) {
                        gate.planner_pan_edge(target);
                    }
                }
            }
            Event::UserEvent(UserEvent::Website(Message::InstallUpdate { token })) => {
                let activity = Activity {
                    game_screen_open: frame.screen_open(),
                    overlay_visible: visible && (page_ready || options.planner_only)
                        && snapshot.as_ref().is_some_and(|s| s.mode != Mode::Collapsed),
                    planner_only: options.planner_only,
                    authenticating: authentication.is_some(),
                    native_dialog: false,
                    locked: target_monitor.as_ref().is_some_and(|m| current_target(m, &frame).2),
                    paused: visibility.paused(),
                    unsaved_build: snapshot.as_ref().is_some_and(|s| s.planner_dirty),
                };
                if updates.authorize_toolbar_update(&token, activity) {
                    request_browser_reload(&view, &reload, ReloadAction::Update(token));
                }
            }
            Event::UserEvent(UserEvent::Website(Message::Reload)) => {
                if visible && (page_ready || options.planner_only) && authentication.is_none() {
                    request_browser_reload(&view, &reload, ReloadAction::Reopen);
                }
            }
            Event::UserEvent(UserEvent::ReloadAccepted(action)) => {
                let activity = Activity {
                    authenticating: authentication.is_some(),
                    locked: target_monitor.as_ref().is_some_and(|m| current_target(m, &frame).2),
                    paused: visibility.paused(),
                    ..Activity::default()
                };
                let preferred = game_switch.offered.or_else(|| frame.target.as_ref().map(GameTarget::window));
                session_end = action.finish(&mut updates, activity, preferred);
                *flow = ControlFlow::Exit;
            }
            Event::UserEvent(UserEvent::Website(Message::Close)) => {
                *flow = ControlFlow::Exit;
            }
            Event::UserEvent(UserEvent::Website(Message::ItemTrade { game:requested,request,item })) => {
                if requested == game && visible && authentication.is_none() { trade.start(request,game,item); }
            }
            Event::UserEvent(UserEvent::Website(Message::ReportBug(versions))) => {
                if visible && authentication.is_none() {
                    bug_report::open(&versions, game, snapshot.as_ref(), options.planner_only, &bug_report::system_webview());
                }
            }
            Event::UserEvent(UserEvent::Website(Message::MobalyticsLoad { game: requested_game, request, url, tracking })) => {
                if GuideImport::allowed(game, requested_game, visible && authentication.is_none(), tracking.as_ref()) {
                    if let Some(script) = guide_import.load(requested_game, request, url, tracking) {
                        let _ = view.evaluate_script(&script);
                    }
                }
            }
            Event::UserEvent(UserEvent::Website(Message::Hide)) => {
                if options.planner_only {
                    *flow = ControlFlow::Exit;
                } else {
                    visibility.hide_until_next_tree();
                }
                frame_dirty = true;
            }
            Event::UserEvent(UserEvent::Website(Message::Snapshot(message))) => {
                if message.planner_game != game { return; }
                if locale.observe(message.locale) {
                    if let Some(auth) = authentication.as_mut() {
                        auth.set_locale(locale);
                    }
                }
                if game == Game::Poe2 { realm.observe(message.planner_ptr); }
                site_layout.observe(&message);
                if snapshot.is_none() {
                    eprintln!("Live planner bridge connected.");
                    last_status.clear();
                }
                last_snapshot_at = Instant::now();
                let build_changed = update_build_selection(snapshot.as_ref(), &message, &mut selection);
                let changed = build_changed
                    || snapshot.as_ref().map(|s| s.mode) != Some(message.mode)
                    || snapshot.as_ref().map(|s| s.rects.as_slice())
                        != Some(message.rects.as_slice());
                guide_needs_sync |= guide_sync.needs_snapshot_update(snapshot.as_ref(), &message, build_changed);
                snapshot = Some(message);
                if changed {
                    frame_dirty = true;
                }
            }
            Event::WindowEvent {
                event: WindowEvent::Resized(_),
                ..
            } => {
                last_regions.clear();
                frame_dirty = true;
            }
            Event::MainEventsCleared => {
                if let Some(script) = trade.finish() { let _ = view.evaluate_script(&script); }
                if let Some(script) = guide_import.poll() {
                    let _ = view.evaluate_script(&script);
                }
                // Reveal the original document before the browser can ask
                // about reloading it. A dirty build can finish saving first.
                if refresh_after_sign_in && authentication.is_none() && visible
                    && (page_ready || options.planner_only)
                    && snapshot.as_ref().is_some_and(|s| !s.planner_dirty)
                {
                    refresh_after_sign_in = false;
                    let _ = view.evaluate_script(
                        "if (!document.querySelector('[data-testid=desk-save] .desk-tb-save-dot')) location.reload()"
                    );
                }
                if let Some(auth) = authentication.as_mut() {
                    if auth.returned() {
                        authentication=None;
                        refresh_after_sign_in=true;
                        frame_dirty=true;
                        if options.planner_only {
                            visible = !visibility.paused();
                            window.set_visible(visible);
                        }
                        eprintln!("Sign-in window returned to the Solved Exile planner.");
                    }
                }
                if target_monitor.as_ref().is_some_and(|monitor|
                    game_switch.should_request(monitor, game, authentication.is_some())) {
                    request_browser_reload(&view, &reload, ReloadAction::Reopen);
                }
                if trees.follow(selection.as_ref(), &frames, &mut frame, &mut planning) {
                    if let Some(gate)=&releases { gate.reproject_tree(); }
                    guide_needs_sync = true;
                    frame_dirty = true;
                }
                trees.native_guide_reference(
                    guide_dir.is_some() && snapshot.as_ref().is_some_and(|s| s.omit_allocated_passives), &frames);
                let captured = take_frame(&frames);
                if guide_needs_sync || captured.is_some() || guide_sync.file_check_due() {
                    guide_sync.reconcile(guide_dir.as_deref(), selection.as_ref(), trees.active.graph.as_deref(),
                        FrameUpdate::guide_capture(captured.as_ref(), &frame), snapshot.as_ref(), guide_needs_sync);
                    guide_needs_sync = false;
                }
                if let Some(update) = captured {
                    if let Some(native) = &surface {
                        native.follow_game(&window, update.target.as_ref());
                    }
                    frame = update;
                    frame_dirty = true;
                }
                let warm_target = target_monitor.as_ref().and_then(|m| preload_target(m,game));
                let preview = releases.as_ref().and_then(|gate| gate.preview(warm_target.as_ref(), &frame));
                let frame = preview.as_ref().unwrap_or(&frame);
                let mut activity = Activity {
                    game_screen_open: frame.screen_open(),
                    overlay_visible: visible,
                    planner_only: options.planner_only,
                    authenticating: authentication.is_some(),
                    native_dialog: false,
                    locked: target_monitor.as_ref().is_some_and(|m| current_target(m, frame).2),
                    paused: visibility.paused(),
                    unsaved_build: snapshot.as_ref().is_some_and(|s| s.planner_dirty),
                };
                updates.poll();
                let mut requested_end = None;
                if let Some(tray) = tray.as_mut() {
                    if last_tray_refresh.elapsed() >= Duration::from_millis(100) {
                        tray.refresh(&tray_state(&updates, activity, &visibility,
                            snapshot.as_ref().map(|s| s.mode), page_ready, locale));
                        last_tray_refresh = Instant::now();
                    }
                    while let Some(action) = tray.poll() {
                        last_tray_refresh = Instant::now() - Duration::from_secs(1);
                        match handle_tray_action(action, &mut updates, activity) {
                            TrayControl::Resume => {
                                visibility.resume();
                                activity.paused = false;
                                if authentication.is_none() {
                                    if options.planner_only {
                                        visible = true;
                                        window.set_visible(true);
                                        window.set_focus();
                                    }
                                    if snapshot.as_ref().is_some_and(|s| s.mode == Mode::Collapsed) {
                                        let mode = if options.planner_only { "planner" } else { "game" };
                                        let _ = view.evaluate_script(&format!("window.__overexile?.setMode('{mode}')"));
                                    }
                                }
                                frame_dirty = true;
                            }
                            TrayControl::ResetOpacity => {
                                let _ = view.evaluate_script("window.__overexile?.resetOpacity()");
                            }
                            TrayControl::Pause => {
                                visibility.pause();
                                activity.paused = true;
                                search_hotkey.set_active(false);
                                if options.planner_only {
                                    visible = false;
                                    window.set_visible(false);
                                }
                                frame_dirty = true;
                            }
                            TrayControl::Quit(end) => { requested_end = Some(end); break; }
                            TrayControl::None => {}
                        }
                    }
                }
                if let Some(end) = requested_end.or_else(|| updates.restart(false, activity)) {
                    session_end = end;
                    search_hotkey.set_active(false);
                    if let Some(native) = surface.as_ref() {
                        native.apply_input(&window, &[]);
                        native.set_ready(&window, false);
                        native.show(&window, false);
                    } else {
                        window.set_visible(false);
                    }
                    invalidate_planning(&view, &mut planning, snapshot.as_ref());
                    *flow = ControlFlow::Exit;
                    return;
                }
                // Keep tray controls live during sign-in but never remap
                // the game overlay or automatically restart that window.
                if authentication.is_some() { return; }
                let (width, height) = platform::logical_size(&window);
                let dims = snapshot
                    .as_ref()
                    .and_then(|s| s.viewport.map(|[w, h]| (w, h)))
                    .filter(|(w, h)| w.is_finite() && h.is_finite() && *w > 0.0 && *h > 0.0)
                    .unwrap_or((width, height));
                if let Some(native) = surface.as_ref() {
                    if let Some(target) = warm_target.as_ref() {
                        let key = (target.id, target.viewport);
                        if configured != Some(key) {
                            // Old shape and markers cannot be reused across viewports.
                            native.apply_input(&window, &[]);
                            invalidate_planning(&view,&mut planning,snapshot.as_ref());
                            native.follow_game(&window, Some(target));
                            native.configure(&window, target.viewport);
                            let _ = view.evaluate_script("window.__overexile?.refreshLayout()");
                            configured = Some(key);
                            configured_at = Instant::now();
                            last_regions.clear();
                            frame_dirty = true;
                        }
                    } else {
                        configured = None;
                    }
                    let (present, active, locked) = target_monitor
                        .as_ref()
                        .map(|m| current_target(m, frame))
                        .unwrap_or((false, false, true));
                    let game_focused=active;
                    let active = active || options.preview || !options.focus_only;
                    let overlay_focus = native.focused(&window) && visible;
                    let desired = visibility.update(
                        frame.live_timestamp(),
                        present,
                        frame.screen_open(),
                        active,
                        overlay_focus,
                        locked,
                    );
                    if desired != visible {
                        if !desired {
                            native.apply_input(&window, &[]);
                            invalidate_planning(&view,&mut planning,snapshot.as_ref());
                        }
                        if desired {
                            native.set_ready(&window, false);
                            page_ready = false;
                        }
                        // Only the host is hidden. Keep its browser controller warm.
                        #[cfg(target_os = "windows")]
                        if desired { let _ = platform::windows_overlay::browser_visible(&view, true); }
                        native.show(&window, desired);
                        visible = desired;
                        last_regions.clear();
                        frame_dirty = true;
                    }
                    let (guide_script, matching_panel) = guide_presentation.synchronize(
                        frame.game_panel, frame.tree_opening.filter(|_| desired),
                        snapshot.as_ref(), last_snapshot_at, Instant::now());
                    if let Some(script) = guide_script {
                        if !matching_panel {
                            native.apply_input(&window, &[]);
                            native.set_ready(&window, false);
                            last_regions.clear();
                            page_ready = false;
                        }
                        let _ = view.evaluate_script(&script);
                    }
                    let snapshot_age = last_snapshot_at.elapsed();
                    if desired && matching_panel && site_layout.request_refresh(snapshot_age) {
                        let _ = view.evaluate_script("window.__overexile?.refreshLayout()");
                    }
                    let ready = matching_panel && site_layout.established()
                        && last_snapshot_at >= configured_at
                        && site_layout.heartbeat_fresh(snapshot_age, page_ready && visible && desired)
                        && snapshot
                            .as_ref()
                            .zip(configured).is_some_and(|(s, (_, target))|
                                overlay::viewport_matches(s, platform::logical_viewport(&window, target)));
                    let guide = snapshot.as_ref().filter(|s| s.mode == Mode::Guide);
                    let cutouts = if visible && ready && guide.is_some() {
                        frame.guide_cutouts_at(dims.0, dims.1)
                    } else { Vec::new() };
                    #[cfg(target_os = "windows")]
                    let ready = ready && (!desired || guide_clip.apply(&window, guide, &cutouts)
                        .inspect_err(|error| eprintln!("Windows guide clip: {error:#}")).is_ok());
                    if ready != page_ready {
                        native.set_ready(&window, ready);
                        page_ready = ready;
                        frame_dirty = true;
                    }
                    // Browsing the floating guides leaves keyboard focus in fullscreen PoE2.
                    // Only a user-selected editable control may activate their webview.
                    let editing = visible && ready && guide.is_some_and(|s| s.guide_editing);
                    let folded_buttons = snapshot.as_ref().and_then(|s| s.guide_buttons.as_ref());
                    // Keep the explicit shortcut focusable while the WM acknowledges
                    // it, even when the pointer still rests on a folded launcher.
                    if overlay_focus || !game_focused || !ready || !visible || guide.is_some() {
                        search_focus_request = None;
                    }
                    let opening_search = search_focus_request.is_some_and(|at| at.elapsed() < Duration::from_millis(750));
                    let planner_focus = frame.game_panel.is_none() || (ready && folded_buttons.is_some_and(|buttons| {
                        overlay_focus || opening_search || !platform::cursor_in_regions(&window, buttons)
                    }));
                    let focusable = editing || (planner_focus && guide.is_none());
                    if accepts_keyboard != focusable {
                        overlay_focusable(&window, focusable);
                        accepts_keyboard = focusable;
                        if editing && (game_focused || overlay_focus) {
                            window.set_focus();
                            let _ = view.focus();
                        }
                    }
                    search_hotkey.set_active(!locked && search_shortcut_active(
                        visible,
                        page_ready,
                        snapshot.as_ref().map(|s|s.mode),
                        game_focused,
                        overlay_focus,
                    ));
                    search_hotkey.poll();
                    if last_guide_cutouts != cutouts {
                        let argument = serde_json::json!(cutouts);
                        if view.evaluate_script(&format!("window.__overexile?.setGuideCutouts({argument})")).is_ok() {
                            last_guide_cutouts.clone_from(&cutouts);
                        }
                    }
                    let mut regions = if visible && ready {
                        snapshot
                            .as_ref()
                            .map(|s| s.regions(dims.0, dims.1))
                            .unwrap_or_default()
                    } else {
                        Vec::new()
                    };
                    for cut in cutouts {
                        regions = regions.into_iter().flat_map(|r| r.without(cut)).collect();
                    }
                    // On desktop systems without native per-rectangle input
                    // masks, the adapter checks the current pointer position.
                    // GTK's mask affects input only and preserves the visible projection.
                    #[cfg(target_os = "linux")]
                    if regions != last_regions || frame_dirty {
                        native.apply_input(&window, &regions);
                        last_regions = regions;
                    }
                    #[cfg(any(target_os = "windows", target_os = "macos"))]
                    {
                        native.apply_input(&window, &regions);
                        last_regions = regions;
                    }
                    let log = format!(
                        "game={} tree={} focused={} overlay={} page={} registration={} ascendancy_nodes={} mode={:?} panel={:?} guide={:?} build={}",
                        frame.target.is_some(),
                        frame.tree,
                        game_focused,
                        visible,
                        page_ready,
                        frame.registration.is_some(),
            frame.ascendancy.as_ref().map_or(0, |w|w.nodes.len()),
                        snapshot.as_ref().map(|s|s.mode),
                        frame.game_panel.map(|p| p.kind),
                        snapshot.as_ref().and_then(|s| s.game_panel),
                        selection.as_ref().map(|s| s.nodes.len()).unwrap_or(0)
                    );
                    if log != last_log {
                        eprintln!("{log}");
                        last_log = log;
                    }
                }
                if snapshot.is_some() && (options.planner_only || page_ready) {
                    let present = game == Game::Poe2 && warm_target.is_some();
                    if character_game_present != Some(present) && view.evaluate_script(&format!("window.__overexile?.setCharacterGamePresent({present})")).is_ok() {
                        character_game_present = Some(present);
                    }
                    let offer = updates.toolbar_offer(activity);
                    if last_update_offer.as_ref() != Some(&offer) {
                        if view.evaluate_script(&update_button_script(offer.as_ref())).is_ok() {
                            last_update_offer = Some(offer);
                        }
                    }
                }
                planning.set_guide_state(&guide_sync, snapshot.as_ref());
                planning.set_camera_hidden(releases.as_ref().is_some_and(|r| r.hides_passives(frame)));
                let commands=planning.tick(snapshot.as_ref(),selection.as_ref(),trees.active.graph.as_deref(),
                    frame,dims,visible&&page_ready&&!options.planner_only,frame_dirty);
                for command in commands {
                    match command {
                        HostCommand::Script(script)=>{let _=view.evaluate_script(&script);}
                        HostCommand::SiteImage(_,_)=>{}
                        HostCommand::Projection{projection,revision,generation}=>{
                            if let Ok(data)=serde_json::to_string(&projection){
                                let _=view.evaluate_script(&format!("window.__overexile?.setProjection({data},{revision},{generation})"));
                            }
                        }
                        HostCommand::Eval(id,script)=>{
                            let proxy=eval_proxy.clone();
                            let _=view.evaluate_script_with_callback(&script,move|raw|{
                                let value=serde_json::from_str::<Value>(&raw).unwrap_or(Value::Null);
                                let _=proxy.send_event(UserEvent::Evaluation(id,value));
                            });
                        }
                    }
                }
                let status=if let Some(panel)=frame.game_panel { panel.status() }
                    else if let Some(text)=planning.status(){text}
                    else if !frame.tree&&!options.planner_only{"Waiting for Passives, Inventory or Skills"}
                    else if snapshot.as_ref().is_some_and(|s|s.mode==Mode::Collapsed){"Overlay hidden · Show OverExile to restore"}
                    else if selection.is_none(){"Waiting for the current planner build"}
                    else if snapshot.as_ref().is_some_and(|s|s.mode==Mode::Planner){"Full website planner"}
                    else if trees.active.graph.as_ref().is_none_or(|g|selection.as_ref().is_some_and(|s|s.tree_version!=g.tree_version)){"Tree version not supported"}
                    else if !frame.surface.can_project(){"Passive tree open · highlights paused by occlusion"}
                    else if frame.registration.is_none(){"Aligning visible tree…"}
                    else if snapshot.as_ref().is_some_and(|s|s.mode==Mode::Game&&s.node_power_loading){"Node power · calculating…"}
                    else if snapshot.as_ref().is_some_and(|s|s.mode==Mode::Game&&s.node_power)&&!planning.mapped(){"Aligning live Node power…"}
                    else if snapshot.as_ref().is_some_and(|s|s.mode==Mode::Planning)&&!planning.mapped(){"Matching live planner rendering…"}
                    else if snapshot.as_ref().is_some_and(|s|s.mode==Mode::Planning){"Planning · click game nodes"}
                    else if snapshot.as_ref().is_some_and(|s|s.node_power){"Actual allocation · Node power"}
                    else if guide_sync.current{GuideSync::STATUS}
                    else{"Actual allocation · differences only"};
                if last_status!=status{set_status(&view,status);last_status=status.to_owned();}
                frame_dirty=false;
            }
            _ => {}
        }
    });
    // Keep the install and profile locks until all native browser/window
    // resources have been closed on their owning thread. Capture order in a
    // moved event-loop closure is not a reliable destruction order.
    search_hotkey.set_active(false);
    if let Some(native) = surface.as_ref() {
        native.apply_input(&window, &[]);
        native.set_ready(&window, false);
        native.show(&window, false);
    } else {
        window.set_visible(false);
    }
    drop(authentication);
    drop(view);
    drop(surface);
    drop(window);
    drop(context);
    drop(tray);
    drop(search_hotkey);
    drop(event_loop);
    drop(instance_lock);
    drop(updates);
    if exit_code != 0 {
        bail!("Desktop event loop exited with status {exit_code}");
    }
    Ok(session_end)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_updates_reuse_the_selection_and_edits_replace_it() {
        let mut snapshot: Snapshot = serde_json::from_value(serde_json::json!({
            "mode":"game", "tree":true, "build":{"id":"local","name":"Build","tree_version":5,"nodes":[1,2]}
        })).unwrap();
        let mut selection = None;
        assert!(update_build_selection(None, &snapshot, &mut selection));
        let original = selection.as_ref().unwrap().nodes.as_ptr();
        let mut next = snapshot.clone();
        next.revision = Some(25);
        assert!(!update_build_selection(
            Some(&snapshot),
            &next,
            &mut selection
        ));
        assert_eq!(selection.as_ref().unwrap().nodes.as_ptr(), original);
        next.build.as_mut().unwrap()["nodes"] = serde_json::json!([2, 3]);
        assert!(update_build_selection(
            Some(&snapshot),
            &next,
            &mut selection
        ));
        assert_eq!(selection.as_ref().unwrap().nodes, [2, 3]);
        snapshot = next.clone();
        next.planner_game = Game::Poe1;
        assert!(update_build_selection(
            Some(&snapshot),
            &next,
            &mut selection
        ));
        assert!(selection.is_none());
        next.planner_game = Game::Poe2;
        next.build = None;
        assert!(update_build_selection(
            Some(&snapshot),
            &next,
            &mut selection
        ));
        assert!(selection.is_none());
        assert!(update_build_selection(
            Some(&next),
            &snapshot,
            &mut selection
        ));
        assert_eq!(selection.unwrap().nodes, [2, 3]);
    }

    #[test]
    fn default_and_legacy_safe_flag_both_launch_the_overlay() {
        for args in [vec![], vec![OsString::from("--safe")]] {
            let options = Options::parse(args.into_iter()).unwrap();
            assert!(!options.planner_only && options.capture.is_none());
        }
        assert!(Options::parse([OsString::from("--unsafe")].into_iter()).is_err());
    }

    #[test]
    fn normal_launches_follow_the_latest_install_but_diagnostics_and_updater_launches_stay_local() {
        let normal = Ok(Options::default());
        assert!(should_follow_latest(&normal, false));
        assert!(!should_follow_latest(&normal, true));
        for options in [
            Options {
                capture: Some("capture.png".into()),
                ..Options::default()
            },
            Options {
                inspect: true,
                ..Options::default()
            },
        ] {
            assert!(!should_follow_latest(&Ok(options), false));
        }
        // A newer controller may understand an option that an older copy does not.
        let unknown_option = Err(anyhow::anyhow!("unknown option"));
        assert!(should_follow_latest(&unknown_option, false));
    }

    #[cfg(unix)]
    #[test]
    fn an_older_launcher_can_forward_arguments_its_parser_cannot_decode() {
        use std::os::unix::ffi::OsStringExt;
        let args = [OsString::from("--data-dir"), OsString::from_vec(vec![0xff])];
        let options = Options::parse(args.into_iter());
        assert!(options.is_err());
        assert!(should_follow_latest(&options, false));
    }

    #[test]
    fn only_an_accepted_reload_carries_its_update_request() {
        let token = "a".repeat(64);
        let mut navigation = ReloadNavigation::Requested(ReloadAction::Update(token.clone()));
        assert_eq!(navigation.accepted(), None);
        assert!(navigation.begin());
        assert!(!navigation.begin());
        assert_eq!(
            navigation.accepted(),
            Some(ReloadAction::Update(token.clone()))
        );
        assert_eq!(navigation.accepted(), None);

        // Stay can be followed by a different reload or a fresh attempt to update.
        navigation = ReloadNavigation::Requested(ReloadAction::Update(token.clone()));
        assert!(navigation.begin());
        navigation = ReloadNavigation::Requested(ReloadAction::Reopen);
        assert!(navigation.begin());
        assert_eq!(navigation.accepted(), Some(ReloadAction::Reopen));
        navigation = ReloadNavigation::Requested(ReloadAction::Update(token));
        assert!(navigation.begin());
        navigation = ReloadNavigation::Idle;
        assert_eq!(navigation.accepted(), None);
    }

    fn window_for_game(id: u64, game: Game) -> GameTarget {
        GameTarget {
            id,
            game,
            focused: true,
            viewport: Viewport {
                x: 0,
                y: 0,
                width: 2560,
                height: 1440,
            },
        }
    }

    #[test]
    fn a_game_switch_leaves_an_unanswered_or_declined_request_alone() {
        let monitor = Arc::new(Mutex::new(TargetObservation {
            target: Some(window_for_game(10, Game::Poe1)),
            locked: false,
            observed_at: Instant::now(),
        }));
        let mut switch = GameSwitch::default();
        assert!(switch.should_request(&monitor, Game::Poe2, false));
        monitor.lock().unwrap().target.as_mut().unwrap().focused = false;
        assert!(!switch.should_request(&monitor, Game::Poe2, false));
        monitor.lock().unwrap().target = None;
        assert!(!switch.should_request(&monitor, Game::Poe2, false));
        monitor.lock().unwrap().target = Some(window_for_game(10, Game::Poe1));
        assert!(!switch.should_request(&monitor, Game::Poe2, false));
        monitor.lock().unwrap().target = Some(window_for_game(20, Game::Poe2));
        assert!(!switch.should_request(&monitor, Game::Poe2, false));
        monitor.lock().unwrap().target = Some(window_for_game(10, Game::Poe1));
        assert!(switch.should_request(&monitor, Game::Poe2, false));
    }

    #[test]
    fn starting_before_either_game_switches_when_it_opens_and_the_desktop_is_available() {
        for (initial, next) in [(Game::Poe2, Game::Poe1), (Game::Poe1, Game::Poe2)] {
            let monitor = Arc::new(Mutex::new(TargetObservation {
                target: None,
                locked: false,
                observed_at: Instant::now(),
            }));
            let mut switch = GameSwitch::default();
            assert!(!switch.should_request(&monitor, initial, false));
            monitor.lock().unwrap().target = Some(window_for_game(10, next));
            // An authentication window or native file dialog can own the desktop.
            assert!(!switch.should_request(&monitor, initial, true));
            monitor.lock().unwrap().locked = true;
            assert!(!switch.should_request(&monitor, initial, false));
            {
                let mut seen = monitor.lock().unwrap();
                seen.locked = false;
                seen.observed_at -= Duration::from_secs(2);
            }
            assert!(!switch.should_request(&monitor, initial, false));
            monitor.lock().unwrap().observed_at = Instant::now();
            assert!(switch.should_request(&monitor, initial, false));
            assert_eq!(switch.offered, Some(GameWindow { id: 10, game: next }));
            monitor.lock().unwrap().target.as_mut().unwrap().focused = false;
            assert!(!GameSwitch::default().should_request(&monitor, next, false));
        }
    }

    #[test]
    fn search_shortcut_only_consumes_keys_in_an_open_focused_overlay() {
        assert!(!search_shortcut_active(
            true,
            true,
            Some(Mode::Guide),
            true,
            false
        ));
        assert!(search_shortcut_active(
            true,
            true,
            Some(Mode::Game),
            true,
            false
        ));
        assert!(search_shortcut_active(
            true,
            true,
            Some(Mode::Planning),
            false,
            true
        ));
        assert!(search_shortcut_active(
            true,
            true,
            Some(Mode::Planner),
            false,
            true
        ));
        assert!(!search_shortcut_active(
            true,
            true,
            Some(Mode::Collapsed),
            true,
            false
        ));
        assert!(!search_shortcut_active(
            true,
            true,
            Some(Mode::Game),
            false,
            false
        ));
        assert!(!search_shortcut_active(
            false,
            true,
            Some(Mode::Game),
            true,
            false
        ));
        assert!(!search_shortcut_active(
            true,
            false,
            Some(Mode::Game),
            true,
            false
        ));
        assert!(!search_shortcut_active(true, true, None, true, false));
    }
    #[test]
    fn frame_mailbox_notifies_once_and_keeps_only_the_latest_frame() {
        let frames = new_frames(TreeGeometry::default());
        assert!(publish_frame(&frames, 0, FrameUpdate::absent(false)));
        assert!(!publish_frame(&frames, 0, FrameUpdate::absent(true)));
        assert!(take_frame(&frames).unwrap().locked);
        assert!(take_frame(&frames).is_none());
        let producer = Arc::clone(&frames);
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(15));
            publish_frame(&producer, 0, FrameUpdate::absent(false));
        });
        let started = Instant::now();
        wait_for_frame(&frames, Duration::from_secs(1));
        assert!(take_frame(&frames).is_some());
        assert!(started.elapsed() < Duration::from_millis(500));
    }
    #[test]
    fn player_passives_reject_old_frames_and_an_incompatible_game_layout() {
        let graph = TreeGraph::from_json(
            r#"{"tree":"Default","nodes":{
            "1":{"id":"one","name":"One","x":0,"y":0},
            "2":{"id":"two","name":"Two","x":200,"y":0}}}"#,
        )
        .unwrap();
        let mut frame = FrameUpdate::absent(false);
        frame.target = Some(window_for_game(10, Game::Poe2));
        frame.tree = true;
        frame.tree_opening = Some(1);
        frame.registration = Some(Registration {
            scale: 1.,
            tx: 0.,
            ty: 0.,
            confidence: 1.,
        });
        let start = Instant::now();
        let mut sync = GuideSync::new();
        let mut sample = |tick, session, source, revision, states: Vec<(u32, Allocation)>| {
            frame.captured_at = start + Duration::from_millis(tick);
            frame.guide_evidence = Some(Arc::new(GuideEvidence {
                revision,
                alternate_layout: None,
                states,
                links: vec![],
            }));
            let snapshot: Snapshot = serde_json::from_value(serde_json::json!({
                "mode":"game","tree":true,"planner_ptr":false,
                "player_passives":{"session":session,"tree_version":source,"nodes":[1]}
            }))
            .unwrap();
            sync.reconcile(
                None,
                None,
                Some(&graph),
                Some(&frame),
                Some(&snapshot),
                false,
            );
            sync.player_spent
                .as_deref()
                .map(|s| s.iter().copied().collect::<Vec<_>>())
        };
        use Allocation::Allocated;
        assert_eq!(
            sample(1, 1, 5, Some(5), vec![(2, Allocated)]),
            Some(vec![1, 2])
        );
        assert_eq!(
            sample(1, 2, 5, Some(5), vec![(2, Allocated)]),
            Some(vec![1])
        );
        assert_eq!(sample(2, 2, 5, Some(100), vec![]), None);
        assert_eq!(
            sample(3, 2, 5, None, vec![]),
            None,
            "an ambiguous camera cannot clear a layout mismatch"
        );
        assert_eq!(sample(4, 2, 5, Some(5), vec![]), Some(vec![1]));
        assert_eq!(sample(5, 2, 100, Some(5), vec![]), None);
    }

    #[test]
    fn player_passives_filter_offscreen_points_and_keep_visual_edits_over_reopen() {
        use serde_json::json;
        let temp = tempfile::tempdir().unwrap();
        let graph = TreeGraph::from_json(
            r#"{"tree":"Default","nodes":{
            "1":{"id":"lightning19","name":"Lightning","x":0,"y":0},
            "2":{"id":"dexterity2","name":"Dexterity","x":8,"y":7},
            "3":{"id":"life3","name":"Life","x":20,"y":10}}}"#,
        )
        .unwrap();
        let plan: BuildSelection = serde_json::from_value(json!({
            "id":"plan","name":"Current","tree_version":5,"nodes":[1,2,3]
        }))
        .unwrap();
        let mut sync = GuideSync::new();
        let mut frame = FrameUpdate::absent(false);
        frame.target = Some(window_for_game(40, Game::Poe2));
        frame.registration = Some(Registration {
            scale: 1.,
            tx: 0.,
            ty: 0.,
            confidence: 1.,
        });
        let start = Instant::now();
        let mut sample =
            |tick, opening, session, nodes: Vec<u32>, states: Vec<(u32, Allocation)>, enabled| {
                frame.tree_opening = opening;
                frame.tree = opening.is_some();
                frame.captured_at = start + Duration::from_millis(tick);
                frame.guide_evidence = Some(Arc::new(GuideEvidence {
                    revision: Some(graph.tree_version),
                    alternate_layout: None,
                    states,
                    links: vec![],
                }));
                let snapshot: Snapshot = serde_json::from_value(json!({
                    "mode":"game","tree":true,"planner_ptr":false,"omit_allocated_passives":enabled,
                    "player_passives":{"session":session,"tree_version":5,"nodes":nodes}
                }))
                .unwrap();
                sync.reconcile(
                    Some(temp.path()),
                    Some(&plan),
                    Some(&graph),
                    Some(&frame),
                    Some(&snapshot),
                    true,
                );
                let doc: Value =
                    serde_json::from_slice(&fs::read(temp.path().join("OverExile.build")).unwrap())
                        .unwrap();
                doc["passives"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|p| p["id"].as_str().unwrap().to_owned())
                    .collect::<Vec<_>>()
            };
        use Allocation::{Allocated, Unallocated, Unknown};
        assert_eq!(
            sample(1, Some(1), 1, vec![1], vec![(3, Unknown)], true),
            ["dexterity2", "life3"]
        );
        assert_eq!(
            sample(2, Some(1), 1, vec![1], vec![(2, Allocated)], true),
            ["life3"]
        );
        sample(3, None, 1, vec![1], vec![], true);
        assert_eq!(
            sample(40000, Some(2), 1, vec![1], vec![(3, Unallocated)], true),
            ["life3"]
        );
        // A refund needs two different captures before rewriting the native file.
        for tick in [40001, 40001] {
            assert_eq!(
                sample(tick, Some(2), 1, vec![1], vec![(1, Unallocated)], true),
                ["life3"]
            );
        }
        assert_eq!(
            sample(40002, Some(2), 1, vec![1], vec![(1, Unallocated)], true),
            ["lightning19", "life3"]
        );
        // The API learned about a third point but still predates the other changes.
        assert_eq!(
            sample(40003, Some(3), 1, vec![1, 3], vec![], true),
            ["lightning19"]
        );
        assert_eq!(
            sample(40004, Some(3), 1, vec![1, 3], vec![], false),
            ["lightning19", "dexterity2", "life3"]
        );
        assert_eq!(
            sample(40005, Some(3), 1, vec![1, 3], vec![], true),
            ["lightning19"]
        );
        assert_eq!(
            sample(40006, Some(3), 2, vec![3], vec![], true),
            ["lightning19", "dexterity2"]
        );
    }

    #[test]
    fn native_guide_ignores_transient_readings_and_cached_replays_until_a_change_is_confirmed() {
        use Allocation::{Allocated, Unallocated, Unknown};
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("OverExile.build");
        let graph = TreeGraph::from_json(
            r#"{"tree":"Default","nodes":{
            "1":{"id":"lightning19","name":"Lightning","x":0,"y":0},
            "2":{"id":"dexterity2","name":"Dexterity","x":8,"y":7}}}"#,
        )
        .unwrap();
        let mut plan: BuildSelection = serde_json::from_str(
            r#"{"id":"plan","name":"Current",
            "tree_version":5,"nodes":[1,2],"weapon_sets":[{"id":1,"set":2}]}"#,
        )
        .unwrap();
        let snapshot: Snapshot = serde_json::from_value(serde_json::json!({
            "mode":"game", "tree":true, "omit_allocated_passives":true
        }))
        .unwrap();
        let mut sync = GuideSync::new();
        let mut frame = FrameUpdate::absent(false);
        frame.target = Some(window_for_game(40, Game::Poe2));
        frame.tree = true;
        frame.tree_opening = Some(1);
        frame.registration = Some(Registration {
            scale: 1.,
            tx: 0.,
            ty: 0.,
            confidence: 1.,
        });
        let start = Instant::now();
        let mut sample = |tick, state, plan: &BuildSelection, planner_changed| {
            frame.captured_at = start + Duration::from_millis(tick);
            frame.guide_evidence = Some(Arc::new(GuideEvidence {
                revision: Some(graph.tree_version),
                alternate_layout: None,
                states: vec![(1, state), (2, Unallocated)],
                links: vec![],
            }));
            sync.reconcile(
                Some(directory.path()),
                Some(plan),
                Some(&graph),
                Some(&frame),
                Some(&snapshot),
                planner_changed,
            );
        };
        let read = || serde_json::from_slice::<Value>(&fs::read(&path).unwrap()).unwrap();
        let modified = || fs::metadata(&path).unwrap().modified().unwrap();
        // Mark the file far in the past so even a same-content replacement is detectable.
        let mark = || {
            fs::OpenOptions::new()
                .write(true)
                .open(&path)
                .unwrap()
                .set_modified(std::time::UNIX_EPOCH + Duration::from_secs(1_000_000_000))
                .unwrap();
            modified()
        };
        sample(0, Allocated, &plan, true);
        let before = read();
        assert_eq!(before["passives"].as_array().unwrap().len(), 1);
        let original_time = mark();
        for (tick, state) in [
            (1, Allocated),
            (2, Unallocated),
            (3, Allocated),
            (4, Unallocated),
            (5, Unknown),
            (6, Allocated),
        ] {
            sample(tick, state, &plan, false);
            assert_eq!(
                modified(),
                original_time,
                "unexpected write at sample {tick}"
            );
        }
        sample(7, Unallocated, &plan, false);
        sample(7, Unallocated, &plan, true); // same capture reused by a planner heartbeat
        assert_eq!(modified(), original_time);
        sample(8, Unallocated, &plan, false);
        assert_eq!(
            read()["passives"][0],
            serde_json::json!({"id":"lightning19","weapon_set":2})
        );
        let refunded_time = mark();
        sample(9, Unallocated, &plan, false);
        sample(10, Allocated, &plan, false);
        assert_eq!(modified(), refunded_time);
        sample(11, Allocated, &plan, false);
        assert_eq!(read(), before);
        // A real planner edit is independent of the next capture.
        plan.name = "Next stage".into();
        sample(11, Allocated, &plan, true);
        assert!(read()["description"]
            .as_str()
            .unwrap()
            .ends_with("Next stage"));
    }

    #[test]
    fn guide_keeps_unfinished_branches_connected_across_dim_and_lit_allocated_paths() {
        let graph = TreeGraph::from_json(
            &serde_json::json!({
                "tree":"Default",
                "nodes":(1..=7).map(|id|(id.to_string(),serde_json::json!({
                    "id":format!("passive{id}"),"skill":id,"name":format!("Passive {id}"),
                    "x":id*10,"y":0
                }))).collect::<serde_json::Map<_,_>>(),
                "edges":(1..7).map(|id|serde_json::json!({"from":id,"to":id+1})).collect::<Vec<_>>()
            })
            .to_string(),
        )
        .unwrap();
        let plan: BuildSelection = serde_json::from_value(serde_json::json!({
            "id":"fixture","name":"Two branches","tree_version":5,"nodes":[1,2,3,4,5,6,7]
        }))
        .unwrap();
        let directory = tempfile::tempdir().unwrap();
        let mut sync = GuideSync::new();
        let mut frame = FrameUpdate::absent(false);
        frame.target = Some(window_for_game(40, Game::Poe2));
        frame.tree = true;
        frame.tree_opening = Some(1);
        frame.registration = Some(Registration {
            scale: 1.,
            tx: 0.,
            ty: 0.,
            confidence: 1.,
        });
        let mut export = |states: &[(u32, Allocation)],
                          links: &[((u32, u32), vision::LinkEvidence)]| {
            frame.captured_at += Duration::from_millis(1);
            frame.nodes = states
                .iter()
                .map(|&(id, allocation)| VisibleNode {
                    id,
                    x: 10.,
                    y: 10.,
                    allocation,
                })
                .collect();
            frame.guide_evidence = (!links.is_empty()).then(|| {
                Arc::new(GuideEvidence {
                    revision: Some(graph.tree_version),
                    alternate_layout: None,
                    states: states.to_vec(),
                    links: links.to_vec(),
                })
            });
            if sync.observe_allocations(true, &frame, Some(&graph)) {
                sync.update(Some(directory.path()), Some(&plan), Some(&graph), false);
            }
            let guide: Value = serde_json::from_slice(
                &fs::read(directory.path().join("OverExile.build")).unwrap(),
            )
            .unwrap();
            guide["passives"]
                .as_array()
                .unwrap()
                .iter()
                .map(|row| {
                    row["id"]
                        .as_str()
                        .unwrap()
                        .strip_prefix("passive")
                        .unwrap()
                        .parse::<u32>()
                        .unwrap()
                })
                .collect::<Vec<_>>()
        };
        use Allocation::{Allocated, Unallocated, Unknown};
        // One end is visibly unspent. The branch at 6--7 is outside the frame.
        assert_eq!(
            export(
                &[
                    (1, Unallocated),
                    (2, Allocated),
                    (3, Allocated),
                    (4, Allocated),
                    (5, Allocated)
                ],
                &[]
            ),
            [1, 2, 5, 6, 7]
        );
        assert_eq!(export(&[(6, Unknown)], &[]), [1, 2, 5, 6, 7]);
        // After panning, verified unfinished ends need their connecting line.
        assert_eq!(export(&[(6, Unallocated)], &[]), [1, 2, 3, 4, 5, 6, 7]);
        assert_eq!(export(&[(6, Unknown)], &[]), [1, 2, 3, 4, 5, 6, 7]);
        use vision::LinkEvidence::{Bright, Dim, Unknown as Unclear};
        // Between two seen branches, the game already draws the lit spans.
        let lit = [((2, 3), Bright), ((3, 4), Bright), ((4, 5), Bright)];
        assert_eq!(export(&[], &lit), [1, 2, 3, 4, 5, 6, 7]);
        assert_eq!(export(&[], &lit), [1, 2, 5, 6, 7]);
        assert_eq!(export(&[], &[((3, 4), Unclear)]), [1, 2, 5, 6, 7]);
        // One dim reading must not put a spent segment back in the file.
        assert_eq!(export(&[], &[((3, 4), Dim)]), [1, 2, 5, 6, 7]);
        assert_eq!(export(&[], &[((3, 4), Bright)]), [1, 2, 5, 6, 7]);
        // Confirmed changes restore both endpoints of a dim span or a refunded branch.
        assert_eq!(export(&[], &[((3, 4), Dim)]), [1, 2, 5, 6, 7]);
        assert_eq!(export(&[], &[((3, 4), Dim)]), [1, 2, 3, 4, 5, 6, 7]);
        assert_eq!(export(&[], &[((3, 4), Bright)]), [1, 2, 3, 4, 5, 6, 7]);
        assert_eq!(export(&[], &[((3, 4), Bright)]), [1, 2, 5, 6, 7]);
        assert_eq!(export(&[(6, Allocated)], &[]), [1, 2, 5, 6, 7]);
        assert_eq!(export(&[(6, Allocated)], &[]), [1, 2, 6, 7]);
        assert_eq!(export(&[(7, Allocated)], &[]), [1, 2]);
        assert_eq!(export(&[(4, Unallocated)], &[]), [1, 2]);
        assert_eq!(export(&[(4, Unallocated)], &[]), [1, 2, 3, 4, 5]);
    }

    #[test]
    fn native_guide_omits_observed_allocations_and_restores_refunds_without_editing_the_plan() {
        let directory = tempfile::tempdir().unwrap();
        let graph = TreeGraph::from_json(
            r#"{"tree":"Default","nodes":{
            "1":{"id":"strength1","skill":1,"name":"Strength","x":0,"y":0},
            "2":{"id":"dexterity2","skill":2,"name":"Dexterity","x":8,"y":7}}}"#,
        )
        .unwrap();
        let plan: BuildSelection = serde_json::from_str(
            r#"{"id":"fixture","name":"Act 2",
            "tree_version":5,"nodes":[1,2],"weapon_sets":[{"id":2,"set":2}],
            "skills":[{"id":"Metadata/Items/Gem/SkillGemEntangle",
            "support_skills":["Metadata/Items/Gems/SupportGemArcaneTempo"]}]}"#,
        )
        .unwrap();
        let original = plan.clone();
        let full = build::native_guide(&plan, &graph).unwrap();
        let path = directory.path().join("OverExile.build");
        let mut sync = GuideSync::new();
        let mut frame = FrameUpdate::absent(false);
        frame.target = Some(window_for_game(40, Game::Poe2));
        frame.tree = true;
        frame.tree_opening = Some(1);
        frame.registration = Some(Registration {
            scale: 1.,
            tx: 0.,
            ty: 0.,
            confidence: 1.,
        });
        let node = |id, allocation| VisibleNode {
            id,
            x: 10.,
            y: 10.,
            allocation,
        };
        frame.nodes = vec![node(1, Allocation::Allocated), node(2, Allocation::Unknown)];
        let mut export = |enabled, frame: &FrameUpdate| {
            sync.observe_allocations(enabled, frame, Some(&graph));
            sync.update(Some(directory.path()), Some(&plan), Some(&graph), false);
            let file: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
            assert_eq!(file["description"], full["description"]);
            assert_eq!(
                file["skills"][0]["id"],
                "Metadata/Items/Gem/SkillGemEntangle"
            );
            assert_eq!(
                file["skills"][0]["support_skills"][0],
                "Metadata/Items/Gems/SupportGemArcaneTempo"
            );
            file["passives"].clone()
        };
        let remaining = serde_json::json!([{"id":"dexterity2","weapon_set":2}]);
        assert_eq!(export(false, &frame), full["passives"]);
        assert_eq!(export(true, &frame), remaining);
        // Missing or locked captures are not evidence that the player refunded everything.
        assert_eq!(export(true, &FrameUpdate::absent(false)), remaining);
        assert_eq!(export(true, &FrameUpdate::absent(true)), remaining);
        frame.nodes = vec![node(1, Allocation::Unknown)];
        frame.captured_at += Duration::from_millis(1);
        assert_eq!(export(true, &frame), remaining);
        frame.nodes = vec![node(2, Allocation::Allocated)];
        frame.captured_at += Duration::from_millis(1);
        assert_eq!(export(true, &frame), serde_json::json!([]));
        frame.nodes = vec![node(2, Allocation::Unallocated)];
        frame.captured_at += Duration::from_millis(1);
        assert_eq!(export(true, &frame), serde_json::json!([]));
        frame.captured_at += Duration::from_millis(1);
        assert_eq!(export(true, &frame), remaining);
        frame.tree = false;
        frame.tree_opening = None;
        frame.nodes.clear();
        assert_eq!(export(true, &frame), remaining);
        frame.tree = true;
        frame.tree_opening = Some(2);
        assert_eq!(export(true, &frame), remaining);
        frame.nodes = vec![node(1, Allocation::Allocated)];
        assert_eq!(export(true, &frame), remaining);
        assert_eq!(export(false, &frame), full["passives"]);
        assert_eq!(plan, original);

        let mut next = serde_json::to_value(&plan).unwrap();
        next["skills"] = serde_json::json!([{"id":"Metadata/Items/Gems/SkillGemSpark"},
            {"id":"Metadata/Items/Gems/../SomethingElse"}]);
        let next: BuildSelection = serde_json::from_value(next).unwrap();
        sync.update(Some(directory.path()), Some(&next), Some(&graph), false);
        let file: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(
            file["skills"],
            serde_json::json!([{"id":"Metadata/Items/Gems/SkillGemSpark"}])
        );
        assert_eq!(file["passives"], full["passives"]);
        let mut empty = next;
        empty.skills.clear();
        sync.update(Some(directory.path()), Some(&empty), Some(&graph), false);
        let file: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert!(file.get("skills").is_none());
    }

    #[test]
    fn native_guide_recovers_after_deletion_and_respects_a_replacement() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("OverExile.build");
        let graph = TreeGraph::from_json(
            r#"{"tree":"Default","nodes":{"1":{"id":"p1","name":"One","x":5,"y":5}}}"#,
        )
        .unwrap();
        let plan: BuildSelection = serde_json::from_value(serde_json::json!({
            "id":"plan","name":"Guide","tree_version":5,"nodes":[1]
        }))
        .unwrap();
        let snapshot: Snapshot =
            serde_json::from_value(serde_json::json!({"mode":"game","tree":true})).unwrap();
        let mut sync = GuideSync::new();
        let update =
            |sync: &mut GuideSync| sync.update(Some(dir.path()), Some(&plan), Some(&graph), false);
        update(&mut sync);
        let before = fs::read(&path).unwrap();
        fs::remove_file(&path).unwrap();
        update(&mut sync);
        assert!(sync.current && path.exists());
        assert_eq!(fs::read(&path).unwrap(), before);
        assert!(!sync.needs_snapshot_update(Some(&snapshot), &snapshot, false));
        fs::remove_file(&path).unwrap();
        sync.next_file_check = Instant::now();
        assert!(sync.file_check_due());
        assert!(
            !sync.needs_snapshot_update(Some(&snapshot), &snapshot, false),
            "a routine file check must not trigger route generation"
        );
        sync.reconcile(
            Some(dir.path()),
            Some(&plan),
            Some(&graph),
            None,
            Some(&snapshot),
            false,
        );
        assert!(sync.current);
        assert_eq!(fs::read(&path).unwrap(), before);
        assert!(!sync.file_check_due());
        fs::write(&path, b"someone else's guide").unwrap();
        sync.next_file_check = Instant::now();
        sync.reconcile(
            Some(dir.path()),
            Some(&plan),
            Some(&graph),
            None,
            Some(&snapshot),
            false,
        );
        assert!(!sync.current);
        assert!(sync.needs_snapshot_update(Some(&snapshot), &snapshot, false));
        assert_eq!(fs::read(&path).unwrap(), b"someone else's guide");
    }

    #[test]
    fn a_shorter_stage_is_not_proof_of_allocated_passives_after_restart() {
        let dir = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        let graph=TreeGraph::from_json(r#"{"tree":"Default","nodes":{"1":{"id":"p1","name":"One","x":5,"y":5},"2":{"id":"p2","name":"Two","x":10,"y":10}}}"#).unwrap();
        let mut plan: BuildSelection = serde_json::from_value(serde_json::json!({
            "id":"plan","name":"Leveling","tree_version":5,"nodes":[1]
        }))
        .unwrap();
        GuideSync::with_data_dir(data.path()).update(
            Some(dir.path()),
            Some(&plan),
            Some(&graph),
            false,
        );
        plan.nodes.push(2);
        let snapshot: Snapshot = serde_json::from_value(serde_json::json!({
            "mode":"game","tree":true,"omit_allocated_passives":true
        }))
        .unwrap();
        let mut sync = GuideSync::with_data_dir(data.path());
        sync.reconcile(
            Some(dir.path()),
            Some(&plan),
            Some(&graph),
            None,
            Some(&snapshot),
            true,
        );
        let value: Value =
            serde_json::from_slice(&fs::read(dir.path().join("OverExile.build")).unwrap()).unwrap();
        assert_eq!(
            value["passives"],
            build::native_guide(&plan, &graph).unwrap()["passives"]
        );
        assert!(sync.current);
    }

    #[test]
    fn restarting_with_a_matching_filtered_build_waits_for_a_registered_tree() {
        let dir = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        let path = dir.path().join("OverExile.build");
        let graph=TreeGraph::from_json(r#"{"tree":"Default","nodes":{"1":{"id":"p1","name":"One","x":5,"y":5},"2":{"id":"p2","name":"Two","x":10,"y":10}}}"#).unwrap();
        let plan: BuildSelection =
            serde_json::from_value(serde_json::json!({"id":"plan","name":"Current tree",
            "tree_version":5,"nodes":[1,2],"weapon_sets":[{"id":2,"set":1}]}))
            .unwrap();
        let full = build::NativeGuide::from_plan(&plan, &graph, &BTreeSet::new()).unwrap();
        let save_filtered = || {
            let mut previous = GuideSync::with_data_dir(data.path());
            previous.allocations.insert(1, Allocation::Allocated);
            previous.update(Some(dir.path()), Some(&plan), Some(&graph), false);
            assert!(previous.current);
        };
        save_filtered();
        let read = || std::fs::read(&path).unwrap();
        let before = read();
        let mut sync = GuideSync::with_data_dir(data.path());
        // A slow site load can span several heartbeats before the planner
        // renders, then briefly show the tree before its build is available.
        let mut snapshot: Snapshot = serde_json::from_value(serde_json::json!({
            "mode":"planner", "tree":false, "omit_allocated_passives":true
        }))
        .unwrap();
        let heartbeat = |sync: &mut GuideSync, snapshot: &Snapshot| {
            sync.reconcile(
                Some(dir.path()),
                None,
                Some(&graph),
                None,
                Some(snapshot),
                true,
            );
        };
        heartbeat(&mut sync, &snapshot);
        sync.invalid_since = sync.invalid_since.map(|t| t - Duration::from_secs(3));
        heartbeat(&mut sync, &snapshot);
        assert_eq!(read(), before, "loading cleared the saved guide");
        assert!(sync.invalid_since.is_none());
        snapshot.tree = true;
        heartbeat(&mut sync, &snapshot);
        assert!(sync.invalid_since.is_some());
        assert_eq!(read(), before);
        for _ in 0..3 {
            sync.update(Some(dir.path()), Some(&plan), Some(&graph), true);
            assert!(sync.current);
            assert_eq!(read(), before);
        }
        fs::remove_file(&path).unwrap();
        sync.update(Some(dir.path()), Some(&plan), Some(&graph), true);
        assert_eq!(read(), before, "the periodic check restored spent points");
        // Turning the preference off before any capture restores the full route.
        sync.update(Some(dir.path()), Some(&plan), Some(&graph), false);
        assert_ne!(read(), before);
        assert!(full
            .filtered_copy_at(dir.path(), sync.filter_file.as_deref().unwrap())
            .unwrap()
            .is_none());
        for change in ["build", "file", "cache"] {
            save_filtered();
            let mut selected = plan.clone();
            let mut restarted = GuideSync::with_data_dir(data.path());
            match change {
                "build" => selected.id = "same-name-different-build".into(),
                "file" => {
                    let mut document: Value = serde_json::from_slice(&read()).unwrap();
                    document["passives"] = serde_json::json!([]);
                    fs::write(&path, serde_json::to_vec(&document).unwrap()).unwrap();
                }
                _ => fs::write(restarted.filter_file.as_ref().unwrap(), "truncated").unwrap(),
            }
            restarted.update(Some(dir.path()), Some(&selected), Some(&graph), true);
            let current: Value = serde_json::from_slice(&read()).unwrap();
            assert_eq!(current["passives"].as_array().unwrap().len(), 2, "{change}");
        }
        save_filtered();
        let mut changed = plan.clone();
        changed.weapon_sets[0].set = 2;
        sync = GuideSync::with_data_dir(data.path());
        sync.update(Some(dir.path()), Some(&changed), Some(&graph), true);
        let current: Value = serde_json::from_slice(&read()).unwrap();
        assert_eq!(current["passives"].as_array().unwrap().len(), 2);
        assert_eq!(current["passives"][1]["weapon_set"], 2);
    }

    #[test]
    fn a_registered_reopen_keeps_corroborated_spent_nodes_and_rechecks_unfinished_branches() {
        let mut graph = TreeGraph::from_json(
            &serde_json::json!({"tree":"Default","nodes":(1..=7)
            .map(|i|(i.to_string(),serde_json::json!({"id":format!("p{i}"),"skill":i,
                "name":format!("Passive {i}"),"x":i,"y":i}))).collect::<serde_json::Map<_,_>>()})
            .to_string(),
        )
        .unwrap();
        graph.nodes.get_mut(&1).unwrap().is_notable = true;
        let mut frame = FrameUpdate::absent(false);
        frame.target = Some(window_for_game(4, Game::Poe2));
        frame.tree = true;
        frame.tree_opening = Some(1);
        frame.registration = Some(Registration {
            scale: 1.,
            tx: 0.,
            ty: 0.,
            confidence: 1.,
        });
        let node = |id, allocation| VisibleNode {
            id,
            x: 0.,
            y: 0.,
            allocation,
        };
        frame.nodes = (1..=6).map(|i| node(i, Allocation::Allocated)).collect();
        frame.nodes.push(node(7, Allocation::Unallocated));
        frame.captured_at = Instant::now() - overlay::FRAME_TTL - Duration::from_millis(5);
        assert!(FrameUpdate::guide_capture(None, &frame).is_none());
        assert!(FrameUpdate::guide_capture(Some(&frame), &frame).is_some());
        let mut sync = GuideSync::new();
        assert!(sync.observe_allocations(true, &frame, Some(&graph)));
        frame.tree_opening = Some(2);
        frame.nodes.clear();
        assert!(!sync.observe_allocations(true, &frame, Some(&graph)));
        frame.nodes = (1..=4).map(|i| node(i, Allocation::Allocated)).collect();
        assert!(sync.observe_allocations(true, &frame, Some(&graph)));
        assert_eq!(sync.allocations.get(&6), Some(&Allocation::Allocated));
        assert!(!sync.allocations.contains_key(&7));
        frame.tree_opening = Some(3);
        frame.nodes[1].allocation = Allocation::Unallocated;
        assert!(sync.observe_allocations(true, &frame, Some(&graph)));
        assert!(!sync.allocations.contains_key(&6));
        assert_eq!(sync.allocations.get(&2), Some(&Allocation::Unallocated));
    }

    #[test]
    fn confirmed_game_layout_replaces_prior_guide_evidence_and_survives_an_ambiguous_view() {
        let graph = TreeGraph::from_json(
            r#"{"tree":"Default","nodes":{"1":{"id":"one","name":"One","x":0,"y":0}}}"#,
        )
        .unwrap();
        let mut frame = FrameUpdate::absent(false);
        frame.target = Some(window_for_game(1, Game::Poe2));
        frame.tree = true;
        frame.tree_opening = Some(1);
        frame.registration = Some(Registration {
            scale: 1.,
            tx: 0.,
            ty: 0.,
            confidence: 1.,
        });
        frame.nodes = vec![VisibleNode {
            id: 1,
            x: 0.,
            y: 0.,
            allocation: Allocation::Allocated,
        }];
        let mut sync = GuideSync::new();
        assert!(sync.observe_allocations(true, &frame, Some(&graph)));
        frame.guide_evidence = Some(Arc::new(GuideEvidence {
            revision: Some(100),
            alternate_layout: None,
            links: vec![],
            states: vec![(2, Allocation::Unallocated)],
        }));
        assert!(sync.observe_allocations(true, &frame, Some(&graph)));
        assert_eq!(
            sync.allocations,
            BTreeMap::from([(2, Allocation::Unallocated)])
        );
        frame.guide_evidence = Some(Arc::new(GuideEvidence {
            revision: None,
            alternate_layout: None,
            links: vec![],
            states: vec![],
        }));
        assert!(!sync.observe_allocations(true, &frame, Some(&graph)));
        frame.nodes.clear();
        frame.guide_evidence = None;
        assert!(!sync.observe_allocations(true, &frame, Some(&graph)));
        assert_eq!(sync.observed_revision, Some(100));
    }

    #[test]
    fn native_guide_sync_retries_collisions_and_keeps_the_same_file_through_build_switches() {
        let directory = tempfile::tempdir().unwrap();
        let graph=TreeGraph::from_json(r#"{"tree":"Default","nodes":{"1":{"id":"strength1","skill":1,"name":"Strength","x":0,"y":0}}}"#).unwrap();
        let selection: BuildSelection = serde_json::from_str(
            r#"{"id":"b_fixture","name":"Fixture","tree_version":5,"nodes":[1]}"#,
        )
        .unwrap();
        let path = directory.path().join("OverExile.build");
        fs::write(&path, "unowned").unwrap();
        let mut sync = GuideSync::new();
        sync.update(
            Some(directory.path()),
            Some(&selection),
            Some(&graph),
            false,
        );
        assert!(sync.applied.is_none() && !sync.initialized && !sync.current);
        let snapshot: Snapshot =
            serde_json::from_value(serde_json::json!({"mode":"game","tree":true})).unwrap();
        assert!(sync.needs_snapshot_update(Some(&snapshot), &snapshot, false));
        assert_eq!(fs::read_to_string(&path).unwrap(), "unowned");
        fs::remove_file(&path).unwrap(); // disposable test collision
        sync.retry_after = Instant::now() - Duration::from_secs(1);
        sync.update(
            Some(directory.path()),
            Some(&selection),
            Some(&graph),
            false,
        );
        assert!(sync.current && path.is_file());
        assert!(!sync.needs_snapshot_update(Some(&snapshot), &snapshot, false));
        assert!(sync.needs_snapshot_update(Some(&snapshot), &snapshot, true));
        let mut highlighted = snapshot.clone();
        highlighted.highlight_poe2_planned_path = true;
        assert!(!sync.needs_snapshot_update(Some(&snapshot), &highlighted, false));
        let mut filtered = snapshot.clone();
        filtered.omit_allocated_passives = true;
        assert!(sync.needs_snapshot_update(Some(&snapshot), &filtered, false));
        let first = fs::read(&path).unwrap();
        sync.update(Some(directory.path()), None, Some(&graph), false);
        assert!(!sync.current);
        assert!(sync.needs_snapshot_update(Some(&snapshot), &snapshot, false));
        assert_eq!(fs::read(&path).unwrap(), first);
        sync.invalid_since = Some(Instant::now() - Duration::from_secs(2));
        sync.update(Some(directory.path()), None, Some(&graph), false);
        let cleared: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(cleared["name"], "OverExile");
        assert_eq!(cleared["passives"], serde_json::json!([]));
        assert!(!sync.needs_snapshot_update(Some(&snapshot), &snapshot, false));
        let mut next = selection.clone();
        next.id = "next".into();
        next.name = "Next build".into();
        sync.update(Some(directory.path()), Some(&next), Some(&graph), false);
        assert!(sync.current);
        let replaced: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(replaced["name"], "OverExile");
        assert_eq!(
            replaced["passives"],
            serde_json::json!([{"id":"strength1","weapon_set":0}])
        );
        assert!(replaced["description"]
            .as_str()
            .unwrap()
            .contains("Next build"));
        next.nodes.clear();
        sync.update(Some(directory.path()), Some(&next), Some(&graph), false);
        assert!(sync.current);
        let stage: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(stage["name"], replaced["name"]);
        assert_eq!(stage["description"], replaced["description"]);
        assert_eq!(stage["passives"], serde_json::json!([]));
    }
    #[test]
    fn explicit_import_is_applied_once_per_launch_even_after_reload() {
        if std::process::Command::new("node")
            .arg("--version")
            .output()
            .is_err()
        {
            return; // Native-only installations do not need Node to run the app.
        }
        let storage = BTreeMap::from([
            (
                "solved_exile_poe2_builds_v1".to_owned(),
                r#"[{"id":"fixture","name":"Imported","code":"SEB1:fixture","savedAt":10}]"#.to_owned(),
            ),
            (
                "solved_exile_poe2_active_build".to_owned(),
                r#"{"id":"fixture","scope":"local","name":"Imported","sourceValue":"code:fixture","libraryCode":"SEB1:fixture"}"#.to_owned(),
            ),
        ]);
        let script = import_script(Game::Poe2, &storage, true, false).unwrap();
        let test = format!(
            r#"
            global.location={{origin:"https://app.solvedexile.com",pathname:"/poe2"}};
            global.window={{}};window.top=window;
            const m=new Map();global.localStorage={{getItem:k=>m.get(k)??null,setItem:(k,v)=>m.set(k,String(v)),removeItem:k=>m.delete(k)}};
            const run=()=>{{ {script} }};
            location.pathname="/auth/callback";run();if(m.size)process.exit(4);
            location.pathname="/poe2";run();if(m.get("overexile:initial-build-pending")!=="fixture")process.exit(5);
            if(!m.get("solved_exile_poe2_builds_v1")?.includes("Imported")) process.exit(2);
            m.set("solved_exile_poe2_active_build",'{{"id":"user-edit","scope":"local"}}');
            run();
            if(!m.get("solved_exile_poe2_active_build")?.includes("user-edit"))process.exit(3);
        "#
        );
        let status = std::process::Command::new("node")
            .arg("-e")
            .arg(test)
            .status()
            .unwrap();
        assert!(
            status.success(),
            "an explicit import must not overwrite later edits on navigation"
        );
    }

    #[test]
    fn portable_import_preserves_newer_local_copy_and_only_restores_a_linked_selection() {
        if std::process::Command::new("node")
            .arg("--version")
            .output()
            .is_err()
        {
            return;
        }
        let mut file = tempfile::NamedTempFile::new().unwrap();
        use std::io::Write;
        file.write_all(include_bytes!(
            "../tests/fixtures/browser-build-bundle.json"
        ))
        .unwrap();
        file.flush().unwrap();
        let storage = build::import_browser_bundle(file.path()).unwrap();
        let script = import_script(Game::Poe2, &storage, true, true).unwrap();
        let test = format!(
            r#"
            global.location={{origin:"https://app.solvedexile.com",pathname:"/poe2"}};
            global.window={{}};window.top=window;
            const m=new Map(),library="solved_exile_poe2_builds_v1",active="solved_exile_poe2_active_build",pending="overexile:initial-build-pending";
            global.localStorage={{getItem:k=>m.get(k)??null,setItem:(k,v)=>m.set(k,String(v)),removeItem:k=>m.delete(k)}};
            const newer={{id:"b_fixture",name:"Newer local edit",code:"SEB1:newer",savedAt:30}};
            const existing=JSON.stringify({{id:"b_fixture",scope:"local",libraryCode:newer.code,sourceValue:"code:newer",name:newer.name}});
            m.set(library,JSON.stringify([newer]));m.set(active,existing);
            const run=()=>{{{script}}};
            run();
            let rows=JSON.parse(m.get(library));
            if(rows.length!==2||rows.find(r=>r.id==="b_fixture").code!=="SEB1:newer")process.exit(2);
            if(m.get(active)!==existing||m.has(pending)||window.__overexileInitialBuild)process.exit(3);
            m.clear();run();
            if(JSON.parse(m.get(active)).id!=="b_fixture"||m.get(pending)!=="b_fixture")process.exit(4);
            m.clear();
            const other=JSON.stringify({{id:"cloud_current",scope:"cloud",name:"Account build"}});
            m.set(active,other);run();
            if(m.get(active)!==other||m.has(pending)||JSON.parse(m.get(library)).length!==2)process.exit(5);
            m.clear();
            m.set(library,JSON.stringify([{{...newer,code:"SEB1:fixture-one"}}]));run();
            if(m.has(active)||m.has(pending))process.exit(6);
            m.clear();
            const retainedRow={{...newer,savedAt:1,code:"SEB1:retained"}};
            const retainedActive=JSON.stringify({{id:retainedRow.id,scope:"local",name:retainedRow.name,libraryCode:retainedRow.code,sourceValue:"code:retained"}});
            m.set(library,JSON.stringify([retainedRow]));m.set(active,retainedActive);run();
            if(m.get(active)!==retainedActive||JSON.parse(m.get(library)).find(r=>r.id===retainedRow.id).code!==retainedRow.code)process.exit(7);
        "#
        );
        assert!(std::process::Command::new("node")
            .args(["-e", &test])
            .status()
            .unwrap()
            .success());
    }

    #[test]
    fn merged_browser_library_is_bounded_without_erasing_existing_data() {
        if std::process::Command::new("node")
            .arg("--version")
            .output()
            .is_err()
        {
            return;
        }
        let storage = BTreeMap::from([(
            "solved_exile_poe2_builds_v1".into(),
            r#"[{"id":"b_fixture","name":"Imported","code":"SEB1:fixture"}]"#.into(),
        )]);
        let script = import_script(Game::Poe2, &storage, true, true).unwrap();
        let test = format!(
            r#"
            global.location={{origin:"https://app.solvedexile.com",pathname:"/poe2"}};
            global.window={{}};window.top=window;
            const m=new Map(),key="solved_exile_poe2_builds_v1";
            global.localStorage={{getItem:k=>m.get(k)??null,setItem:(k,v)=>m.set(k,String(v)),removeItem:k=>m.delete(k)}};
            const run=()=>{{{script}}};
            const base={{id:"b_large",name:"Existing",code:"SEB1:"}};
            base.code+="x".repeat(2*1024*1024-JSON.stringify([base]).length-8);
            const prior=JSON.stringify([base]);m.set(key,prior);
            run();
            if(m.get(key)!==prior||!window.__overexileImportError)process.exit(2);
            m.clear();window.__overexileImportError='';
            const many=JSON.stringify(Array.from({{length:1024}},(_,i)=>({{id:"b_"+i,code:"SEB1:x",name:"Existing"}})));
            m.set(key,many);run();
            if(m.get(key)!==many||!window.__overexileImportError)process.exit(3);
        "#
        );
        assert!(std::process::Command::new("node")
            .args(["-e", &test])
            .status()
            .unwrap()
            .success());
    }

    #[test]
    fn poe1_device_import_restores_only_its_verified_compressed_selection() {
        if std::process::Command::new("node")
            .arg("--version")
            .output()
            .is_err()
        {
            return;
        }
        let code =
            "eJyzCUgsyfBPcyrNzEnJzEu3swkpSk21swkuSE1WyMtPSS22VTI01DG01DExUtK3s9GHSOuj6QIAM40Wvw==";
        let row = serde_json::json!({"id":"b_one","name":"PoE1 fixture","code":code,"savedAt":19});
        let active = serde_json::json!({"id":"b_one","name":"PoE1 fixture","scope":"local","sourceValue":code,"libraryCode":code});
        let storage = BTreeMap::from([
            (
                "solved_exile_builds_v1".into(),
                serde_json::json!([row]).to_string(),
            ),
            ("solved_exile_active_build".into(), active.to_string()),
        ]);
        let script = import_script(Game::Poe1, &storage, true, true).unwrap();
        let test = format!(
            r#"
          const assert=require('node:assert/strict'),m=new Map();
          global.window={{}};window.top=window;
          global.location={{origin:'https://app.solvedexile.com',pathname:'/poe2'}};
          global.localStorage={{getItem:k=>m.get(k)??null,setItem:(k,v)=>m.set(k,v),removeItem:k=>m.delete(k)}};
          const run=()=>{{{script}}};run();assert.equal(m.size,0);
          location.pathname='/poe1';run();
          assert.equal(m.get('overexile:poe1:initial-build-pending'),'b_one');
          assert.equal(JSON.parse(m.get('solved_exile_active_build')).libraryCode,{code:?});
          assert.equal(m.has('solved_exile_poe2_builds_v1'),false);
        "#
        );
        assert!(std::process::Command::new("node")
            .args(["-e", &test])
            .status()
            .unwrap()
            .success());
    }
}
