//! KDE's native LayerShellQt presentation host. The child owns only the
//! browser window and native input region; game recognition, guide data,
//! allocation comparison and all decisions remain in Rust.
use super::*;
use serde_json::json;
use std::{
    io::{BufRead, BufReader, Write},
    process::{Child, ChildStdin, Command, Stdio},
};

pub(super) fn find_helper() -> Option<PathBuf> {
    let executable = std::env::current_exe().ok()?;
    let adjacent = executable.parent()?.join("overexile-kde-host");
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    [
        adjacent,
        root.join("target/kde-overlay/overexile-kde-host"),
        root.join("native/kde-overlay/build/overexile-kde-host"),
    ]
    .into_iter()
    .find(|p| p.is_file())
}

struct Helper {
    child: Child,
    input: ChildStdin,
    // One KDE accelerator identity per desktop session, even if the user
    // opens another isolated --data-dir. Only its owner can clean it up.
    shortcut_lock: Option<fs::File>,
}

#[derive(Default, PartialEq)]
struct BrowserRegions {
    input: Vec<Rect>,
    visual: Vec<Rect>,
    panel_opacities: Vec<overlay::PanelOpacity>,
    projection_opacity: Option<u8>,
    mode: Option<Mode>,
    revision: Option<u64>,
    guide_frame: Option<Rect>,
    guide_colors: Option<[[u8; 3]; 2]>,
    guide_cutouts: Vec<Rect>,
    guide_editing: bool,
    guide_buttons: Option<[Rect; 2]>,
}

fn shortcut_lock_in(directory: &Path) -> Option<fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    let file = fs::OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .mode(0o600)
        .open(directory.join("overexile-search-shortcut.lock"))
        .ok()?;
    fs2::FileExt::try_lock_exclusive(&file).ok()?;
    Some(file)
}

fn release_own_accelerator() {
    // KGlobalAccel can retain an active action if its client is abruptly
    // killed. Remove exactly this application's one action, never a
    // key-based binding or any other component. The session lock prevents
    // removing another running OverExile instance's registration.
    let _ = Command::new("gdbus")
        .args([
            "call",
            "--session",
            "--dest",
            "org.kde.kglobalaccel",
            "--object-path",
            "/kglobalaccel",
            "--method",
            "org.kde.KGlobalAccel.unregister",
            "--timeout",
            "1",
            "OverExile",
            "overexile-search",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

#[cfg(test)]
mod shortcut_tests {
    use super::*;
    #[test]
    fn only_one_controller_owns_the_session_accelerator_identity() {
        let dir = tempfile::tempdir().unwrap();
        let owner = shortcut_lock_in(dir.path()).expect("first shortcut owner");
        assert!(shortcut_lock_in(dir.path()).is_none());
        drop(owner);
        // Parallel process-launch tests may temporarily inherit a
        // close-on-exec lock descriptor between fork and exec.
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            if shortcut_lock_in(dir.path()).is_some() {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "released shortcut lock remained held"
            );
            thread::sleep(Duration::from_millis(5));
        }
    }
}

impl Helper {
    fn start(path: &Path, events: mpsc::Sender<Value>) -> Result<Self> {
        let shortcut_lock = dirs::runtime_dir().and_then(|dir| shortcut_lock_in(&dir));
        if shortcut_lock.is_some() {
            release_own_accelerator();
        } else {
            eprintln!("Ctrl+K accelerator is unavailable or owned by another OverExile instance.");
        }
        let mut child = Command::new(path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .context("start KDE overlay host")?;
        let input = child.stdin.take().context("KDE host stdin")?;
        let output = child.stdout.take().context("KDE host stdout")?;
        thread::spawn(move || {
            let reader = BufReader::new(output);
            for line in reader.lines() {
                let Ok(line) = line else {
                    break;
                };
                if line.len() > 8 * 1024 * 1024 {
                    continue;
                }
                if let Ok(value) = serde_json::from_str::<Value>(&line) {
                    if events.send(value).is_err() {
                        break;
                    }
                }
            }
            let _ = events.send(json!({"kind":"eof"}));
        });
        Ok(Self {
            child,
            input,
            shortcut_lock,
        })
    }
    fn send(&mut self, command: Value) -> Result<()> {
        // Serialize into one contiguous buffer. A projection can contain
        // hundreds of regions; streaming individual JSON tokens into the
        // child pipe caused thousands of tiny system calls per frame.
        let mut bytes = serde_json::to_vec(&command)?;
        bytes.push(b'\n');
        self.input.write_all(&bytes)?;
        self.input.flush()?;
        Ok(())
    }
    fn script(&mut self, script: String) -> Result<()> {
        self.send(json!({"cmd":"script","script":script}))
    }
    fn regions(&mut self, layout: &BrowserRegions) -> Result<()> {
        self.send(json!({
            "cmd": "regions", "rects": layout.input, "visual_rects": layout.visual,
            "panel_opacities": layout.panel_opacities,
            "projection_opacity": layout.projection_opacity,
            "mode": layout.mode, "revision": layout.revision, "guide_frame": layout.guide_frame, "guide_editing": layout.guide_editing,
            "guide_colors": layout.guide_colors,
            "guide_buttons": layout.guide_buttons, "guide_cutouts": layout.guide_cutouts
        }))
    }
    fn planning_command(&mut self, command: HostCommand) -> Result<()> {
        match command {
            HostCommand::Script(script) => self.script(script),
            HostCommand::Eval(id, script) => {
                self.send(json!({"cmd":"evaluate","id":id,"script":script}))
            }
            HostCommand::SiteImage(frame_id, data_url) => {
                if std::env::var_os("OVEREXILE_DISABLE_PROJECTION").is_some() {
                    return Ok(());
                }
                self.send(json!({"cmd":"site-image","frame_id":frame_id,"data_url":data_url}))
            }
            HostCommand::Projection {
                projection,
                revision: _,
                generation,
            } => {
                if std::env::var_os("OVEREXILE_DISABLE_PROJECTION").is_some() {
                    return Ok(());
                }
                self.send(
                    json!({"cmd":"projection","projection":projection,"generation":generation}),
                )
            }
        }
    }
    fn clear_projection(&mut self) -> Result<()> {
        self.script(
            "window.__overexile?.setProjection(null);window.__overexile?.setPlanTargets([]);window.__overexile?.setObservedAscendancy?.(null)".into(),
        )?;
        if std::env::var_os("OVEREXILE_DISABLE_PROJECTION").is_none() {
            self.send(json!({"cmd":"projection","projection":Value::Null,"generation":0}))?;
        }
        Ok(())
    }
    fn status(&mut self, status: &str) -> Result<()> {
        self.script(format!(
            "window.__overexile?.setStatus({})",
            serde_json::to_string(status)?
        ))
    }
}
impl Drop for Helper {
    fn drop(&mut self) {
        let _ = self.send(json!({"cmd":"quit"}));
        // EOF exits the private helper. Kill only our own child if it is
        // still alive; never operate on the game or unrelated processes.
        let mut exited = false;
        // A normal shutdown must give WebEngine time to close its profile
        // and the KWin helper time to restore the fullscreen lease before
        // an updater can replace the native bundle.
        for _ in 0..100 {
            if self.child.try_wait().ok().flatten().is_some() {
                exited = true;
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        if !exited {
            let _ = self.child.kill();
            exited = self.child.wait().is_ok();
        }
        if exited && self.shortcut_lock.is_some() {
            release_own_accelerator();
        }
    }
}

pub(super) fn run(
    game: Game,
    (target_monitor, releases): (TargetMonitor, release_capture::ReleaseSession),
    options: &Options,
    dir: &Path,
    helper_path: PathBuf,
    imported: &BTreeMap<String, String>,
    mut trees: PlannerTrees,
    guide_dir: Option<PathBuf>,
    updates: &mut UpdateManager,
    startup_ack: &mut Option<StartupAck>,
    realm: &mut RealmPreference,
) -> Result<SessionEnd> {
    let (events_send, events) = mpsc::channel();
    let mut helper = Helper::start(&helper_path, events_send)?;
    let mut tray = create_tray();
    let mut last_tray_refresh = Instant::now() - Duration::from_secs(1);
    let mut last_update_offer: Option<Option<UpdateOffer>> = None;
    let mut character_game_present = None;
    let profile = dir.join("webview-qt");
    fs::create_dir_all(&profile)?;
    let channel = private_channel()?;
    let script = format!(
        "{}\nwindow.__overexileStartMode='game';\n{}\n{}",
        import_script(
            game,
            imported,
            options.reimport,
            options.browser_bundle.is_some()
        )?,
        channel_script(&channel, true, realm.url_for(game)),
        PLANNER_BRIDGE
    );
    helper.send(json!({"cmd":"init","data_dir":profile,"script":script,
        "url":realm.url_for(game),"planner_only":false}))?;
    let frames = new_frames(trees.active.clone());
    let mut game_switch = GameSwitch::default();
    let mut planning = PlanningState::new(trees.active.world.clone());
    start_capture(
        game,
        frames.clone(),
        target_monitor.clone(),
        Arc::clone(&releases),
        None,
    );
    let mut frame = FrameUpdate::absent(false);
    let mut snapshot = None::<Snapshot>;
    let mut locale = Locale::default();
    let mut selection = None::<BuildSelection>;
    let mut gate = Visibility::default();
    if options.start_paused && tray.is_some() {
        gate.pause();
    }
    let mut configured = None::<(u64, Viewport)>;
    let mut configured_at = Instant::now();
    let mut geometry_ack = false;
    let mut focus = false;
    let mut native_focus = false;
    let mut visible = false;
    let mut ready = false;
    let mut authenticating = false;
    let mut native_dialog = false;
    let mut search_hotkey_enabled = false;
    let mut site_layout = overlay::SiteLayoutGate::default();
    let mut guide_presentation = GuidePresentation::default();
    let mut last_layout = None;
    let mut last_snapshot = Instant::now();
    let mut status = String::new();
    let mut log = String::new();
    let mut guide_sync = GuideSync::with_data_dir(dir);
    let mut guide_import = GuideImport::default();
    let mut trade = TradeSearch::default();

    let mut dimensions = (1600., 900.);
    let mut dom_diagnosed = false;
    let debug_motion = std::env::var_os("OVEREXILE_DEBUG_SURFACE").is_some();
    let mut submitted = BTreeMap::<u64, Instant>::new();
    let mut presented_total = Duration::ZERO;
    let mut render_total = 0f64;
    let mut presented_count = 0u32;
    let mut presented_max = Duration::ZERO;
    let mut last_present_log = Instant::now();

    eprintln!(
        "KDE native overlay running for {}. Open Passives, Inventory or Skills.",
        game.as_str()
    );
    loop {
        let mut dirty = false;
        let mut outputs_changed = false;
        let mut guide_needs_sync = false;
        while let Ok(event) = events.try_recv() {
            match event.get("kind").and_then(Value::as_str).unwrap_or("") {
                "initialized" => updates.native_ready(startup_ack),
                "outputs-changed" => {
                    outputs_changed = true;
                    releases.invalidate();
                    frame = FrameUpdate::absent(false);
                }
                "reload-accepted" => {
                    let action = event
                        .get("update_token")
                        .and_then(Value::as_str)
                        .filter(|token| !token.is_empty())
                        .map_or(ReloadAction::Reopen, |token| {
                            ReloadAction::Update(token.into())
                        });
                    let activity = Activity {
                        authenticating,
                        native_dialog,
                        locked: current_target(&target_monitor, &frame).2,
                        paused: gate.paused(),
                        ..Activity::default()
                    };
                    let preferred = game_switch
                        .offered
                        .or_else(|| frame.target.as_ref().map(GameTarget::window));
                    return Ok(action.finish(updates, activity, preferred));
                }
                "closed" | "eof" => {
                    eprintln!(
                        "KDE host reported {}",
                        event.get("kind").and_then(Value::as_str).unwrap_or("exit")
                    );
                    for _ in 0..20 {
                        if let Some(exit) = helper.child.try_wait()? {
                            if !exit.success() {
                                bail!("KDE overlay host exited: {exit}");
                            }
                            return Ok(SessionEnd::Quit);
                        }
                        thread::sleep(Duration::from_millis(20));
                    }
                    return Ok(SessionEnd::Quit);
                }
                "authentication" => {
                    authenticating = event
                        .get("active")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    if let Some(script) =
                        planning.invalidate(snapshot.as_ref().and_then(|s| s.camera_sync))
                    {
                        helper.script(script)?;
                    }
                    helper.clear_projection()?;
                    last_layout = None;
                    dirty = true;
                    eprintln!(
                        "{}",
                        if authenticating {
                            "Opened separate Solved Exile sign-in window."
                        } else {
                            "Returned from sign-in to Solved Exile."
                        }
                    );
                }
                "native-dialog" => {
                    native_dialog = event
                        .get("active")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    if native_dialog {
                        focus = false;
                        native_focus = false;
                        if let Some(script) =
                            planning.invalidate(snapshot.as_ref().and_then(|s| s.camera_sync))
                        {
                            helper.script(script)?;
                        }
                        helper.clear_projection()?;
                    }
                    dirty = true;
                }
                "focus" => {
                    focus = event
                        .get("active")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    native_focus = event
                        .get("native")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                }
                "hotkey-status" => {
                    if event.get("registered").and_then(Value::as_bool) == Some(true) {
                        if debug_motion {
                            eprintln!("Ctrl+K search shortcut registered.");
                        }
                    } else if let Some(reason) = event.get("reason").and_then(Value::as_str) {
                        eprintln!("Ctrl+K search shortcut unavailable: {reason}");
                    }
                }
                "hotkey" if debug_motion => {
                    if event.get("action").and_then(Value::as_str) == Some("search") {
                        eprintln!("Ctrl+K opened Solved Exile search.");
                    }
                }
                "projection-presented" if debug_motion => {
                    if let Some(generation) = event.get("generation").and_then(Value::as_u64) {
                        if let Some(at) = submitted.remove(&generation) {
                            let age = at.elapsed();
                            presented_total += age;
                            presented_max = presented_max.max(age);
                            render_total +=
                                event.get("render_ms").and_then(Value::as_f64).unwrap_or(0.);
                            presented_count = presented_count.saturating_add(1);
                        }
                        // Coalesced generations never receive a presentation
                        // acknowledgement. Retain only possible future frames.
                        submitted.retain(|id, _| *id > generation);
                    }
                }
                "navigation" => {
                    if let Some(target) = frame.target.as_ref() {
                        releases.planner_drag(target, false);
                    }
                    guide_presentation = GuidePresentation::default();
                    updates.rotate_toolbar_offer();
                    last_update_offer = None;
                    character_game_present = None;
                    site_layout.reset();
                    if let Some(script) =
                        planning.invalidate(snapshot.as_ref().and_then(|s| s.camera_sync))
                    {
                        helper.script(script)?;
                    }
                    snapshot = None;
                    selection = None;
                    last_snapshot = Instant::now();
                    status.clear();
                    last_layout = None;
                    dirty = true;
                    helper.clear_projection()?;
                    helper.regions(&BrowserRegions::default())?;
                    helper.send(json!({"cmd":"ready","ready":false}))?;
                    ready = false;
                }
                "loaded" => {
                    eprintln!("Live planner page loaded (KDE host).");
                    status.clear();
                    if std::env::var_os("OVEREXILE_DEBUG_SURFACE").is_some() {
                        helper.script("window.ipc?.postMessage(JSON.stringify({type:'diagnostic',channel:window.__overexileChannel,bridge:!!window.__overexile,viewport:[innerWidth,innerHeight],state:document.readyState}))".to_owned())?;
                    }
                }
                "evaluation" => {
                    if let Some(id) = event.get("id").and_then(Value::as_u64) {
                        planning
                            .on_evaluation(id, event.get("value").cloned().unwrap_or(Value::Null));
                        dirty = true;
                    }
                }
                "geometry" => {
                    if let (Some(w), Some(h)) = (
                        event.get("width").and_then(Value::as_f64),
                        event.get("height").and_then(Value::as_f64),
                    ) {
                        if w > 0. && h > 0. {
                            dimensions = (w, h);
                            dirty = true;
                            last_layout = None;
                            if std::env::var_os("OVEREXILE_DEBUG_SURFACE").is_some() {
                                eprintln!("KDE native geometry: {w}x{h}");
                            }
                            let scale = event.get("scale").and_then(Value::as_f64).unwrap_or(1.);
                            let was_ready = geometry_ack;
                            geometry_ack = configured.is_some_and(|(_, v)| {
                                (w * scale - f64::from(v.width)).abs() <= 3.
                                    && (h * scale - f64::from(v.height)).abs() <= 3.
                            });
                            if geometry_ack && !was_ready {
                                helper.script("window.__overexile?.refreshLayout()".into())?;
                            }
                        }
                    }
                }
                "website" => {
                    if std::env::var_os("OVEREXILE_DEBUG_SURFACE").is_some() {
                        if let Some(body) = event
                            .get("body")
                            .and_then(Value::as_str)
                            .and_then(|v| serde_json::from_str::<Value>(v).ok())
                        {
                            if body.get("type").and_then(Value::as_str) == Some("diagnostic") {
                                eprintln!(
                                    "Bridge diagnostic: auth={} bridge={} viewport={}",
                                    body["channel"].as_str() == Some(channel.as_str()),
                                    body["bridge"],
                                    body["viewport"]
                                );
                                if let Some(elements) = body.get("elements") {
                                    eprintln!("Center DOM: {elements}");
                                }
                                if let Some(pixels) = body.get("markerPixels") {
                                    eprintln!(
                                        "Marker canvas: painted pixels={pixels} display={} z={}",
                                        body["canvasDisplay"], body["canvasZ"]
                                    );
                                }
                            } else if snapshot.is_none() {
                                eprintln!(
                                    "Bridge initial IPC: auth={} type={} viewport={}",
                                    body["channel"].as_str() == Some(channel.as_str()),
                                    body["type"],
                                    body["viewport"]
                                );
                            }
                        }
                    }
                    let Some(message) = event
                        .get("url")
                        .and_then(Value::as_str)
                        .zip(event.get("body").and_then(Value::as_str))
                        .and_then(|(uri, body)| {
                            overlay::parse_authenticated_message(uri, body, &channel)
                        })
                    else {
                        continue;
                    };
                    match message {
                        Message::InputRelease { wheel } => {
                            if visible && !authenticating && !native_dialog {
                                if let Some(target) = frame.target.as_ref() {
                                    releases.request(target, wheel);
                                }
                            }
                        }
                        Message::TreeDrag { active } => {
                            if !active || (visible && !authenticating && !native_dialog) {
                                if let Some(target) = frame.target.as_ref() {
                                    releases.planner_drag(target, active);
                                }
                            }
                        }
                        Message::PanEdge => {
                            if visible && !authenticating && !native_dialog {
                                if let Some(target) = frame.target.as_ref() {
                                    releases.planner_pan_edge(target);
                                }
                            }
                        }
                        Message::Close => return Ok(SessionEnd::Quit),
                        Message::Reload => {
                            if visible && ready && !authenticating && !native_dialog {
                                helper.send(json!({"cmd":"request-reload"}))?;
                            }
                        }
                        Message::ItemTrade {
                            game: requested,
                            request,
                            item,
                        } => {
                            if requested == game && visible && !authenticating && !native_dialog {
                                trade.start(request, game, item);
                            }
                        }
                        Message::ReportBug(versions) => {
                            if visible && !authenticating && !native_dialog {
                                bug_report::open(
                                    &versions,
                                    game,
                                    snapshot.as_ref(),
                                    options.planner_only,
                                    "Qt WebEngine",
                                );
                            }
                        }
                        Message::MobalyticsLoad {
                            game: requested_game,
                            request,
                            url,
                            tracking,
                        } => {
                            if GuideImport::allowed(
                                game,
                                requested_game,
                                visible && !authenticating && !native_dialog,
                                tracking.as_ref(),
                            ) {
                                if let Some(script) =
                                    guide_import.load(requested_game, request, url, tracking)
                                {
                                    helper.script(script)?;
                                }
                            }
                        }
                        Message::InstallUpdate { token } => {
                            let activity = Activity {
                                game_screen_open: frame.screen_open(),
                                overlay_visible: visible
                                    && ready
                                    && snapshot.as_ref().is_some_and(|s| s.mode != Mode::Collapsed),
                                planner_only: false,
                                authenticating,
                                native_dialog,
                                locked: current_target(&target_monitor, &frame).2,
                                paused: gate.paused(),
                                unsaved_build: snapshot.as_ref().is_some_and(|s| s.planner_dirty),
                            };
                            if updates.authorize_toolbar_update(&token, activity) {
                                helper
                                    .send(json!({"cmd":"request-reload","update_token":token}))?;
                            }
                        }
                        Message::Hide => {
                            gate.hide_until_next_tree();
                            dirty = true;
                        }
                        Message::PlanNode {
                            id,
                            x,
                            y,
                            revision,
                            frame_generation,
                        } if !native_dialog && !authenticating => {
                            planning.queue_click(
                                id,
                                x,
                                y,
                                revision,
                                frame_generation,
                                snapshot.as_ref(),
                                &frame,
                                dimensions,
                                selection.as_ref(),
                                trees.active.graph.as_deref(),
                            );
                            dirty = true;
                        }
                        Message::PlanNode { .. } => {}
                        Message::Snapshot(s) => {
                            if s.planner_game != game {
                                continue;
                            }
                            if locale.observe(s.locale) {
                                helper.send(
                                    json!({"cmd":"language", "messages":locale.messages()}),
                                )?;
                            }
                            if game == Game::Poe2 {
                                realm.observe(s.planner_ptr);
                            }
                            site_layout.observe(&s);
                            if snapshot.is_none() {
                                eprintln!("Live planner bridge connected.");
                                status.clear();
                            }
                            let build_changed =
                                update_build_selection(snapshot.as_ref(), &s, &mut selection);
                            dirty |= build_changed
                                || snapshot.as_ref().map(|old| old.revision) != Some(s.revision);
                            last_snapshot = Instant::now();
                            guide_needs_sync |= guide_sync.needs_snapshot_update(
                                snapshot.as_ref(),
                                &s,
                                build_changed,
                            );
                            if selection.is_some()
                                && !dom_diagnosed
                                && std::env::var_os("OVEREXILE_DEBUG_SURFACE").is_some()
                            {
                                dom_diagnosed = true;
                                if let (Some(sel), Some(g)) = (
                                    selection.as_ref(),
                                    trees.active.graph.as_ref().filter(|g| g.game == Game::Poe2),
                                ) {
                                    if let Err(e) = build::native_guide(sel, g) {
                                        eprintln!("Guide validation: {e:#}");
                                    }
                                }
                                eprintln!(
                                    "Site layout: mode={:?} tree={} rects={} revision={:?}",
                                    s.mode,
                                    s.tree,
                                    s.rects.len(),
                                    s.revision
                                );
                                eprintln!("Site input rectangles: {:?}", s.rects);
                                helper.script(r#"setTimeout(()=>{ const elements=[...document.querySelectorAll('body *')].map(e=>({e,r:e.getBoundingClientRect(),s:getComputedStyle(e)})).filter(({r,s})=>r.width>500&&r.height>350&&s.display!=='none'&&s.visibility!=='hidden'&&s.opacity!=='0').slice(0,45).map(({e,r,s})=>({tag:e.tagName,cls:String(e.className).slice(0,110),id:e.id,test:e.getAttribute('data-testid'),rect:[Math.round(r.x),Math.round(r.y),Math.round(r.width),Math.round(r.height)],bg:s.backgroundColor,z:s.zIndex,pos:s.position,pointer:s.pointerEvents,opacity:s.opacity})); window.ipc?.postMessage(JSON.stringify({type:'diagnostic',channel:window.__overexileChannel,bridge:!!window.__overexile,viewport:[innerWidth,innerHeight],elements,mode:document.documentElement.getAttribute('data-overexile-mode')})); },1500)"#.to_owned())?;
                            }
                            snapshot = Some(s);
                        }
                    }
                }
                _ => {}
            }
        }
        if game_switch.should_request(&target_monitor, game, authenticating || native_dialog) {
            helper.send(json!({"cmd":"request-reload"}))?;
        }
        if trees.follow(selection.as_ref(), &frames, &mut frame, &mut planning) {
            releases.reproject_tree();
            guide_needs_sync = true;
            dirty = true;
        }
        trees.native_guide_reference(
            guide_dir.is_some() && snapshot.as_ref().is_some_and(|s| s.omit_allocated_passives),
            &frames,
        );
        let captured = take_frame(&frames);
        if guide_needs_sync || captured.is_some() || guide_sync.file_check_due() {
            guide_sync.reconcile(
                guide_dir.as_deref(),
                selection.as_ref(),
                trees.active.graph.as_deref(),
                FrameUpdate::guide_capture(captured.as_ref(), &frame),
                snapshot.as_ref(),
                guide_needs_sync,
            );
        }
        if let Some(update) = captured {
            frame = update;
            dirty = true;
        }
        let warm_target = preload_target(&target_monitor, game);
        let preview = releases.preview(warm_target.as_ref(), &frame);
        let frame = preview.as_ref().unwrap_or(&frame);
        if let Some(target) = warm_target.as_ref() {
            let key = (target.id, target.viewport);
            if configured != Some(key) || outputs_changed {
                if let Some(script) =
                    planning.invalidate(snapshot.as_ref().and_then(|s| s.camera_sync))
                {
                    helper.script(script)?;
                }
                helper.clear_projection()?;
                helper.regions(&BrowserRegions::default())?;
                helper.send(
                    json!({"cmd":"configure","target_id":target.id,"x":target.viewport.x,"y":target.viewport.y,
                    "width":target.viewport.width,"height":target.viewport.height}),
                )?;
                configured = Some(key);
                configured_at = Instant::now();
                geometry_ack = false;
                last_layout = None;
                dirty = true;
            }
        } else if configured.take().is_some() {
            helper.send(json!({"cmd":"unconfigure"}))?;
            geometry_ack = false;
        }
        let (present, target_focus, locked) = current_target(&target_monitor, frame);
        let mut activity = Activity {
            game_screen_open: frame.screen_open(),
            overlay_visible: visible,
            planner_only: false,
            authenticating,
            native_dialog,
            locked,
            paused: gate.paused(),
            unsaved_build: snapshot.as_ref().is_some_and(|s| s.planner_dirty),
        };
        updates.poll();
        if let Some(script) = trade.finish() {
            helper.script(script)?;
        }
        if let Some(script) = guide_import.poll() {
            helper.script(script)?;
        }
        if let Some(tray) = tray.as_mut() {
            if last_tray_refresh.elapsed() >= Duration::from_millis(100) {
                tray.refresh(&tray_state(
                    updates,
                    activity,
                    &gate,
                    snapshot.as_ref().map(|s| s.mode),
                    ready,
                    locale,
                ));
                last_tray_refresh = Instant::now();
            }
            while let Some(action) = tray.poll() {
                last_tray_refresh = Instant::now() - Duration::from_secs(1);
                match handle_tray_action(action, updates, activity) {
                    TrayControl::Resume => {
                        gate.resume();
                        activity.paused = false;
                        if !authenticating
                            && !native_dialog
                            && snapshot.as_ref().is_some_and(|s| s.mode == Mode::Collapsed)
                        {
                            helper.script("window.__overexile?.setMode('game')".into())?;
                        }
                        dirty = true;
                    }
                    TrayControl::ResetOpacity => {
                        helper.script("window.__overexile?.resetOpacity()".into())?
                    }
                    TrayControl::Pause => {
                        gate.pause();
                        activity.paused = true;
                        dirty = true;
                    }
                    TrayControl::Quit(end) => {
                        let _ = helper.send(json!({"cmd":"show","visible":false}));
                        return Ok(end);
                    }
                    TrayControl::None => {}
                }
            }
        }
        if let Some(end) = updates.restart(false, activity) {
            let _ = helper.send(json!({"cmd":"show","visible":false}));
            return Ok(end);
        }
        let game_focused = target_focus;
        let target_focus = target_focus || options.preview || !options.focus_only;
        let desired = gate.update(
            frame.live_timestamp(),
            present,
            frame.screen_open(),
            target_focus,
            focus && visible,
            locked,
        );
        let (guide_script, matching_panel) = guide_presentation.synchronize(
            frame.game_panel,
            frame
                .tree_opening
                .filter(|_| desired && !authenticating && !native_dialog),
            snapshot.as_ref(),
            last_snapshot,
            Instant::now(),
        );
        if let Some(script) = guide_script {
            if !matching_panel {
                helper.regions(&BrowserRegions::default())?;
                helper.send(json!({"cmd":"ready","ready":false}))?;
                last_layout = None;
                ready = false;
            }
            helper.send(json!({"cmd":"script","latest":"game-panel","script":script}))?;
        }
        let snapshot_age = last_snapshot.elapsed();
        if desired
            && matching_panel
            && !authenticating
            && !native_dialog
            && site_layout.request_refresh(snapshot_age)
        {
            helper.script("window.__overexile?.refreshLayout()".into())?;
        }
        let page_ready = matching_panel
            && site_layout.established()
            && geometry_ack
            && last_snapshot >= configured_at
            && site_layout.heartbeat_fresh(snapshot_age, ready && visible && desired)
            && snapshot
                .as_ref()
                .is_some_and(|s| overlay::viewport_matches(s, dimensions));
        if page_ready != ready {
            helper.send(json!({"cmd":"ready","ready":page_ready}))?;
            ready = page_ready;
            dirty = true;
        }
        if visible != desired {
            if !desired {
                if let Some(script) =
                    planning.invalidate(snapshot.as_ref().and_then(|s| s.camera_sync))
                {
                    helper.script(script)?;
                }
                helper.clear_projection()?;
                helper.regions(&BrowserRegions::default())?;
                focus = false;
                native_focus = false;
            } else {
                helper.send(json!({"cmd":"ready","ready":ready}))?;
            }
            helper.send(json!({"cmd":"show","visible":desired}))?;
            visible = desired;
            last_layout = None;
            dirty = true;
        }
        let dims = snapshot
            .as_ref()
            .and_then(|s| s.viewport)
            .map(|v| (v[0], v[1]))
            .filter(|(w, h)| w.is_finite() && h.is_finite() && *w > 0. && *h > 0.)
            .unwrap_or(dimensions);
        let layout = snapshot
            .as_ref()
            .filter(|_| visible && ready && !authenticating)
            .map(|s| {
                let guide_frame = s
                    .guide_frame
                    .filter(|_| s.mode == Mode::Guide)
                    .and_then(|r| r.clipped(dims.0, dims.1));
                BrowserRegions {
                    input: s.regions(dims.0, dims.1),
                    visual: s.panel_regions(dims.0, dims.1),
                    panel_opacities: s.panel_opacities.clone(),
                    projection_opacity: Some(s.projection_opacity),
                    mode: Some(s.mode),
                    revision: s.revision,
                    guide_frame,
                    guide_colors: s.guide_colors.filter(|_| guide_frame.is_some()),
                    guide_cutouts: if s.mode == Mode::Guide {
                        frame.guide_cutouts_at(dims.0, dims.1)
                    } else {
                        Vec::new()
                    },
                    guide_editing: guide_frame.is_some() && s.guide_editing,
                    guide_buttons: s.guide_buttons,
                }
            })
            .unwrap_or_default();
        if last_layout.as_ref() != Some(&layout) {
            helper.regions(&layout)?;
            last_layout = Some(layout);
            dirty = true;
        }
        let wanted_hotkey = !authenticating
            && !native_dialog
            && helper.shortcut_lock.is_some()
            && !locked
            && search_shortcut_active(
                visible,
                ready,
                snapshot.as_ref().map(|s| s.mode),
                game_focused,
                native_focus && visible,
            );
        if wanted_hotkey != search_hotkey_enabled {
            helper.send(json!({"cmd":"hotkey-enabled","enabled":wanted_hotkey}))?;
            search_hotkey_enabled = wanted_hotkey;
        }
        if ready && !authenticating && !native_dialog && snapshot.is_some() {
            let present = game == Game::Poe2 && warm_target.is_some();
            if character_game_present != Some(present) {
                helper.script(format!(
                    "window.__overexile?.setCharacterGamePresent({present})"
                ))?;
                character_game_present = Some(present);
            }
            let offer = updates.toolbar_offer(activity);
            if last_update_offer.as_ref() != Some(&offer) {
                helper.script(update_button_script(offer.as_ref()))?;
                last_update_offer = Some(offer);
            }
        }
        planning.set_guide_state(&guide_sync, snapshot.as_ref());
        planning.set_camera_hidden(releases.hides_passives(frame));
        let commands = planning.tick(
            snapshot.as_ref(),
            selection.as_ref(),
            trees.active.graph.as_deref(),
            frame,
            dims,
            visible && ready && !authenticating && !native_dialog,
            dirty,
        );
        for command in commands {
            if debug_motion {
                if let HostCommand::Projection {
                    projection,
                    generation,
                    ..
                } = &command
                {
                    if !projection.is_null() {
                        submitted.insert(*generation, frame.captured_at);
                    } else {
                        submitted.clear();
                    }
                    while submitted.len() > 256 {
                        let _ = submitted.pop_first();
                    }
                }
            }
            helper.planning_command(command)?;
        }
        if debug_motion && last_present_log.elapsed() >= Duration::from_secs(5) {
            if presented_count > 0 {
                let n = f64::from(presented_count);
                eprintln!("Presented newest projection: {:.1} Hz · age {:.1} ms avg / {:.1} ms max · render {:.1} ms",
                    n/last_present_log.elapsed().as_secs_f64(),presented_total.as_secs_f64()*1000./n,
                    presented_max.as_secs_f64()*1000.,render_total/n);
            }
            last_present_log = Instant::now();
            presented_count = 0;
            presented_total = Duration::ZERO;
            presented_max = Duration::ZERO;
            render_total = 0.;
        }
        let next_status = if let Some(panel) = frame.game_panel {
            panel.status()
        } else if let Some(text) = planning.status() {
            text
        } else if !frame.tree {
            "Waiting for Passives, Inventory or Skills"
        } else if snapshot.as_ref().is_some_and(|s| s.mode == Mode::Collapsed) {
            "Overlay hidden · Show OverExile to restore"
        } else if selection.is_none() {
            "Waiting for the current planner build"
        } else if snapshot.as_ref().is_some_and(|s| s.mode == Mode::Planner) {
            "Full website planner"
        } else if trees.active.graph.as_ref().is_none_or(|g| {
            selection
                .as_ref()
                .is_some_and(|s| s.tree_version != g.tree_version)
        }) {
            "Tree version not supported"
        } else if !frame.surface.can_project() {
            "Passive tree open · highlights paused by occlusion"
        } else if frame.registration.is_none() {
            "Aligning visible tree…"
        } else if snapshot
            .as_ref()
            .is_some_and(|s| s.mode == Mode::Game && s.node_power_loading)
        {
            "Node power · calculating…"
        } else if snapshot
            .as_ref()
            .is_some_and(|s| s.mode == Mode::Game && s.node_power)
            && !planning.mapped()
        {
            "Aligning live Node power…"
        } else if snapshot.as_ref().is_some_and(|s| s.mode == Mode::Planning) && !planning.mapped()
        {
            "Matching live planner rendering…"
        } else if snapshot.as_ref().is_some_and(|s| s.mode == Mode::Planning) {
            "Planning · click game nodes"
        } else if snapshot.as_ref().is_some_and(|s| s.node_power) {
            "Actual allocation · Node power"
        } else if guide_sync.current {
            GuideSync::STATUS
        } else {
            "Actual allocation · differences only"
        };
        if next_status != status {
            helper.status(next_status)?;
            status = next_status.to_owned();
        }
        let state = format!(
            "game={} tree={} focused={} overlay={} page={} registration={} ascendancy_nodes={} mode={:?} panel={:?} guide={:?} power={} scoring={} build={}",
            frame.target.is_some(),
            frame.tree,
            game_focused,
            visible,
            ready,
            frame.registration.is_some(),
            frame.ascendancy.as_ref().map_or(0, |w|w.nodes.len()),
            snapshot.as_ref().map(|s| s.mode),
            frame.game_panel.map(|p| p.kind),
            snapshot.as_ref().and_then(|s| s.game_panel),
            snapshot.as_ref().and_then(|s|s.node_power_key.as_deref()).filter(|s|!s.is_empty()).unwrap_or("off"),
            snapshot.as_ref().is_some_and(|s|s.node_power_loading),
            selection
                .as_ref()
                .map(|s| s.nodes.len())
                .unwrap_or_default()
        );
        if log != state {
            eprintln!("{state}");
            log = state;
        }
        if let Some(exit) = helper.child.try_wait()? {
            if !exit.success() {
                bail!("KDE overlay host exited: {exit}");
            }
            return Ok(SessionEnd::Quit);
        }
        // A newly captured camera frame wakes the controller immediately.
        // Keep the short timeout for independent website IPC and visibility
        // events, but don't add a polling delay to every motion update.
        wait_for_frame(&frames, Duration::from_millis(if visible { 3 } else { 20 }));
    }
}
