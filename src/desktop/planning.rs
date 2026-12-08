//! Direct planning and live site-pixel projection. All edits are routed
//! through the embedded site's own visible tree interaction, never the game.
use super::camera::{self, Camera};
use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::Deserialize;
use serde_json::json;

const MAX_SITE_IMAGE: usize = 6 * 1024 * 1024;
const MAX_TARGETS: usize = 1800;
const MAX_EDIT_TIME: Duration = Duration::from_secs(12);
const MAX_CAMERA_SYNC_TIME: Duration = Duration::from_millis(4700);
const MAX_CAMERA_MOVES: u8 = 3;

#[derive(Clone, Debug, Deserialize)]
struct CanvasCapture {
    revision: u64,
    frame_id: u64,
    width: u32,
    height: u32,
    rect: Rect,
    stage_rect: Rect,
    #[serde(default)]
    blocked_rects: Vec<Rect>,
    #[serde(default)]
    unchanged: bool,
    #[serde(default)]
    data_url: String,
    #[serde(default)]
    power_data_url: Option<String>,
}
#[derive(Clone)]
struct SiteMap {
    revision: u64,
    frame_id: u64,
    rect: Rect,
    stage: Rect,
    blocked: Vec<Rect>,
    image: Arc<image::RgbImage>,
    registration: Registration,
    power_layer: bool,
}
impl SiteMap {
    fn camera(&self) -> Option<Camera> {
        Camera::from_registration(self.registration, self.rect, self.image.dimensions())
    }
    fn site_point(&self, node: &WorldNode) -> (f64, f64) {
        let p = self.registration.position(node.x, node.y);
        (
            self.rect.x + p.0 * self.rect.width / f64::from(self.image.width()),
            self.rect.y + p.1 * self.rect.height / f64::from(self.image.height()),
        )
    }
    fn can_click(&self, node: &WorldNode) -> bool {
        let (x, y) = self.site_point(node);
        x > self.stage.x + 8.
            && y > self.stage.y + 8.
            && x < self.stage.x + self.stage.width - 8.
            && y < self.stage.y + self.stage.height - 8.
            && !self.blocked.iter().any(|r| r.contains(x, y))
            && vision::tree_image_node_visible(&self.image, &self.registration, node)
    }
}

#[derive(Clone, Debug, serde::Serialize)]
struct Target {
    id: u32,
    x: f64,
    y: f64,
    r: f64,
}
#[derive(Clone)]
struct PendingEdit {
    id: u32,
    revision: u64,
    requested: Instant,
    pans: u8,
    was_allocated: bool,
}
enum Request {
    Capture {
        power: bool,
        effect_only: bool,
        camera_only: bool,
        sync_id: Option<u64>,
    },
    AlignCamera {
        id: u64,
        predicted: Camera,
    },
    ConfirmCamera {
        id: u64,
        zoom_error: f64,
        pan_error: f64,
    },
    Pan,
    Zoom,
    Edit {
        node: u32,
        was_allocated: bool,
    },
}
impl Request {
    fn sync_id(&self) -> Option<u64> {
        match self {
            Self::Capture { sync_id, .. } => *sync_id,
            Self::AlignCamera { id, .. } | Self::ConfirmCamera { id, .. } => Some(*id),
            _ => None,
        }
    }
}
struct CameraSync {
    id: u64,
    started: Instant,
    moves: u8,
    finished: bool,
}
struct RegistrationJob {
    receiver: mpsc::Receiver<(u64, u64, Option<SiteMap>)>,
    camera_only: bool,
    sync_id: Option<u64>,
    discard: bool,
    keep_seed: bool,
}
pub(super) enum HostCommand {
    Eval(u64, String),
    Script(String),
    SiteImage(u64, String),
    Projection {
        projection: Value,
        revision: u64,
        generation: u64,
    },
}
pub(super) struct PlanningState {
    revision: Option<u64>,
    world: Arc<Vec<WorldNode>>,
    map: Option<SiteMap>,
    // A geometry-only prior survives mode changes. It is never painted
    // or trusted until the current site bitmap registers against it.
    site_prior: Option<Camera>,
    warm_capture_attempted: bool,
    camera_sync: Option<CameraSync>,
    rejected_camera_sync: Option<u64>,
    register: Option<RegistrationJob>,
    failed_capture: Option<(u64, u64)>,
    zoom_attempts: u8,
    pending: Option<PendingEdit>,
    request: Option<(u64, Request, Instant)>,
    sequence: u64,
    generation: u64,
    last_target_generation: u64,
    last_targets: Vec<Target>,
    last_capture: Instant,
    next_capture: Instant,
    last_render: Instant,
    rendered_signature: Option<(u64, u64, i64, i64, i64, u64, i64, i64)>,
    rendered_panels: Vec<Rect>,
    status: Option<(String, Instant)>,
    awaiting: Option<(u32, bool, Instant)>,
    outbox: Vec<HostCommand>,
}
impl PlanningState {
    pub(super) fn new(world: Arc<Vec<WorldNode>>) -> Self {
        let now = Instant::now();
        Self {
            revision: None,
            world,
            map: None,
            site_prior: None,
            warm_capture_attempted: false,
            camera_sync: None,
            rejected_camera_sync: None,
            register: None,
            failed_capture: None,
            zoom_attempts: 0,
            pending: None,
            request: None,
            sequence: 0,
            generation: 0,
            last_target_generation: 0,
            last_targets: Vec::new(),
            last_capture: now - Duration::from_secs(5),
            next_capture: now,
            last_render: now - Duration::from_secs(5),
            rendered_signature: None,
            rendered_panels: Vec::new(),
            status: None,
            awaiting: None,
            outbox: Vec::new(),
        }
    }
    pub(super) fn reset(&mut self) {
        self.reset_state(false);
    }
    fn reset_state(&mut self, keep_seed: bool) {
        self.revision = None;
        self.map = None;
        self.site_prior = None;
        self.warm_capture_attempted = false;
        self.camera_sync = None;
        // A detached registration can take several seconds. Keep one
        // worker slot until it finishes, even after its image is obsolete.
        // A resize/navigation never retains that old registration seed.
        if let Some(job) = self.register.as_mut() {
            if !job.discard {
                job.keep_seed = keep_seed;
            } else if !keep_seed {
                job.keep_seed = false;
            }
            job.discard = true;
        }
        self.failed_capture = None;
        self.zoom_attempts = 0;
        self.pending = None;
        self.request = None;
        self.rendered_signature = None;
        self.rendered_panels.clear();
        self.last_targets.clear();
        self.awaiting = None;
        self.outbox.clear();
        self.last_capture = Instant::now() - Duration::from_secs(5);
        self.next_capture = Instant::now();
    }
    fn reset_presentation(&mut self) {
        // A mode/metric/layout revision invalidates image ownership and
        // all pending IPC. Keep only a camera search seed in this document.
        let prior = self.site_prior;
        let warmed = self.warm_capture_attempted;
        let sync = self.camera_sync.take();
        self.reset_state(true);
        self.site_prior = prior;
        self.warm_capture_attempted = warmed;
        self.camera_sync = sync;
    }
    fn drop_stale_camera_work(&mut self) {
        let active = self
            .camera_sync
            .as_ref()
            .filter(|s| !s.finished)
            .map(|s| s.id);
        if self
            .request
            .as_ref()
            .and_then(|(_, kind, _)| kind.sync_id())
            .is_some_and(|id| Some(id) != active)
        {
            self.request = None;
            self.next_capture = Instant::now();
        }
        if let Some(job) = self
            .register
            .as_mut()
            .filter(|job| job.sync_id.is_some_and(|id| Some(id) != active))
        {
            if !job.discard {
                job.keep_seed = true;
            }
            job.discard = true;
        }
    }
    fn cancel_camera_request(&mut self, reported: Option<u64>) -> Option<String> {
        let id = reported.or_else(|| self.camera_sync.as_ref().map(|s| s.id))?;
        self.camera_sync = None;
        self.drop_stale_camera_work();
        if self.rejected_camera_sync == Some(id) {
            return None;
        }
        self.rejected_camera_sync = Some(id);
        Some(format!("window.__overexile?.finishCameraSync({id})"))
    }
    /// Native invalidations are also browser request cancellations. The
    /// same snapshot may arrive again before the release script executes;
    /// never re-adopt its canceled ID.
    pub(super) fn invalidate(&mut self, reported: Option<u64>) -> Option<String> {
        let cancel = self.cancel_camera_request(reported);
        self.reset();
        cancel
    }
    fn inform(&mut self, text: &str) {
        self.status = Some((text.to_owned(), Instant::now() + Duration::from_secs(3)));
    }
    pub(super) fn status(&self) -> Option<&str> {
        self.status
            .as_ref()
            .filter(|(_, until)| Instant::now() < *until)
            .map(|(s, _)| s.as_str())
    }
    pub(super) fn mapped(&self) -> bool {
        self.map.is_some()
    }
    fn evaluation(&mut self, kind: Request, script: String) -> HostCommand {
        self.sequence = self.sequence.wrapping_add(1).max(1);
        self.request = Some((self.sequence, kind, Instant::now()));
        HostCommand::Eval(self.sequence, script)
    }
    fn capture_camera(&mut self, power: bool, now: Instant, sync_id: Option<u64>) -> HostCommand {
        // One geometry capture uses a smaller image and does not upload a
        // second full renderer frame to the native projection surface.
        self.warm_capture_attempted = true;
        self.next_capture = now + Duration::from_millis(500);
        self.evaluation(
            Request::Capture {
                power,
                effect_only: false,
                camera_only: true,
                sync_id,
            },
            "window.__overexile?.captureTree(1600,0,false) ?? null".into(),
        )
    }
    fn finish_camera_fallback(&mut self, commands: &mut Vec<HostCommand>, reason: &str) {
        if let Some(sync) = self.camera_sync.as_mut().filter(|s| !s.finished) {
            sync.finished = true;
            commands.push(HostCommand::Script(format!(
                "window.__overexile?.finishCameraSync({})",
                sync.id
            )));
            if std::env::var_os("OVEREXILE_DEBUG_SURFACE").is_some() {
                eprintln!("Mode camera handoff ended without a verified match: {reason}");
            }
        }
        self.drop_stale_camera_work();
    }
    fn tick_camera_sync(
        &mut self,
        snapshot: &Snapshot,
        guide_valid: bool,
        frame: &FrameUpdate,
        dims: (f64, f64),
        now: Instant,
        commands: &mut Vec<HostCommand>,
    ) {
        let Some(sync) = self.camera_sync.as_ref().filter(|s| !s.finished) else {
            return;
        };
        let id = sync.id;
        let elapsed = sync.started.elapsed();
        let moves = sync.moves;
        if elapsed >= MAX_CAMERA_SYNC_TIME {
            self.finish_camera_fallback(commands, "time limit");
            return;
        }
        let target = frame
            .registration
            .filter(|_| {
                frame.tree
                    && !frame.locked
                    && frame.captured_at.elapsed() <= Duration::from_millis(500)
            })
            .and_then(|r| {
                Camera::from_registration(
                    r,
                    Rect {
                        x: 0.,
                        y: 0.,
                        width: dims.0,
                        height: dims.1,
                    },
                    frame.size,
                )
            });
        if !guide_valid || target.is_none() || snapshot.node_power_loading {
            if elapsed >= Duration::from_millis(450) {
                self.finish_camera_fallback(commands, "no current camera or calculation");
            }
            return;
        }
        let target = target.unwrap();
        if self.request.is_some() || self.register.is_some() {
            return;
        }
        let revision = snapshot.revision.unwrap_or(0);
        if let Some(map) = self.map.as_ref().filter(|m| m.revision == revision) {
            if let Some(current) = map.camera() {
                let frame_id = map.frame_id;
                let (zoom_error, pan_error) = current.error(target, map.stage);
                if current.matches(target, map.stage) {
                    // The bridge must confirm the current canvas fingerprint
                    // before releasing a held planner. A stale image is a seed
                    // only, even when its measured camera equals the game.
                    commands.push(self.evaluation(Request::ConfirmCamera{id,zoom_error,pan_error},
                        format!("window.__overexile?.finishCameraSync({id},{revision},{frame_id}) ?? false")));
                    return;
                }
                if moves >= MAX_CAMERA_MOVES {
                    self.finish_camera_fallback(commands, "nearest supported site camera");
                    return;
                }
                if let Some(plan) = camera::alignment_move(current, target, map.stage, &map.blocked)
                {
                    let anchor = serde_json::to_string(&plan.anchor).unwrap_or_default();
                    let pan = serde_json::to_string(&plan.pan).unwrap_or_default();
                    if let Some(sync) = self.camera_sync.as_mut() {
                        sync.moves += 1;
                    }
                    let delta = plan.delta;
                    if std::env::var_os("OVEREXILE_DEBUG_SURFACE").is_some() {
                        eprintln!(
                            "Aligning planner camera: zoom error {:.2}% · offset {:.1}px · move {}",
                            zoom_error * 100.,
                            pan_error,
                            moves + 1
                        );
                    }
                    commands.push(self.evaluation(Request::AlignCamera{id,predicted:plan.predicted},
                        format!("window.__overexile?.alignCamera({delta},{anchor},{pan},{revision},{frame_id},{id}) ?? false")));
                    // Comparison remains tied to the current game frame.
                    // A source image may not survive an unverified page move.
                    self.map = None;
                    self.rendered_signature = None;
                    return;
                }
                self.finish_camera_fallback(commands, "site tree controls unavailable");
                return;
            }
        }
        self.map = None;
        if now >= self.next_capture {
            commands.push(self.capture_camera(snapshot.node_power, now, Some(id)));
        }
    }
    pub(super) fn queue_click(
        &mut self,
        id: u32,
        x: f64,
        y: f64,
        revision: u64,
        frame_generation: u64,
        snapshot: Option<&Snapshot>,
        frame: &FrameUpdate,
        dims: (f64, f64),
        selection: Option<&BuildSelection>,
    ) {
        let Some(s) = snapshot else {
            return;
        };
        if s.mode != Mode::Planning
            || s.revision != Some(revision)
            || self.revision != Some(revision)
            || frame.registration.is_none()
            || frame.captured_at.elapsed() > Duration::from_millis(250)
            || self.pending.is_some()
            || self.awaiting.is_some()
            || (frame_generation > self.last_target_generation
                || self.last_target_generation - frame_generation > 2)
            || frame.size.0 == 0
            || frame.size.1 == 0
        {
            return;
        }
        let Some(t) = self.last_targets.iter().find(|t| t.id == id) else {
            return;
        };
        if (x - t.x).hypot(y - t.y) > t.r + 2. {
            return;
        }
        let Some(current) = frame.nodes.iter().find(|n| n.id == id) else {
            return;
        };
        let p = (
            current.x * dims.0 / f64::from(frame.size.0),
            current.y * dims.1 / f64::from(frame.size.1),
        );
        if (x - p.0).hypot(y - p.1) > t.r + 4. {
            return;
        }
        let Some(build) = selection else {
            return;
        };
        self.pending = Some(PendingEdit {
            id,
            revision,
            requested: Instant::now(),
            pans: 0,
            was_allocated: build.nodes.contains(&id),
        });
        self.inform("Planning selected node…");
    }
    pub(super) fn on_evaluation(&mut self, id: u64, value: Value) {
        let Some((expected, kind, started)) = self.request.take() else {
            return;
        };
        if id != expected {
            self.request = Some((expected, kind, started));
            return;
        }
        let value = if let Some(raw) = value.as_str() {
            serde_json::from_str(raw).unwrap_or(value)
        } else {
            value
        };
        match kind {
            Request::Capture {
                power,
                effect_only,
                camera_only,
                sync_id,
            } => {
                if sync_id.is_some_and(|id| {
                    !self
                        .camera_sync
                        .as_ref()
                        .is_some_and(|s| s.id == id && !s.finished)
                }) {
                    return;
                }
                self.last_capture = Instant::now();
                let capture = match serde_json::from_value::<CanvasCapture>(value) {
                    Ok(capture) => capture,
                    Err(error) => {
                        if effect_only {
                            self.map = None;
                            self.rendered_signature = None;
                        }
                        if std::env::var_os("OVEREXILE_DEBUG_SURFACE").is_some() {
                            eprintln!("Planner capture not ready: {error}");
                        }
                        self.next_capture = Instant::now() + Duration::from_millis(650);
                        return;
                    }
                };
                if Some(capture.revision) != self.revision
                    || capture.width < 64
                    || capture.height < 64
                    || capture.width > 2048
                    || capture.height > 2048
                    || capture.data_url.len() > MAX_SITE_IMAGE
                    || capture.power_data_url.as_ref().is_some_and(|p| {
                        p.len() > MAX_SITE_IMAGE
                            || p.len() + capture.data_url.len() > 7 * 1024 * 1024
                    })
                    || capture.blocked_rects.len() > 96
                {
                    if std::env::var_os("OVEREXILE_DEBUG_SURFACE").is_some() {
                        eprintln!("Planner capture rejected: revision or dimensions");
                    }
                    return;
                }
                if capture.unchanged {
                    // A small response is accepted only for the exact
                    // image and geometry already verified by this host.
                    if let Some(map) = self.map.as_mut().filter(|map| {
                        map.revision == capture.revision
                            && map.frame_id == capture.frame_id
                            && map.image.dimensions() == (capture.width, capture.height)
                            && map.rect == capture.rect
                            && map.stage == capture.stage_rect
                            && capture.data_url.is_empty()
                            && map.power_layer == effect_only
                    }) {
                        map.blocked = capture.blocked_rects;
                    } else {
                        self.map = None;
                        self.next_capture = Instant::now();
                    }
                    return;
                }
                let Some(raw) = capture.data_url.strip_prefix("data:image/png;base64,") else {
                    return;
                };
                let Ok(bytes) = STANDARD.decode(raw) else {
                    return;
                };
                if bytes.len() > MAX_SITE_IMAGE {
                    return;
                }
                let source_url = if camera_only {
                    None
                } else if effect_only {
                    let Some(effect) = capture
                        .power_data_url
                        .as_ref()
                        .filter(|url| url.starts_with("data:image/png;base64,"))
                    else {
                        self.map = None;
                        self.rendered_signature = None;
                        self.next_capture = Instant::now() + Duration::from_millis(650);
                        return;
                    };
                    Some(effect.clone())
                } else {
                    Some(capture.data_url.clone())
                };
                if std::env::var_os("OVEREXILE_DEBUG_SURFACE").is_some() {
                    eprintln!(
                        "Captured live planner bitmap {}x{} ({} bytes)",
                        capture.width,
                        capture.height,
                        bytes.len()
                    );
                }
                if let Some(source_url) = source_url {
                    self.outbox
                        .push(HostCommand::SiteImage(capture.frame_id, source_url));
                }
                let world = self.world.clone();
                let prior = self
                    .site_prior
                    .and_then(|c| c.registration_for(capture.rect, (capture.width, capture.height)))
                    .or_else(|| {
                        self.map
                            .as_ref()
                            .filter(|m| m.image.dimensions() == (capture.width, capture.height))
                            .map(|m| m.registration)
                    });
                let (tx, rx) = mpsc::channel();
                self.register = Some(RegistrationJob {
                    receiver: rx,
                    camera_only,
                    sync_id,
                    discard: false,
                    keep_seed: false,
                });
                thread::spawn(move || {
                    let map = (|| {
                        let mut reader = image::ImageReader::with_format(
                            std::io::Cursor::new(bytes),
                            image::ImageFormat::Png,
                        );
                        let mut limits = image::Limits::default();
                        limits.max_image_width = Some(2048);
                        limits.max_image_height = Some(2048);
                        limits.max_alloc = Some(32 * 1024 * 1024);
                        reader.limits(limits);
                        let rgba = reader.decode().ok()?.to_rgba8();
                        if rgba.dimensions() != (capture.width, capture.height) {
                            return None;
                        }
                        let rgb =
                            image::RgbImage::from_fn(capture.width, capture.height, |x, y| {
                                let p = rgba.get_pixel(x, y).0;
                                let a = u16::from(p[3]);
                                image::Rgb([
                                    ((u16::from(p[0]) * a + 8 * (255 - a)) / 255) as u8,
                                    ((u16::from(p[1]) * a + 9 * (255 - a)) / 255) as u8,
                                    ((u16::from(p[2]) * a + 17 * (255 - a)) / 255) as u8,
                                ])
                            });
                        let image = Arc::new(rgb);
                        let registration = if power {
                            vision::register_power_image(&image, &world, prior.as_ref())?
                        } else {
                            vision::register_tree_image(&image, &world, prior.as_ref())?
                        };
                        Some(SiteMap {
                            revision: capture.revision,
                            frame_id: capture.frame_id,
                            rect: capture.rect,
                            stage: capture.stage_rect,
                            blocked: capture.blocked_rects,
                            image,
                            registration,
                            power_layer: effect_only,
                        })
                    })();
                    if map.is_none() && std::env::var_os("OVEREXILE_DEBUG_SURFACE").is_some() {
                        eprintln!("Planner canvas geometry did not register");
                    }
                    let _ = tx.send((capture.revision, capture.frame_id, map));
                });
            }
            Request::AlignCamera { id, predicted } => {
                if self
                    .camera_sync
                    .as_ref()
                    .is_some_and(|c| c.id == id && !c.finished)
                {
                    if value.as_bool() == Some(true) {
                        self.site_prior = Some(predicted);
                    }
                    // Never treat the prediction as a completed registration.
                    // Even a rejected gesture may mean the site camera moved.
                    self.map = None;
                    self.rendered_signature = None;
                    self.next_capture = Instant::now() + Duration::from_millis(120);
                }
            }
            Request::ConfirmCamera {
                id,
                zoom_error,
                pan_error,
            } => {
                if let Some(sync) = self
                    .camera_sync
                    .as_mut()
                    .filter(|s| s.id == id && !s.finished)
                {
                    if value.as_bool() == Some(true) {
                        sync.finished = true;
                        if std::env::var_os("OVEREXILE_DEBUG_SURFACE").is_some() {
                            eprintln!(
                                "Mode camera aligned: zoom error {:.2}% · offset {:.1}px · {:.0}ms",
                                zoom_error * 100.,
                                pan_error,
                                sync.started.elapsed().as_secs_f64() * 1000.
                            );
                        }
                    } else {
                        self.map = None;
                        self.rendered_signature = None;
                        self.next_capture = Instant::now();
                    }
                }
            }
            Request::Zoom => {
                self.failed_capture = None;
                self.map = None;
                self.next_capture = Instant::now() + Duration::from_millis(250);
                if value.as_bool() != Some(true) {
                    self.next_capture = Instant::now() + Duration::from_secs(2);
                }
            }
            Request::Pan => {
                self.map = None;
                self.next_capture = Instant::now() + Duration::from_millis(150);
                if value.as_bool() != Some(true) {
                    self.pending = None;
                    self.inform("Planner could not navigate to this node");
                }
            }
            Request::Edit {
                node,
                was_allocated,
            } => {
                self.pending = None;
                self.map = None;
                self.next_capture = Instant::now() + Duration::from_millis(350);
                if value.as_bool() == Some(true) {
                    self.awaiting =
                        Some((node, was_allocated, Instant::now() + Duration::from_secs(3)));
                    self.inform("Updating Solved Exile build…");
                } else {
                    self.inform("Planner edit was not accepted");
                }
            }
        }
    }
    pub(super) fn tick(
        &mut self,
        snapshot: Option<&Snapshot>,
        selection: Option<&BuildSelection>,
        graph: Option<&TreeGraph>,
        frame: &FrameUpdate,
        dims: (f64, f64),
        ready: bool,
        frame_dirty: bool,
    ) -> Vec<HostCommand> {
        let mut commands = std::mem::take(&mut self.outbox);
        let now = Instant::now();
        if !ready || !frame.tree || frame.locked {
            if let Some(script) = self.cancel_camera_request(snapshot.and_then(|s| s.camera_sync)) {
                commands.push(HostCommand::Script(script));
            }
        }
        let Some(s) = snapshot.filter(|s| s.transparent() && s.revision.is_some() && ready) else {
            if self.revision.is_some() || self.rendered_signature.is_some() {
                self.reset_presentation();
                commands.push(HostCommand::Projection {
                    projection: Value::Null,
                    revision: 0,
                    generation: self.generation,
                });
                commands.push(HostCommand::Script(
                    "window.__overexile?.setPlanTargets([])".into(),
                ));
            }
            return commands;
        };
        let revision = s.revision.unwrap();
        if self.revision != Some(revision) {
            let awaited = self.awaiting.take();
            self.reset_presentation();
            self.awaiting = awaited;
            self.revision = Some(revision);
            // The first frame of a new mode/metric can request its source
            // immediately; reset's clock sample is slightly later than now.
            self.next_capture = now;
        }
        match s.camera_sync {
            Some(id) if self.rejected_camera_sync == Some(id) => {
                self.camera_sync = None;
            }
            Some(id) if self.camera_sync.as_ref().is_none_or(|sync| sync.id != id) => {
                self.camera_sync = Some(CameraSync {
                    id,
                    started: now,
                    moves: 0,
                    finished: false,
                });
                self.failed_capture = None;
            }
            None => self.camera_sync = None,
            _ => {}
        }
        self.drop_stale_camera_work();
        if let Some((id, was, until)) = self.awaiting {
            if selection.is_some_and(|b| b.nodes.contains(&id) != was) {
                self.awaiting = None;
                self.inform("Solved Exile build updated");
            } else if now >= until {
                self.awaiting = None;
                self.inform("Node unavailable under current planner rules");
            }
        }
        if let Some(job) = self.register.as_ref() {
            match job.receiver.try_recv() {
                Ok((capture_revision, frame_id, map)) => {
                    let job = self.register.take().unwrap();
                    if job.discard || capture_revision != revision {
                        // An obsolete frame is never painted or used to
                        // recover a camera. A same-document registration
                        // may still provide a checked search seed.
                        if job.keep_seed {
                            if let Some(seed) = map.as_ref().and_then(SiteMap::camera) {
                                self.site_prior = Some(seed);
                                self.warm_capture_attempted = true;
                            }
                        }
                        self.next_capture = now;
                    } else if let Some(m) = map.filter(|m| m.revision == revision) {
                        self.failed_capture = None;
                        self.zoom_attempts = 0;
                        if std::env::var_os("OVEREXILE_DEBUG_SURFACE").is_some() {
                            eprintln!(
                                "Live planner canvas registered at {:.5} scale, confidence {:.3}.",
                                m.registration.scale, m.registration.confidence
                            );
                        }
                        self.map = Some(m);
                        self.site_prior = self.map.as_ref().and_then(SiteMap::camera);
                        self.warm_capture_attempted = true;
                        self.rendered_signature = None;
                    } else {
                        // Camera-only work must not trigger ordinary Node
                        // power auto-zoom, especially after cancellation.
                        if !job.camera_only {
                            self.failed_capture = Some((capture_revision, frame_id));
                        }
                        self.next_capture = Instant::now() + Duration::from_millis(500);
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.register = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if self
            .request
            .as_ref()
            .is_some_and(|(_, _, started)| started.elapsed() > Duration::from_secs(8))
        {
            self.request = None;
            self.pending = None;
            self.inform("Planner request timed out");
        }
        if self.pending.as_ref().is_some_and(|p| {
            p.requested.elapsed() > MAX_EDIT_TIME
                || p.revision != revision
                || s.mode != Mode::Planning
        }) {
            self.pending = None;
            self.inform("Planning selection expired");
        }
        // Ordinary Actual allocation needs no planner bitmap. Only the
        // site's real Node power visualization and Planning need a mapped
        // canvas. Do not use an in-progress scoring frame.
        let capture_needed = !s.node_power_loading
            && (s.mode == Mode::Planning || (s.mode == Mode::Game && s.node_power));
        if s.camera_sync.is_some() {
            let guide_valid = selection
                .zip(graph)
                .is_some_and(|(sel, g)| build::native_guide(sel, g).is_ok());
            self.tick_camera_sync(s, guide_valid, frame, dims, now, &mut commands);
        } else if capture_needed && self.request.is_none() && self.register.is_none() {
            if self.map.is_none()
                && self.zoom_attempts < 4
                && self.failed_capture.is_some_and(|(rev, _)| rev == revision)
            {
                let (_, frame_id) = self.failed_capture.take().unwrap();
                self.zoom_attempts += 1;
                commands.push(self.evaluation(
                    Request::Zoom,
                    format!("window.__overexile?.zoomTree(-180,{revision},{frame_id}) ?? false"),
                ));
            } else if let (Some(p), Some(m)) = (self.pending.as_ref(), self.map.as_ref()) {
                if let Some(node) = self.world.iter().find(|n| n.id == p.id) {
                    let (x, y) = m.site_point(node);
                    if m.can_click(node) {
                        let id = p.id;
                        let was = p.was_allocated;
                        let frame_id = m.frame_id;
                        commands.push(self.evaluation(Request::Edit{node:id,was_allocated:was},
                            format!("window.__overexile?.planAt({x},{y},{revision},{frame_id}) ?? false")));
                    } else if p.pans < 3 {
                        let dx = (m.stage.x + m.stage.width * 0.50 - x)
                            .clamp(-m.stage.width * 0.65, m.stage.width * 0.65);
                        let dy = (m.stage.y + m.stage.height * 0.55 - y)
                            .clamp(-m.stage.height * 0.65, m.stage.height * 0.65);
                        let frame_id = m.frame_id;
                        if let Some(edit) = self.pending.as_mut() {
                            edit.pans += 1;
                        }
                        commands.push(self.evaluation(Request::Pan,format!("window.__overexile?.panTree({dx},{dy},{revision},{frame_id}) ?? false")));
                    } else {
                        self.pending = None;
                        self.inform("Could not confidently find this planner node");
                    }
                } else {
                    self.pending = None;
                }
            } else if now >= self.next_capture
                && (self.map.is_none()
                    || self.last_capture.elapsed() > Duration::from_secs(3)
                    || (s.mode == Mode::Game
                        && s.node_power
                        && self.map.as_ref().is_some_and(|m| !m.power_layer)))
            {
                // The capture is the actual site's rendered canvas and the
                // bitmap is kept by the JS adapter for aligned projection.
                let known = self.map.as_ref().map(|m| m.frame_id).unwrap_or(0);
                let power = s.node_power;
                let effect_only = s.mode == Mode::Game && power;
                commands.push(self.evaluation(
                    Request::Capture {
                        power,
                        effect_only,
                        camera_only: false,
                        sync_id: None,
                    },
                    format!("window.__overexile?.captureTree(1920,{known},{power}) ?? null"),
                ));
                self.next_capture =
                    now + Duration::from_millis(if self.zoom_attempts >= 4 { 2200 } else { 500 });
            }
        } else if !capture_needed
            && s.mode == Mode::Game
            && !s.node_power_loading
            && !self.warm_capture_attempted
            && self.site_prior.is_none()
            && self.world.len() >= 15
            && selection
                .zip(graph)
                .is_some_and(|(sel, g)| build::native_guide(sel, g).is_ok())
            && frame.tree
            && frame.registration.is_some()
            && self.request.is_none()
            && self.register.is_none()
            && now >= self.next_capture
        {
            // Pre-register the hidden site once so the first Planning
            // switch can use a verified camera instead of a global search.
            commands.push(self.capture_camera(false, now, None));
        }

        let generation = self.generation.wrapping_add(1).max(1);
        let (Some(sel), Some(graph), Some(reg)) = (selection, graph, frame.registration.as_ref())
        else {
            if self.rendered_signature.is_some() {
                self.rendered_signature = None;
                self.last_targets.clear();
                commands.push(HostCommand::Projection {
                    projection: Value::Null,
                    revision,
                    generation,
                });
                commands.push(HostCommand::Script(format!(
                    "window.__overexile?.setPlanTargets([],{revision},{generation})"
                )));
                self.generation = generation;
            }
            return commands;
        };
        if !frame.tree
            || frame.captured_at.elapsed() > overlay::FRAME_TTL
            || frame.size.0 == 0
            || frame.size.1 == 0
            || build::native_guide(sel, graph).is_err()
        {
            if self.rendered_signature.is_some() {
                self.rendered_signature = None;
                self.last_targets.clear();
                self.generation = generation;
                commands.push(HostCommand::Projection {
                    projection: Value::Null,
                    revision,
                    generation,
                });
                commands.push(HostCommand::Script(format!(
                    "window.__overexile?.setPlanTargets([],{revision},{generation})"
                )));
            }
            return commands;
        }
        let sx = dims.0 / f64::from(frame.size.0);
        let sy = dims.1 / f64::from(frame.size.1);
        let frame_id = self.map.as_ref().map(|m| m.frame_id).unwrap_or(0);
        // Ignore sub-pixel stationary camera jitter. Movement and changed
        // evidence generate a fresh single-frame projection, never append.
        let evidence = frame.nodes.iter().fold(0u64, |a, n| {
            a.wrapping_add(u64::from(n.id).wrapping_mul(match n.allocation {
                Allocation::Allocated => 3,
                Allocation::Unallocated => 5,
                Allocation::Unknown => 7,
            }))
        });
        let (clip_left, clip_right) = frame.surface.bounds(dims.0);
        let signature = (
            revision,
            frame_id,
            (reg.scale * sx * 100000.).round() as i64,
            (reg.tx * sx * 2.).round() as i64,
            (reg.ty * sy * 2.).round() as i64,
            evidence,
            (clip_left * 2.).round() as i64,
            (clip_right * 2.).round() as i64,
        );
        // A visual-only crop (such as a website tooltip) can change
        // without a new site renderer revision or game camera. Reclip
        // the registered projection immediately, not at the next refresh.
        let panels = s.panel_regions(dims.0, dims.1);
        let changed = self.rendered_signature != Some(signature) || self.rendered_panels != panels;
        if (frame_dirty || changed || self.last_render.elapsed() > Duration::from_millis(350))
            && (changed || self.last_render.elapsed() > Duration::from_millis(350))
        {
            self.generation = generation;
            let projection = make_projection(frame, sel, graph, s, dims, self.map.as_ref());
            commands.push(HostCommand::Projection {
                projection,
                revision,
                generation,
            });
            self.last_render = now;
            self.rendered_signature = Some(signature);
            self.rendered_panels = panels;
            if s.mode == Mode::Planning {
                self.last_targets = make_targets(frame, graph, s, dims);
                self.last_target_generation = generation;
                let targets =
                    serde_json::to_string(&self.last_targets).unwrap_or_else(|_| "[]".into());
                commands.push(HostCommand::Script(format!(
                    "window.__overexile?.setPlanTargets({targets},{revision},{generation})"
                )));
            } else if !self.last_targets.is_empty() {
                self.last_targets.clear();
                commands.push(HostCommand::Script(format!(
                    "window.__overexile?.setPlanTargets([],{revision},{generation})"
                )));
            }
        }
        commands
    }
}

fn make_targets(
    frame: &FrameUpdate,
    graph: &TreeGraph,
    snapshot: &Snapshot,
    dims: (f64, f64),
) -> Vec<Target> {
    let Some(reg) = frame.registration.as_ref() else {
        return Vec::new();
    };
    if frame.size.0 == 0 || frame.size.1 == 0 {
        return Vec::new();
    }
    let sx = dims.0 / f64::from(frame.size.0);
    let sy = dims.1 / f64::from(frame.size.1);
    let panels = snapshot.panel_regions(dims.0, dims.1);
    let radius = (reg.scale * sx * 36.).clamp(6., 16.);
    let mut unique: HashMap<(i64, i64), Option<Target>> = HashMap::new();
    for node in &frame.nodes {
        if !graph.nodes.get(&node.id).is_some_and(|n| n.is_playable()) {
            continue;
        }
        let (x, y) = (node.x * sx, node.y * sy);
        if x < 0. || y < 0. || x >= dims.0 || y >= dims.1 || panels.iter().any(|r| r.contains(x, y))
        {
            continue;
        }
        let key = ((x * 2.).round() as i64, (y * 2.).round() as i64);
        // Two public node IDs at one displayed position are not a safe
        // unique click target; refuse both, rather than toggling the wrong one.
        unique
            .entry(key)
            .and_modify(|v| *v = None)
            .or_insert(Some(Target {
                id: node.id,
                x,
                y,
                r: radius,
            }));
    }
    let mut targets: Vec<_> = unique.into_values().flatten().collect();
    targets.sort_by_key(|t| t.id);
    targets.truncate(MAX_TARGETS);
    targets
}

#[derive(Clone)]
struct ProjectionNode {
    id: u32,
    x: f64,
    y: f64,
    r: f64,
    kind: &'static str,
    color: &'static str,
    desired: bool,
}

const MISSING_STYLE: (&str, &str) = ("missing", "#00e5ff");
const INCORRECT_STYLE: (&str, &str) = ("incorrect", "#ff3545");
const COMPLETED_STYLE: (&str, &str) = ("completed", "#68b8c4");

#[derive(Clone, Copy)]
struct ComparedNode {
    id: u32,
    x: f64,
    y: f64,
    r: f64,
    planned: bool,
    allocation: Allocation,
}

fn edge_points(
    edge: &build::TreeEdge,
    graph: &TreeGraph,
    reg: &Registration,
    sx: f64,
    sy: f64,
    a: (f64, f64),
    b: (f64, f64),
) -> Vec<[f64; 2]> {
    if let Some((cx, cy)) = edge.center {
        if let (Some(na), Some(nb)) = (graph.nodes.get(&edge.from), graph.nodes.get(&edge.to)) {
            let angle = (na.y - cy).atan2(na.x - cx);
            let end = (nb.y - cy).atan2(nb.x - cx);
            let turn = (end - angle + std::f64::consts::PI).rem_euclid(2. * std::f64::consts::PI)
                - std::f64::consts::PI;
            let world_r = (na.x - cx).hypot(na.y - cy);
            return (0..=10)
                .map(|i| {
                    let t = angle + turn * f64::from(i) / 10.;
                    let p = reg.position(cx + world_r * t.cos(), cy + world_r * t.sin());
                    [p.0 * sx, p.1 * sy]
                })
                .collect();
        }
    }
    vec![[a.0, a.1], [b.0, b.1]]
}

/// Actual allocation is a comparison, not a second painted copy of the
/// build. Retain matching nodes only as endpoints of differing connections.
/// Unknown, occluded and ambiguous allocations never assert a difference.
fn make_difference_projection(
    frame: &FrameUpdate,
    selection: &BuildSelection,
    graph: &TreeGraph,
    snapshot: &Snapshot,
    dims: (f64, f64),
    reg: &Registration,
) -> Value {
    if frame.size.0 == 0 || frame.size.1 == 0 {
        return Value::Null;
    }
    let planned: HashSet<_> = selection.nodes.iter().copied().collect();
    let sx = dims.0 / f64::from(frame.size.0);
    let sy = dims.1 / f64::from(frame.size.1);
    let panels = snapshot.panel_regions(dims.0, dims.1);
    let radius = (reg.scale * sx * 53.).clamp(7., 28.);
    let mut unique = HashMap::<(i64, i64), Option<ComparedNode>>::new();
    for visible in &frame.nodes {
        let Some(node) = graph.nodes.get(&visible.id).filter(|n| n.is_playable()) else {
            continue;
        };
        let (x, y) = (visible.x * sx, visible.y * sy);
        if !x.is_finite()
            || !y.is_finite()
            || x < 0.
            || y < 0.
            || x >= dims.0
            || y >= dims.1
            || panels.iter().any(|r| r.contains(x, y))
        {
            continue;
        }
        let candidate = ComparedNode {
            id: visible.id,
            x,
            y,
            r: radius
                * if node.is_notable || node.is_keystone {
                    1.5
                } else {
                    1.
                },
            planned: planned.contains(&visible.id),
            allocation: visible.allocation,
        };
        let key = ((x * 2.).round() as i64, (y * 2.).round() as i64);
        unique
            .entry(key)
            .and_modify(|existing| {
                if existing.is_some_and(|old| {
                    old.id != candidate.id || old.allocation != candidate.allocation
                }) {
                    *existing = None;
                }
            })
            .or_insert(Some(candidate));
    }
    let points: BTreeMap<_, _> = unique
        .into_values()
        .flatten()
        .filter(|n| n.allocation != Allocation::Unknown)
        .map(|n| (n.id, n))
        .collect();
    let nodes: Vec<_> = points
        .values()
        .filter_map(|n| {
            let (kind, color) = match (n.planned, n.allocation) {
                (true, Allocation::Unallocated) => MISSING_STYLE,
                (false, Allocation::Allocated) => INCORRECT_STYLE,
                (true, Allocation::Allocated) if snapshot.show_allocated => COMPLETED_STYLE,
                _ => return None,
            };
            Some(json!({"x":n.x,"y":n.y,"r":n.r,"kind":kind,"color":color}))
        })
        .collect();
    let paths: Vec<_> = graph
        .edges
        .iter()
        .filter_map(|edge| {
            let (a, b) = (points.get(&edge.from)?, points.get(&edge.to)?);
            let (kind, color) = if a.planned
                && b.planned
                && (a.allocation == Allocation::Unallocated
                    || b.allocation == Allocation::Unallocated)
            {
                MISSING_STYLE
            } else if a.allocation == Allocation::Allocated
                && b.allocation == Allocation::Allocated
                && (!a.planned || !b.planned)
            {
                INCORRECT_STYLE
            } else if snapshot.show_allocated
                && a.planned
                && b.planned
                && a.allocation == Allocation::Allocated
                && b.allocation == Allocation::Allocated
            {
                COMPLETED_STYLE
            } else {
                return None;
            };
            Some(
                json!({"points":edge_points(edge,graph,reg,sx,sy,(a.x,a.y),(b.x,b.y)),
            "width":(reg.scale*sx*24.).clamp(4.,14.),"kind":kind,"color":color}),
            )
        })
        .collect();
    json!({"matrix":[1.,0.,0.,1.,0.,0.],"source_rect":Rect{x:0.,y:0.,width:dims.0,height:dims.1},
        "frame_id":null,"nodes":nodes,"paths":paths})
}

fn site_matrix(map: &SiteMap, game: &Registration, sx: f64, sy: f64) -> [f64; 6] {
    let ax = map.rect.width / f64::from(map.image.width());
    let ay = map.rect.height / f64::from(map.image.height());
    let kx = game.scale * sx / (map.registration.scale * ax);
    let ky = game.scale * sy / (map.registration.scale * ay);
    [
        kx,
        0.,
        0.,
        ky,
        game.tx * sx - kx * (map.rect.x + map.registration.tx * ax),
        game.ty * sy - ky * (map.rect.y + map.registration.ty * ay),
    ]
}

fn attach_power_layer(
    projection: &mut Value,
    frame: &FrameUpdate,
    graph: &TreeGraph,
    snapshot: &Snapshot,
    dims: (f64, f64),
    site: &SiteMap,
    reg: &Registration,
) {
    if !snapshot.node_power
        || snapshot.node_power_loading
        || !site.power_layer
        || snapshot.revision != Some(site.revision)
        || frame.size.0 == 0
        || frame.size.1 == 0
    {
        return;
    }
    let sx = dims.0 / f64::from(frame.size.0);
    let sy = dims.1 / f64::from(frame.size.1);
    let panels = snapshot.panel_regions(dims.0, dims.1);
    // The site effect is an alpha-only renderer capture. Labels have a
    // fixed footprint in source pixels, so allow their full footprint above
    // each verified in-game icon after applying the registered camera.
    let pixel_x = reg.scale * sx / site.registration.scale;
    let pixel_y = reg.scale * sy / site.registration.scale;
    if !pixel_x.is_finite() || !pixel_y.is_finite() || pixel_x <= 0. || pixel_y <= 0. {
        return;
    }
    let half_width = (36. * pixel_x).clamp(12., 180.);
    let above = (28. * pixel_y).clamp(10., 120.);
    let below = (12. * pixel_y).clamp(6., 60.);
    let clips: Vec<_> = frame
        .nodes
        .iter()
        .filter(|n| graph.nodes.get(&n.id).is_some_and(|n| n.is_playable()))
        .filter_map(|n| {
            if !frame
                .surface
                .content_position(n.x, n.y, frame.size.0, frame.size.1)
            {
                return None;
            }
            let (x, y) = (n.x * sx, n.y * sy);
            if panels.iter().any(|r| r.contains(x, y)) {
                return None;
            }
            Rect {
                x: x - half_width,
                y: y - above,
                width: 2. * half_width,
                height: above + below,
            }
            .clipped(dims.0, dims.1)
        })
        .take(4096)
        .collect();
    if clips.is_empty() {
        return;
    }
    projection["frame_id"] = json!(site.frame_id);
    projection["matrix"] = json!(site_matrix(site, reg, sx, sy));
    projection["source_rect"] = json!(site.rect);
    projection["power_layer"] = Value::Bool(true);
    projection["power_clip"] = json!(clips);
}

fn make_projection(
    frame: &FrameUpdate,
    selection: &BuildSelection,
    graph: &TreeGraph,
    snapshot: &Snapshot,
    dims: (f64, f64),
    site: Option<&SiteMap>,
) -> Value {
    let Some(reg) = frame.registration.as_ref() else {
        return Value::Null;
    };
    let (left, right) = frame.surface.bounds(dims.0);
    let clip = Rect {
        x: left,
        y: 0.,
        width: right - left,
        height: dims.1,
    };
    if snapshot.mode == Mode::Game {
        let mut comparison =
            make_difference_projection(frame, selection, graph, snapshot, dims, reg);
        if let Some(site) = site {
            attach_power_layer(&mut comparison, frame, graph, snapshot, dims, site, reg);
        }
        return comparison;
    }
    let plan: HashSet<_> = selection.nodes.iter().copied().collect();
    let search: HashSet<_> = if selection.search_ids.is_empty() {
        selection
            .search_query
            .as_deref()
            .map(|q| graph.search_nodes(q))
            .unwrap_or_default()
            .into_iter()
            .collect()
    } else {
        selection.search_ids.iter().copied().collect()
    };
    let selected: HashSet<_> = selection.selected_ids.iter().copied().collect();
    let sets: HashMap<_, _> = selection
        .weapon_sets
        .iter()
        .map(|s| (s.id, s.set))
        .collect();
    let sx = dims.0 / f64::from(frame.size.0);
    let sy = dims.1 / f64::from(frame.size.1);
    let panels = snapshot.panel_regions(dims.0, dims.1);
    let radius = (reg.scale * sx * 53.).clamp(7., 28.);
    let mut nodes = Vec::new();
    let mut seen = HashSet::new();
    for n in &frame.nodes {
        let Some(node) = graph.nodes.get(&n.id).filter(|n| n.is_playable()) else {
            continue;
        };
        let desired = plan.contains(&n.id);
        // Planning reflects the desired site build, regardless of which
        // points the live character has already allocated. Actual mode
        // has its own exclusive, two-color difference renderer.
        let (kind, mut color) = if desired {
            ("site", "#d3bf86")
        } else if search.contains(&n.id) || selected.contains(&n.id) {
            ("site", "#60dcf0")
        } else {
            continue;
        };
        if desired {
            match sets.get(&n.id) {
                Some(1) => color = "#df9557",
                Some(2) => color = "#b18cdd",
                _ => {}
            }
        }
        let (x, y) = (n.x * sx, n.y * sy);
        if panels.iter().any(|r| r.contains(x, y)) {
            continue;
        }
        if !seen.insert(((x * 2.).round() as i64, (y * 2.).round() as i64)) {
            continue;
        }
        let r = radius
            * if node.is_notable || node.is_keystone {
                1.5
            } else {
                1.
            };
        nodes.push(ProjectionNode {
            id: n.id,
            x,
            y,
            r,
            kind,
            color,
            desired,
        });
    }
    let by_id: HashMap<_, _> = nodes.iter().map(|n| (n.id, n)).collect();
    let mut paths = Vec::new();
    for edge in &graph.edges {
        let (Some(a), Some(b)) = (by_id.get(&edge.from), by_id.get(&edge.to)) else {
            continue;
        };
        if !(a.desired && b.desired) {
            continue;
        }
        let kind = "site";
        let color = a.color;
        let points = edge_points(edge, graph, reg, sx, sy, (a.x, a.y), (b.x, b.y));
        paths.push(json!({"points":points,"width":(reg.scale*sx*24.).clamp(4.,14.),"kind":kind,"color":color}));
    }
    let (matrix, rect, frame_id) = if let Some(m) = site {
        (site_matrix(m, reg, sx, sy), m.rect, Some(m.frame_id))
    } else {
        (
            [1., 0., 0., 1., 0., 0.],
            Rect {
                x: 0.,
                y: 0.,
                width: dims.0,
                height: dims.1,
            },
            None,
        )
    };
    json!({
        "matrix":matrix,"source_rect":rect,"frame_id":frame_id,"clip":clip,
        "nodes":nodes.iter().map(|n|json!({"x":n.x,"y":n.y,"r":n.r,"kind":n.kind,"color":n.color})).collect::<Vec<_>>(),
        "paths":paths
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires a private local game capture, matching public graph, and owned guide"]
    fn real_guide_missing_node_has_cyan_connection() {
        let graph = TreeGraph::from_pinned_json(
            &fs::read_to_string(std::env::var("OVEREXILE_COMPARE_GRAPH").unwrap()).unwrap(),
        )
        .unwrap();
        let raw = image::open(std::env::var("OVEREXILE_COMPARE_IMAGE").unwrap())
            .unwrap()
            .into_rgb8();
        let sample = if raw.width() >= 1920 && raw.height() >= 1000 {
            2
        } else {
            1
        };
        let image =
            image::RgbImage::from_fn(raw.width() / sample, raw.height() / sample, |x, y| {
                *raw.get_pixel(x * sample, y * sample)
            });
        let guide: Value = serde_json::from_str(
            &fs::read_to_string(std::env::var("OVEREXILE_COMPARE_GUIDE").unwrap()).unwrap(),
        )
        .unwrap();
        let passive_ids: HashSet<_> = guide["passives"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|p| p["id"].as_str())
            .collect();
        let ids: Vec<_> = graph
            .nodes
            .values()
            .filter(|n| {
                n.passive_id
                    .as_deref()
                    .is_some_and(|id| passive_ids.contains(id))
            })
            .map(|n| n.id)
            .collect();
        let selection:BuildSelection=serde_json::from_value(json!({"id":"fixture","name":"Real guide fixture","tree_version":graph.tree_version,"nodes":ids})).unwrap();
        let world = graph
            .nodes
            .values()
            .filter(|n| n.ascendancy.is_none() && n.is_playable())
            .map(|n| WorldNode {
                id: n.id,
                x: n.x,
                y: n.y,
                neighbors: n.neighbors.clone(),
            })
            .collect::<Vec<_>>();
        let edges = graph
            .edges
            .iter()
            .map(|e| WorldEdge {
                from: e.from,
                to: e.to,
                center: e.center,
            })
            .collect::<Vec<_>>();
        let reg = vision::register(&image, &world, None).expect("real game registration");
        let nodes = vision::visible_nodes_with_edges(&image, &world, &edges, &reg);
        let missing: u32 = std::env::var("OVEREXILE_COMPARE_MISSING_ID")
            .unwrap()
            .parse()
            .unwrap();
        let node = *nodes
            .iter()
            .find(|n| n.id == missing)
            .expect("expected guide node visible in real game");
        assert_eq!(node.allocation, Allocation::Unallocated);
        let dims = (f64::from(raw.width()), f64::from(raw.height()));
        let frame = FrameUpdate {
            target: None,
            tree: true,
            captured_at: Instant::now(),
            size: image.dimensions(),
            surface: TreeSurface::default(),
            registration: Some(reg),
            nodes,
            locked: false,
        };
        let snapshot = Snapshot {
            mode: Mode::Game,
            tree: true,
            interactive: false,
            show_allocated: false,
            node_power: false,
            node_power_loading: false,
            node_power_key: None,
            camera_sync: None,
            rects: vec![],
            panel_rects: vec![],
            build: None,
            viewport: Some([dims.0, dims.1]),
            revision: Some(1),
        };
        let projection = make_projection(&frame, &selection, &graph, &snapshot, dims, None);
        let point = [node.x * f64::from(sample), node.y * f64::from(sample)];
        let is_target = |v: &Value| {
            v["x"].as_f64().is_some_and(|x| (x - point[0]).abs() < 0.1)
                && v["y"].as_f64().is_some_and(|y| (y - point[1]).abs() < 0.1)
        };
        assert!(projection["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| is_target(v) && v["color"] == "#00e5ff"));
        assert!(projection["paths"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["color"] == "#00e5ff"
                && v["points"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|p| p[0].as_f64().is_some_and(|x| (x - point[0]).abs() < 1.)
                        && p[1].as_f64().is_some_and(|y| (y - point[1]).abs() < 1.))));
        eprintln!(
            "Verified missing guide node {missing} and cyan path at ({:.1},{:.1}) game pixels",
            point[0], point[1]
        );
    }
    #[test]
    fn actual_allocation_projects_only_confirmed_cyan_and_red_differences() {
        let graph = TreeGraph::from_json(
            r#"{
            "tree":"Default","nodes":{
              "1":{"id":"one","name":"One","x":100,"y":100,"out":[2,4,9]},
              "2":{"id":"two","name":"Two","x":200,"y":100,"out":[3]},
              "3":{"id":"three","name":"Three","x":300,"y":100,"out":[6]},
              "4":{"id":"four","name":"Four","x":100,"y":200,"out":[5,7]},
              "5":{"id":"five","name":"Five","x":200,"y":200},
              "6":{"id":"six","name":"Six","x":300,"y":200,"out":[8]},
              "7":{"id":"seven","name":"Seven","x":100,"y":300},
              "8":{"id":"eight","name":"Eight","x":200,"y":300},
              "9":{"id":"nine","name":"Nine","x":300,"y":300}
            }}"#,
        )
        .unwrap();
        let selection: BuildSelection = serde_json::from_value(json!({
            "id":"fixture","name":"Fixture","tree_version":5,"nodes":[1,2,3,6,9],
            "search_ids":[7],"selected_ids":[8]
        }))
        .unwrap();
        let frame = FrameUpdate {
            target: None,
            tree: true,
            captured_at: Instant::now(),
            size: (800, 600),
            surface: TreeSurface::default(),
            registration: Some(Registration {
                scale: 1.,
                tx: 0.,
                ty: 0.,
                confidence: 1.,
            }),
            nodes: graph
                .nodes
                .values()
                .map(|n| VisibleNode {
                    id: n.id,
                    x: n.x,
                    y: n.y,
                    allocation: match n.id {
                        1 | 4 | 5 | 9 => Allocation::Allocated,
                        2 | 3 | 7 => Allocation::Unallocated,
                        _ => Allocation::Unknown,
                    },
                })
                .collect(),
            locked: false,
        };
        let snapshot = Snapshot {
            mode: Mode::Game,
            tree: true,
            interactive: false,
            show_allocated: false,
            node_power: false,
            node_power_loading: false,
            node_power_key: None,
            camera_sync: None,
            rects: vec![],
            panel_rects: vec![],
            build: None,
            viewport: Some([800., 600.]),
            revision: Some(1),
        };
        let p = make_projection(&frame, &selection, &graph, &snapshot, (800., 600.), None);
        let nodes = p["nodes"].as_array().unwrap();
        let paths = p["paths"].as_array().unwrap();
        assert_eq!(
            nodes.len(),
            4,
            "only two missing and two extra nodes: {nodes:?}"
        );
        assert!(nodes
            .iter()
            .filter(|n| n["kind"] == "missing")
            .all(|n| n["color"] == "#00e5ff" && n["y"] == 100.));
        assert_eq!(nodes.iter().filter(|n| n["kind"] == "missing").count(), 2);
        assert_eq!(nodes.iter().filter(|n| n["kind"] == "incorrect").count(), 2);
        assert!(nodes
            .iter()
            .filter(|n| n["kind"] == "incorrect")
            .all(|n| n["color"] == "#ff3545" && n["y"] == 200.));
        assert_eq!(
            paths.len(),
            4,
            "include links from a mismatch to its matching allocated neighbor: {paths:?}"
        );
        assert_eq!(paths.iter().filter(|p| p["color"] == "#00e5ff").count(), 2);
        assert_eq!(paths.iter().filter(|p| p["color"] == "#ff3545").count(), 2);
        assert!(
            paths
                .iter()
                .any(|p| p["color"] == "#00e5ff"
                    && p["points"] == json!([[100., 100.], [200., 100.]]))
        );
        assert!(
            paths
                .iter()
                .any(|p| p["color"] == "#ff3545"
                    && p["points"] == json!([[100., 100.], [100., 200.]]))
        );
        assert!(
            p["frame_id"].is_null(),
            "comparison must not carry the website's matching-node bitmap"
        );
        let mut exact = frame.clone();
        for node in &mut exact.nodes {
            if node.allocation != Allocation::Unknown {
                node.allocation = if selection.nodes.contains(&node.id) {
                    Allocation::Allocated
                } else {
                    Allocation::Unallocated
                };
            }
        }
        let matched = make_projection(&exact, &selection, &graph, &snapshot, (800., 600.), None);
        assert!(matched["nodes"].as_array().unwrap().is_empty());
        assert!(matched["paths"].as_array().unwrap().is_empty());
        let mut show_allocated = snapshot.clone();
        show_allocated.show_allocated = true;
        let shown = make_projection(
            &frame,
            &selection,
            &graph,
            &show_allocated,
            (800., 600.),
            None,
        );
        let shown_nodes = shown["nodes"].as_array().unwrap();
        let shown_paths = shown["paths"].as_array().unwrap();
        assert_eq!(shown_nodes.len(), 6);
        assert_eq!(
            shown_nodes
                .iter()
                .filter(|n| n["kind"] == "completed" && n["color"] == "#68b8c4")
                .count(),
            2
        );
        assert_eq!(
            shown_nodes
                .iter()
                .filter(|n| n["kind"] == "missing")
                .count(),
            2
        );
        assert_eq!(
            shown_nodes
                .iter()
                .filter(|n| n["kind"] == "incorrect")
                .count(),
            2
        );
        assert_eq!(shown_paths.len(), 5);
        assert!(shown_paths.iter().any(
            |p| p["kind"] == "completed" && p["points"] == json!([[100., 100.], [300., 300.]])
        ));
        show_allocated.show_allocated = false;
        assert_eq!(
            make_projection(
                &frame,
                &selection,
                &graph,
                &show_allocated,
                (800., 600.),
                None
            ),
            p
        );
        let mut planner_snapshot = snapshot.clone();
        planner_snapshot.mode = Mode::Planning;
        let planner = make_projection(
            &frame,
            &selection,
            &graph,
            &planner_snapshot,
            (800., 600.),
            None,
        );
        let planned_nodes = planner["nodes"].as_array().unwrap();
        assert_eq!(planned_nodes.len(),7,"Planning displays the complete plan and exposed site highlights, not extra game allocations");
        assert!(planned_nodes.iter().all(|n| n["kind"] == "site"));
        assert!(planner["paths"]
            .as_array()
            .unwrap()
            .iter()
            .all(|p| p["kind"] == "site"));

        // The optional power layer adds the actual transparent site image
        // without recoloring or restoring matching allocation nodes.
        let site = SiteMap {
            revision: 1,
            frame_id: 88,
            rect: Rect {
                x: 0.,
                y: 0.,
                width: 800.,
                height: 600.,
            },
            stage: Rect {
                x: 0.,
                y: 0.,
                width: 800.,
                height: 600.,
            },
            blocked: vec![],
            image: Arc::new(image::RgbImage::new(640, 360)),
            registration: Registration {
                scale: 0.5,
                tx: 20.,
                ty: 30.,
                confidence: 1.,
            },
            power_layer: true,
        };
        let mut powered = snapshot.clone();
        powered.node_power = true;
        powered.node_power_key = Some("dps:fixture".into());
        let power = make_projection(
            &frame,
            &selection,
            &graph,
            &powered,
            (800., 600.),
            Some(&site),
        );
        assert_eq!(power["power_layer"], true);
        assert_eq!(power["frame_id"], 88);
        assert_eq!(power["nodes"], p["nodes"]);
        assert_eq!(power["paths"], p["paths"]);
        assert!(!power["power_clip"].as_array().unwrap().is_empty());
        let matrix = site_matrix(&site, frame.registration.as_ref().unwrap(), 1., 1.);
        let (x, y) = site.site_point(&WorldNode {
            id: 2,
            x: 200.,
            y: 100.,
            neighbors: vec![],
        });
        assert!(
            (matrix[0] * x + matrix[4] - 200.).abs() < 1e-6
                && (matrix[3] * y + matrix[5] - 100.).abs() < 1e-6
        );
        let mut switched = powered.clone();
        switched.node_power_key = Some("defence:fixture".into());
        switched.revision = Some(2);
        assert_eq!(
            make_projection(
                &frame,
                &selection,
                &graph,
                &switched,
                (800., 600.),
                Some(&site)
            ),
            p,
            "a changed power mode must not use the previous renderer frame"
        );
        powered.node_power_loading = true;
        assert_eq!(
            make_projection(
                &frame,
                &selection,
                &graph,
                &powered,
                (800., 600.),
                Some(&site)
            ),
            p
        );
        powered.node_power_loading = false;
        powered.node_power = false;
        assert_eq!(
            make_projection(
                &frame,
                &selection,
                &graph,
                &powered,
                (800., 600.),
                Some(&site)
            ),
            p
        );
        let mut state = PlanningState::new(Arc::new(vec![]));
        let ordinary = state.tick(
            Some(&snapshot),
            Some(&selection),
            Some(&graph),
            &frame,
            (800., 600.),
            true,
            true,
        );
        assert!(!ordinary.iter().any(|c| matches!(c, HostCommand::Eval(..))));
        powered.node_power = true;
        powered.revision = Some(2);
        let with_power = state.tick(
            Some(&powered),
            Some(&selection),
            Some(&graph),
            &frame,
            (800., 600.),
            true,
            true,
        );
        assert!(with_power.iter().any(|c|matches!(c,HostCommand::Eval(_,script) if script.contains("captureTree(1920,0,true)"))));
    }

    #[test]
    fn visual_only_panels_reclip_the_current_projection_without_registration() {
        let graph = TreeGraph::from_json(
            r#"{"tree":"Default","nodes":{"1":{"id":"one","name":"One","x":100,"y":100,"out":[2]},"2":{"id":"two","name":"Two","x":200,"y":100}}}"#,
        )
        .unwrap();
        let selection: BuildSelection = serde_json::from_value(json!({
            "id":"fixture","name":"Fixture","tree_version":5,"nodes":[1,2]
        }))
        .unwrap();
        let registration = Registration {
            scale: 1.,
            tx: 0.,
            ty: 0.,
            confidence: 1.,
        };
        let frame = FrameUpdate {
            target: None,
            tree: true,
            captured_at: Instant::now(),
            size: (800, 600),
            surface: TreeSurface::default(),
            registration: Some(registration),
            nodes: vec![
                VisibleNode {
                    id: 1,
                    x: 100.,
                    y: 100.,
                    allocation: Allocation::Allocated,
                },
                VisibleNode {
                    id: 2,
                    x: 200.,
                    y: 100.,
                    allocation: Allocation::Unallocated,
                },
            ],
            locked: false,
        };
        let mut snapshot: Snapshot = serde_json::from_value(json!({
            "mode":"game","tree":true,"revision":11,"node_power":true,
            "rects":[{"x":0,"y":0,"width":800,"height":40}],
            "panel_rects":[{"x":0,"y":0,"width":800,"height":40}],
            "viewport":[800,600]
        }))
        .unwrap();
        let area = Rect {
            x: 0.,
            y: 0.,
            width: 800.,
            height: 600.,
        };
        let mut state = PlanningState::new(Arc::new(vec![]));
        state.revision = snapshot.revision;
        state.last_capture = Instant::now();
        state.map = Some(SiteMap {
            revision: 11,
            frame_id: 88,
            rect: area,
            stage: area,
            blocked: vec![],
            image: Arc::new(image::RgbImage::new(800, 600)),
            registration,
            power_layer: true,
        });
        let mut project = |s: &Snapshot| {
            let commands = state.tick(
                Some(s),
                Some(&selection),
                Some(&graph),
                &frame,
                (800., 600.),
                true,
                false,
            );
            assert!(
                !commands.iter().any(|c| matches!(c, HostCommand::Eval(..))),
                "tooltip layout must not recapture the registered power frame"
            );
            assert_eq!(state.map.as_ref().unwrap().frame_id, 88);
            state.last_render = Instant::now();
            commands.into_iter().find_map(|c| match c {
                HostCommand::Projection { projection, .. } => Some(projection),
                _ => None,
            })
        };
        let ordinary = project(&snapshot).expect("initial comparison");
        assert_eq!(ordinary["nodes"].as_array().unwrap().len(), 1);
        assert_eq!(ordinary["frame_id"], 88);
        assert!(
            project(&snapshot).is_none(),
            "stationary frames are coalesced"
        );
        snapshot.panel_rects.push(Rect {
            x: 180.,
            y: 40.,
            width: 100.,
            height: 80.,
        });
        let hovered = project(&snapshot).expect("immediate tooltip reclip");
        assert!(hovered["nodes"].as_array().unwrap().is_empty());
        assert_eq!(hovered["frame_id"], 88);
        snapshot.panel_rects.pop();
        assert_eq!(
            project(&snapshot).unwrap(),
            ordinary,
            "hover-out restores the exposed comparison"
        );
    }

    #[test]
    fn collapsed_mode_clears_native_projection_and_planning_targets() {
        let mut state = PlanningState::new(Arc::new(vec![]));
        state.revision = Some(1);
        state.last_targets.push(Target {
            id: 1,
            x: 50.,
            y: 50.,
            r: 10.,
        });
        state.rendered_signature = Some((1, 0, 1, 1, 1, 1, 0, 0));
        let snapshot = Snapshot {
            mode: Mode::Collapsed,
            tree: false,
            interactive: false,
            show_allocated: false,
            node_power: false,
            node_power_loading: false,
            node_power_key: None,
            camera_sync: None,
            rects: vec![],
            panel_rects: vec![],
            build: None,
            viewport: Some([800., 600.]),
            revision: Some(2),
        };
        let commands = state.tick(
            Some(&snapshot),
            None,
            None,
            &FrameUpdate::absent(false),
            (800., 600.),
            true,
            true,
        );
        assert!(commands.iter().any(|c| matches!(
            c,
            HostCommand::Projection {
                projection: Value::Null,
                ..
            }
        )));
        assert!(state.revision.is_none() && state.last_targets.is_empty());
    }

    #[test]
    fn explicit_mode_switch_aligns_site_camera_without_delaying_game_differences() {
        let graph = TreeGraph::from_json(
            r#"{"tree":"Default","nodes":{"1":{"id":"one","name":"One","x":100,"y":100}}}"#,
        )
        .unwrap();
        let selection: BuildSelection = serde_json::from_value(
            json!({"id":"fixture","name":"Fixture","tree_version":5,"nodes":[1]}),
        )
        .unwrap();
        let game = Registration {
            scale: 0.2,
            tx: 300.,
            ty: 200.,
            confidence: 1.,
        };
        let frame = FrameUpdate {
            target: None,
            tree: true,
            captured_at: Instant::now(),
            size: (800, 600),
            surface: TreeSurface::default(),
            registration: Some(game),
            nodes: vec![VisibleNode {
                id: 1,
                x: 320.,
                y: 220.,
                allocation: Allocation::Unallocated,
            }],
            locked: false,
        };
        let snapshot: Snapshot =
            serde_json::from_value(json!({"mode":"game","tree":true,"revision":1,
            "viewport":[800,600],"camera_sync":91}))
            .unwrap();
        let area = Rect {
            x: 0.,
            y: 0.,
            width: 800.,
            height: 600.,
        };
        let map = SiteMap {
            revision: 1,
            frame_id: 7,
            rect: area,
            stage: area,
            blocked: vec![],
            image: Arc::new(image::RgbImage::new(800, 600)),
            registration: Registration {
                scale: 0.1,
                tx: 100.,
                ty: 200.,
                confidence: 0.9,
            },
            power_layer: false,
        };
        let mut state = PlanningState::new(Arc::new(vec![]));
        state.revision = Some(1);
        state.map = Some(map.clone());
        let commands = state.tick(
            Some(&snapshot),
            Some(&selection),
            Some(&graph),
            &frame,
            (800., 600.),
            true,
            true,
        );
        assert!(commands
            .iter()
            .any(|c| matches!(c,HostCommand::Eval(_,script) if script.contains("alignCamera("))));
        assert!(commands.iter().any(|c| matches!(c,HostCommand::Projection{projection,..}
            if projection["nodes"].as_array().is_some_and(|nodes| nodes.iter().any(|n| n["kind"]=="missing" && n["x"]==320.)))));
        assert_eq!(frame.registration.unwrap().tx, game.tx);
        let id = commands
            .iter()
            .find_map(|c| match c {
                HostCommand::Eval(id, script) if script.contains("alignCamera(") => Some(*id),
                _ => None,
            })
            .unwrap();
        assert!(
            state.map.is_none(),
            "a requested site movement must invalidate its image"
        );
        state.on_evaluation(id, Value::Bool(true));
        assert!(
            state.map.is_none(),
            "a successful gesture is not verified geometry"
        );
        assert!(
            state.site_prior.is_some(),
            "the prediction is only a search seed"
        );

        // A new measured canvas, not the predicted transform alone, must
        // be used to confirm the switch. A matching frame needs no gesture.
        let mut aligned = PlanningState::new(Arc::new(vec![]));
        aligned.revision = Some(1);
        aligned.map = Some(SiteMap {
            registration: game,
            ..map
        });
        let commands = aligned.tick(
            Some(&snapshot),
            Some(&selection),
            Some(&graph),
            &frame,
            (800., 600.),
            true,
            true,
        );
        assert!(commands.iter().any(|c| matches!(c,HostCommand::Eval(_,script) if script.contains("finishCameraSync(91,1,7)"))));
    }

    #[test]
    fn camera_handoff_releases_an_expired_request_without_moving_either_camera() {
        let mut state = PlanningState::new(Arc::new(vec![]));
        state.revision = Some(1);
        state.camera_sync = Some(CameraSync {
            id: 93,
            started: Instant::now() - Duration::from_secs(6),
            moves: 0,
            finished: false,
        });
        let snapshot: Snapshot = serde_json::from_value(
            json!({"mode":"game","tree":true,"revision":1,"camera_sync":93}),
        )
        .unwrap();
        let commands = state.tick(
            Some(&snapshot),
            None,
            None,
            &FrameUpdate::absent(false),
            (800., 600.),
            true,
            true,
        );
        assert!(commands.iter().any(
            |c| matches!(c,HostCommand::Script(script) if script.contains("finishCameraSync(93)"))
        ));
        assert!(!commands.iter().any(|c| matches!(c, HostCommand::Eval(..))));
        let again = state.tick(
            Some(&snapshot),
            None,
            None,
            &FrameUpdate::absent(false),
            (800., 600.),
            true,
            true,
        );
        assert!(again.iter().all(
            |c| !matches!(c,HostCommand::Script(script) if script.contains("finishCameraSync"))
        ));
    }

    #[test]
    fn losing_native_readiness_cancels_the_request_even_if_the_old_snapshot_returns() {
        let mut state = PlanningState::new(Arc::new(vec![]));
        let snapshot: Snapshot = serde_json::from_value(
            json!({"mode":"game","tree":true,"revision":1,"camera_sync":94}),
        )
        .unwrap();
        let commands = state.tick(
            Some(&snapshot),
            None,
            None,
            &FrameUpdate::absent(false),
            (800., 600.),
            false,
            true,
        );
        assert!(commands.iter().any(
            |c| matches!(c,HostCommand::Script(script) if script.contains("finishCameraSync(94)"))
        ));
        let mut frame = FrameUpdate::absent(false);
        frame.tree = true;
        frame.size = (800, 600);
        frame.registration = Some(Registration {
            scale: 0.1,
            tx: 100.,
            ty: 100.,
            confidence: 1.,
        });
        let commands = state.tick(
            Some(&snapshot),
            None,
            None,
            &frame,
            (800., 600.),
            true,
            true,
        );
        assert!(state.camera_sync.is_none());
        assert!(!commands.iter().any(|c| matches!(c, HostCommand::Eval(..))));
    }

    #[test]
    fn a_camera_prior_survives_mode_changes_but_not_document_reset() {
        let mut state = PlanningState::new(Arc::new(vec![]));
        state.site_prior = Some(Camera {
            scale: 0.1,
            tx: 30.,
            ty: 40.,
        });
        state.warm_capture_attempted = true;
        state.reset_presentation();
        assert!(state.site_prior.is_some() && state.warm_capture_attempted);
        assert!(state.map.is_none());
        state.reset();
        assert!(state.site_prior.is_none() && !state.warm_capture_attempted);
    }

    #[test]
    fn canceled_camera_registration_cannot_trigger_power_zoom_recovery() {
        let mut state = PlanningState::new(Arc::new(vec![]));
        state.revision = Some(1);
        state.camera_sync = Some(CameraSync {
            id: 95,
            started: Instant::now(),
            moves: 1,
            finished: false,
        });
        let (tx, rx) = mpsc::channel();
        tx.send((1, 7, None)).unwrap();
        state.register = Some(RegistrationJob {
            receiver: rx,
            camera_only: true,
            sync_id: Some(95),
            discard: false,
            keep_seed: false,
        });
        let snapshot: Snapshot = serde_json::from_value(
            json!({"mode":"game","tree":true,"revision":1,"node_power":true}),
        )
        .unwrap();
        let mut frame = FrameUpdate::absent(false);
        frame.tree = true;
        frame.size = (800, 600);
        frame.registration = Some(Registration {
            scale: 0.1,
            tx: 100.,
            ty: 100.,
            confidence: 1.,
        });
        let commands = state.tick(
            Some(&snapshot),
            None,
            None,
            &frame,
            (800., 600.),
            true,
            true,
        );
        assert!(state.failed_capture.is_none());
        assert!(commands
            .iter()
            .all(|c| !matches!(c,HostCommand::Eval(_,script) if script.contains("zoomTree("))));
    }

    #[test]
    fn presentation_resets_do_not_start_overlapping_registration_workers() {
        let mut state = PlanningState::new(Arc::new(vec![]));
        state.revision = Some(1);
        let (tx, rx) = mpsc::channel();
        state.register = Some(RegistrationJob {
            receiver: rx,
            camera_only: true,
            sync_id: None,
            discard: false,
            keep_seed: false,
        });
        state.reset_presentation();
        assert!(state
            .register
            .as_ref()
            .is_some_and(|job| job.discard && job.keep_seed));
        state.invalidate(Some(96));
        assert!(state
            .register
            .as_ref()
            .is_some_and(|job| job.discard && !job.keep_seed));
        let snapshot: Snapshot = serde_json::from_value(
            json!({"mode":"game","tree":true,"revision":2,"node_power":true}),
        )
        .unwrap();
        let mut frame = FrameUpdate::absent(false);
        frame.tree = true;
        frame.size = (800, 600);
        frame.registration = Some(Registration {
            scale: 0.1,
            tx: 100.,
            ty: 100.,
            confidence: 1.,
        });
        let commands = state.tick(
            Some(&snapshot),
            None,
            None,
            &frame,
            (800., 600.),
            true,
            true,
        );
        assert!(!commands.iter().any(|c| matches!(c, HostCommand::Eval(..))));
        tx.send((1, 7, None)).unwrap();
        let commands = state.tick(
            Some(&snapshot),
            None,
            None,
            &frame,
            (800., 600.),
            true,
            true,
        );
        assert!(state.register.is_none());
        assert!(commands
            .iter()
            .any(|c| matches!(c,HostCommand::Eval(_,script) if script.contains("captureTree("))));
    }

    #[test]
    fn projection_matrix_maps_the_same_world_point_between_cameras() {
        let game = Registration {
            scale: 0.2,
            tx: 300.,
            ty: 400.,
            confidence: 1.,
        };
        let site = Registration {
            scale: 0.1,
            tx: 50.,
            ty: 60.,
            confidence: 1.,
        };
        let world = (123., 456.);
        let sp = site.position(world.0, world.1);
        let gp = game.position(world.0, world.1);
        let ratio = game.scale / site.scale;
        let dx = game.tx - ratio * site.tx;
        let dy = game.ty - ratio * site.ty;
        assert!((sp.0 * ratio + dx - gp.0).abs() < 1e-8);
        assert!((sp.1 * ratio + dy - gp.1).abs() < 1e-8);
    }
}
