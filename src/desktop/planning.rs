//! Direct planning and live site-pixel projection. All edits are routed
//! through the embedded site's own visible tree interaction, never the game.
use super::camera::{self, Camera};
use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use build::passive_route::{NearbyCandidates, PassivePlan, PassiveRoute};
use serde::Deserialize;
use serde_json::json;

const MAX_SITE_IMAGE: usize = 6 * 1024 * 1024;
const MAX_TARGETS: usize = 1800;
const MAX_EDIT_TIME: Duration = Duration::from_secs(12);
const MAX_CAMERA_SYNC_TIME: Duration = Duration::from_millis(4700);
const MAX_CAMERA_MOVES: u8 = 3;
const MAX_PROJECTION_SHAPES: usize = 4096;

#[derive(Default)]
struct SearchMatches {
    key: Option<SearchKey>,
    ids: HashSet<u32>,
}

struct SearchKey {
    // A build conversion can select another pinned graph during one session.
    graph: usize,
    query: String,
    explicit_ids: Vec<u32>,
    context: Option<build::PlannedContext>,
}

impl SearchMatches {
    fn update(
        &mut self,
        snapshot: &Snapshot,
        selection: Option<&BuildSelection>,
        graph: &TreeGraph,
    ) -> bool {
        let top_level = snapshot.search_query.is_some() || !snapshot.search_ids.is_empty();
        let (query, ids) = if top_level {
            (
                snapshot.search_query.as_deref(),
                snapshot.search_ids.as_slice(),
            )
        } else if let Some(selection) = selection {
            (
                selection.search_query.as_deref(),
                selection.search_ids.as_slice(),
            )
        } else {
            (None, &[][..])
        };
        // Older Planning snapshots exposed IDs without search text. Keep
        // recognizing those site highlights, but never introduce Actual
        // mode rings without an active query.
        let active = query.is_some_and(|q| !q.trim().is_empty())
            || (!top_level
                && snapshot.mode == Mode::Planning
                && query.is_none()
                && !ids.is_empty());
        if !active || !overlay::valid_node_search(query, ids) {
            self.ids.clear();
            return self.key.take().is_some();
        }
        let query = query.unwrap_or_default().trim();
        let identity = graph as *const TreeGraph as usize;
        // Explicit site results already identify their intended slots.
        // Text fallback instead needs the effective planned class/branch;
        // never retain another class's matches after a build switch.
        let context = if ids.is_empty() {
            selection.and_then(|s| graph.planned_context(s).ok())
        } else {
            None
        };
        if self.key.as_ref().is_some_and(|key| {
            key.graph == identity
                && key.query == query
                && key.explicit_ids == ids
                && key.context == context
        }) {
            return false;
        }
        let matches = if ids.is_empty() {
            // The real site may not expose result IDs. Scan its public
            // stat/name data only when the search itself changes, not for
            // every frame while the user moves the game camera.
            graph.search_nodes_for_plan(query, context.as_ref())
        } else {
            ids.to_vec()
        };
        // Site search results may identify a different skill at the same
        // public main-tree slot. Draw its position, not an equivalence of
        // the actual character's stats. Ascendancy wheels are separate.
        self.ids = matches
            .into_iter()
            .filter_map(|id| graph.main_tree_slot(id))
            .collect();
        self.key = Some(SearchKey {
            graph: identity,
            query: query.to_owned(),
            explicit_ids: ids.to_vec(),
            context,
        });
        true
    }
}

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
    #[serde(default)]
    planner_targets: Vec<(u32, f64, f64)>,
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
    fn misses_game_nodes(&self, frame: &FrameUpdate) -> bool {
        let Some(game) = frame.registration else {
            return false;
        };
        if frame.nodes.len() < 3 || game.scale <= 0. {
            return false;
        }
        let (w, h) = self.image.dimensions();
        !frame.nodes.iter().any(|n| {
            let (x, y) = self
                .registration
                .position((n.x - game.tx) / game.scale, (n.y - game.ty) / game.scale);
            x >= 0. && x < f64::from(w) && y >= 0. && y < f64::from(h)
        })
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
#[derive(Debug, PartialEq, serde::Serialize)]
struct GameTooltip {
    id: u32,
    site: Option<[f64; 2]>,
    anchor: [f64; 2],
    bounds: [f64; 4],
}

impl GameTooltip {
    fn under_pointer(
        frame: &FrameUpdate,
        graph: &TreeGraph,
        selection: Option<&BuildSelection>,
        snapshot: &Snapshot,
        dims: (f64, f64),
        camera: Option<Camera>,
    ) -> Option<Self> {
        let [px, py] = frame.tooltip_pointer?;
        let reg = frame.registration?;
        let (x, y) = (px * dims.0, py * dims.1);
        let bounds = frame.surface.tooltip_bounds_near(x, y, dims.0, dims.1)?;
        if graph.game != snapshot.planner_game
            || !frame.tree
            || frame.locked
            || !frame
                .target
                .as_ref()
                .is_some_and(|t| t.focused && t.game == graph.game)
            || !frame.fresh_for(Duration::from_millis(450))
            || frame.size.0 == 0
            || frame.size.1 == 0
            || snapshot.rects.iter().any(|r| r.contains(x, y))
        {
            return None;
        }
        let sx = dims.0 / f64::from(frame.size.0);
        let sy = dims.1 / f64::from(frame.size.1);
        let n = if graph.game == Game::Poe2 {
            let mut fresh = frame.tooltip_node?;
            if fresh.allocation == Allocation::Unknown {
                // The rim still identifies the node when the native card covers an
                // incident path. Only its own accepted visible state can fill the gap.
                if let Some(visible) = frame.nodes.iter().find(|n| n.id == fresh.id) {
                    fresh.allocation = visible.allocation;
                }
            }
            fresh
        } else {
            let radius = (reg.scale * sx * 40.).clamp(5., 20.);
            let mut nearest = None;
            let mut first = f64::INFINITY;
            let mut second = f64::INFINITY;
            for n in &frame.nodes {
                let distance = (n.x * sx - x).hypot(n.y * sy - y);
                if distance > radius * 1.5 {
                    continue;
                }
                let Some(node) = graph.nodes.get(&n.id) else {
                    continue;
                };
                if distance > radius && !(node.is_keystone || node.is_notable) {
                    continue;
                }
                if distance < first {
                    second = first;
                    first = distance;
                    nearest = Some(n);
                } else {
                    second = second.min(distance);
                }
            }
            if second - first <= 1. {
                return None;
            }
            *nearest?
        };
        let node = graph.nodes.get(&n.id)?;
        if graph.main_tree_slot(n.id) != Some(n.id) {
            return None;
        }
        let planned = selection
            .filter(|b| b.game == graph.game && b.tree_version == graph.tree_version)
            .is_some_and(|b| {
                b.nodes
                    .iter()
                    .any(|&id| graph.main_tree_slot(id) == Some(n.id))
            });
        let settings = snapshot.node_tooltips;
        let (allocated, unallocated) = if planned {
            (settings.allocated_planned, settings.unallocated_planned)
        } else {
            (settings.allocated_unplanned, settings.unallocated_unplanned)
        };
        let enabled = match n.allocation {
            Allocation::Allocated => allocated,
            Allocation::Unallocated => unallocated,
            // The native tooltip can cover the evidence of allocation. Either
            // state gives the same answer when both categories are enabled.
            Allocation::Unknown => allocated && unallocated,
        };
        if !enabled {
            return None;
        }
        // This coordinate requests a hover only. The website must independently
        // identify this exact node before its card can cover any game pixels.
        Some(Self {
            id: n.id,
            site: camera.map(|c| {
                [
                    (node.x * c.scale + c.tx).round(),
                    (node.y * c.scale + c.ty).round(),
                ]
            }),
            anchor: [(n.x * sx).round(), (n.y * sy).round()],
            bounds,
        })
    }
}

#[derive(Clone)]
struct PendingEdit {
    id: u32,
    revision: u64,
    requested: Instant,
    pans: u8,
    was_allocated: bool,
    // In safe mode confirm this displayed target against the click's new game snapshot.
    release_point: Option<[f64; 3]>,
}

fn hit_game_node(frame: &FrameUpdate, id: u32, [x, y, radius]: [f64; 3], dims: (f64, f64)) -> bool {
    if frame.size.0 == 0 || frame.size.1 == 0 {
        return false;
    }
    frame.nodes.iter().find(|n| n.id == id).is_some_and(|node| {
        let px = node.x * dims.0 / f64::from(frame.size.0);
        let py = node.y * dims.1 / f64::from(frame.size.1);
        (x - px).hypot(y - py) <= radius + 4.
            && !frame
                .surface
                .tooltip_occludes(px, py, dims.0, dims.1, radius + 4.)
    })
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
struct PlannerBuild {
    revision: u64,
    graph: Option<usize>,
    selection: Option<BuildSelection>,
    projectable: bool,
    passives: Option<PassivePlan>,
    last_route: Option<(u32, Option<PassiveRoute>)>,
    last_candidates: Option<BTreeSet<u32>>,
    nearby: Option<NearbyCandidates>,
    passive_opening: Option<(u64, u64)>,
    spent: BTreeSet<u32>,
}

impl PlannerBuild {
    // Search and selection highlights change the projection, but must not
    // discard spent points that have since moved outside the viewport.
    fn same_plan(&self, selection: Option<&BuildSelection>) -> bool {
        match (&self.selection, selection) {
            (Some(a), Some(b)) => {
                a.game == b.game
                    && a.id == b.id
                    && a.name == b.name
                    && a.tree_version == b.tree_version
                    && a.ascendancy == b.ascendancy
                    && a.nodes == b.nodes
                    && a.weapon_sets == b.weapon_sets
            }
            (None, None) => true,
            _ => false,
        }
    }

    fn observe_opening(&mut self, frame: &FrameUpdate) {
        let opening = frame
            .tree_opening
            .map(|id| (frame.target.as_ref().map_or(0, |t| t.id), id));
        if self.passive_opening != opening {
            // The browser drops its visible target on each opening, even
            // when a quick reopen leaves the planner revision unchanged.
            self.passive_opening = opening;
            self.spent.clear();
            self.last_candidates = None;
            self.last_route = None;
        }
    }

    fn route_steps(
        &mut self,
        snapshot: &Snapshot,
        graph: &TreeGraph,
        frame: &FrameUpdate,
        player: Option<&BTreeSet<u32>>,
        commands: &mut Vec<HostCommand>,
    ) -> &[u32] {
        let Some(plan) = &self.passives else {
            return &[];
        };
        // Without a verified player, visual evidence is scoped to one
        // opening. A linked character survives both reopening and guide edits.
        if player.is_some() || self.passive_opening.is_none() {
            self.spent.clear();
        }
        // The host has already reconciled linked observations against the
        // current roster and rejects old captures and clipped endpoints.
        let observations = frame
            .known_endpoints
            .iter()
            .chain(&frame.nodes)
            .filter(|_| player.is_none());
        for node in observations
            .clone()
            .filter(|n| graph.main_tree_slot(n.id) == Some(n.id))
        {
            match node.allocation {
                Allocation::Allocated => {
                    self.spent.insert(node.id);
                }
                Allocation::Unallocated => {
                    self.spent.remove(&node.id);
                }
                Allocation::Unknown => {}
            }
        }
        // Remember all observations across switches, but avoid restarting a
        // guide-only calculation when an unrelated spent node comes into view.
        let off_build = snapshot.passive_off_build;
        let actual = player.unwrap_or(&self.spent);
        let spent: BTreeSet<_> = actual
            .iter()
            .copied()
            .filter(|&id| off_build || plan.contains(id))
            .collect();
        if self.last_candidates.as_ref() != Some(&spent) || self.nearby.is_some() != off_build {
            self.nearby = off_build.then(|| plan.nearby(graph, &spent));
            let choices = match &self.nearby {
                Some(choices) => json!(choices),
                None => json!(plan.candidates(&spent)),
            };
            commands.push(HostCommand::Script(format!(
                "window.__overexile?.setPassiveCandidates?.({choices},{},{off_build})",
                self.revision
            )));
            self.last_candidates = Some(spent);
        }
        let Some(target) = snapshot.next_passive_target else {
            self.last_route = None;
            return &[];
        };
        let allocations = actual.iter().map(|&id| (id, Allocation::Allocated)).chain(
            observations
                .filter(|n| n.allocation == Allocation::Unallocated)
                .map(|n| (n.id, n.allocation)),
        );
        let mut route = match &self.nearby {
            Some(choices) => choices.route(target, allocations),
            None => plan.route(target, allocations),
        };
        if let (Some(route), Some(_)) = (&mut route, player) {
            // Unlike a partial scan the character export also identifies
            // unspent nodes outside this viewport.
            route.estimated = false;
        }
        let result = (target, route);
        if self.last_route.as_ref() != Some(&result) {
            commands.push(HostCommand::Script(format!(
                "window.__overexile?.setPassiveRoute?.({target},{},{})",
                json!(result.1),
                self.revision
            )));
            self.last_route = Some(result);
        }
        self.last_route
            .as_ref()
            .and_then(|(_, route)| route.as_ref())
            .map_or(&[], |route| route.steps.as_slice())
    }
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
    power_recenter_attempted: bool,
    pending: Option<PendingEdit>,
    request: Option<(u64, Request, Instant)>,
    sequence: u64,
    generation: u64,
    last_target_generation: u64,
    last_targets: Vec<Target>,
    last_capture: Instant,
    next_capture: Instant,
    last_render: Instant,
    rendered_release: Option<(Instant, u64, u64)>,
    game_tooltip: Option<GameTooltip>,
    last_tooltip_send: Instant,
    // A discarded render key does not mean the native raster is gone.
    // Keep this state until sending a replacement or an explicit clear.
    projection_published: bool,
    native_path_only: bool,
    camera_hidden: bool,
    rendered_signature: Option<(u64, u64, i64, i64, i64, u64, i64, i64)>,
    rendered_panels: Vec<Rect>,
    rendered_colors: overlay::HighlightColors,
    search: SearchMatches,
    planner_build: Option<PlannerBuild>,
    player_spent: Option<Arc<BTreeSet<u32>>>,
    passive_targets_visible: bool,
    ascendancy_guide_payload: Value,
    observed_wheel: Option<(Instant, u64)>,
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
            power_recenter_attempted: false,
            pending: None,
            request: None,
            sequence: 0,
            generation: 0,
            last_target_generation: 0,
            last_targets: Vec::new(),
            last_capture: now - Duration::from_secs(5),
            next_capture: now,
            last_render: now - Duration::from_secs(5),
            rendered_release: None,
            game_tooltip: None,
            last_tooltip_send: now,
            projection_published: false,
            native_path_only: false,
            camera_hidden: false,
            rendered_signature: None,
            rendered_panels: Vec::new(),
            rendered_colors: overlay::HighlightColors::default(),
            search: SearchMatches::default(),
            planner_build: None,
            player_spent: None,
            passive_targets_visible: false,
            ascendancy_guide_payload: Value::Null,
            observed_wheel: None,
            status: None,
            awaiting: None,
            outbox: Vec::new(),
        }
    }
    pub(super) fn change_world(&mut self, world: Arc<Vec<WorldNode>>) {
        self.reset();
        self.world = world;
        self.search = SearchMatches::default();
    }
    pub(super) fn reset(&mut self) {
        self.reset_state(false);
        // The bridge may have been recreated. Republish a current guide
        // (or clear the previous one) at the next verified site revision.
        self.planner_build = None;
        self.observed_wheel = None;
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
        self.power_recenter_attempted = false;
        self.pending = None;
        self.request = None;
        self.rendered_signature = None;
        self.rendered_release = None;
        self.rendered_panels.clear();
        self.last_targets.clear();
        self.awaiting = None;
        self.outbox.clear();
        self.last_capture = Instant::now() - Duration::from_secs(5);
        self.next_capture = Instant::now();
    }
    fn reset_presentation(&mut self) {
        // A mode/metric/layout revision invalidates image ownership and
        // all pending IPC. Keep the camera search seed and remember that
        // the previously published native raster still needs replacement.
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
    fn update_game_tooltip(
        &mut self,
        desired: Option<GameTooltip>,
        revision: u64,
        released_at: Option<Instant>,
        commands: &mut Vec<HostCommand>,
    ) {
        let refresh = released_at.map_or_else(
            || self.last_tooltip_send.elapsed() >= Duration::from_millis(350),
            |at| at > self.last_tooltip_send,
        );
        if desired == self.game_tooltip && (desired.is_none() || !refresh) {
            return;
        }
        commands.push(HostCommand::Script(format!(
            "window.__overexile?.setGameTooltip({},{revision})",
            serde_json::to_string(&desired).unwrap_or_else(|_| "null".into())
        )));
        self.game_tooltip = desired;
        self.last_tooltip_send = Instant::now();
    }
    fn update_planner_build(
        &mut self,
        snapshot: Option<&Snapshot>,
        selection: Option<&BuildSelection>,
        graph: Option<&TreeGraph>,
        game_revision: Option<u32>,
        ready: bool,
        commands: &mut Vec<HostCommand>,
    ) -> bool {
        // A visible Items or Skills guide also makes the browser ready.
        // These panels never need the tree's graph or its candidate routes.
        let Some(revision) = snapshot
            .filter(|s| ready && s.mode != Mode::Guide)
            .and_then(|s| s.revision)
        else {
            self.planner_build = None;
            return false;
        };
        let graph_identity = graph.map(|g| g as *const TreeGraph as usize);
        let revision_changed =
            self.planner_build.as_ref().map(|key| key.revision) != Some(revision);
        let mut publish = revision_changed && !self.ascendancy_guide_payload.is_null();
        let mut publish_targets = revision_changed;
        let state = match &mut self.planner_build {
            Some(state) if state.graph == graph_identity && state.same_plan(selection) => state,
            state => {
                let (projectable, diagram) = selection
                    .zip(graph)
                    .map(|(s, g)| build::planner_guides(s, g))
                    .unwrap_or((false, Ok(None)));
                let payload = diagram
                    .ok()
                    .flatten()
                    .and_then(|guide| serde_json::to_value(guide).ok())
                    .unwrap_or(Value::Null);
                publish |= self.ascendancy_guide_payload != payload;
                self.ascendancy_guide_payload = payload;
                let passives = selection
                    .zip(graph)
                    .filter(|_| projectable)
                    .and_then(|(s, g)| PassivePlan::new(s, g).ok())
                    .filter(PassivePlan::has_main_tree);
                publish_targets = true;
                state.insert(PlannerBuild {
                    revision,
                    graph: graph_identity,
                    selection: selection.cloned(),
                    projectable,
                    passives,
                    last_route: None,
                    last_candidates: None,
                    nearby: None,
                    passive_opening: None,
                    spent: BTreeSet::new(),
                })
            }
        };
        state.revision = revision;
        // Numerical IDs can be reused between patches. Never offer a
        // route on a confirmed different game layout.
        let targets = state
            .passives
            .as_ref()
            .filter(|_| game_revision.is_none() || game_revision == graph.map(|g| g.tree_version))
            .map(|plan| &plan.targets);
        if self.passive_targets_visible != targets.is_some() {
            self.passive_targets_visible = targets.is_some();
            state.passive_opening = None;
            self.rendered_signature = None;
            self.rendered_release = None;
            publish_targets = true;
        } else if targets.is_none() {
            publish_targets = false;
        }
        if publish_targets {
            state.last_route = None;
            state.last_candidates = None;
            let steps = state
                .passives
                .as_ref()
                .filter(|_| targets.is_some() && snapshot.is_some_and(|s| s.guidance_open))
                .map(PassivePlan::guidance_steps);
            commands.push(HostCommand::Script(format!(
                "window.__overexile?.setPassiveGuide?.({},{revision},{})",
                json!(targets),
                json!(steps)
            )));
        }
        if publish {
            let payload = &self.ascendancy_guide_payload;
            commands.push(HostCommand::Script(format!(
                "window.__overexile?.setAscendancyGuide?.({payload},{revision})"
            )));
        }
        state.projectable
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
            .filter(|_| frame.tree && !frame.locked && frame.fresh_for(Duration::from_millis(500)))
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
        graph: Option<&TreeGraph>,
    ) {
        let Some(s) = snapshot else {
            return;
        };
        if self.camera_hidden
            || s.mode != Mode::Planning
            || s.revision != Some(revision)
            || self.revision != Some(revision)
            || frame.registration.is_none()
            || !frame.fresh_for(Duration::from_millis(250))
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
        let point = [x, y, t.r];
        if !hit_game_node(frame, id, point, dims) {
            return;
        }
        let (Some(build), Some(graph)) = (selection, graph) else {
            return;
        };
        self.pending = Some(PendingEdit {
            id,
            revision,
            requested: Instant::now(),
            release_point: frame.release_generation.is_some().then_some(point),
            pans: 0,
            was_allocated: build
                .nodes
                .iter()
                .any(|&skill| graph.main_tree_slot(skill) == Some(id)),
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
                    || capture.planner_targets.len() > 64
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
                        self.failed_capture = Some((capture.revision, capture.frame_id));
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
                        let registration = vision::register_planner_targets(
                            &image,
                            &world,
                            &capture.planner_targets,
                        )
                        .or_else(|| {
                            if power {
                                vision::register_power_image(&image, &world, prior.as_ref())
                            } else {
                                vision::register_tree_image(&image, &world, prior.as_ref())
                            }
                        })?;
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
    pub(super) fn set_guide_state(&mut self, guide: &GuideSync, snapshot: Option<&Snapshot>) {
        let native_only = guide.current && !snapshot.is_some_and(|s| s.highlight_poe2_planned_path);
        let player = guide.player_spent.as_ref().filter(|_| {
            snapshot.is_some_and(|s| {
                s.player_passives.is_some() && s.player_passives == guide.player_seed
            })
        });
        let same_player = match (self.player_spent.as_ref(), player) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if self.native_path_only != native_only || !same_player {
            self.native_path_only = native_only;
            self.player_spent = player.cloned();
            self.rendered_signature = None;
            // Repaint the last authorized game frame without invalidating Node Power's site bitmap.
            self.rendered_release = None;
        }
    }

    pub(super) fn set_camera_hidden(&mut self, hidden: bool) {
        if self.camera_hidden == hidden {
            return;
        }
        self.camera_hidden = hidden;
        if hidden {
            // Only retire marks tied to a game camera. The website, its crops,
            // focus, guide windows and source bitmap keep their existing state.
            self.generation = self.generation.wrapping_add(1).max(1);
            self.outbox.push(HostCommand::Projection {
                projection: Value::Null,
                revision: self.revision.unwrap_or(0),
                generation: self.generation,
            });
            self.observed_wheel = None;
            self.outbox.push(HostCommand::Script(
                "window.__overexile?.setPlanTargets([]);window.__overexile?.setGameTooltip(null);window.__overexile?.setObservedAscendancy?.(null)"
                    .into(),
            ));
            self.pending = None;
            self.last_targets.clear();
            self.game_tooltip = None;
            self.projection_published = false;
            self.rendered_signature = None;
            self.rendered_release = None;
        }
        if std::env::var_os("OVEREXILE_DEBUG_SURFACE").is_some() {
            if hidden {
                eprintln!("Safe mode hid passive projections for camera movement");
            } else {
                eprintln!("Safe mode resumed passive projections");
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
        // This separate planned-branch reference needs neither a live
        // game camera nor a registered ascendancy wheel.
        let game_revision = frame.guide_evidence.as_ref().and_then(|e| e.revision);
        let projectable = self.update_planner_build(
            snapshot,
            selection,
            graph,
            game_revision,
            ready,
            &mut commands,
        );
        if self.camera_hidden {
            return commands;
        }
        let game_tree = snapshot.filter(|s| {
            ready
                && s.mode == Mode::Game
                && s.tree
                && s.camera_sync.is_none()
                && frame.tree
                && !frame.locked
                && !frame.pan_edge
        });
        if let (Some(s), Some(graph), Some(state)) = (
            game_tree.filter(|_| self.passive_targets_visible),
            graph,
            self.planner_build.as_mut(),
        ) {
            state.observe_opening(frame);
            // Confirm linked routes on the first image so the card can reuse
            // its scores. Rings still require the registered frame below.
            if let Some(spent) = self.player_spent.as_deref().filter(|_| {
                state.passive_opening.is_some()
                    && state.last_candidates.is_none()
                    && frame.registration.is_none()
            }) {
                state.route_steps(s, graph, frame, Some(spent), &mut commands);
            }
        }
        let observed = game_tree
            .zip(graph)
            .zip(frame.ascendancy.as_deref())
            .and_then(|((s, g), obs)| {
                let g = frame.wheel_graph(g);
                Some((s, g, obs, g.ascendancy_wheels.get(obs.index)?, s.revision?))
            });
        let wheel_key = observed.map(|(.., revision)| (frame.captured_at, revision));
        if self.observed_wheel != wheel_key {
            self.observed_wheel = wheel_key;
            let payload = observed.and_then(|(s, g, obs, wheel, _)| {
                let session = wheel_session(frame, g, wheel);
                let identity = wheel_identity(s, &session, wheel);
                let diagram = wheel.observed_diagram(&obs.nodes, &obs.lit_edges, g, identity)?;
                let x = obs.nodes.iter().map(|n| n.x).sum::<f64>()
                    / (obs.nodes.len() as f64 * f64::from(frame.size.0));
                Some(
                    json!({"diagram":diagram, "names":wheel.names, "session":session, "x":x,
                    "tooltip":frame.surface.tooltip_bounds(1.,1.)}),
                )
            });
            commands.push(HostCommand::Script(format!(
                "window.__overexile?.setObservedAscendancy?.({},{})",
                payload.unwrap_or(Value::Null),
                wheel_key.map_or(0, |(_, r)| r)
            )));
        }
        let hover = snapshot
            .filter(|s| {
                ready
                    && s.mode == Mode::Game
                    && s.tree
                    && s.camera_sync.is_none()
                    && s.revision.is_some()
                    && s.revision == self.revision
            })
            .and_then(|s| {
                GameTooltip::under_pointer(frame, graph?, selection, s, dims, self.site_prior)
            });
        self.update_game_tooltip(
            hover,
            snapshot.and_then(|s| s.revision).unwrap_or(0),
            frame
                .release_generation
                .is_some()
                .then_some(frame.captured_at),
            &mut commands,
        );
        if !ready || !frame.tree || frame.locked {
            if let Some(script) = self.cancel_camera_request(snapshot.and_then(|s| s.camera_sync)) {
                commands.push(HostCommand::Script(script));
            }
        }
        let Some(s) = snapshot.filter(|s| s.transparent() && s.revision.is_some() && ready) else {
            if self.revision.is_some() || self.projection_published {
                self.reset_presentation();
                self.projection_published = false;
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
            if selection.zip(graph).is_some_and(|(b, g)| {
                b.nodes
                    .iter()
                    .any(|&skill| g.main_tree_slot(skill) == Some(id))
                    != was
            }) {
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
        let selection = selection.filter(|_| projectable);
        if let Some(edit) = self.pending.as_mut() {
            if let Some(point) = edit
                .release_point
                .filter(|_| frame.captured_at >= edit.requested)
            {
                if hit_game_node(frame, edit.id, point, dims) {
                    edit.release_point = None;
                } else {
                    self.pending = None;
                    self.inform("The game node is no longer under the click");
                }
            }
        }
        let capture_needed = !s.node_power_loading
            && (s.mode == Mode::Planning || (s.mode == Mode::Game && s.node_power));
        if s.camera_sync.is_some() {
            self.tick_camera_sync(s, selection.is_some(), frame, dims, now, &mut commands);
        } else if capture_needed && self.request.is_none() && self.register.is_none() {
            // A saved or edited planner can retain a camera far from its passives.
            // Recover the hidden site's camera once using its own Recenter action.
            let lost_power_frame =
                if s.mode == Mode::Game && s.node_power && !self.power_recenter_attempted {
                    self.map
                        .as_ref()
                        .filter(|map| map.power_layer && map.misses_game_nodes(frame))
                        .map(|map| map.frame_id)
                        .or_else(|| {
                            self.failed_capture
                                .filter(|(rev, _)| *rev == revision)
                                .map(|(_, id)| id)
                        })
                } else {
                    None
                };
            if let Some(id) = lost_power_frame {
                self.power_recenter_attempted = true;
                commands.push(self.evaluation(
                    Request::Zoom,
                    format!("window.__overexile?.recenterPowerTree({revision},{id}) ?? false"),
                ));
            } else if self.map.is_none()
                && self.zoom_attempts < 4
                && self.failed_capture.is_some_and(|(rev, _)| rev == revision)
            {
                let (_, frame_id) = self.failed_capture.take().unwrap();
                self.zoom_attempts += 1;
                commands.push(self.evaluation(
                    Request::Zoom,
                    format!("window.__overexile?.zoomTree(-180,{revision},{frame_id}) ?? false"),
                ));
            } else if let (Some(p), Some(m)) = (
                self.pending.as_ref().filter(|p| p.release_point.is_none()),
                self.map.as_ref(),
            ) {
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
                    || (self.last_capture.elapsed() > Duration::from_secs(3)
                        && (frame.release_generation.is_none()
                            || self.last_capture < frame.captured_at))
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
            && selection.is_some()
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
        let (Some(graph), Some(reg)) = (graph, frame.registration.as_ref()) else {
            if self.projection_published {
                self.projection_published = false;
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
        let search_changed = self.search.update(s, selection, graph);
        if !frame.tree
            || !frame.fresh_for(overlay::FRAME_TTL)
            || frame.size.0 == 0
            || frame.size.1 == 0
            || graph.game != s.planner_game
            || (selection.is_none() && !(s.mode == Mode::Game && !self.search.ids.is_empty()))
        {
            if self.projection_published {
                self.projection_published = false;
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
        let mix_evidence = |mut key: u64| {
            key = (key ^ (key >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
            key = (key ^ (key >> 27)).wrapping_mul(0x94d049bb133111eb);
            key ^ (key >> 31)
        };
        let evidence = frame
            .nodes
            .iter()
            .map(|n| (n, false))
            .chain(frame.known_endpoints.iter().map(|n| (n, true)))
            .fold(0u64, |a, (n, hidden)| {
                // Order-independent mixed identity avoids simple sum
                // collisions and includes visible↔clipped transitions.
                let key = (u64::from(n.id) << 3)
                    | (u64::from(hidden) << 2)
                    | match n.allocation {
                        Allocation::Allocated => 1,
                        Allocation::Unallocated => 2,
                        Allocation::Unknown => 3,
                    };
                a.wrapping_add(mix_evidence(key))
            });
        let evidence = frame.active_links.iter().fold(evidence, |hash, &(a, b)| {
            // Edge state can change while both allocated node frames
            // and the camera remain identical.
            hash.wrapping_add(mix_evidence(
                ((u64::from(a) << 32) | u64::from(b)) ^ 0x9e3779b97f4a7c15,
            ))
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
        // Either site's or game's tooltip can change without a new site
        // renderer revision, camera, or completed allocation scan. Reclip
        // immediately so stale marks never paint over that tooltip.
        let mut panels = s.panel_regions(dims.0, dims.1);
        if let Some([l, t, r, b]) = frame.surface.tooltip_bounds(dims.0, dims.1) {
            panels.push(Rect {
                x: l,
                y: t,
                width: r - l,
                height: b - t,
            });
        }
        let changed = self.rendered_signature != Some(signature)
            || self.rendered_panels != panels
            || self.rendered_colors != s.highlight_colors
            || search_changed;
        let publish = if frame.release_generation.is_some() {
            // A passive edit, scoring completion, or newly registered planner bitmap
            // can replace the site's projection using the same authorized game camera.
            // A heartbeat alone never redraws it, and dragging is gated above.
            let source = (frame.captured_at, revision, frame_id);
            self.rendered_release != Some(source) && (frame_dirty || changed)
        } else {
            changed || self.last_render.elapsed() > Duration::from_millis(350)
        };
        if publish {
            self.generation = generation;
            let steps = self
                .planner_build
                .as_mut()
                .filter(|_| {
                    self.passive_targets_visible && s.mode == Mode::Game && s.camera_sync.is_none()
                })
                .map_or(&[][..], |state| {
                    state.route_steps(s, graph, frame, self.player_spent.as_deref(), &mut commands)
                });
            let projection = make_projection(
                frame,
                selection,
                graph,
                s,
                dims,
                self.map.as_ref(),
                &self.search.ids,
                steps,
                self.native_path_only,
                self.player_spent.as_deref(),
            );
            self.projection_published = !projection.is_null();
            commands.push(HostCommand::Projection {
                projection,
                revision,
                generation,
            });
            self.last_render = now;
            self.rendered_release = frame
                .release_generation
                .map(|_| (frame.captured_at, revision, frame_id));
            self.rendered_signature = Some(signature);
            self.rendered_panels = panels;
            self.rendered_colors.clone_from(&s.highlight_colors);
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
        if graph.main_tree_slot(node.id) != Some(node.id) {
            continue;
        }
        let (x, y) = (node.x * sx, node.y * sy);
        if x < 0.
            || y < 0.
            || x >= dims.0
            || y >= dims.1
            || panels.iter().any(|r| r.contains(x, y))
            || frame
                .surface
                .tooltip_occludes(x, y, dims.0, dims.1, radius + 1.)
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
) -> Option<Vec<[f64; 2]>> {
    let Some(center) = edge.center else {
        return Some(vec![[a.0, a.1], [b.0, b.1]]);
    };
    let (na, nb) = (graph.nodes.get(&edge.from)?, graph.nodes.get(&edge.to)?);
    let arc = overexile::geometry::CircularArc::new(
        (na.x, na.y),
        (nb.x, nb.y),
        center,
        edge.shared_orbit,
    )?;
    // Bound each chord's screen-space deviation by the circle's sagitta.
    // Small arcs need few vertices; zoomed-in arcs need more. Both native
    // and WebView renderers accept at most 64 points per path.
    let radius = arc.radius * reg.scale * sx.max(sy);
    if !radius.is_finite() || radius <= 0. {
        return None;
    }
    let segments = (arc.turn.abs() * (radius / (8. * 0.35)).sqrt())
        .ceil()
        .clamp(2., 63.) as usize;
    let mut points: Vec<_> = (0..=segments)
        .map(|i| {
            let (x, y) = arc.point(i as f64 / segments as f64);
            let p = reg.position(x, y);
            [p.0 * sx, p.1 * sy]
        })
        .collect();
    // Retain exact projected endpoints when export coordinates are rounded.
    points[0] = [a.0, a.1];
    points[segments] = [b.0, b.1];
    Some(points)
}

fn path_occluded_by_tooltip(
    surface: TreeSurface,
    dims: (f64, f64),
    points: &[[f64; 2]],
    width: f64,
) -> bool {
    // Check the full stroked polyline (including curved public edges),
    // not just its two visible endpoints.
    if surface.tooltip_bounds(dims.0, dims.1).is_none() {
        return false;
    }
    points.windows(2).any(|p| {
        surface.tooltip_intersects_segment(
            (p[0][0], p[0][1]),
            (p[1][0], p[1][1]),
            dims.0,
            dims.1,
            width / 2. + 1.,
        )
    })
}

fn actual_clip_regions(frame: &FrameUpdate, snapshot: &Snapshot, dims: (f64, f64)) -> Vec<Rect> {
    let (w, h) = (f64::from(frame.size.0), f64::from(frame.size.1));
    if w <= 0. || h <= 0. || dims.0 <= 0. || dims.1 <= 0. {
        return Vec::new();
    }
    let (sx, sy) = (dims.0 / w, dims.1 / h);
    let exclusions: Vec<_> = snapshot
        .panel_regions(dims.0, dims.1)
        .iter()
        .map(|r| [r.x / sx, r.y / sy, r.width / sx, r.height / sy])
        .collect();
    frame
        .surface
        .projection_regions(w, h, &exclusions)
        .into_iter()
        .map(|[x, y, width, height]| Rect {
            x: x * sx,
            y: y * sy,
            width: width * sx,
            height: height * sy,
        })
        .collect()
}

fn disk_exposed(regions: &[Rect], x: f64, y: f64, radius: f64) -> bool {
    regions.iter().any(|r| {
        let px = x.clamp(r.x, r.x + r.width);
        let py = y.clamp(r.y, r.y + r.height);
        (x - px).hypot(y - py) < radius
    })
}

fn segment_range(a: [f64; 2], b: [f64; 2], rect: Rect, pad: f64) -> Option<(f64, f64)> {
    let (mut enter, mut exit) = (0.0f64, 1.0f64);
    for (start, delta, low, high) in [
        (a[0], b[0] - a[0], rect.x - pad, rect.x + rect.width + pad),
        (a[1], b[1] - a[1], rect.y - pad, rect.y + rect.height + pad),
    ] {
        if delta == 0. {
            if start < low || start > high {
                return None;
            }
        } else {
            let (p, q) = ((low - start) / delta, (high - start) / delta);
            enter = enter.max(p.min(q));
            exit = exit.min(p.max(q));
            if enter > exit {
                return None;
            }
        }
    }
    Some((enter, exit))
}

fn exposed_paths(
    points: Vec<[f64; 2]>,
    width: f64,
    dims: (f64, f64),
    regions: &[Rect],
) -> Vec<Vec<[f64; 2]>> {
    if points.iter().flatten().any(|v| !v.is_finite()) {
        return Vec::new();
    }
    let exposed = |p: &[[f64; 2]]| {
        p.windows(2).any(|ab| {
            regions
                .iter()
                .any(|r| segment_range(ab[0], ab[1], *r, width / 2. + 1.).is_some())
        })
    };
    let (w, h) = dims;
    if points
        .iter()
        .all(|[x, y]| *x >= -w && *x <= 2. * w && *y >= -h && *y <= 2. * h)
    {
        return if exposed(&points) {
            vec![points]
        } else {
            Vec::new()
        };
    }
    // Cached known neighbors can be very far outside the viewport. Trim
    // only that far geometry to the renderer's bounded coordinate range,
    // preserving joins of each connected polyline. The draw mask handles
    // the actual visible boundary, without changing the stroke's ends.
    let bounds = Rect {
        x: -w,
        y: -h,
        width: 3. * w,
        height: 3. * h,
    };
    let mut fragments = Vec::new();
    let mut current = Vec::new();
    for ab in points.windows(2) {
        let Some((enter, exit)) = segment_range(ab[0], ab[1], bounds, 0.) else {
            if current.len() > 1 {
                fragments.push(std::mem::take(&mut current));
            }
            continue;
        };
        let at = |t: f64| {
            [
                (ab[0][0] + (ab[1][0] - ab[0][0]) * t).clamp(-w, 2. * w),
                (ab[0][1] + (ab[1][1] - ab[0][1]) * t).clamp(-h, 2. * h),
            ]
        };
        if enter > 0. && current.len() > 1 {
            fragments.push(std::mem::take(&mut current));
        }
        if current.is_empty() {
            current.push(at(enter));
        }
        current.push(at(exit));
        if exit < 1. {
            fragments.push(std::mem::take(&mut current));
        }
    }
    if current.len() > 1 {
        fragments.push(current);
    }
    fragments.retain(|p| exposed(p));
    fragments
}

/// Actual allocation is a comparison, not a second painted copy of the
/// build. Retain matching nodes only as endpoints of differing connections.
/// A planned connection is missing if either end is confirmed unspent.
/// Its other endpoint needs an unambiguous position to draw the path.
fn make_difference_projection(
    frame: &FrameUpdate,
    selection: &BuildSelection,
    graph: &TreeGraph,
    snapshot: &Snapshot,
    dims: (f64, f64),
    reg: &Registration,
    clip_regions: &[Rect],
    draw_missing: bool,
    player: Option<&BTreeSet<u32>>,
) -> Value {
    if frame.size.0 == 0 || frame.size.1 == 0 {
        return Value::Null;
    }
    let planned: HashSet<_> = selection
        .nodes
        .iter()
        .filter_map(|&id| graph.main_tree_slot(id))
        .collect();
    let sx = dims.0 / f64::from(frame.size.0);
    let sy = dims.1 / f64::from(frame.size.1);
    let radius = (reg.scale * sx * 53.).clamp(7., 28.);
    let mut unique = HashMap::<(i64, i64), Option<ComparedNode>>::new();
    let visible_ids: HashSet<_> = frame.nodes.iter().map(|n| n.id).collect();
    for visible in frame.nodes.iter().chain(
        frame
            .known_endpoints
            .iter()
            .filter(|n| n.allocation != Allocation::Unknown && !visible_ids.contains(&n.id)),
    ) {
        let Some(node) = graph
            .nodes
            .get(&visible.id)
            .filter(|n| n.is_playable() && n.ascendancy.is_none())
        else {
            continue;
        };
        let (x, y) = (visible.x * sx, visible.y * sy);
        let r = radius
            * if node.is_notable || node.is_keystone {
                1.5
            } else {
                1.
            };
        if !x.is_finite() || !y.is_finite() {
            continue;
        }
        let candidate = ComparedNode {
            id: visible.id,
            x,
            y,
            r,
            planned: planned.contains(&visible.id),
            // Fill only an ambiguous reading at a currently projected node.
            // Never synthesize screen positions or active connections.
            allocation: match (visible.allocation, player) {
                (Allocation::Unknown, Some(spent)) => {
                    if spent.contains(&visible.id) {
                        Allocation::Allocated
                    } else {
                        Allocation::Unallocated
                    }
                }
                (state, _) => state,
            },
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
        .filter(|n| n.planned || n.allocation != Allocation::Unknown)
        .map(|n| (n.id, n))
        .collect();
    let colors = &snapshot.highlight_colors;
    let missing = ("missing", colors.missing.as_str());
    let incorrect = ("incorrect", colors.incorrect.as_str());
    let completed = ("completed", colors.completed.as_str());
    let nodes: Vec<_> = points
        .values()
        .filter(|n| disk_exposed(clip_regions, n.x, n.y, n.r))
        .filter_map(|n| {
            let (kind, color) = match (n.planned, n.allocation) {
                (true, Allocation::Unallocated) if draw_missing => missing,
                (false, Allocation::Allocated) => incorrect,
                (true, Allocation::Allocated) if snapshot.show_allocated => completed,
                _ => return None,
            };
            Some(json!({"x":n.x,"y":n.y,"r":n.r,"kind":kind,"color":color}))
        })
        .take(MAX_PROJECTION_SHAPES)
        .collect();
    let paths: Vec<_> = graph
        .edges
        .iter()
        .filter_map(|edge| {
            let (a, b) = (points.get(&edge.from)?, points.get(&edge.to)?);
            let active = frame
                .active_links
                .contains(&(edge.from.min(edge.to), edge.from.max(edge.to)));
            let (kind, color) = if draw_missing
                && a.planned
                && b.planned
                && (a.allocation == Allocation::Unallocated
                    || b.allocation == Allocation::Unallocated)
            {
                missing
            } else if active
                && a.allocation == Allocation::Allocated
                && b.allocation == Allocation::Allocated
                && (!a.planned || !b.planned)
            {
                incorrect
            } else if active
                && snapshot.show_allocated
                && a.planned
                && b.planned
                && a.allocation == Allocation::Allocated
                && b.allocation == Allocation::Allocated
            {
                completed
            } else {
                return None;
            };
            let points = edge_points(edge, graph, reg, sx, sy, (a.x, a.y), (b.x, b.y))?;
            let width = (reg.scale * sx * 24.).clamp(4., 14.);
            Some(exposed_paths(points,width,dims,clip_regions).into_iter()
                .map(move |points|json!({"points":points,"width":width,"kind":kind,"color":color})))
        })
        .flatten()
        .take(MAX_PROJECTION_SHAPES)
        .collect();
    json!({"matrix":[1.,0.,0.,1.,0.,0.],"source_rect":Rect{x:0.,y:0.,width:dims.0,height:dims.1},
        "frame_id":null,"nodes":nodes,"paths":paths})
}

fn make_ring_nodes(
    frame: &FrameUpdate,
    graph: &TreeGraph,
    snapshot: &Snapshot,
    dims: (f64, f64),
    reg: &Registration,
    matches: &HashSet<u32>,
    steps: &[u32],
) -> Vec<Value> {
    if (matches.is_empty() && steps.is_empty()) || frame.size.0 == 0 || frame.size.1 == 0 {
        return Vec::new();
    }
    let (sx, sy) = (
        dims.0 / f64::from(frame.size.0),
        dims.1 / f64::from(frame.size.1),
    );
    let panels = snapshot.panel_regions(dims.0, dims.1);
    let base_radius = (reg.scale * sx * 53.).clamp(7., 28.);
    let mut unique = BTreeMap::<(i64, i64), Option<&VisibleNode>>::new();
    for node in &frame.nodes {
        // Frame nodes have current pixel evidence. Ambiguity is resolved
        // before checking matches: an unmatched coincident node is just
        // as ambiguous as a second matching node.
        if graph.main_tree_slot(node.id) != Some(node.id)
            || !frame
                .surface
                .content_position(node.x, node.y, frame.size.0, frame.size.1)
        {
            continue;
        }
        let key = (
            (node.x * sx * 2.).round() as i64,
            (node.y * sy * 2.).round() as i64,
        );
        unique
            .entry(key)
            .and_modify(|existing| {
                if existing.is_some_and(|other| other.id != node.id) {
                    *existing = None;
                }
            })
            .or_insert(Some(node));
    }
    let mut rings = Vec::new();
    for n in unique
        .into_values()
        .flatten()
        .filter(|n| matches.contains(&n.id) || steps.contains(&n.id))
    {
        let node = &graph.nodes[&n.id];
        let r = 1.65
            * base_radius
            * if node.is_notable || node.is_keystone {
                1.5
            } else {
                1.
            };
        let (x, y) = (n.x * sx, n.y * sy);
        // Leave a complete outer ring clear of native game controls
        // and site-owned UI. Allocation color stays untouched in the
        // ring's hollow center, even for an Unknown allocation.
        let clear = |radius: f64| {
            frame.surface.contains(
                n.x,
                n.y,
                f64::from(frame.size.0),
                f64::from(frame.size.1),
                (radius + 1.) / sx.min(sy),
            ) && !panels.iter().any(|panel| {
                let px = x.clamp(panel.x, panel.x + panel.width);
                let py = y.clamp(panel.y, panel.y + panel.height);
                (x - px).hypot(y - py) <= radius + 1.
            })
        };
        if matches.contains(&n.id) && clear(r) {
            rings.push(
                json!({"x":x,"y":y,"r":r,"kind":"search","color":snapshot.highlight_colors.search}),
            );
        }
        if let Some(index) = steps.iter().position(|&id| id == n.id) {
            // Reserve room for the badge and the independent search stroke.
            let radius = r + 5.;
            if n.allocation != Allocation::Allocated && clear(radius + 9.) {
                rings.push(
                    json!({"x":x,"y":y,"r":radius,"kind":"next","step":index+1,"color":"#ffd36c"}),
                );
            }
        }
    }
    rings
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
    // Labels have a fixed CSS text size, but sit above the scaled icon.
    // Use the source rectangle even when the registration PNG was reduced.
    let [pixel_x, _, _, pixel_y, _, _] = site_matrix(site, reg, sx, sy);
    if !pixel_x.is_finite() || !pixel_y.is_finite() || pixel_x <= 0. || pixel_y <= 0. {
        return;
    }
    let half_width = (36. * pixel_x).clamp(12., 180.);
    let above = (32. * pixel_y + 100. * reg.scale * sy).clamp(10., 160.);
    let below = (12. * pixel_y).max(50. * reg.scale * sy).clamp(6., 60.);
    let tooltip = frame.surface.tooltip_bounds(dims.0, dims.1);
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
            let region = Rect {
                x: x - half_width,
                y: y - above,
                width: 2. * half_width,
                height: above + below,
            }
            .clipped(dims.0, dims.1)?;
            if tooltip.is_some_and(|[l, t, r, b]| {
                region.x <= r
                    && region.x + region.width >= l
                    && region.y <= b
                    && region.y + region.height >= t
            }) {
                return None;
            }
            Some(region)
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

fn wheel_session(frame: &FrameUpdate, graph: &TreeGraph, wheel: &build::AscendancyWheel) -> String {
    format!(
        "{}.{}.{}.{}",
        frame.target.as_ref().map_or(0, |t| t.id),
        frame.tree_opening.unwrap_or(0),
        graph.tree_version,
        wheel.start
    )
}

fn wheel_identity<'a>(
    s: &'a Snapshot,
    session: &str,
    wheel: &build::AscendancyWheel,
) -> Option<&'a str> {
    s.wheel_choice
        .as_ref()
        .filter(|choice| choice.session == session && wheel.names.contains(&choice.name))
        .map(|choice| choice.name.as_str())
}

fn add_wheel_projection(
    projection: &mut Value,
    frame: &FrameUpdate,
    selection: &BuildSelection,
    graph: &TreeGraph,
    snapshot: &Snapshot,
    dims: (f64, f64),
    clip: &[Rect],
    draw_missing: bool,
) {
    let Some(obs) = frame.ascendancy.as_deref() else {
        return;
    };
    // The card can compare two public revisions side by side. Only color
    // individual game skills when this is also the guide's registered revision.
    if frame.wheel_graph(graph).tree_version != graph.tree_version {
        return;
    }
    let Some(wheel) = graph.ascendancy_wheels.get(obs.index) else {
        return;
    };
    let identity = wheel_identity(snapshot, &wheel_session(frame, graph, wheel), wheel);
    let Some(plan) = wheel
        .plan(selection, graph, identity)
        .filter(|p| p.compatible)
    else {
        return;
    };
    // A replacement at the same position may grant a different skill. Only
    // compare identical skills until the player identifies a shared wheel.
    let comparable = |id| plan.same_identity || wheel.unique_skill(id);
    let planned = |id| id == wheel.start || plan.selected.contains(&id);
    let sx = dims.0 / f64::from(frame.size.0);
    let sy = dims.1 / f64::from(frame.size.1);
    let colors = &snapshot.highlight_colors;
    let style = |wanted, allocated: Allocation| match (wanted, allocated) {
        (true, Allocation::Unallocated) if draw_missing => Some(("missing", &colors.missing)),
        (true, Allocation::Allocated) if snapshot.show_allocated => {
            Some(("completed", &colors.completed))
        }
        (false, Allocation::Allocated) => Some(("incorrect", &colors.incorrect)),
        _ => None,
    };
    let visible: BTreeMap<_, _> = obs
        .nodes
        .iter()
        .filter(|n| comparable(n.id))
        .map(|n| (n.id, n))
        .collect();
    if let Some(nodes) = projection["nodes"].as_array_mut() {
        let room = MAX_PROJECTION_SHAPES.saturating_sub(nodes.len());
        nodes.extend(
            visible
                .values()
                .filter(|n| n.id != wheel.start)
                .filter_map(|n| {
                    let (kind, color) = style(planned(n.id), n.allocation)?;
                    let node = &graph.nodes[&n.id];
                    let (x, y) = (n.x * sx, n.y * sy);
                    let r = (obs.camera.scale
                        * sx
                        * if node.is_notable || node.is_keystone {
                            84.
                        } else {
                            52.
                        })
                    .clamp(3., 45.);
                    disk_exposed(clip, x, y, r)
                        .then(|| json!({"x":x,"y":y,"r":r,"kind":kind,"color":color}))
                })
                .take(room),
        );
    }
    if let Some(paths) = projection["paths"].as_array_mut() {
        let width = (obs.camera.scale * sx * 23.).clamp(2., 14.);
        for &i in &wheel.edges {
            let edge = &graph.edges[i];
            let (Some(a), Some(b)) = (visible.get(&edge.from), visible.get(&edge.to)) else {
                continue;
            };
            let allocation = if obs
                .lit_edges
                .contains(&(edge.from.min(edge.to), edge.from.max(edge.to)))
            {
                Allocation::Allocated
            } else if [a.allocation, b.allocation].contains(&Allocation::Unallocated) {
                Allocation::Unallocated
            } else {
                continue;
            };
            let Some((kind, color)) = style(planned(a.id) && planned(b.id), allocation) else {
                continue;
            };
            let Some(points) = edge_points(
                edge,
                graph,
                &obs.camera,
                sx,
                sy,
                (a.x * sx, a.y * sy),
                (b.x * sx, b.y * sy),
            ) else {
                continue;
            };
            for points in exposed_paths(points, width, dims, clip) {
                if paths.len() >= MAX_PROJECTION_SHAPES {
                    return;
                }
                paths.push(json!({"points":points,"width":width,"kind":kind,"color":color}));
            }
        }
    }
}

fn make_projection(
    frame: &FrameUpdate,
    selection: Option<&BuildSelection>,
    graph: &TreeGraph,
    snapshot: &Snapshot,
    dims: (f64, f64),
    site: Option<&SiteMap>,
    search: &HashSet<u32>,
    steps: &[u32],
    native_path_only: bool,
    player: Option<&BTreeSet<u32>>,
) -> Value {
    if !frame.surface.can_project() {
        return Value::Null;
    }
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
        let clip_regions = actual_clip_regions(frame, snapshot, dims);
        let mut comparison = if let Some(selection) = selection {
            let draw_missing = graph.game != Game::Poe2 || !native_path_only;
            make_difference_projection(
                frame,
                selection,
                graph,
                snapshot,
                dims,
                reg,
                &clip_regions,
                draw_missing,
                player,
            )
        } else {
            json!({"matrix":[1.,0.,0.,1.,0.,0.],
                "source_rect":Rect{x:0.,y:0.,width:dims.0,height:dims.1},
                "frame_id":null,"nodes":[],"paths":[]})
        };
        if let Some(selection) = selection {
            add_wheel_projection(
                &mut comparison,
                frame,
                selection,
                graph,
                snapshot,
                dims,
                &clip_regions,
                graph.game != Game::Poe2 || !native_path_only,
            );
        }
        comparison["clip_regions"] = json!(clip_regions);
        if let Some(nodes) = comparison["nodes"].as_array_mut() {
            // Never reject a full comparison due to extra search rings
            // exceeding the native or portable renderer's shape budget.
            let remaining = MAX_PROJECTION_SHAPES.saturating_sub(nodes.len());
            nodes.extend(
                make_ring_nodes(frame, graph, snapshot, dims, reg, search, steps)
                    .into_iter()
                    .take(remaining),
            );
        }
        if let Some(site) = site.filter(|_| selection.is_some()) {
            attach_power_layer(&mut comparison, frame, graph, snapshot, dims, site, reg);
        }
        return comparison;
    }
    let Some(selection) = selection else {
        return Value::Null;
    };
    let plan: HashSet<_> = selection
        .nodes
        .iter()
        .filter_map(|&id| graph.main_tree_slot(id))
        .collect();
    let selected: HashSet<_> = selection
        .selected_ids
        .iter()
        .filter_map(|&id| graph.main_tree_slot(id))
        .collect();
    let sets: HashMap<_, _> = selection
        .weapon_sets
        .iter()
        .filter_map(|s| graph.main_tree_slot(s.id).map(|slot| (slot, s.set)))
        .collect();
    let sx = dims.0 / f64::from(frame.size.0);
    let sy = dims.1 / f64::from(frame.size.1);
    let panels = snapshot.panel_regions(dims.0, dims.1);
    let radius = (reg.scale * sx * 53.).clamp(7., 28.);
    let mut nodes = Vec::new();
    let mut seen = HashSet::new();
    for n in &frame.nodes {
        let Some(node) = graph
            .nodes
            .get(&n.id)
            .filter(|n| n.is_playable() && n.ascendancy.is_none())
        else {
            continue;
        };
        let desired = plan.contains(&n.id);
        // Planning reflects the desired site build, regardless of which
        // points the live character has already allocated. Actual mode
        // keeps allocation comparisons and search rings separate.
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
        let r = radius
            * if node.is_notable || node.is_keystone {
                1.5
            } else {
                1.
            };
        if panels.iter().any(|r| r.contains(x, y))
            || frame.surface.tooltip_occludes(x, y, dims.0, dims.1, r + 1.)
        {
            continue;
        }
        if !seen.insert(((x * 2.).round() as i64, (y * 2.).round() as i64)) {
            continue;
        }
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
        let Some(points) = edge_points(edge, graph, reg, sx, sy, (a.x, a.y), (b.x, b.y)) else {
            continue;
        };
        let width = (reg.scale * sx * 24.).clamp(4., 14.);
        if path_occluded_by_tooltip(frame.surface, dims, &points, width) {
            continue;
        }
        paths.push(json!({"points":points,"width":width,"kind":kind,"color":color}));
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

    fn fixture_projection(
        frame: &FrameUpdate,
        selection: &BuildSelection,
        graph: &TreeGraph,
        snapshot: &Snapshot,
        dims: (f64, f64),
        site: Option<&SiteMap>,
    ) -> Value {
        let mut search = SearchMatches::default();
        search.update(snapshot, Some(selection), graph);
        super::make_projection(
            frame,
            Some(selection),
            graph,
            snapshot,
            dims,
            site,
            &search.ids,
            &[],
            false,
            None,
        )
    }

    fn exposed_at(projection: &Value, x: f64, y: f64) -> bool {
        projection["clip_regions"]
            .as_array()
            .expect("Actual projection carries a draw-only visible tree mask")
            .iter()
            .any(|v| {
                serde_json::from_value::<Rect>(v.clone())
                    .unwrap()
                    .contains(x, y)
            })
    }

    #[test]
    fn expanded_wheel_compares_only_equivalent_skills_and_keeps_the_native_guide_preference() {
        let graph =
            TreeGraph::from_json(include_str!("../../tests/fixtures/ascendancy-wheel.json"))
                .unwrap();
        let wheel = &graph.ascendancy_wheels[0];
        let selection: BuildSelection=serde_json::from_value(json!({"id":"fixture","name":"Guide","tree_version":graph.tree_version,"nodes":[210,13],"ascendancy":"Alternate wheel"})).unwrap();
        let camera = Registration {
            scale: 0.1,
            tx: -1000.,
            ty: 2400.,
            confidence: 1.,
        };
        let nodes = wheel
            .nodes
            .iter()
            .map(|id| {
                let node = &graph.nodes[id];
                let (x, y) = camera.position(node.x, node.y);
                VisibleNode {
                    id: *id,
                    x,
                    y,
                    allocation: if *id == 13 {
                        Allocation::Unallocated
                    } else {
                        Allocation::Allocated
                    },
                }
            })
            .collect();
        let mut frame = FrameUpdate {
            tree: true,
            tree_opening: Some(4),
            size: (1200, 800),
            registration: Some(camera),
            ascendancy: Some(Arc::new(vision::ascendancy::ObservedWheel {
                index: 0,
                camera,
                nodes,
                lit_edges: BTreeSet::new(),
            })),
            ..FrameUpdate::absent(false)
        };
        let mut snapshot: Snapshot = serde_json::from_value(
            json!({"tree":true,"mode":"game","revision":1,"show_allocated":true}),
        )
        .unwrap();
        let project =
            |frame: &FrameUpdate, selection: &BuildSelection, snapshot: &Snapshot, native_only| {
                super::make_projection(
                    frame,
                    Some(selection),
                    &graph,
                    snapshot,
                    (1200., 800.),
                    None,
                    &HashSet::new(),
                    &[],
                    native_only,
                    None,
                )
            };
        let count = |p: &Value, kind: &str| {
            p["nodes"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|n| n["kind"] == kind)
                .count()
        };
        assert_eq!(
            count(&project(&frame, &selection, &snapshot, false), "completed"),
            0
        );
        snapshot.wheel_choice = Some(overlay::WheelChoice {
            session: wheel_session(&frame, &graph, wheel),
            name: "Alternate wheel".into(),
        });
        let p = project(&frame, &selection, &snapshot, false);
        assert_eq!(count(&p, "completed"), 1);
        assert_eq!(count(&p, "missing"), 1);
        assert_eq!(
            count(&project(&frame, &selection, &snapshot, true), "missing"),
            0
        );
        let mut other = selection.clone();
        other.nodes.clear();
        other.ascendancy = Some("Another ascendancy".into());
        assert!(project(&frame, &other, &snapshot, false)["nodes"]
            .as_array()
            .unwrap()
            .is_empty());
        frame.tree_opening = Some(5);
        assert_eq!(
            count(&project(&frame, &selection, &snapshot, false), "completed"),
            0
        );
        frame.clear_tree_geometry();
        assert!(frame.ascendancy.is_none());
    }

    #[test]
    fn implicit_group_orbit_paths_remain_smooth_at_all_comparison_zooms() {
        let graph = TreeGraph::from_json(
            r#"{
          "tree":"Default","groups":{"7":{"x":0,"y":0}},
          "nodes":{
            "1":{"id":"one","name":"One","x":600,"y":0,"group":7,"orbit":2},
            "2":{"id":"two","name":"Two","x":0,"y":600,"group":7,"orbit":2}
          },"edges":[{"from":1,"to":2}]
        }"#,
        )
        .unwrap();
        let dims = (2400., 2000.);
        for scale in [0.12, 0.3, 1., 2.] {
            let reg = Registration {
                scale,
                tx: 300.,
                ty: 300.,
                confidence: 1.,
            };
            for kind in ["missing", "incorrect", "completed"] {
                let plan = if kind == "incorrect" {
                    vec![1]
                } else {
                    vec![1, 2]
                };
                let selection = serde_json::from_value(
                    json!({"id":"fixture","name":"Fixture","tree_version":5,"nodes":plan}),
                )
                .unwrap();
                let snapshot: Snapshot=serde_json::from_value(json!({"mode":"game","tree":true,"revision":1,"viewport":[dims.0,dims.1],"show_allocated":kind=="completed"})).unwrap();
                let frame = FrameUpdate {
                    release_generation: None,
                    tree_opening: None,
                    guide_panels: Default::default(),
                    guide_cutouts: Vec::new(),
                    pan_edge: false,
                    tooltip_pointer: None,
                    tooltip_node: None,
                    game_panel: None,
                    target: None,
                    tree: true,
                    captured_at: Instant::now(),
                    size: (2400, 2000),
                    surface: TreeSurface::default(),
                    registration: Some(reg),
                    nodes: graph
                        .nodes
                        .values()
                        .map(|n| {
                            let (x, y) = reg.position(n.x, n.y);
                            VisibleNode {
                                id: n.id,
                                x,
                                y,
                                allocation: if n.id == 2 && kind == "missing" {
                                    Allocation::Unallocated
                                } else {
                                    Allocation::Allocated
                                },
                            }
                        })
                        .collect(),
                    ascendancy: None,
                    guide_evidence: None,
                    known_endpoints: vec![],
                    active_links: [(1, 2)].into_iter().collect(),
                    locked: false,
                };
                let projection =
                    fixture_projection(&frame, &selection, &graph, &snapshot, dims, None);
                let paths = projection["paths"].as_array().unwrap();
                assert_eq!(paths.len(), 1, "{scale}: {kind}");
                assert_eq!(paths[0]["kind"], kind);
                let points: Vec<[f64; 2]> =
                    serde_json::from_value(paths[0]["points"].clone()).unwrap();
                assert!(
                    (3..=64).contains(&points.len()),
                    "an arc cannot be reduced to its chord: {points:?}"
                );
                assert_eq!(points[0], [300. + 600. * scale, 300.]);
                assert_eq!(*points.last().unwrap(), [300., 300. + 600. * scale]);
                // Independent points on the expected quarter circle. Check
                // the painted polyline, not just the submitted arc samples.
                for i in 0..=80 {
                    let angle = std::f64::consts::FRAC_PI_2 * f64::from(i) / 80.;
                    let expected = [
                        300. + 600. * scale * angle.cos(),
                        300. + 600. * scale * angle.sin(),
                    ];
                    let error = points
                        .windows(2)
                        .map(|ab| {
                            let dx = ab[1][0] - ab[0][0];
                            let dy = ab[1][1] - ab[0][1];
                            let t = (((expected[0] - ab[0][0]) * dx
                                + (expected[1] - ab[0][1]) * dy)
                                / (dx * dx + dy * dy))
                                .clamp(0., 1.);
                            (expected[0] - ab[0][0] - t * dx).hypot(expected[1] - ab[0][1] - t * dy)
                        })
                        .fold(f64::INFINITY, f64::min);
                    assert!(error<=0.5,"{kind} curve at zoom {scale} departs from the native arc by {error} pixels");
                }
            }
        }
    }

    #[test]
    fn rounded_shared_semicircle_uses_the_native_wrap_direction() {
        // Public 0.5.5 Seal Generation Frequency connection. Rounded
        // coordinates make the wrong half slightly shorter numerically.
        let graph=TreeGraph::from_json(r#"{
          "tree":"Default","groups":{"1037":{"x":2898.16,"y":-5489.12}},
          "nodes":{
            "31517":{"id":"spells27","name":"Seal Generation Frequency","x":3040.19,"y":-5571.12,"group":1037,"orbit":2,"orbitIndex":4},
            "11722":{"id":"spells28","name":"Seal Generation Frequency","x":2756.14,"y":-5407.12,"group":1037,"orbit":2,"orbitIndex":16}
          },"edges":[{"from":31517,"to":11722}]
        }"#).unwrap();
        let reg = Registration {
            scale: 1.,
            tx: 600. - 2898.16,
            ty: 400. + 5489.12,
            confidence: 1.,
        };
        let edge = &graph.edges[0];
        let a = &graph.nodes[&edge.from];
        let b = &graph.nodes[&edge.to];
        let points = edge_points(
            edge,
            &graph,
            &reg,
            1.,
            1.,
            reg.position(a.x, a.y),
            reg.position(b.x, b.y),
        )
        .unwrap();
        assert!(
            points.iter().any(|p| p[1] < 270. && p[0] < 550.),
            "the native arc wraps over the top-left side: {points:?}"
        );
        assert!(
            points.iter().all(|p| p[1] <= 482.1),
            "do not bend around the other half of the ring"
        );
    }

    #[test]
    fn confirmed_hidden_endpoints_keep_exposed_paths_and_partial_glows() {
        let graph = TreeGraph::from_json(
            r#"{"tree":"Default","nodes":{
              "1":{"id":"one","name":"One","x":144,"y":637,"out":[2]},
              "2":{"id":"two","name":"Two","x":144,"y":669},
              "3":{"id":"three","name":"Three","x":500,"y":720,"out":[4,5]},
              "4":{"id":"four","name":"Four","x":500,"y":780},
              "5":{"id":"five","name":"Five","x":500,"y":900},
              "6":{"id":"six","name":"Six","x":50,"y":900}
            }}"#,
        )
        .unwrap();
        let selection: BuildSelection = serde_json::from_value(json!({
            "id":"fixture","name":"Fixture","tree_version":5,"nodes":[1,3,4,5]
        }))
        .unwrap();
        let snapshot: Snapshot = serde_json::from_value(json!({
            "mode":"game","tree":true,"revision":1,"viewport":[1000,800],
            "panel_rects":[{"x":480,"y":740,"width":40,"height":15}]
        }))
        .unwrap();
        let visible = |id, allocation| {
            let node = &graph.nodes[&id];
            VisibleNode {
                id,
                x: node.x,
                y: node.y,
                allocation,
            }
        };
        let mut frame = FrameUpdate {
            release_generation: None,
            tree_opening: None,
            guide_panels: Default::default(),
            guide_cutouts: Vec::new(),
            pan_edge: false,
            tooltip_pointer: None,
            tooltip_node: None,
            game_panel: None,
            target: None,
            tree: true,
            captured_at: Instant::now(),
            size: (1000, 800),
            surface: TreeSurface::default(),
            registration: Some(Registration {
                scale: 1.,
                tx: 0.,
                ty: 0.,
                confidence: 1.,
            }),
            nodes: vec![
                visible(1, Allocation::Allocated),
                visible(3, Allocation::Allocated),
            ],
            ascendancy: None,
            guide_evidence: None,
            known_endpoints: vec![
                visible(2, Allocation::Allocated),
                visible(4, Allocation::Unallocated),
                visible(5, Allocation::Unknown),
                visible(6, Allocation::Allocated),
            ],
            active_links: [(1, 2)].into_iter().collect(),
            locked: false,
        };
        let mut state = PlanningState::new(Arc::new(vec![]));
        let mut render = |frame: &FrameUpdate| {
            state
                .tick(
                    Some(&snapshot),
                    Some(&selection),
                    Some(&graph),
                    frame,
                    (1000., 800.),
                    true,
                    false,
                )
                .into_iter()
                .find_map(|c| match c {
                    HostCommand::Projection { projection, .. } => Some(projection),
                    _ => None,
                })
        };
        let p = render(&frame).unwrap();
        assert_eq!(
            p["nodes"].as_array().unwrap().len(),
            2,
            "keep two partial glows without painting fully hidden or unknown nodes"
        );
        assert!(p["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n["kind"] == "incorrect" && n["x"] == 144. && n["y"] == 669.));
        assert!(p["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n["kind"] == "missing" && n["x"] == 500. && n["y"] == 780.));
        assert_eq!(
            p["paths"].as_array().unwrap().len(),
            2,
            "only confirmed endpoints can establish a comparison path"
        );
        assert!(p["paths"]
            .as_array()
            .unwrap()
            .iter()
            .any(|path| path["kind"] == "incorrect"
                && path["points"] == json!([[144., 637.], [144., 669.]])));
        assert!(p["paths"]
            .as_array()
            .unwrap()
            .iter()
            .any(|path| path["kind"] == "missing"
                && path["points"] == json!([[500., 720.], [500., 780.]])));
        assert!(
            exposed_at(&p, 144., 647.) && !exposed_at(&p, 144., 666.),
            "red stroke reaches the upper shoulder of the life globe"
        );
        assert!(
            exposed_at(&p, 164., 669.),
            "part of a HUD-clipped node glow remains exposed"
        );
        assert!(
            !exposed_at(&p, 500., 745.)
                && exposed_at(&p, 500., 760.)
                && exposed_at(&p, 500., 769.)
                && !exposed_at(&p, 500., 776.),
            "cyan stroke clips against both site panel and bottom HUD"
        );
        // Moving a point back into the independently visible list must
        // not leave a second glow at its cached offscreen position.
        frame.nodes.push(VisibleNode {
            id: 2,
            x: 240.,
            y: 550.,
            allocation: Allocation::Allocated,
        });
        frame.known_endpoints.retain(|n| n.id != 2);
        let moved = render(&frame).expect("endpoint visibility transition republishes immediately");
        assert_eq!(
            moved["nodes"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|n| n["kind"] == "incorrect")
                .count(),
            1
        );
        assert!(moved["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n["kind"] == "incorrect" && n["x"] == 240. && n["y"] == 550.));
        assert!(moved["paths"].as_array().unwrap().iter().any(
            |p| p["kind"] == "incorrect" && p["points"] == json!([[144., 637.], [240., 550.]])
        ));
    }

    fn search_fixture() -> (TreeGraph, FrameUpdate, BuildSelection, Snapshot) {
        let graph = TreeGraph::from_json(
            r#"{
            "tree":"Default","nodes":{
              "1":{"id":"one","name":"One","x":250,"y":300,"out":[2]},
              "2":{"id":"two","name":"Life","x":400,"y":300},
              "3":{"id":"three","name":"Small passive","stats":["Increased maximum life"],"x":550,"y":300},
              "4":{"id":"four","name":"Life notable","isNotable":true,"x":700,"y":300},
              "5":{"id":"five","name":"Life","x":860,"y":300},
              "6":{"id":"six","name":"Life","x":40,"y":300},
              "7":{"id":"seven","name":"Life","x":550,"y":450},
              "8":{"id":"eight","name":"Mana","x":550,"y":450},
              "9":{"id":"nine","name":"Life","x":970,"y":450},
              "10":{"id":"ten","name":"Life","x":400,"y":450},
              "11":{"id":"eleven","name":"Life","isMastery":true,"x":700,"y":450}
            }}"#,
        )
        .unwrap();
        let selection = serde_json::from_value(json!({
            "id":"fixture","name":"Fixture","tree_version":5,"nodes":[1,2]
        }))
        .unwrap();
        let mut nodes: Vec<_> = graph
            .nodes
            .values()
            .filter(|n| n.id != 9)
            .map(|n| VisibleNode {
                id: n.id,
                x: n.x,
                y: n.y,
                allocation: match n.id {
                    1 => Allocation::Allocated,
                    4 => Allocation::Unknown,
                    _ => Allocation::Unallocated,
                },
            })
            .collect();
        // Repeated matching IDs are not repeated rings.
        nodes.push(*nodes.iter().find(|n| n.id == 10).unwrap());
        let frame = FrameUpdate {
            release_generation: None,
            tree_opening: None,
            guide_panels: Default::default(),
            guide_cutouts: Vec::new(),
            pan_edge: false,
            tooltip_pointer: None,
            tooltip_node: None,
            game_panel: None,
            target: None,
            tree: true,
            captured_at: Instant::now(),
            size: (1200, 800),
            surface: TreeSurface::from_width_fractions(0.10, 0.90).unwrap(),
            registration: Some(Registration {
                scale: 1.,
                tx: 0.,
                ty: 0.,
                confidence: 1.,
            }),
            nodes,
            ascendancy: None,
            guide_evidence: None,
            known_endpoints: Vec::new(),
            active_links: BTreeSet::new(),
            locked: false,
        };
        let snapshot = serde_json::from_value(json!({
            "mode":"game","tree":true,"revision":1,"viewport":[1200,800],
            "panel_rects":[{"x":820,"y":250,"width":90,"height":100}]
        }))
        .unwrap();
        (graph, frame, selection, snapshot)
    }

    fn override_projection_fixture() -> (TreeGraph, FrameUpdate, BuildSelection, Snapshot) {
        let graph = TreeGraph::from_json(
            r#"{
            "tree":"Default",
            "classes":[{"name":"Fixture class","overridePairs":{"2":102},"ascendancies":[
              {"id":"Alpha","name":"Alpha","overridePairs":[]},
              {"id":"Alpha2","name":"Alternate Alpha","overridePairs":{"71":171}}
            ]},{"name":"Other class","overridePairs":[],"ascendancies":[{"id":"Beta","name":"Beta"}]}],
            "skillOverrides":{
              "102":{"skill":102,"id":"second_variant","name":"Distinct Arcane Damage"},
              "171":{"skill":171,"id":"branch_variant","name":"Different Alpha Notable","ascendancyId":"Alpha2","isNotable":true}
            },
            "nodes":{
              "1":{"id":"one","name":"One","x":250,"y":300,"out":[2]},
              "2":{"id":"two","name":"Different stat","x":400,"y":300,"out":[3]},
              "3":{"id":"three","name":"Three","x":550,"y":300,"out":[4]},
              "4":{"id":"four","name":"Four","x":700,"y":300},
              "70":{"id":"branchstart","name":"Legacy Alpha","x":9000,"y":0,"ascendancyId":"Alpha","isAscendancyStart":true,"out":[71]},
              "71":{"id":"branchfirst","name":"Base Alpha Notable","x":10000,"y":0,"ascendancyId":"Alpha","isNotable":true,"out":[72]},
              "72":{"id":"branchsecond","name":"Other Branch Passive","x":9000,"y":1000,"ascendancyId":"Alpha"}
            },
            "edges":[{"from":71,"to":72,"orbitX":9000,"orbitY":0}]
            }"#,
        ).unwrap();
        let selection = serde_json::from_value(json!({
            "id":"fixture","name":"Fixture","tree_version":5,"nodes":[1,102,3,70,171],
            "ascendancy":"Alternate Alpha"
        }))
        .unwrap();
        let nodes = [
            (1, 250., Allocation::Allocated),
            (2, 400., Allocation::Unallocated),
            (3, 550., Allocation::Unallocated),
            (4, 700., Allocation::Allocated),
        ]
        .into_iter()
        .map(|(id, x, allocation)| VisibleNode {
            id,
            x,
            y: 300.,
            allocation,
        })
        .collect();
        let frame = FrameUpdate {
            release_generation: None,
            tree_opening: None,
            guide_panels: Default::default(),
            guide_cutouts: Vec::new(),
            pan_edge: false,
            tooltip_pointer: None,
            tooltip_node: None,
            game_panel: None,
            target: None,
            tree: true,
            captured_at: Instant::now(),
            size: (1200, 800),
            surface: TreeSurface::default(),
            registration: Some(Registration {
                scale: 1.,
                tx: 0.,
                ty: 0.,
                confidence: 1.,
            }),
            nodes,
            ascendancy: None,
            guide_evidence: None,
            known_endpoints: Vec::new(),
            active_links: BTreeSet::new(),
            locked: false,
        };
        let snapshot = serde_json::from_value(json!({
            "mode":"game","tree":true,"revision":1,"viewport":[1200,800]
        }))
        .unwrap();
        (graph, frame, selection, snapshot)
    }

    fn captured_power_map(frame: &FrameUpdate) -> SiteMap {
        let (width, height) = frame.size;
        let area = Rect {
            x: 0.,
            y: 0.,
            width: width.into(),
            height: height.into(),
        };
        SiteMap {
            revision: 1,
            frame_id: 88,
            rect: area,
            stage: area,
            blocked: vec![],
            image: Arc::new(image::RgbImage::new(width, height)),
            registration: frame.registration.unwrap(),
            power_layer: true,
        }
    }

    #[test]
    fn safe_drag_clears_only_camera_overlays_and_redraws_from_the_next_capture() {
        let (graph, mut frame, selection, mut snapshot) = search_fixture();
        snapshot.node_power = true;
        frame.release_generation = Some(1);
        let mut state = PlanningState::new(Arc::new(Vec::new()));
        state.revision = snapshot.revision;
        state.map = Some(captured_power_map(&frame));
        let tick = |state: &mut PlanningState, frame: &FrameUpdate| {
            state.tick(
                Some(&snapshot),
                Some(&selection),
                Some(&graph),
                frame,
                (1200., 800.),
                true,
                true,
            )
        };
        let projection = |commands: Vec<HostCommand>| {
            commands.into_iter().find_map(|c| match c {
                HostCommand::Projection { projection, .. } => Some(projection),
                _ => None,
            })
        };
        let before = projection(tick(&mut state, &frame)).unwrap();
        assert_eq!(before["power_layer"], true);
        assert!(!before["nodes"].as_array().unwrap().is_empty());
        assert!(!before["paths"].as_array().unwrap().is_empty());
        state.set_camera_hidden(true);
        assert_eq!(projection(tick(&mut state, &frame)), Some(Value::Null));
        assert_eq!(state.revision, snapshot.revision);
        assert!(tick(&mut state, &frame).is_empty());
        state.set_camera_hidden(false);
        frame.release_generation = Some(2);
        frame.captured_at = Instant::now();
        frame.registration.as_mut().unwrap().tx += 30.;
        for node in &mut frame.nodes {
            node.x += 30.;
        }
        let after = projection(tick(&mut state, &frame)).unwrap();
        assert_eq!(after["power_layer"], true);
        assert_eq!(after["frame_id"], before["frame_id"]);
        assert_ne!(after["matrix"], before["matrix"]);
        assert_ne!(after["nodes"], before["nodes"]);
        assert_ne!(after["paths"], before["paths"]);
    }

    #[test]
    fn lost_power_canvas_recenters_the_hidden_planner_once() {
        let (graph, mut frame, selection, mut snapshot) = search_fixture();
        snapshot.node_power = true;
        frame.release_generation = Some(3);
        let mut state = PlanningState::new(Arc::new(vec![]));
        state.revision = snapshot.revision;
        let mut map = captured_power_map(&frame);
        map.registration.tx += 10000.;
        assert!(map.misses_game_nodes(&frame));
        state.map = Some(map);
        let tick = |state: &mut PlanningState| {
            state.tick(
                Some(&snapshot),
                Some(&selection),
                Some(&graph),
                &frame,
                (1200., 800.),
                true,
                false,
            )
        };
        let id = tick(&mut state)
            .into_iter()
            .find_map(|c| match c {
                HostCommand::Eval(id, script) if script.contains("recenterPowerTree(1,88)") => {
                    Some(id)
                }
                _ => None,
            })
            .expect("a registered but offscreen power canvas should recover");
        state.on_evaluation(id, Value::Bool(true));
        assert!(!tick(&mut state).iter().any(
            |c| matches!(c,HostCommand::Eval(_,script) if script.contains("recenterPowerTree"))
        ));
    }

    #[test]
    fn recalculated_power_replaces_the_bitmap_on_the_same_game_capture() {
        let (graph, mut frame, selection, mut snapshot) = search_fixture();
        frame.release_generation = Some(1);
        snapshot.node_power = true;
        let mut state = PlanningState::new(Arc::new(vec![]));
        state.revision = snapshot.revision;
        state.map = Some(captured_power_map(&frame));
        let render = |state: &mut PlanningState, snap: &Snapshot| {
            state
                .tick(
                    Some(snap),
                    Some(&selection),
                    Some(&graph),
                    &frame,
                    (1200., 800.),
                    true,
                    false,
                )
                .into_iter()
                .find_map(|command| match command {
                    HostCommand::Projection { projection, .. } => Some(projection),
                    _ => None,
                })
        };
        assert_eq!(render(&mut state, &snapshot).unwrap()["frame_id"], 88);
        snapshot.revision = Some(2);
        snapshot.node_power_loading = true;
        assert_ne!(render(&mut state, &snapshot).unwrap()["power_layer"], true);
        snapshot.revision = Some(3);
        snapshot.node_power_loading = false;
        render(&mut state, &snapshot);
        let mut map = captured_power_map(&frame);
        map.revision = 3;
        map.frame_id = 89;
        state.map = Some(map);
        let updated = render(&mut state, &snapshot)
            .expect("publish the recalculated effect without another game input");
        assert_eq!(updated["power_layer"], true);
        assert_eq!(updated["frame_id"], 89);
        assert!(render(&mut state, &snapshot).is_none());
        state.map.as_mut().unwrap().frame_id = 90;
        assert_eq!(render(&mut state, &snapshot).unwrap()["frame_id"], 90);
        snapshot.mode = Mode::Planner;
        snapshot.revision = Some(4);
        assert_eq!(render(&mut state, &snapshot), Some(Value::Null));
        snapshot.mode = Mode::Game;
        snapshot.revision = Some(5);
        render(&mut state, &snapshot);
        let mut returned = captured_power_map(&frame);
        returned.revision = 5;
        returned.frame_id = 91;
        state.map = Some(returned);
        let restored = render(&mut state, &snapshot)
            .expect("mode round trip must not wait for another screen read");
        assert_eq!(restored["power_layer"], true);
        assert_eq!(restored["frame_id"], 91);
    }

    #[test]
    fn released_projection_survives_idle_without_timer_redraws() {
        let (graph, mut frame, selection, mut snapshot) = override_projection_fixture();
        frame.release_generation = Some(1);
        frame.captured_at = Instant::now() - Duration::from_secs(10);
        let mut state = PlanningState::new(Arc::new(Vec::new()));
        let tick = |state: &mut PlanningState, frame: &FrameUpdate, snapshot: &Snapshot| {
            state.tick(
                Some(snapshot),
                Some(&selection),
                Some(&graph),
                frame,
                (1200., 800.),
                true,
                true,
            )
        };
        assert!(tick(&mut state, &frame, &snapshot).iter().any(
            |cmd| matches!(cmd, HostCommand::Projection { projection, .. } if !projection.is_null())
        ));
        state.last_render = Instant::now() - Duration::from_secs(5);
        snapshot.highlight_colors.missing = "#abcdef".into();
        assert!(!tick(&mut state, &frame, &snapshot)
            .iter()
            .any(|cmd| matches!(cmd, HostCommand::Projection { .. })));
        frame.captured_at = Instant::now();
        assert!(tick(&mut state, &frame, &snapshot).iter().any(
            |cmd| matches!(cmd, HostCommand::Projection { projection, .. } if !projection.is_null())
        ));
        frame.release_generation = None;
        frame.captured_at = Instant::now() - Duration::from_secs(10);
        assert!(tick(&mut state, &frame, &snapshot).iter().any(
            |cmd| matches!(cmd, HostCommand::Projection { projection, .. } if projection.is_null())
        ));
    }

    #[test]
    fn highlight_colors_repaint_a_stationary_projection_and_fall_back_per_kind() {
        let (graph, frame, selection, _) = override_projection_fixture();
        let mut state = PlanningState::new(Arc::new(vec![]));
        let mut render = |colors: Value| {
            let snapshot = serde_json::from_value(json!({
                "mode":"game", "tree":true, "revision":1, "viewport":[1200,800],
                "show_allocated":true, "search_query":"one", "search_ids":[1],
                "highlight_colors":colors
            }))
            .unwrap();
            state
                .tick(
                    Some(&snapshot),
                    Some(&selection),
                    Some(&graph),
                    &frame,
                    (1200., 800.),
                    true,
                    false,
                )
                .into_iter()
                .find_map(|cmd| match cmd {
                    HostCommand::Projection { projection, .. } => Some(projection),
                    _ => None,
                })
        };
        let defaults = render(Value::Null).expect("first projection");
        let custom = json!({
            "missing":"#2244CC", "incorrect":"#228844", "completed":"#aa3388", "search":"#dddd00"
        });
        let recolored = render(custom.clone()).expect("color change must repaint immediately");
        assert!(render(custom).is_none());
        let partial = render(json!({"missing":"#112233", "incorrect":"#bad",
                                    "completed":42, "search":"#aa0011ff"}))
        .unwrap();
        for (kind, original, changed, fallback) in [
            ("missing", "#00e5ff", "#2244cc", "#112233"),
            ("incorrect", "#ff3545", "#228844", "#ff3545"),
            ("completed", "#68b8c4", "#aa3388", "#68b8c4"),
            ("search", "#ff6767", "#dddd00", "#ff6767"),
        ] {
            for (projection, color) in [
                (&defaults, original),
                (&recolored, changed),
                (&partial, fallback),
            ] {
                let nodes = projection["nodes"].as_array().unwrap();
                assert!(
                    nodes.iter().any(|n| n["kind"] == kind),
                    "fixture needs {kind}"
                );
                let paths = projection["paths"].as_array().unwrap();
                assert!(
                    nodes
                        .iter()
                        .chain(paths)
                        .filter(|shape| shape["kind"] == kind)
                        .all(|shape| shape["color"] == color),
                    "{kind} must use {color}"
                );
            }
        }
    }

    #[test]
    fn mixed_override_plan_keeps_verified_shared_main_tree_differences() {
        let (graph, frame, selection, snapshot) = override_projection_fixture();
        let mut state = PlanningState::new(Arc::new(vec![]));
        let projection = state
            .tick(
                Some(&snapshot),
                Some(&selection),
                Some(&graph),
                &frame,
                (1200., 800.),
                true,
                true,
            )
            .into_iter()
            .find_map(|command| match command {
                HostCommand::Projection { projection, .. } => Some(projection),
                _ => None,
            })
            .expect("valid class and ascendancy overrides must not suppress ordinary comparisons");
        let markers: Vec<_> = projection["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|node| (node["x"].as_f64().unwrap(), node["kind"].as_str().unwrap()))
            .collect();
        assert_eq!(
            markers,
            vec![(400., "missing"), (550., "missing"), (700., "incorrect")]
        );
        let paths = projection["paths"].as_array().unwrap();
        assert_eq!(paths.len(), 2);
        assert!(paths.iter().all(|path| path["kind"] == "missing"));
        // The branch's intended geometry is not an actual-wheel comparison.
        assert!(markers.iter().all(|(x, _)| *x < 1200.));
    }

    #[test]
    fn replacement_search_projects_one_verified_main_tree_position() {
        let (graph, frame, selection, mut snapshot) = override_projection_fixture();
        snapshot.search_query = Some("Different planner result".into());
        snapshot.search_ids = vec![102, 102, 171];
        let explicit =
            fixture_projection(&frame, &selection, &graph, &snapshot, (1200., 800.), None);
        assert_eq!(projected_search_positions(&explicit), vec![(400, 300)]);
        snapshot.search_ids.push(2);
        let duplicate =
            fixture_projection(&frame, &selection, &graph, &snapshot, (1200., 800.), None);
        assert_eq!(projected_search_positions(&duplicate), vec![(400, 300)]);
        snapshot.search_ids.clear();
        snapshot.search_query = Some("Distinct Arcane Damage".into());
        let fallback =
            fixture_projection(&frame, &selection, &graph, &snapshot, (1200., 800.), None);
        assert_eq!(projected_search_positions(&fallback), vec![(400, 300)]);
    }

    #[test]
    fn fallback_search_uses_effective_class_text_and_recomputes_on_class_change() {
        let (graph, frame, alpha, mut snapshot) = override_projection_fixture();
        let mut beta = alpha.clone();
        beta.nodes = vec![1, 2, 3];
        beta.ascendancy = Some("Beta".into());
        let mut state = SearchMatches::default();
        let mut render = |selection: Option<&BuildSelection>, snapshot: &Snapshot| {
            state.update(snapshot, selection, &graph);
            projected_search_positions(&make_projection(
                &frame,
                selection,
                &graph,
                snapshot,
                (1200., 800.),
                None,
                &state.ids,
                &[],
                false,
                None,
            ))
        };
        snapshot.search_query = Some("Distinct Arcane Damage".into());
        assert_eq!(render(Some(&alpha), &snapshot), vec![(400, 300)]);
        assert!(
            render(Some(&beta), &snapshot).is_empty(),
            "same query must not preserve another class's variant ring"
        );
        assert!(
            render(None, &snapshot).is_empty(),
            "unknown class defaults to base text, not every replacement"
        );
        snapshot.search_query = Some("Different stat".into());
        assert_eq!(render(Some(&beta), &snapshot), vec![(400, 300)]);
        assert!(
            render(Some(&alpha), &snapshot).is_empty(),
            "effective replacement text supersedes the original stat"
        );
        // Explicit site result IDs still represent their exact positions.
        snapshot.search_ids = vec![102];
        assert_eq!(render(Some(&beta), &snapshot), vec![(400, 300)]);
    }

    #[test]
    fn safe_planning_click_waits_for_new_pixels_and_rejects_a_moved_node() {
        let (graph, mut frame, selection, mut snapshot) = override_projection_fixture();
        frame.release_generation = Some(1);
        frame.captured_at = Instant::now() - Duration::from_secs(30);
        snapshot.mode = Mode::Planning;
        let dims = (1200., 800.);
        let mut state = PlanningState::new(Arc::new(vec![]));
        state.revision = snapshot.revision;
        state.last_target_generation = 1;
        state.last_targets = make_targets(&frame, &graph, &snapshot, dims);
        state.queue_click(
            2,
            400.,
            300.,
            1,
            1,
            Some(&snapshot),
            &frame,
            dims,
            Some(&selection),
            Some(&graph),
        );
        let pending = state
            .pending
            .as_ref()
            .expect("a held target can still be clicked");
        assert!(pending.release_point.is_some());
        let clicked_at = pending.requested;
        state.tick(
            Some(&snapshot),
            Some(&selection),
            Some(&graph),
            &frame,
            dims,
            true,
            true,
        );
        assert!(state.pending.as_ref().unwrap().release_point.is_some());
        frame.captured_at = clicked_at + Duration::from_millis(1);
        frame.nodes.iter_mut().find(|n| n.id == 2).unwrap().x += 128.;
        state.tick(
            Some(&snapshot),
            Some(&selection),
            Some(&graph),
            &frame,
            dims,
            true,
            true,
        );
        assert!(state.pending.is_none());
    }

    #[test]
    fn planning_click_acknowledges_the_allocated_replacement_slot() {
        let (graph, frame, selection, mut snapshot) = override_projection_fixture();
        snapshot.mode = Mode::Planning;
        let mut state = PlanningState::new(Arc::new(vec![]));
        state.revision = snapshot.revision;
        state.last_target_generation = 1;
        state.last_targets = make_targets(&frame, &graph, &snapshot, (1200., 800.));
        state.queue_click(
            2,
            400.,
            300.,
            1,
            1,
            Some(&snapshot),
            &frame,
            (1200., 800.),
            Some(&selection),
            Some(&graph),
        );
        assert!(
            state.pending.unwrap().was_allocated,
            "a planner click targets the slot, not the base skill ID"
        );
    }

    #[test]
    fn planned_ascendancy_reference_is_independent_of_game_camera_and_revision_safe() {
        let (graph, _, mut selection, mut snapshot) = override_projection_fixture();
        let frame = FrameUpdate::absent(false);
        let mut state = PlanningState::new(Arc::new(vec![]));
        let mut render = |selection: Option<&BuildSelection>, snapshot: &Snapshot| {
            state
                .tick(
                    Some(snapshot),
                    selection,
                    Some(&graph),
                    &frame,
                    (1200., 800.),
                    true,
                    false,
                )
                .into_iter()
                .find_map(|cmd| match cmd {
                    HostCommand::Script(script) => {
                        let payload = script
                            .strip_prefix("window.__overexile?.setAscendancyGuide?.(")?
                            .strip_suffix(')')?;
                        let (value, revision) = payload.rsplit_once(',')?;
                        assert_eq!(revision.parse::<u64>().unwrap(), snapshot.revision.unwrap());
                        Some(serde_json::from_str::<Value>(value).unwrap())
                    }
                    _ => None,
                })
        };
        let guide = render(Some(&selection), &snapshot)
            .expect("guide-only branch reference needs no game registration");
        assert_eq!(guide["name"], "Alternate Alpha");
        let nodes = guide["nodes"].as_array().unwrap();
        assert_eq!(nodes.len(), 3);
        assert_eq!(
            nodes.iter().find(|n| n["start"] == true).unwrap()["name"],
            "Alternate Alpha"
        );
        let selected: Vec<_> = nodes.iter().filter(|n| n["selected"] == true).collect();
        assert_eq!(selected.len(), 1);
        assert_eq!(selected[0]["name"], "Different Alpha Notable");
        assert_eq!(selected[0]["notable"], true);
        assert!(nodes.iter().all(|n| ["x", "y"]
            .iter()
            .all(|k| (0.0..=1.0).contains(&n[*k].as_f64().unwrap()))));
        let paths = guide["paths"].as_array().unwrap();
        assert_eq!(paths.len(), 2);
        assert_eq!(paths.iter().filter(|p| p["selected"] == true).count(), 1);
        let arc = paths
            .iter()
            .find(|p| p["points"].as_array().unwrap().len() > 2)
            .expect("public curved edge retained");
        let mid = &arc["points"].as_array().unwrap()[arc["points"].as_array().unwrap().len() / 2];
        assert!(
            mid[0].as_f64().unwrap() > 0.6 && mid[1].as_f64().unwrap() > 0.6,
            "arc is not replaced with its straight chord"
        );
        assert!(
            render(Some(&selection), &snapshot).is_none(),
            "stationary reference is coalesced"
        );
        snapshot.revision = Some(2);
        assert_eq!(
            render(Some(&selection), &snapshot).unwrap(),
            guide,
            "new site revision republishes reference"
        );
        selection.nodes.retain(|id| *id != 171);
        selection.nodes.push(72);
        let changed =
            render(Some(&selection), &snapshot).expect("changed planned branch choices republish");
        assert_eq!(
            changed["nodes"]
                .as_array()
                .unwrap()
                .iter()
                .find(|n| n["selected"] == true)
                .unwrap()["name"],
            "Other Branch Passive"
        );
        assert!(
            render(None, &snapshot).unwrap().is_null(),
            "no current plan clears the guide"
        );
        assert!(render(None, &snapshot).is_none(), "clear is coalesced");
    }

    #[test]
    fn independent_allocations_do_not_create_a_false_red_connection() {
        let (graph, mut frame, mut selection, snapshot) = search_fixture();
        selection.nodes = vec![1];
        frame.nodes.iter_mut().filter(|n| n.id == 2).for_each(|n| {
            n.allocation = Allocation::Allocated;
        });
        let projection =
            fixture_projection(&frame, &selection, &graph, &snapshot, (1200., 800.), None);
        assert!(projection["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|node| { node["x"] == 400. && node["y"] == 300. && node["kind"] == "incorrect" }));
        assert!(
            projection["paths"].as_array().unwrap().is_empty(),
            "an allocated jewel-enabled node does not prove its graph edge was lit"
        );
        let mut state = PlanningState::new(Arc::new(vec![]));
        let mut render = |frame: &FrameUpdate| {
            state
                .tick(
                    Some(&snapshot),
                    Some(&selection),
                    Some(&graph),
                    frame,
                    (1200., 800.),
                    true,
                    false,
                )
                .into_iter()
                .find_map(|command| match command {
                    HostCommand::Projection { projection, .. } => Some(projection),
                    _ => None,
                })
                .unwrap()
        };
        assert!(render(&frame)["paths"].as_array().unwrap().is_empty());
        // A later scan proves the edge without changing either endpoint.
        // Its independent change must invalidate the render key.
        frame.active_links.insert((1, 2));
        let lit = render(&frame);
        assert_eq!(lit["paths"].as_array().unwrap().len(), 1);
        assert_eq!(lit["paths"][0]["kind"], "incorrect");
        frame.active_links.clear();
        assert!(render(&frame)["paths"].as_array().unwrap().is_empty());
    }

    fn projected_search_positions(projection: &Value) -> Vec<(u64, u64)> {
        let mut positions: Vec<_> = projection["nodes"]
            .as_array()
            .expect("registered node projection")
            .iter()
            .filter(|n| n["kind"] == "search")
            .map(|n| {
                (
                    n["x"].as_f64().unwrap() as u64,
                    n["y"].as_f64().unwrap() as u64,
                )
            })
            .collect();
        positions.sort_unstable();
        positions
    }

    #[test]
    fn off_build_switch_changes_candidates_and_marks_only_the_current_scope() {
        let (mut graph, mut frame, selection, mut s) = search_fixture();
        graph.nodes.get_mut(&2).unwrap().neighbors.push(4);
        graph.nodes.get_mut(&4).unwrap().neighbors.push(2);
        frame.tree_opening = Some(1);
        let mut state = PlanningState::new(Arc::new(vec![]));
        let mut render = |s: &Snapshot| {
            let commands = state.tick(
                Some(s),
                Some(&selection),
                Some(&graph),
                &frame,
                (1200., 800.),
                true,
                true,
            );
            let mut script = String::new();
            let mut rings = 0;
            for cmd in commands {
                match cmd {
                    HostCommand::Script(js) if js.contains("setPassiveCandidates") => script = js,
                    HostCommand::Projection { projection, .. } => {
                        rings = projection["nodes"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .filter(|n| n["kind"] == "next")
                            .count()
                    }
                    _ => {}
                }
            }
            (script, rings)
        };
        let (on, _) = render(&s);
        assert!(on.contains(r#""routes":[]"#));
        s.passive_off_build = true;
        s.revision = Some(2);
        let (off, _) = render(&s);
        assert!(off.contains(r#""path":[2,4]"#), "{off}");
        s.next_passive_target = Some(4);
        s.revision = Some(3);
        assert_eq!(render(&s).1, 2);
        s.passive_off_build = false;
        s.revision = Some(4);
        assert_eq!(render(&s).1, 0);
    }

    #[test]
    fn standalone_side_panels_do_not_prepare_passive_routes() {
        let (graph, _, selection, mut snapshot) = search_fixture();
        let frame = FrameUpdate::absent(false);
        let mut state = PlanningState::new(Arc::new(vec![]));
        snapshot.mode = Mode::Guide;
        snapshot.tree = false;
        for revision in 1..4 {
            snapshot.revision = Some(revision);
            let commands = state.tick(
                Some(&snapshot),
                Some(&selection),
                Some(&graph),
                &frame,
                (1200., 800.),
                true,
                true,
            );
            assert!(state.planner_build.is_none());
            assert!(!commands.iter().any(|command| matches!(command,
                HostCommand::Script(script) if script.contains("setPassive"))));
        }
    }

    #[test]
    fn clicks_and_searches_keep_spent_passives_outside_the_viewport() {
        let (mut graph, mut frame, mut selection, mut snapshot) = search_fixture();
        graph.nodes.get_mut(&4).unwrap().neighbors = vec![2];
        selection.nodes.push(4);
        frame.tree_opening = Some(2);
        let mut state = PlanningState::new(Arc::new(vec![]));
        let mut candidates = |frame: &FrameUpdate, selection: &BuildSelection, s: &Snapshot| {
            state
                .tick(
                    Some(s),
                    Some(selection),
                    Some(&graph),
                    frame,
                    (1200., 800.),
                    true,
                    true,
                )
                .into_iter()
                .find_map(|cmd| match cmd {
                    HostCommand::Script(js) if js.contains("setPassiveCandidates") => Some(js),
                    _ => None,
                })
                .unwrap()
        };
        let first = candidates(&frame, &selection, &snapshot);
        assert!(first.contains(r#""path":[2,4]"#), "{first}");
        frame.nodes.retain(|n| n.id != 1);
        selection.selected_ids = vec![4];
        selection.search_query = Some("life".into());
        selection.search_ids = vec![2, 4];
        snapshot.revision = Some(2);
        let refreshed = candidates(&frame, &selection, &snapshot);
        assert!(refreshed.contains(r#""path":[2,4]"#), "{refreshed}");
        frame
            .nodes
            .iter_mut()
            .find(|n| n.id == 2)
            .unwrap()
            .allocation = Allocation::Allocated;
        assert!(candidates(&frame, &selection, &snapshot).contains(r#""path":[4]"#));
        frame
            .nodes
            .iter_mut()
            .find(|n| n.id == 2)
            .unwrap()
            .allocation = Allocation::Unallocated;
        assert!(candidates(&frame, &selection, &snapshot).contains(r#""path":[2,4]"#));
    }

    #[test]
    fn publishes_auto_candidates_before_selection_and_refreshes_only_for_progress_or_revision() {
        let (mut graph, mut frame, mut selection, mut snapshot) = search_fixture();
        graph.nodes.get_mut(&4).unwrap().neighbors = vec![2];
        selection.nodes.push(4);
        frame.tree_opening = Some(2);
        let mut state = PlanningState::new(Arc::new(vec![]));
        let mut render = |f: &FrameUpdate, s: &Snapshot| {
            state
                .tick(
                    Some(s),
                    Some(&selection),
                    Some(&graph),
                    f,
                    (1200., 800.),
                    true,
                    true,
                )
                .into_iter()
                .find_map(|cmd| match cmd {
                    HostCommand::Script(script) if script.contains("setPassiveCandidates") => {
                        Some(script)
                    }
                    _ => None,
                })
        };
        assert!(render(&frame, &snapshot)
            .unwrap()
            .contains(r#""path":[2,4]"#));
        frame
            .nodes
            .iter_mut()
            .find(|n| n.id == 3)
            .unwrap()
            .allocation = Allocation::Allocated;
        assert!(render(&frame, &snapshot).is_none());
        frame
            .nodes
            .iter_mut()
            .find(|n| n.id == 2)
            .unwrap()
            .allocation = Allocation::Allocated;
        assert!(render(&frame, &snapshot).unwrap().contains(r#""path":[4]"#));
        snapshot.revision = Some(2);
        assert!(render(&frame, &snapshot).unwrap().contains(r#""path":[4]"#));
        frame
            .nodes
            .iter_mut()
            .find(|n| n.id == 4)
            .unwrap()
            .allocation = Allocation::Allocated;
        assert!(render(&frame, &snapshot)
            .unwrap()
            .contains(r#""routes":[]"#));
    }

    #[test]
    fn reopening_confirms_linked_candidates_before_camera_registration() {
        let (mut graph, mut frame, mut selection, snapshot) = search_fixture();
        graph.nodes.get_mut(&4).unwrap().neighbors = vec![2];
        selection.nodes.push(4);
        frame.tree_opening = Some(2);
        frame.nodes.clear();
        frame.registration = None;
        let mut state = PlanningState::new(Arc::new(vec![]));
        let render = |state: &mut PlanningState, frame: &FrameUpdate| {
            let commands = state.tick(
                Some(&snapshot),
                Some(&selection),
                Some(&graph),
                frame,
                (1200., 800.),
                true,
                true,
            );
            assert!(!commands.iter().any(|cmd| matches!(cmd,
                HostCommand::Projection { projection, .. } if !projection.is_null()
            )));
            commands.into_iter().find_map(|cmd| match cmd {
                HostCommand::Script(js) if js.contains("setPassiveCandidates") => Some(js),
                _ => None,
            })
        };
        assert!(
            render(&mut state, &frame).is_none(),
            "wait for visual evidence"
        );
        state.player_spent = Some(Arc::new(BTreeSet::from([1, 2])));
        let candidates = render(&mut state, &frame).unwrap();
        assert!(candidates.contains(r#""path":[4]"#));
        assert!(
            render(&mut state, &frame).is_none(),
            "send the same routes once"
        );
        // The capture mailbox may skip the intervening closed frame.
        frame.tree_opening = Some(3);
        assert_eq!(render(&mut state, &frame), Some(candidates));
    }

    #[test]
    fn player_passives_resume_the_route_after_close_without_reusing_screen_positions() {
        let (mut graph, mut frame, mut selection, mut snapshot) = search_fixture();
        graph.nodes.get_mut(&4).unwrap().neighbors = vec![2];
        selection.nodes.push(4);
        frame.target = Some(GameTarget {
            game: Game::Poe2,
            id: 1,
            focused: true,
            viewport: Viewport {
                x: 0,
                y: 0,
                width: 1200,
                height: 800,
            },
        });
        frame.nodes.retain(|n| n.id == 4);
        frame.nodes[0].allocation = Allocation::Unallocated;
        snapshot.next_passive_target = Some(4);
        snapshot.planner_ptr = Some(false);
        snapshot.player_passives = Some(overlay::PlayerPassives {
            session: 1,
            tree_version: 5,
            nodes: vec![1, 2],
        });
        let mut state = PlanningState::new(Arc::new(vec![]));
        let mut sync = GuideSync::new();
        let start = Instant::now();
        let mut render =
            |frame: &mut FrameUpdate, snapshot: &Snapshot, tick, opening: Option<u64>| {
                frame.tree = opening.is_some();
                frame.tree_opening = opening;
                frame.captured_at = start + Duration::from_secs(tick);
                sync.reconcile(
                    None,
                    Some(&selection),
                    Some(&graph),
                    Some(frame),
                    Some(snapshot),
                    true,
                );
                state.set_guide_state(&sync, Some(snapshot));
                let commands = state.tick(
                    Some(snapshot),
                    Some(&selection),
                    Some(&graph),
                    frame,
                    (1200., 800.),
                    frame.tree,
                    true,
                );
                commands
                    .into_iter()
                    .find_map(|cmd| match cmd {
                        HostCommand::Projection { projection, .. } => {
                            projection["nodes"].as_array().cloned()
                        }
                        _ => None,
                    })
                    .unwrap_or_default()
            };
        let step = |marks: &[Value]| {
            marks
                .iter()
                .find(|n| n["kind"] == "next")
                .and_then(|n| n["step"].as_u64())
        };
        let marks = render(&mut frame, &snapshot, 0, Some(1));
        assert_eq!(
            step(&marks),
            Some(1),
            "offscreen points from the character already count"
        );
        assert!(
            marks.iter().all(|n| n["x"] == 700.),
            "no remembered coordinates"
        );
        assert!(render(&mut frame, &snapshot, 1, None).is_empty());
        frame.nodes[0].x = 620.;
        let marks = render(&mut frame, &snapshot, 35, Some(2));
        assert_eq!(step(&marks), Some(1));
        assert!(marks.iter().all(|n| n["x"] == 620.));
        // A purchase persists even after the player closes the tree and
        // the next view cannot read this node's color.
        frame.nodes[0].allocation = Allocation::Allocated;
        assert_eq!(step(&render(&mut frame, &snapshot, 36, Some(2))), None);
        render(&mut frame, &snapshot, 37, None);
        frame.nodes[0].allocation = Allocation::Unknown;
        snapshot.show_allocated = true;
        snapshot.revision = Some(2);
        let marks = render(&mut frame, &snapshot, 75, Some(3));
        assert_eq!(step(&marks), None);
        assert!(marks.iter().any(|n| n["kind"] == "completed"));
        // A single clearly visible refund also updates the suggestions
        // immediately, independently of the file's two-capture rule.
        frame.nodes[0].allocation = Allocation::Unallocated;
        assert_eq!(step(&render(&mut frame, &snapshot, 76, Some(3))), Some(1));
        render(&mut frame, &snapshot, 77, None);
        frame.nodes[0].allocation = Allocation::Unknown;
        assert_eq!(step(&render(&mut frame, &snapshot, 95, Some(4))), Some(1));
        snapshot.player_passives.as_mut().unwrap().session = 2;
        snapshot.player_passives.as_mut().unwrap().nodes = vec![1];
        snapshot.revision = Some(3);
        assert_eq!(step(&render(&mut frame, &snapshot, 96, Some(4))), Some(2));
    }

    #[test]
    fn next_passives_advance_and_stay_independent_of_search_and_the_native_guide() {
        let (mut graph, mut frame, mut selection, mut snapshot) = search_fixture();
        graph.nodes.get_mut(&4).unwrap().neighbors = vec![2];
        frame.tree_opening = Some(1);
        selection.nodes.push(4);
        snapshot.next_passive_target = Some(4);
        snapshot.search_query = Some("Life".into());
        let mut state = PlanningState::new(Arc::new(vec![]));
        state.set_guide_state(
            &GuideSync {
                current: true,
                ..GuideSync::new()
            },
            Some(&snapshot),
        );
        let render = |state: &mut PlanningState, frame: &FrameUpdate, snapshot: &Snapshot| {
            let commands = state.tick(
                Some(snapshot),
                Some(&selection),
                Some(&graph),
                frame,
                (1200., 800.),
                true,
                true,
            );
            let nodes = commands
                .iter()
                .find_map(|cmd| match cmd {
                    HostCommand::Projection { projection, .. } => {
                        projection["nodes"].as_array().cloned()
                    }
                    _ => None,
                })
                .unwrap();
            assert!(nodes.iter().any(|n| n["kind"] == "search"));
            nodes
                .into_iter()
                .filter(|n| n["kind"] == "next")
                .map(|n| (n["x"].as_f64().unwrap() as u32, n["step"].as_u64().unwrap()))
                .collect::<Vec<_>>()
        };
        assert_eq!(render(&mut state, &frame, &snapshot), [(400, 1), (700, 2)]);
        frame
            .nodes
            .iter_mut()
            .find(|n| n.id == 2)
            .unwrap()
            .allocation = Allocation::Allocated;
        assert_eq!(render(&mut state, &frame, &snapshot), [(700, 1)]);
        // The spent predecessor is now beyond the short-lived geometry cache.
        let mut panned = frame.clone();
        panned.nodes.retain(|n| n.id != 2);
        assert_eq!(render(&mut state, &panned, &snapshot), [(700, 1)]);
        // A visible refund overrides a remembered point.
        frame
            .nodes
            .iter_mut()
            .find(|n| n.id == 2)
            .unwrap()
            .allocation = Allocation::Unallocated;
        assert_eq!(render(&mut state, &frame, &snapshot), [(400, 1), (700, 2)]);
        frame
            .nodes
            .iter_mut()
            .find(|n| n.id == 2)
            .unwrap()
            .allocation = Allocation::Allocated;
        assert_eq!(render(&mut state, &frame, &snapshot), [(700, 1)]);
        panned.tree_opening = Some(2);
        assert_eq!(render(&mut state, &panned, &snapshot), [(700, 2)]);
        // A known layout mismatch must never mark reused IDs on another tree.
        frame.guide_evidence = Some(Arc::new(GuideEvidence {
            revision: Some(graph.tree_version + 1),
            alternate_layout: None,
            states: Vec::new(),
            links: Vec::new(),
        }));
        assert!(render(&mut state, &frame, &snapshot).is_empty());
        frame.guide_evidence = None;
        snapshot.revision = Some(2);
        snapshot.next_passive_target = None;
        assert!(render(&mut state, &frame, &snapshot).is_empty());
    }

    #[test]
    fn poe2_planned_path_switch_repaints_over_the_native_guide_on_the_same_game_frame() {
        let (graph, mut frame, selection, mut snapshot) = search_fixture();
        frame.release_generation = Some(1);
        frame
            .nodes
            .iter_mut()
            .find(|n| n.id == 3)
            .unwrap()
            .allocation = Allocation::Allocated;
        snapshot.search_query = Some("Life".into());
        snapshot.show_allocated = true;
        snapshot.highlight_colors.missing = "#a781ff".into();
        snapshot.node_power = true;
        snapshot.node_power_key = Some("damage:fixture".into());
        let mut state = PlanningState::new(Arc::new(vec![]));
        state.revision = snapshot.revision;
        state.map = Some(captured_power_map(&frame));
        let render = |state: &mut PlanningState, snapshot: &Snapshot, native: bool| {
            state.set_guide_state(
                &GuideSync {
                    current: native,
                    ..GuideSync::new()
                },
                Some(snapshot),
            );
            state
                .tick(
                    Some(snapshot),
                    Some(&selection),
                    Some(&graph),
                    &frame,
                    (1200., 800.),
                    true,
                    false,
                )
                .into_iter()
                .find_map(|c| match c {
                    HostCommand::Projection { projection, .. } => Some(projection),
                    _ => None,
                })
        };
        let mut fallback = render(&mut state, &snapshot, false).unwrap();
        for layer in ["nodes", "paths"] {
            let shapes = fallback[layer].as_array().unwrap();
            assert!(shapes
                .iter()
                .any(|s| s["kind"] == "missing" && s["color"] == "#a781ff"));
        }
        let native = render(&mut state, &snapshot, true).unwrap();
        snapshot.highlight_poe2_planned_path = true;
        assert_eq!(
            render(&mut state, &snapshot, true).as_ref(),
            Some(&fallback)
        );
        assert!(render(&mut state, &snapshot, true).is_none());
        snapshot.highlight_poe2_planned_path = false;
        assert_eq!(render(&mut state, &snapshot, true).as_ref(), Some(&native));
        assert_eq!(
            render(&mut state, &snapshot, false).as_ref(),
            Some(&fallback)
        );
        for layer in ["nodes", "paths"] {
            fallback[layer]
                .as_array_mut()
                .unwrap()
                .retain(|s| s["kind"] != "missing");
        }
        assert_eq!(native, fallback);
        for kind in ["search", "incorrect", "completed"] {
            assert!(native["nodes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|s| s["kind"] == kind));
        }
        assert_eq!(native["power_layer"], true);
    }

    #[test]
    fn actual_search_retains_comparison_and_power_and_clears_immediately() {
        let (graph, frame, mut selection, mut snapshot) = search_fixture();
        let mut state = PlanningState::new(Arc::new(vec![]));
        snapshot.node_power = true;
        snapshot.node_power_key = Some("damage:fixture".into());
        state.revision = snapshot.revision;
        state.last_capture = Instant::now();
        state.map = Some(captured_power_map(&frame));
        let mut render = |selection: &BuildSelection, snapshot: &Snapshot| {
            let commands = state.tick(
                Some(snapshot),
                Some(selection),
                Some(&graph),
                &frame,
                (1200., 800.),
                true,
                false,
            );
            assert!(
                !commands.iter().any(|c| matches!(c, HostCommand::Eval(..))),
                "A node search does not need a new site capture"
            );
            commands.into_iter().find_map(|c| match c {
                HostCommand::Projection { projection, .. } => Some(projection),
                _ => None,
            })
        };

        let ordinary = render(&selection, &snapshot).unwrap();
        assert_eq!(ordinary["nodes"].as_array().unwrap().len(), 1);
        assert_eq!(ordinary["paths"].as_array().unwrap().len(), 1);
        assert!(projected_search_positions(&ordinary).is_empty());
        assert_eq!(ordinary["frame_id"], 88);
        assert_eq!(ordinary["power_layer"], true);

        // The legacy selection field still supplies the public-text search.
        selection.search_query = Some("life".into());
        let mut searched = render(&selection, &snapshot).expect("immediate search projection");
        assert_eq!(
            projected_search_positions(&searched),
            vec![(400, 300), (400, 450), (550, 300), (700, 300)],
            "highlight only verified, unambiguous, unobscured playable nodes"
        );
        searched["nodes"]
            .as_array_mut()
            .unwrap()
            .retain(|n| n["kind"] != "search");
        assert_eq!(
            searched, ordinary,
            "search must not alter comparisons or Node power"
        );
        assert!(
            render(&selection, &snapshot).is_none(),
            "stationary search frames coalesce"
        );
        selection.search_query = None;
        assert_eq!(render(&selection, &snapshot).unwrap(), ordinary);
    }

    #[test]
    fn actual_search_without_a_linked_build_uses_top_level_query_and_ids() {
        let (graph, frame, _, _) = search_fixture();
        let mut state = PlanningState::new(Arc::new(vec![]));
        let mut revision = 0;
        let mut render = |query: &str, ids: &[u32]| {
            // Every actual input change advances the bridge revision.
            revision += 1;
            let snapshot = serde_json::from_value(json!({
                "mode":"game","tree":true,"revision":revision,"viewport":[1200,800],
                "panel_rects":[{"x":820,"y":250,"width":90,"height":100}],
                "search_query":query,"search_ids":ids
            }))
            .unwrap();
            let commands = state.tick(
                Some(&snapshot),
                None,
                Some(&graph),
                &frame,
                (1200., 800.),
                true,
                false,
            );
            assert!(
                !commands.iter().any(|c| matches!(c, HostCommand::Eval(..))),
                "a search-only projection is independent of the site bitmap"
            );
            commands.into_iter().find_map(|c| match c {
                HostCommand::Projection { projection, .. } => Some(projection),
                _ => None,
            })
        };
        let found = render("life", &[]).expect("search-only projection");
        assert_eq!(
            projected_search_positions(&found),
            vec![(400, 300), (400, 450), (550, 300), (700, 300)]
        );
        assert!(found["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .all(|n| n["kind"] == "search"));
        assert!(found["paths"].as_array().unwrap().is_empty());
        assert!(found["frame_id"].is_null());
        let explicit = render("not a public stat", &[3, 3, 999]).unwrap();
        assert_eq!(
            projected_search_positions(&explicit),
            vec![(550, 300)],
            "a bounded explicit set is preferred over fallback text matches"
        );
        assert!(
            render("", &[]).unwrap().is_null(),
            "clearing restores search-free passthrough"
        );
        assert!(render("life", &[]).is_some());
        assert!(
            render("not a matching stat", &[]).unwrap().is_null(),
            "a new no-match query clears the previous native raster"
        );
    }

    #[test]
    fn search_revision_without_registration_clears_previous_native_projection() {
        let (graph, mut frame, _, mut snapshot) = search_fixture();
        snapshot.search_query = Some("life".into());
        let mut state = PlanningState::new(Arc::new(vec![]));
        let initial = state.tick(
            Some(&snapshot),
            None,
            Some(&graph),
            &frame,
            (1200., 800.),
            true,
            false,
        );
        assert!(initial.iter().any(|cmd| matches!(cmd,
            HostCommand::Projection { projection, .. } if !projection.is_null()
        )));
        snapshot.revision = Some(2);
        snapshot.search_query = Some("mana".into());
        frame.registration = None;
        let changed = state.tick(
            Some(&snapshot),
            None,
            Some(&graph),
            &frame,
            (1200., 800.),
            true,
            false,
        );
        // The independently painted native raster does not see the site's
        // internal revision reset. It needs an explicit clear if the
        // replacement frame cannot be registered yet.
        assert!(changed.iter().any(|cmd| matches!(cmd,
            HostCommand::Projection { projection, revision: 2, .. } if projection.is_null()
        )));
        assert!(changed.iter().any(|cmd| matches!(cmd,
            HostCommand::Script(script) if script.starts_with("window.__overexile?.setPlanTargets([],")
        )));
    }

    #[test]
    fn top_level_search_clear_overrides_stale_legacy_highlights() {
        let (graph, frame, mut selection, _) = search_fixture();
        selection.search_query = Some("life".into());
        selection.search_ids = vec![2, 3];
        let snapshot = serde_json::from_value(json!({
            "mode":"game","tree":true,"revision":1,"viewport":[1200,800],
            "search_query":"","search_ids":[2,3]
        }))
        .unwrap();
        let mut state = PlanningState::new(Arc::new(vec![]));
        let p = state
            .tick(
                Some(&snapshot),
                Some(&selection),
                Some(&graph),
                &frame,
                (1200., 800.),
                true,
                true,
            )
            .into_iter()
            .find_map(|c| match c {
                HostCommand::Projection { projection, .. } => Some(projection),
                _ => None,
            })
            .unwrap();
        assert!(projected_search_positions(&p).is_empty());
        assert_eq!(p["nodes"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn game_tooltip_uses_current_node_evidence_and_native_tooltip_bounds() {
        let graph = TreeGraph::from_json(
            r#"{"tree":"Default","nodes":{
            "11":{"id":"one","name":"One","x":500,"y":300},
            "19":{"id":"other","name":"Other","x":650,"y":300}
        }}"#,
        )
        .unwrap();
        let build: BuildSelection = serde_json::from_value(json!({
            "id":"fixture","name":"Fixture","tree_version":5,"nodes":[11]
        }))
        .unwrap();
        let mut snapshot: Snapshot = serde_json::from_value(json!({
            "mode":"game","tree":true,"revision":12,"viewport":[2000,1200],"show_allocated":false
        }))
        .unwrap();
        let mut frame = FrameUpdate::absent(false);
        frame.tree = true;
        frame.size = (1000, 600);
        frame.target = Some(GameTarget {
            game: overexile::game::Game::Poe2,
            id: 1,
            focused: true,
            viewport: Viewport {
                x: 0,
                y: 0,
                width: 2000,
                height: 1200,
            },
        });
        frame.surface = TreeSurface::default()
            .with_tooltip_fractions([0.54, 0.23, 0.72, 0.48])
            .unwrap();
        frame.registration = Some(Registration {
            scale: 1.,
            tx: 0.,
            ty: 0.,
            confidence: 0.99,
        });
        frame.nodes = vec![
            VisibleNode {
                id: 11,
                x: 500.,
                y: 300.,
                allocation: Allocation::Unallocated,
            },
            VisibleNode {
                id: 19,
                x: 650.,
                y: 300.,
                allocation: Allocation::Unallocated,
            },
        ];
        frame.tooltip_pointer = Some([0.5, 0.5]);
        let mut state = PlanningState::new(Arc::new(vec![]));
        state.revision = Some(12);
        state.site_prior = Some(Camera {
            scale: 0.5,
            tx: 20.,
            ty: 30.,
        });
        let check = |state: &mut PlanningState, frame: &FrameUpdate, snapshot: &Snapshot| {
            let mut frame = frame.clone();
            // Every test pointer is at an icon centre. Model the capture's
            // independently verified result, including an ambiguous pair.
            frame.tooltip_node = frame.tooltip_pointer.and_then(|[x, y]| {
                let mut hits = frame.nodes.iter().filter(|n| {
                    (n.x - x * f64::from(frame.size.0)).abs() < 0.1
                        && (n.y - y * f64::from(frame.size.1)).abs() < 0.1
                });
                let node = *hits.next()?;
                hits.next().is_none().then_some(node)
            });
            let out = state.tick(
                Some(snapshot),
                Some(&build),
                Some(&graph),
                &frame,
                (2000., 1200.),
                true,
                true,
            );
            out.into_iter()
                .filter_map(|c| {
                    if let HostCommand::Script(s) = c {
                        Some(s)
                    } else {
                        None
                    }
                })
                .find(|s| s.contains("setGameTooltip"))
        };
        let first = check(&mut state, &frame, &snapshot).expect("publish the site hover");
        assert!(
            first.contains(r#""id":11"#)
                && first.contains(r#""anchor":[1000.0,600.0]"#)
                && first.contains("[270.0,180.0]")
                && first.contains("[1080.0,276.0,1440.0,576.0]"),
            "{first}"
        );
        frame.nodes[0].allocation = Allocation::Allocated;
        assert!(
            check(&mut state, &frame, &snapshot).is_none(),
            "the same on-build card stays up when the node becomes allocated"
        );
        frame.nodes[1].allocation = Allocation::Allocated;
        frame.tooltip_pointer = Some([0.65, 0.5]);
        assert!(check(&mut state, &frame, &snapshot)
            .expect("a confirmed off-build allocation has its own card")
            .contains(r#""id":19"#));
        frame.nodes[1].allocation = Allocation::Unallocated;
        assert!(check(&mut state, &frame, &snapshot)
            .unwrap()
            .contains("null"));
        frame.tooltip_pointer = Some([0.5, 0.5]);
        frame.known_endpoints.push(frame.nodes[0]);
        frame.nodes[0].allocation = Allocation::Unknown;
        assert!(
            check(&mut state, &frame, &snapshot).is_some_and(|s| s.contains(r#""id":11"#)),
            "either allocation of this identified planned node uses the site card"
        );
        snapshot.node_tooltips.allocated_planned = false;
        assert!(
            check(&mut state, &frame, &snapshot).is_some_and(|s| s.contains("null")),
            "mixed preferences need current allocation evidence"
        );
        snapshot.node_tooltips.allocated_planned = true;
        frame.tooltip_pointer = Some([0.65, 0.5]);
        assert!(check(&mut state, &frame, &snapshot).is_none());
        frame.nodes[1].allocation = Allocation::Unknown;
        snapshot.node_tooltips.unallocated_unplanned = true;
        assert!(check(&mut state, &frame, &snapshot).is_some_and(|s| s.contains(r#""id":19"#)));
        snapshot.node_tooltips.unallocated_unplanned = false;
        assert!(check(&mut state, &frame, &snapshot).is_some_and(|s| s.contains("null")));
        frame.nodes[1].allocation = Allocation::Unallocated;
        frame.nodes[0].allocation = Allocation::Unallocated;
        frame.tooltip_pointer = Some([0.5, 0.5]);
        frame.nodes[1].x = 500.;
        assert!(
            check(&mut state, &frame, &snapshot).is_none(),
            "coincident node"
        );
        frame.nodes[1].x = 650.;
        snapshot.rects.push(Rect {
            x: 980.,
            y: 570.,
            width: 40.,
            height: 60.,
        });
        assert!(
            check(&mut state, &frame, &snapshot).is_none(),
            "site control"
        );
        snapshot.rects.clear();
        assert!(check(&mut state, &frame, &snapshot)
            .unwrap()
            .contains(r#""id":11"#));
        frame.surface = TreeSurface::default();
        assert!(check(&mut state, &frame, &snapshot)
            .unwrap()
            .contains("null"));
        frame.surface = TreeSurface::default()
            .with_tooltip_fractions([0.54, 0.23, 0.72, 0.48])
            .unwrap();
        state.site_prior = None;
        assert!(check(&mut state, &frame, &snapshot)
            .expect("site can resolve its own camera")
            .contains(r#""id":11"#));
        frame.game_panel = Some(GamePanel {
            kind: overlay::GuideKind::Skills,
            anchor: [0.34, 0.83],
            edge: 0.35,
            opposite_edge: Some(0.65),
            opposite_anchor: Some([0.66, 0.83]),
            inventory_skills: false,
            gemcutting_space: None,
            tree: true,
        });
        assert!(
            check(&mut state, &frame, &snapshot).is_none(),
            "folded side-panel buttons must preserve the current passive tooltip"
        );
    }

    #[test]
    fn poe2_native_tooltip_uses_the_visible_keystone_rim() {
        let (mut graph, mut frame, selection, mut snapshot) = search_fixture();
        graph.nodes.get_mut(&4).unwrap().is_keystone = true;
        let reg = Registration {
            scale: 0.072,
            tx: 0.,
            ty: 0.,
            confidence: 0.99,
        };
        let (cx, cy) = (700., 300.);
        frame.registration = Some(reg);
        frame.target = Some(GameTarget {
            game: Game::Poe2,
            id: 1,
            focused: true,
            viewport: Viewport {
                x: 0,
                y: 0,
                width: 2400,
                height: 1600,
            },
        });
        frame.surface = TreeSurface::default()
            .with_tooltip_fractions([0.46, 0.20, 0.66, 0.35])
            .unwrap();
        frame.tooltip_pointer = Some([(cx + 7.) / 1200., cy / 800.]);
        frame.tooltip_node = frame.nodes.iter().find(|n| n.id == 4).copied();
        frame.nodes.clear();
        snapshot.node_tooltips.allocated_unplanned = true;
        snapshot.node_tooltips.unallocated_unplanned = true;
        assert_eq!(
            GameTooltip::under_pointer(
                &frame,
                &graph,
                Some(&selection),
                &snapshot,
                (2400., 1600.),
                None
            )
            .map(|tip| tip.id),
            Some(4),
            "the keystone rim extends seven sampled pixels from its centre"
        );
    }

    #[test]
    fn poe2_tooltip_prefers_fresh_allocation_then_the_same_visible_slot() {
        let (graph, mut frame, selection, mut snapshot) = search_fixture();
        frame.target = Some(GameTarget {
            game: Game::Poe2,
            id: 1,
            focused: true,
            viewport: Viewport {
                x: 0,
                y: 0,
                width: 1200,
                height: 800,
            },
        });
        frame.surface = frame
            .surface
            .with_tooltip_fractions([0.35, 0.16, 0.58, 0.37])
            .unwrap();
        frame.tooltip_pointer = Some([400. / 1200., 300. / 800.]);
        let current = VisibleNode {
            id: 2,
            x: 400.,
            y: 300.,
            allocation: Allocation::Allocated,
        };
        let unknown = VisibleNode {
            allocation: Allocation::Unknown,
            ..current
        };
        frame.tooltip_node = Some(unknown);
        frame.nodes = vec![current];
        snapshot.node_tooltips.allocated_planned = true;
        snapshot.node_tooltips.unallocated_planned = false;
        let card = |frame: &FrameUpdate| {
            GameTooltip::under_pointer(
                frame,
                &graph,
                Some(&selection),
                &snapshot,
                (1200., 800.),
                None,
            )
            .map(|t| t.id)
        };
        assert_eq!(card(&frame), Some(2));
        frame.tooltip_node = Some(VisibleNode {
            allocation: Allocation::Unallocated,
            ..current
        });
        assert_eq!(card(&frame), None, "the actually sampled state wins");
        frame.tooltip_node = Some(unknown);
        frame.known_endpoints.push(current);
        frame.nodes[0].id = 1;
        assert_eq!(
            card(&frame),
            None,
            "a different node or a clipped endpoint supplies no allocation"
        );
        frame.tooltip_node = None;
        frame.nodes = vec![current];
        assert_eq!(
            card(&frame),
            None,
            "the hovered ring itself must be verified"
        );
    }

    #[test]
    fn node_tooltip_switches_apply_to_the_hovered_node_in_both_games() {
        let (mut graph, mut frame, mut build, _) = search_fixture();
        frame.tooltip_pointer = Some([400. / 1200., 300. / 800.]);
        frame.surface = frame
            .surface
            .with_tooltip_fractions([0.35, 0.16, 0.58, 0.37])
            .unwrap();
        let cases = [
            ("allocated_planned", Allocation::Allocated, true),
            ("unallocated_unplanned", Allocation::Unallocated, false),
            ("unallocated_planned", Allocation::Unallocated, true),
            ("allocated_unplanned", Allocation::Allocated, false),
        ];
        for (game, version) in [
            (Game::Poe1, build::POE1_TREE_VERSION),
            (Game::Poe2, build::TREE_VERSION),
        ] {
            graph.game = game;
            graph.tree_version = version;
            build.game = game;
            build.tree_version = version;
            frame.target = Some(GameTarget {
                game,
                id: 1,
                focused: true,
                viewport: Viewport {
                    x: 0,
                    y: 0,
                    width: 1200,
                    height: 800,
                },
            });
            let mut state = PlanningState::new(Arc::new(vec![]));
            state.revision = Some(1);
            for (category, allocation, planned) in cases {
                let visible = frame.nodes.iter_mut().find(|n| n.id == 2).unwrap();
                visible.allocation = allocation;
                frame.tooltip_node = Some(*visible);
                build.nodes = if planned { vec![1, 2] } else { vec![1] };
                for (enabled, _, _) in cases {
                    let mut preferences = json!({});
                    for (key, _, _) in cases {
                        preferences[key] = json!(key == enabled);
                    }
                    for query in ["", "Life"] {
                        let snapshot = serde_json::from_value(json!({
                            "mode":"game","tree":true,"revision":1,"viewport":[1200,800],
                            "planner_game":game,"search_query":query,"node_tooltips":preferences
                        }))
                        .unwrap();
                        state.tick(
                            Some(&snapshot),
                            Some(&build),
                            Some(&graph),
                            &frame,
                            (1200., 800.),
                            true,
                            true,
                        );
                        assert_eq!(
                            state.game_tooltip.as_ref().map(|t| t.id),
                            (category == enabled).then_some(2),
                            "{game} {category} with only {enabled} enabled and search {query:?}"
                        );
                        assert_eq!(state.search.ids.contains(&2), !query.is_empty());
                    }
                }
            }
        }
    }

    #[test]
    fn native_tooltip_reclips_paths_node_search_and_power_without_camera_movement() {
        let graph = TreeGraph::from_json(
            r#"{"tree":"Default","nodes":{
              "1":{"id":"one","name":"One","x":250,"y":300,"out":[2,3]},
              "2":{"id":"two","name":"Life","x":800,"y":300},
              "3":{"id":"three","name":"Life","x":400,"y":500},
              "4":{"id":"four","name":"Life","x":580,"y":350},
              "5":{"id":"five","name":"Life","x":605,"y":350}
            }}"#,
        )
        .unwrap();
        let selection = serde_json::from_value(json!({
            "id":"fixture","name":"Fixture","tree_version":5,"nodes":[1,2,3,4,5]
        }))
        .unwrap();
        let snapshot: Snapshot = serde_json::from_value(json!({
            "mode":"game","tree":true,"revision":1,"viewport":[1200,800],
            "node_power":true,"search_query":"life"
        }))
        .unwrap();
        let reg = Registration {
            scale: 1.,
            tx: 0.,
            ty: 0.,
            confidence: 1.,
        };
        let mut frame = FrameUpdate {
            release_generation: None,
            tree_opening: None,
            guide_panels: Default::default(),
            guide_cutouts: Vec::new(),
            pan_edge: false,
            tooltip_pointer: None,
            tooltip_node: None,
            game_panel: None,
            target: None,
            tree: true,
            captured_at: Instant::now(),
            size: (1200, 800),
            surface: TreeSurface::default(),
            registration: Some(reg),
            nodes: graph
                .nodes
                .values()
                .map(|n| VisibleNode {
                    id: n.id,
                    x: n.x,
                    y: n.y,
                    allocation: if n.id == 1 {
                        Allocation::Allocated
                    } else {
                        Allocation::Unallocated
                    },
                })
                .collect(),
            ascendancy: None,
            guide_evidence: None,
            known_endpoints: Vec::new(),
            active_links: BTreeSet::new(),
            locked: false,
        };
        let area = Rect {
            x: 0.,
            y: 0.,
            width: 1200.,
            height: 800.,
        };
        let mut state = PlanningState::new(Arc::new(vec![]));
        state.revision = snapshot.revision;
        state.last_capture = Instant::now();
        state.map = Some(SiteMap {
            revision: 1,
            frame_id: 88,
            rect: area,
            stage: area,
            blocked: vec![],
            image: Arc::new(image::RgbImage::new(1200, 800)),
            registration: reg,
            power_layer: true,
        });
        let mut render = |frame: &FrameUpdate| {
            let commands = state.tick(
                Some(&snapshot),
                Some(&selection),
                Some(&graph),
                frame,
                (1200., 800.),
                true,
                false,
            );
            assert!(
                !commands.iter().any(|c| matches!(c, HostCommand::Eval(..))),
                "a game tooltip must not recapture the site renderer"
            );
            commands.into_iter().find_map(|c| match c {
                HostCommand::Projection { projection, .. } => Some(projection),
                _ => None,
            })
        };
        let exposed = render(&frame).unwrap();
        assert_eq!(exposed["paths"].as_array().unwrap().len(), 2);
        assert_eq!(projected_search_positions(&exposed).len(), 4);
        assert_eq!(exposed["power_clip"].as_array().unwrap().len(), 5);
        // The tooltip covers the middle of 1→2, intersects node 4's
        // glow, and crosses only the larger search ring/label on node 5.
        // Keep the camera and cached node evidence identical to exercise
        // immediate clipping even before the next allocation scan.
        frame.surface = frame
            .surface
            .with_tooltip_fractions([450. / 1200., 250. / 800., 570. / 1200., 400. / 800.])
            .unwrap();
        let occluded = render(&frame).expect("immediate native tooltip reclip");
        assert_eq!(
            occluded["paths"], exposed["paths"],
            "confirmed paths keep their exposed segments around a game tooltip"
        );
        assert!(exposed_at(&occluded, 440., 300.) && !exposed_at(&occluded, 500., 300.));
        let missing: Vec<_> = occluded["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|n| n["kind"] == "missing")
            .map(|n| n["x"].as_f64().unwrap() as u64)
            .collect();
        assert_eq!(missing, vec![800, 400, 580, 605]);
        assert!(
            exposed_at(&occluded, 580., 350.) && !exposed_at(&occluded, 565., 350.),
            "the glow keeps its exposed footprint without tinting the tooltip"
        );
        assert_eq!(
            projected_search_positions(&occluded),
            vec![(400, 500), (800, 300)]
        );
        assert_eq!(occluded["frame_id"], 88);
        assert_eq!(occluded["power_clip"].as_array().unwrap().len(), 3);
        assert_eq!(occluded["power_layer"], true);
        frame.surface = frame
            .surface
            .with_tooltip_fractions([760. / 1200., 260. / 800., 840. / 1200., 340. / 800.])
            .unwrap();
        let moved = render(&frame).expect("moving the native tooltip immediately reclips");
        assert_eq!(
            projected_search_positions(&moved),
            vec![(400, 500), (580, 350), (605, 350)]
        );
        assert_eq!(moved["paths"], exposed["paths"]);
        assert!(exposed_at(&moved, 500., 300.) && !exposed_at(&moved, 800., 300.));
        assert!(
            !moved["nodes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|n| n["x"] == 800.),
            "only fully hidden node glows disappear"
        );
        assert_eq!(moved["power_clip"].as_array().unwrap().len(), 4);
        frame.surface = TreeSurface::default();
        assert_eq!(
            render(&frame).unwrap(),
            exposed,
            "tooltip closure restores the registered projection"
        );
    }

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
        let edges = graph.edges.iter().map(WorldEdge::from).collect::<Vec<_>>();
        let reg = vision::register(&image, &world, None).expect("real game registration");
        let surface = vision::passive_tree_surface(&image).expect("open passive tree");
        let scan =
            vision::scan_tree_allocations(&image, &world, &edges, &reg, surface, Some(&graph));
        let missing: Vec<u32> = std::env::var("OVEREXILE_COMPARE_MISSING_ID")
            .unwrap()
            .split(',')
            .map(|id| id.parse().unwrap())
            .collect();
        let dims = (f64::from(raw.width()), f64::from(raw.height()));
        let frame = FrameUpdate {
            release_generation: None,
            tree_opening: None,
            guide_panels: Default::default(),
            guide_cutouts: Vec::new(),
            pan_edge: false,
            tooltip_pointer: None,
            tooltip_node: None,
            game_panel: None,
            target: None,
            tree: true,
            captured_at: Instant::now(),
            size: image.dimensions(),
            surface,
            registration: Some(reg),
            nodes: scan.observations.into_iter().map(|o| o.node).collect(),
            ascendancy: None,
            guide_evidence: None,
            known_endpoints: Vec::new(),
            active_links: scan
                .links
                .into_iter()
                .filter_map(|(pair, evidence)| {
                    (evidence == vision::LinkEvidence::Bright).then_some(pair)
                })
                .collect(),
            locked: false,
        };
        let snapshot = Snapshot {
            planner_game: overexile::game::Game::Poe2,
            locale: None,
            game_panel: None,
            guide_context: 0,
            guide_buttons: None,
            mode: Mode::Game,
            tree: true,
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
            node_tooltips: Default::default(),
            highlight_colors: overlay::HighlightColors::default(),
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
            viewport: Some([dims.0, dims.1]),
            revision: Some(1),
        };
        let projection = fixture_projection(&frame, &selection, &graph, &snapshot, dims, None);
        if let Ok(path) = std::env::var("OVEREXILE_COMPARE_PROJECTION") {
            fs::write(path, serde_json::to_vec(&projection).unwrap()).unwrap();
        }
        for missing in missing {
            let node = *frame
                .nodes
                .iter()
                .find(|n| n.id == missing)
                .expect("expected guide node visible in real game");
            assert_eq!(
                node.allocation,
                Allocation::Unallocated,
                "missing guide node {missing}"
            );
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
            release_generation: None,
            tree_opening: None,
            guide_panels: Default::default(),
            guide_cutouts: Vec::new(),
            pan_edge: false,
            tooltip_pointer: None,
            tooltip_node: None,
            game_panel: None,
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
            ascendancy: None,
            guide_evidence: None,
            known_endpoints: Vec::new(),
            active_links: [(1, 4), (4, 5), (1, 9)].into_iter().collect(),
            locked: false,
        };
        let snapshot = Snapshot {
            planner_game: overexile::game::Game::Poe2,
            locale: None,
            game_panel: None,
            guide_context: 0,
            guide_buttons: None,
            mode: Mode::Game,
            tree: true,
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
            node_tooltips: Default::default(),
            highlight_colors: overlay::HighlightColors::default(),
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
            viewport: Some([800., 600.]),
            revision: Some(1),
        };
        let p = fixture_projection(&frame, &selection, &graph, &snapshot, (800., 600.), None);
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
            5,
            "a verified missing passive also needs its path to a visible planned neighbor with an unreadable state"
        );
        assert_eq!(paths.iter().filter(|p| p["color"] == "#00e5ff").count(), 3);
        assert!(paths
            .iter()
            .any(|p| p["kind"] == "missing" && p["points"] == json!([[300., 100.], [300., 200.]])));
        assert!(nodes.iter().all(|n| n["x"] != 300. || n["y"] != 200.));
        assert_eq!(paths.iter().filter(|p| p["color"] == "#ff3545").count(), 2);
        let native = make_projection(
            &frame,
            Some(&selection),
            &graph,
            &snapshot,
            (800., 600.),
            None,
            &HashSet::new(),
            &[],
            true,
            None,
        );
        let incorrect_paths: Vec<_> = paths
            .iter()
            .filter(|p| p["kind"] == "incorrect")
            .cloned()
            .collect();
        assert_eq!(native["paths"], json!(incorrect_paths));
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
        let matched = fixture_projection(&exact, &selection, &graph, &snapshot, (800., 600.), None);
        assert!(matched["nodes"].as_array().unwrap().is_empty());
        assert!(matched["paths"].as_array().unwrap().is_empty());
        let mut show_allocated = snapshot.clone();
        show_allocated.show_allocated = true;
        let shown = fixture_projection(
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
        assert_eq!(shown_paths.len(), 6);
        assert!(shown_paths.iter().any(
            |p| p["kind"] == "completed" && p["points"] == json!([[100., 100.], [300., 300.]])
        ));
        show_allocated.show_allocated = false;
        assert_eq!(
            fixture_projection(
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
        let planner = fixture_projection(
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
        let power = fixture_projection(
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
            fixture_projection(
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
            fixture_projection(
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
            fixture_projection(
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
            release_generation: None,
            tree_opening: None,
            guide_panels: Default::default(),
            guide_cutouts: Vec::new(),
            pan_edge: false,
            tooltip_pointer: None,
            tooltip_node: None,
            game_panel: None,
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
            ascendancy: None,
            guide_evidence: None,
            known_endpoints: Vec::new(),
            active_links: BTreeSet::new(),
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
        assert_eq!(
            hovered["nodes"], ordinary["nodes"],
            "keep a partial glow at the site's tooltip edge"
        );
        assert_eq!(hovered["paths"], ordinary["paths"]);
        assert!(!exposed_at(&hovered, 200., 100.) && exposed_at(&hovered, 175., 100.));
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
            planner_game: overexile::game::Game::Poe2,
            locale: None,
            game_panel: None,
            guide_context: 0,
            guide_buttons: None,
            mode: Mode::Collapsed,
            tree: false,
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
            node_tooltips: Default::default(),
            highlight_colors: overlay::HighlightColors::default(),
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
            release_generation: None,
            tree_opening: None,
            guide_panels: Default::default(),
            guide_cutouts: Vec::new(),
            pan_edge: false,
            tooltip_pointer: None,
            tooltip_node: None,
            game_panel: None,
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
            ascendancy: None,
            guide_evidence: None,
            known_endpoints: Vec::new(),
            active_links: BTreeSet::new(),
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
