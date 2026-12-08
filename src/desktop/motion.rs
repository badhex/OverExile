//! Allocation evidence is captured independently of the fast camera loop.

use super::*;
use image::RgbImage;
use std::collections::VecDeque;

const ACQUISITION_INTERVAL: Duration = Duration::from_millis(120);
const HISTORY_INTERVAL: Duration = Duration::from_millis(65);
const HISTORY_LIMIT: usize = 64 * 1024 * 1024;

struct RegistrationJob {
    epoch: u64,
    image: RgbImage,
    prior: Option<Registration>,
}

#[derive(Default)]
struct AcquisitionHistory {
    epoch: u64,
    frames: VecDeque<Arc<RgbImage>>,
    last_record: Option<Instant>,
    bytes: usize,
}

impl AcquisitionHistory {
    fn clear(&mut self, epoch: u64) {
        self.epoch = epoch;
        self.frames.clear();
        self.last_record = None;
        self.bytes = 0;
    }

    fn push(&mut self, image: &RgbImage, now: Instant) {
        if self
            .last_record
            .is_some_and(|at| now.saturating_duration_since(at) < HISTORY_INTERVAL)
        {
            return;
        }
        let bytes = image.as_raw().len();
        if bytes > HISTORY_LIMIT {
            return;
        }
        while self.bytes + bytes > HISTORY_LIMIT || self.frames.len() >= 25 {
            let Some(old) = self.frames.pop_front() else {
                break;
            };
            self.bytes -= old.as_raw().len();
        }
        self.frames.push_back(Arc::new(image.clone()));
        self.bytes += bytes;
        self.last_record = Some(now);
    }
}

pub(super) struct RegistrationCandidate {
    epoch: u64,
    baseline: Option<Registration>,
    tracker: Option<vision::QuickTracker>,
    elapsed: Duration,
}

impl RegistrationCandidate {
    /// Only use a historical result as a seed. Even one received moments
    /// ago can refer to the wrong pan/zoom after a wheel event.
    pub(super) fn follow(
        mut self,
        image: &RgbImage,
    ) -> Option<(Registration, Option<vision::QuickTracker>)> {
        let mut tracker = self.tracker.take()?;
        let reg = tracker.track(image)?;
        Some((reg, Some(tracker)))
    }
}

/// Global registration may take a second or longer. Keep capturing and
/// clearing unverified projections while it runs. A bounded snapshot
/// history allows its solution to catch up to a moving camera on the
/// worker, rather than publish stale geometry or block the capture loop.
pub(super) struct RegistrationWorker {
    sender: mpsc::SyncSender<RegistrationJob>,
    receiver: mpsc::Receiver<RegistrationCandidate>,
    history: Arc<Mutex<AcquisitionHistory>>,
    epoch: u64,
    pending: bool,
    last_request: Option<Instant>,
}

impl RegistrationWorker {
    pub(super) fn new(world: Arc<Vec<WorldNode>>) -> Self {
        let (sender, jobs) = mpsc::sync_channel::<RegistrationJob>(1);
        let (results, receiver) = mpsc::channel();
        let history = Arc::new(Mutex::new(AcquisitionHistory::default()));
        let snapshots = Arc::clone(&history);
        thread::spawn(move || {
            while let Ok(job) = jobs.recv() {
                let start = Instant::now();
                // Closing/reopening the same passive screen often keeps
                // its camera exactly unchanged, including extreme zoom.
                // Re-seed from prior geometry only if the new rendered
                // frame independently verifies it, then use the broader
                // local/global acquisition when that quick proof fails.
                let mut tracker = job.prior.and_then(|prior| {
                    let mut seeded = vision::QuickTracker::new(&job.image, &world, prior)?;
                    seeded.track(&job.image)?;
                    Some(seeded)
                });
                let mut baseline = tracker.as_ref().and_then(|t| t.current());
                if baseline.is_none() {
                    baseline = job
                        .prior
                        .as_ref()
                        .and_then(|prior| {
                            vision::recover_tree_registration(&job.image, &world, prior)
                        })
                        .or_else(|| vision::register(&job.image, &world, job.prior.as_ref()));
                    tracker =
                        baseline.and_then(|reg| vision::QuickTracker::new(&job.image, &world, reg));
                }
                let frames = snapshots
                    .lock()
                    .ok()
                    .filter(|h| h.epoch == job.epoch)
                    .map(|h| h.frames.clone())
                    .unwrap_or_default();
                if let Some(reg) = baseline {
                    if let (Some(initial), Some(latest)) = (tracker.as_mut(), frames.back()) {
                        if let Some(current) = initial.track(latest) {
                            baseline = Some(current);
                        } else {
                            // The camera may have changed more than one
                            // tracker's search window. Replay sampled
                            // intervening frames privately on the worker.
                            tracker = vision::QuickTracker::new(&job.image, &world, reg);
                            if let Some(replay) = tracker.as_mut() {
                                for frame in &frames {
                                    if let Some(current) = replay.track(frame) {
                                        baseline = Some(current);
                                    } else if !replay.can_retry() {
                                        break;
                                    }
                                }
                            }
                        }
                    }
                }
                // If history replay could not catch the camera, make a
                // broader local recovery here, never on the capture thread.
                if tracker.as_ref().is_none_or(|t| t.current().is_none()) {
                    if let Some(prior) = baseline {
                        let latest = frames.back().map(|im| im.as_ref()).unwrap_or(&job.image);
                        if let Some(reg) = vision::recover_tree_registration(latest, &world, &prior)
                        {
                            baseline = Some(reg);
                            tracker = vision::QuickTracker::new(latest, &world, reg);
                        }
                    }
                }
                if results
                    .send(RegistrationCandidate {
                        epoch: job.epoch,
                        baseline,
                        tracker,
                        elapsed: start.elapsed(),
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
        Self {
            sender,
            receiver,
            history,
            epoch: 0,
            pending: false,
            last_request: None,
        }
    }

    pub(super) fn reset(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
        self.last_request = None;
        if let Ok(mut h) = self.history.lock() {
            h.clear(self.epoch);
        }
    }

    pub(super) fn record(&self, image: &RgbImage) {
        if self.pending {
            if let Ok(mut h) = self.history.lock() {
                if h.epoch == self.epoch {
                    h.push(image, Instant::now());
                }
            }
        }
    }

    pub(super) fn take_ready(&mut self) -> Option<RegistrationCandidate> {
        match self.receiver.try_recv() {
            Ok(candidate) => {
                self.pending = false;
                if let Ok(mut h) = self.history.lock() {
                    h.clear(self.epoch);
                }
                if candidate.epoch != self.epoch {
                    return None;
                }
                if std::env::var_os("OVEREXILE_DEBUG_SURFACE").is_some() {
                    eprintln!(
                        "Background tree registration: {:.1} ms · found={}",
                        candidate.elapsed.as_secs_f64() * 1000.,
                        candidate.baseline.is_some()
                    );
                }
                Some(candidate)
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                self.pending = false;
                None
            }
            Err(mpsc::TryRecvError::Empty) => None,
        }
    }

    pub(super) fn request(&mut self, image: &RgbImage, prior: Option<Registration>) {
        let now = Instant::now();
        if self.pending
            || self
                .last_request
                .is_some_and(|at| now.saturating_duration_since(at) < ACQUISITION_INTERVAL)
        {
            return;
        }
        if let Ok(mut h) = self.history.lock() {
            h.clear(self.epoch);
            h.last_record = Some(now);
        }
        if self
            .sender
            .try_send(RegistrationJob {
                epoch: self.epoch,
                image: image.clone(),
                prior,
            })
            .is_ok()
        {
            self.pending = true;
            self.last_request = Some(now);
        }
    }
}

const COMPARISON_INTERVAL: Duration = Duration::from_millis(90);
const EVIDENCE_TTL: Duration = Duration::from_millis(750);
// A moving, sampled icon can briefly lose its link brightness evidence.
// Preserve an established allocation through a short zoom transition
// while that icon remains visible. Contrary confirmed evidence wins
// immediately, and unknown samples never extend the confirmation time.
const UNKNOWN_GRACE: Duration = Duration::from_millis(750);
const ICON_GRACE: Duration = Duration::from_millis(160);
const PARTIAL_EVIDENCE_TTL: Duration = Duration::from_millis(280);

struct ComparisonJob {
    epoch: u64,
    captured_at: Instant,
    registration: Registration,
    surface: TreeSurface,
    image: RgbImage,
}

struct ComparisonResult {
    epoch: u64,
    captured_at: Instant,
    size: (u32, u32),
    surface: TreeSurface,
    registration: Registration,
    nodes: Vec<VisibleNode>,
    partial_dim: HashSet<u32>,
    elapsed: Duration,
}

#[derive(Clone, Copy)]
struct NodeEvidence {
    allocation: Allocation,
    seen_at: Instant,
    confirmed_at: Option<Instant>,
    partial_at: Option<Instant>,
}

#[derive(Default)]
struct AllocationCache {
    epoch: u64,
    nodes: BTreeMap<u32, NodeEvidence>,
    tooltip: Option<[f64; 4]>,
}

impl AllocationCache {
    fn reset(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
        self.nodes.clear();
        self.tooltip = None;
    }

    /// Discard evidence potentially established by a newly recognized
    /// tooltip, but keep unrelated allocations through this UI transition.
    /// Older scans must not repopulate the cache after the tooltip closes.
    fn update_tooltip(
        &mut self,
        surface: TreeSurface,
        positions: &HashMap<u32, (f64, f64)>,
        edges: &[WorldEdge],
        reg: &Registration,
        size: (u32, u32),
    ) -> bool {
        let current = surface.tooltip_bounds(1.0, 1.0);
        let unit = (f64::from(size.1) / 720.0).clamp(0.75, 3.0);
        let changed = match (self.tooltip, current) {
            (None, None) => false,
            (Some(a), Some(b)) => a.into_iter().zip(b).enumerate().any(|(i, (a, b))| {
                let extent = if i % 2 == 0 { size.0 } else { size.1 };
                (a - b).abs() * f64::from(extent) > 2.0 * unit
            }),
            _ => true,
        };
        if !changed {
            return false;
        }
        self.tooltip = current;
        self.epoch = self.epoch.wrapping_add(1);
        if current.is_none() {
            return true;
        }
        let (w, h) = (f64::from(size.0), f64::from(size.1));
        let pad = vision::allocation_icon_sample_extent(reg.scale, size.1);
        let pixel = |id: &u32| positions.get(id).map(|&(x, y)| reg.position(x, y));
        let mut affected: HashSet<u32> = self
            .nodes
            .keys()
            .copied()
            .filter(|id| pixel(id).is_some_and(|(x, y)| surface.tooltip_occludes(x, y, w, h, pad)))
            .collect();
        // A tooltip edge can also mimic a link between two otherwise
        // visible icons. Invalidate those endpoints using public arcs/lines.
        for edge in edges {
            if !self.nodes.contains_key(&edge.from) && !self.nodes.contains_key(&edge.to) {
                continue;
            }
            let (Some(a), Some(b)) = (pixel(&edge.from), pixel(&edge.to)) else {
                continue;
            };
            let center = edge.center.map(|(x, y)| reg.position(x, y));
            if vision::edge_touches_tooltip(surface, a, b, center, size, 5.0 * unit) {
                affected.insert(edge.from);
                affected.insert(edge.to);
            }
        }
        self.nodes.retain(|id, _| !affected.contains(id));
        true
    }

    fn accept(
        &mut self,
        result: ComparisonResult,
        positions: &HashMap<u32, (f64, f64)>,
        now: Instant,
    ) -> bool {
        if result.epoch != self.epoch
            || now.saturating_duration_since(result.captured_at) > EVIDENCE_TTL
        {
            return false;
        }
        let observed: HashSet<_> = result.nodes.iter().map(|n| n.id).collect();
        self.nodes.retain(|id, e| {
            if now.saturating_duration_since(e.seen_at) > EVIDENCE_TTL {
                return false;
            }
            // Retain recently observed off-screen nodes so a short reverse
            // pan can use them immediately. A disappeared on-screen icon
            // expires much faster and is not treated as newly verified.
            let visible = positions.get(id).is_some_and(|&(wx, wy)| {
                let (x, y) = result.registration.position(wx, wy);
                result
                    .surface
                    .content_position(x, y, result.size.0, result.size.1)
            });
            !visible
                || observed.contains(id)
                || now.saturating_duration_since(e.seen_at) <= ICON_GRACE
        });
        for node in result.nodes {
            let old = self.nodes.get(&node.id).copied();
            let partial = result.partial_dim.contains(&node.id);
            let retained = old.filter(|e| {
                node.allocation == Allocation::Unknown
                    && e.allocation != Allocation::Unknown
                    && (e
                        .confirmed_at
                        .is_some_and(|at| now.saturating_duration_since(at) <= UNKNOWN_GRACE)
                        || (e.allocation == Allocation::Unallocated && partial))
            });
            let evidence = if let Some(mut e) = retained {
                e.seen_at = result.captured_at;
                // Positive current evidence from a muted icon and its
                // visible dim links can preserve a prior missing state
                // when zoom crops other endpoints. Do not renew the
                // original strong confirmation, and never create a new
                // missing state from partial evidence alone.
                e.partial_at = (e.allocation == Allocation::Unallocated && partial)
                    .then_some(result.captured_at);
                e
            } else {
                NodeEvidence {
                    allocation: node.allocation,
                    seen_at: result.captured_at,
                    confirmed_at: (node.allocation != Allocation::Unknown)
                        .then_some(result.captured_at),
                    partial_at: None,
                }
            };
            self.nodes.insert(node.id, evidence);
        }
        true
    }

    #[cfg(test)]
    fn project(
        &mut self,
        positions: &HashMap<u32, (f64, f64)>,
        reg: &Registration,
        size: (u32, u32),
        now: Instant,
    ) -> Vec<VisibleNode> {
        self.project_in(positions, reg, size, TreeSurface::default(), now)
    }

    fn project_in(
        &mut self,
        positions: &HashMap<u32, (f64, f64)>,
        reg: &Registration,
        size: (u32, u32),
        surface: TreeSurface,
        now: Instant,
    ) -> Vec<VisibleNode> {
        let tooltip = surface.tooltip_bounds(f64::from(size.0), f64::from(size.1));
        let unit = (f64::from(size.1) / 720.0).clamp(0.75, 3.0);
        self.nodes.retain(|id, e| {
            now.saturating_duration_since(e.seen_at) <= EVIDENCE_TTL
                && (tooltip.is_none()
                    || !positions.get(id).is_some_and(|&(wx, wy)| {
                        let (x, y) = reg.position(wx, wy);
                        surface.tooltip_occludes(
                            x,
                            y,
                            f64::from(size.0),
                            f64::from(size.1),
                            3.0 * unit,
                        )
                    }))
        });
        self.nodes
            .iter()
            .filter_map(|(&id, e)| {
                let &(wx, wy) = positions.get(&id)?;
                let (x, y) = reg.position(wx, wy);
                if !surface.content_position(x, y, size.0, size.1) {
                    return None;
                }
                let allocation = if e.confirmed_at.is_some_and(|at| {
                    e.seen_at > at && now.saturating_duration_since(at) > UNKNOWN_GRACE
                }) && !e
                    .partial_at
                    .is_some_and(|at| now.saturating_duration_since(at) <= PARTIAL_EVIDENCE_TTL)
                {
                    Allocation::Unknown
                } else {
                    e.allocation
                };
                Some(VisibleNode {
                    id,
                    x,
                    y,
                    allocation,
                })
            })
            .collect()
    }
}

/// At most one allocation scan is in flight. The capture thread only
/// copies the current sampled bitmap and polls completed evidence; it never
/// waits for the graph/link analysis. Obsolete scene epochs are rejected.
pub(super) struct ComparisonWorker {
    sender: mpsc::SyncSender<ComparisonJob>,
    receiver: mpsc::Receiver<ComparisonResult>,
    cache: AllocationCache,
    edges: Arc<Vec<WorldEdge>>,
    pending: bool,
    last_request: Option<Instant>,
    pub(super) last_elapsed: Duration,
}

impl ComparisonWorker {
    pub(super) fn new(world: Arc<Vec<WorldNode>>, edges: Arc<Vec<WorldEdge>>) -> Self {
        let (sender, jobs) = mpsc::sync_channel::<ComparisonJob>(1);
        let (results, receiver) = mpsc::channel();
        let scan_edges = edges.clone();
        thread::spawn(move || {
            while let Ok(job) = jobs.recv() {
                let start = Instant::now();
                let observations = vision::observe_nodes_with_edges_in(
                    &job.image,
                    &world,
                    &scan_edges,
                    &job.registration,
                    job.surface,
                );
                let partial_dim = observations
                    .iter()
                    .filter(|n| n.partial_dim)
                    .map(|n| n.node.id)
                    .collect();
                let nodes = observations.into_iter().map(|n| n.node).collect();
                if results
                    .send(ComparisonResult {
                        epoch: job.epoch,
                        captured_at: job.captured_at,
                        size: job.image.dimensions(),
                        surface: job.surface,
                        registration: job.registration,
                        nodes,
                        partial_dim,
                        elapsed: start.elapsed(),
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
        Self {
            sender,
            receiver,
            cache: AllocationCache::default(),
            edges,
            pending: false,
            last_request: None,
            last_elapsed: Duration::ZERO,
        }
    }

    pub(super) fn reset(&mut self) {
        self.cache.reset();
        self.last_request = None;
        // A previously queued scan may finish, but its epoch no longer
        // matches. Do not queue a second unbounded job while it runs.
    }

    pub(super) fn project(
        &mut self,
        image: &RgbImage,
        reg: &Registration,
        surface: TreeSurface,
        captured_at: Instant,
        positions: &HashMap<u32, (f64, f64)>,
        acquired: bool,
    ) -> Vec<VisibleNode> {
        let now = Instant::now();
        if self
            .cache
            .update_tooltip(surface, positions, &self.edges, reg, image.dimensions())
        {
            self.last_request = None;
        }
        while let Ok(result) = self.receiver.try_recv() {
            self.pending = false;
            self.last_elapsed = result.elapsed;
            self.cache.accept(result, positions, now);
        }
        let due = acquired
            || self
                .last_request
                .is_none_or(|at| now.saturating_duration_since(at) >= COMPARISON_INTERVAL);
        if !self.pending && due && now.saturating_duration_since(captured_at) <= EVIDENCE_TTL {
            let job = ComparisonJob {
                epoch: self.cache.epoch,
                captured_at,
                registration: *reg,
                surface,
                image: image.clone(),
            };
            if self.sender.try_send(job).is_ok() {
                self.pending = true;
                self.last_request = Some(now);
            }
        }
        self.cache
            .project_in(positions, reg, image.dimensions(), surface, now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn historical_transform_cannot_be_published_without_a_verified_current_tracker() {
        let candidate = RegistrationCandidate {
            epoch: 0,
            baseline: Some(registration(100., 100.)),
            tracker: None,
            elapsed: Duration::from_secs(1),
        };
        assert!(candidate.follow(&RgbImage::new(320, 240)).is_none());
    }

    #[test]
    #[ignore = "private screenshot and previously verified public-graph camera seed"]
    fn reopening_zoomed_tree_revalidates_the_remembered_camera() {
        let image = image::open(std::env::var("OVEREXILE_CAMERA_FIXTURE").unwrap())
            .unwrap()
            .into_rgb8();
        let graph = TreeGraph::from_json(
            &fs::read_to_string(std::env::var("OVEREXILE_VISION_GRAPH").unwrap()).unwrap(),
        )
        .unwrap();
        let world: Arc<Vec<_>> = Arc::new(
            graph
                .nodes
                .values()
                .filter(|n| n.ascendancy.is_none() && n.is_playable())
                .map(|n| WorldNode {
                    id: n.id,
                    x: n.x,
                    y: n.y,
                    neighbors: n.neighbors.clone(),
                })
                .collect(),
        );
        let seed: Vec<f64> = std::env::var("OVEREXILE_CAMERA_SEED")
            .unwrap()
            .split(',')
            .map(|v| v.parse().unwrap())
            .collect();
        assert_eq!(seed.len(), 3);
        let prior = Registration {
            scale: seed[0],
            tx: seed[1],
            ty: seed[2],
            confidence: 0.9,
        };
        let started = Instant::now();
        let mut worker = RegistrationWorker::new(world);
        worker.request(&image, Some(prior));
        let candidate = loop {
            if let Some(candidate) = worker.take_ready() {
                break candidate;
            }
            assert!(
                started.elapsed() < Duration::from_secs(10),
                "registration timed out"
            );
            thread::sleep(Duration::from_millis(2));
        };
        let (now, _) = candidate
            .follow(&image)
            .expect("remembered camera verified on current frame");
        assert!((now.scale / prior.scale - 1.).abs() < 0.003);
        assert!((now.tx - prior.tx).hypot(now.ty - prior.ty) < 2.);
        eprintln!(
            "Reopened extreme-zoom tree in {:.1}ms",
            started.elapsed().as_secs_f64() * 1000.
        );
    }

    #[test]
    fn registration_acquisition_discards_completed_work_from_a_previous_scene() {
        let mut worker = RegistrationWorker::new(Arc::new(Vec::new()));
        let image = RgbImage::new(320, 240);
        worker.request(&image, None);
        assert!(worker.pending);
        worker.reset();
        let deadline = Instant::now() + Duration::from_secs(2);
        while worker.pending && Instant::now() < deadline {
            assert!(worker.take_ready().is_none());
            thread::sleep(Duration::from_millis(2));
        }
        assert!(!worker.pending, "obsolete acquisition is drained");
        worker.request(&image, None);
        assert!(
            worker.pending,
            "the latest scene can request a new acquisition"
        );
    }

    #[test]
    #[ignore = "requires a private sampled-frame sequence and public graph"]
    fn replay_live_allocation_evidence() {
        let directory = std::env::var("OVEREXILE_MOTION_FIXTURE").unwrap();
        let graph = TreeGraph::from_json(
            &fs::read_to_string(std::env::var("OVEREXILE_VISION_GRAPH").unwrap()).unwrap(),
        )
        .unwrap();
        let world: Vec<_> = graph
            .nodes
            .values()
            .filter(|n| n.ascendancy.is_none() && n.is_playable())
            .map(|n| WorldNode {
                id: n.id,
                x: n.x,
                y: n.y,
                neighbors: n.neighbors.clone(),
            })
            .collect();
        let edges: Vec<_> = graph
            .edges
            .iter()
            .map(|e| WorldEdge {
                from: e.from,
                to: e.to,
                center: e.center,
            })
            .collect();
        let ids: Vec<u32> = std::env::var("OVEREXILE_EVIDENCE_IDS")
            .unwrap()
            .split(',')
            .map(|s| s.parse().unwrap())
            .collect();
        let mut paths: Vec<_> = fs::read_dir(directory)
            .unwrap()
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|e| e == "png" || e == "ppm"))
            .collect();
        paths.sort();
        assert!(!paths.is_empty());
        let images: Vec<_> = paths
            .iter()
            .map(|p| {
                if p.extension().is_some_and(|e| e == "ppm") {
                    // Private capture diagnostic's simple binary P6 files.
                    let data = fs::read(p).unwrap();
                    let header = data.splitn(4, |&b| b == b'\n').collect::<Vec<_>>();
                    assert_eq!(header[0], b"P6");
                    assert_eq!(header[2], b"255");
                    let size = std::str::from_utf8(header[1])
                        .unwrap()
                        .split_whitespace()
                        .map(|s| s.parse::<u32>().unwrap())
                        .collect::<Vec<_>>();
                    RgbImage::from_raw(size[0], size[1], header[3].to_vec()).unwrap()
                } else {
                    image::open(p).unwrap().into_rgb8()
                }
            })
            .collect();
        let mut prior = vision::register(&images[0], &world, None).unwrap();
        let mut quick = vision::QuickTracker::new(&images[0], &world, prior).unwrap();
        let mut counts = BTreeMap::<u32, [usize; 4]>::new();
        let stable_missing: Option<u32> = std::env::var("OVEREXILE_EXPECT_STABLE_MISSING")
            .ok()
            .map(|id| id.parse().unwrap());
        let positions: HashMap<_, _> = world.iter().map(|n| (n.id, (n.x, n.y))).collect();
        let mut cache = AllocationCache::default();
        let replay_start = Instant::now();
        let cycles: usize = std::env::var("OVEREXILE_MOTION_CYCLES")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(1);
        for (index, image) in images
            .iter()
            .cycle()
            .take(images.len() * cycles)
            .enumerate()
        {
            prior = if let Some(r) = quick.track(image) {
                r
            } else {
                eprintln!("frame {index}: lost quick registration");
                let r = vision::register(image, &world, Some(&prior)).unwrap();
                quick = vision::QuickTracker::new(image, &world, r).unwrap();
                r
            };
            let observations = vision::observe_nodes_with_edges(image, &world, &edges, &prior);
            let partial_dim: HashSet<_> = observations
                .iter()
                .filter(|n| n.partial_dim)
                .map(|n| n.node.id)
                .collect();
            let visible: Vec<_> = observations.into_iter().map(|n| n.node).collect();
            let states: Vec<_> = ids
                .iter()
                .map(|id| {
                    let state = visible.iter().find(|n| n.id == *id).map(|n| n.allocation);
                    let j = match state {
                        Some(Allocation::Allocated) => 0,
                        Some(Allocation::Unallocated) => 1,
                        Some(Allocation::Unknown) => 2,
                        None => 3,
                    };
                    counts.entry(*id).or_default()[j] += 1;
                    state
                })
                .collect();
            eprintln!(
                "frame {index}: {:.8} ({:.3},{:.3}) {states:?}",
                prior.scale, prior.tx, prior.ty
            );
            if let Some(id) = stable_missing {
                // Model the real asynchronous scan cadence independently
                // of each fast camera frame. The temporary captured replay
                // has roughly 21 ms between consecutive pictures.
                let at = replay_start + Duration::from_millis(index as u64 * 21);
                if index % 5 == 0 {
                    cache.accept(
                        ComparisonResult {
                            epoch: cache.epoch,
                            captured_at: at,
                            size: image.dimensions(),
                            surface: TreeSurface::default(),
                            registration: prior,
                            nodes: visible,
                            partial_dim,
                            elapsed: Duration::from_millis(25),
                        },
                        &positions,
                        at,
                    );
                }
                let projected = cache.project(&positions, &prior, image.dimensions(), at);
                assert_eq!(
                    projected.iter().find(|n| n.id == id).map(|n| n.allocation),
                    Some(Allocation::Unallocated),
                    "verified missing node blinked at camera frame {index}"
                );
            }
        }
        eprintln!("Counts [allocated, unallocated, unknown, absent]: {counts:?}");
    }

    fn registration(tx: f64, ty: f64) -> Registration {
        Registration {
            scale: 1.,
            tx,
            ty,
            confidence: 1.,
        }
    }

    #[test]
    fn older_allocation_evidence_follows_the_current_camera_not_its_original_frame() {
        let now = Instant::now();
        let positions = HashMap::from([(1, (100., 100.)), (2, (160., 100.))]);
        let mut cache = AllocationCache::default();
        let response = ComparisonResult {
            epoch: cache.epoch,
            captured_at: now,
            size: (800, 600),
            surface: TreeSurface::default(),
            registration: registration(100., 100.),
            nodes: vec![
                VisibleNode {
                    id: 1,
                    x: 200.,
                    y: 200.,
                    allocation: Allocation::Allocated,
                },
                VisibleNode {
                    id: 2,
                    x: 260.,
                    y: 200.,
                    allocation: Allocation::Unallocated,
                },
            ],
            partial_dim: HashSet::new(),
            elapsed: Duration::from_millis(30),
        };
        assert!(cache.accept(response, &positions, now));
        let nodes = cache.project(
            &positions,
            &registration(136., 120.),
            (800, 600),
            now + Duration::from_millis(10),
        );
        assert_eq!(nodes.len(), 2);
        assert_eq!(
            (nodes[0].x, nodes[0].y, nodes[0].allocation),
            (236., 220., Allocation::Allocated)
        );
        assert_eq!(
            (nodes[1].x, nodes[1].y, nodes[1].allocation),
            (296., 220., Allocation::Unallocated)
        );
    }

    #[test]
    fn newly_opened_native_panels_clip_cached_nodes_before_the_next_scan() {
        let now = Instant::now();
        let positions = HashMap::from([(1, (200., 310.)), (2, (640., 310.)), (3, (1090., 310.))]);
        let mut cache = AllocationCache::default();
        let reg = registration(0., 0.);
        assert!(cache.accept(
            ComparisonResult {
                epoch: cache.epoch,
                captured_at: now,
                size: (1280, 720),
                surface: TreeSurface::default(),
                registration: reg,
                nodes: positions
                    .iter()
                    .map(|(&id, &(x, y))| VisibleNode {
                        id,
                        x,
                        y,
                        allocation: Allocation::Unallocated,
                    })
                    .collect(),
                partial_dim: HashSet::new(),
                elapsed: Duration::ZERO,
            },
            &positions,
            now
        ));
        let covered = TreeSurface::from_width_fractions(0.35, 0.65).unwrap();
        let projected = cache.project_in(&positions, &reg, (1280, 720), covered, now);
        assert_eq!(projected.iter().map(|n| n.id).collect::<Vec<_>>(), vec![2]);
    }

    #[test]
    fn closed_tooltip_does_not_republish_its_old_cached_allocation() {
        let now = Instant::now();
        let positions = HashMap::from([(1, (400., 310.)), (2, (850., 310.))]);
        let mut cache = AllocationCache::default();
        let reg = registration(0., 0.);
        let size = (1280, 720);
        assert!(cache.accept(
            ComparisonResult {
                epoch: cache.epoch,
                captured_at: now,
                size,
                surface: TreeSurface::default(),
                registration: reg,
                nodes: positions
                    .iter()
                    .map(|(&id, &(x, y))| VisibleNode {
                        id,
                        x,
                        y,
                        allocation: Allocation::Allocated
                    })
                    .collect(),
                partial_dim: HashSet::new(),
                elapsed: Duration::ZERO,
            },
            &positions,
            now
        ));
        let covered = TreeSurface::default()
            .with_tooltip_fractions([0.25, 0.33, 0.50, 0.6])
            .unwrap();
        let hidden = cache.project_in(&positions, &reg, size, covered, now);
        assert_eq!(hidden.iter().map(|n| n.id).collect::<Vec<_>>(), vec![2]);
        // No new comparison scan has completed yet. A cached allocation
        // potentially read from the tooltip must not reappear upon closing.
        let reopened = cache.project(&positions, &reg, size, now + Duration::from_millis(20));
        assert_eq!(reopened.iter().map(|n| n.id).collect::<Vec<_>>(), vec![2]);
    }

    #[test]
    fn tooltip_transition_rejects_old_jobs_and_invalidates_crossing_line_and_arc_only() {
        let now = Instant::now();
        let positions = HashMap::from([
            (1, (350., 300.)),
            (2, (800., 300.)),
            (3, (350., 220.)),
            (4, (800., 220.)),
            (5, (970., 390.)),
        ]);
        let edges = [
            WorldEdge {
                from: 1,
                to: 2,
                center: None,
            },
            WorldEdge {
                from: 3,
                to: 4,
                center: Some((575., 20.)),
            },
        ];
        let reg = registration(0., 0.);
        let size = (1280, 720);
        let mut cache = AllocationCache::default();
        let response = |epoch| ComparisonResult {
            epoch,
            captured_at: now,
            size,
            surface: TreeSurface::default(),
            registration: reg,
            nodes: positions
                .iter()
                .map(|(&id, &(x, y))| VisibleNode {
                    id,
                    x,
                    y,
                    allocation: Allocation::Allocated,
                })
                .collect(),
            partial_dim: HashSet::new(),
            elapsed: Duration::ZERO,
        };
        assert!(cache.accept(response(cache.epoch), &positions, now));
        let old_epoch = cache.epoch;
        let mask = TreeSurface::default()
            .with_tooltip_fractions([0.35, 0.35, 0.55, 0.55])
            .unwrap();
        assert!(cache.update_tooltip(mask, &positions, &edges, &reg, size));
        // Both ends of the line and arc are outside the padded rectangle.
        // The arc bows into the tooltip even though its chord never crosses.
        assert_eq!(cache.nodes.keys().copied().collect::<Vec<_>>(), vec![5]);
        assert!(!cache.accept(response(old_epoch), &positions, now));
        assert!(
            !cache.update_tooltip(mask, &positions, &edges, &reg, size),
            "stationary hover does not churn evidence"
        );
        let slight = TreeSurface::default()
            .with_tooltip_fractions([0.35 + 1. / 1280., 0.35, 0.55, 0.55])
            .unwrap();
        assert!(
            !cache.update_tooltip(slight, &positions, &edges, &reg, size),
            "one-pixel edge jitter is harmless"
        );
        assert!(cache.update_tooltip(TreeSurface::default(), &positions, &edges, &reg, size));
        assert_eq!(
            cache
                .project(&positions, &reg, size, now)
                .iter()
                .map(|n| n.id)
                .collect::<Vec<_>>(),
            vec![5]
        );
        // Only a newly captured post-tooltip scan can reestablish allocation.
        assert!(cache.accept(response(cache.epoch), &positions, now));
        assert_eq!(cache.project(&positions, &reg, size, now).len(), 5);
    }

    #[test]
    fn tooltip_transition_invalidates_evidence_from_largest_neutral_rim() {
        let now = Instant::now();
        // At this zoom the fixed core detector can still measure a 40px
        // icon. Its neutral-rim proof reaches 60px, even though the
        // scale-based outer-radius guess is substantially smaller.
        let positions = HashMap::from([(1, (1000., 1000.)), (2, (2000., 1000.))]);
        let reg = Registration {
            scale: 0.2,
            tx: 320.,
            ty: 100.,
            confidence: 1.,
        };
        let size = (1280, 720);
        let mut cache = AllocationCache::default();
        assert!(cache.accept(
            ComparisonResult {
                epoch: cache.epoch,
                captured_at: now,
                size,
                surface: TreeSurface::default(),
                registration: reg,
                nodes: vec![
                    VisibleNode {
                        id: 1,
                        x: 520.,
                        y: 300.,
                        allocation: Allocation::Unallocated
                    },
                    VisibleNode {
                        id: 2,
                        x: 720.,
                        y: 300.,
                        allocation: Allocation::Allocated
                    },
                ],
                partial_dim: HashSet::new(),
                elapsed: Duration::ZERO,
            },
            &positions,
            now
        ));
        let mask = TreeSurface::default()
            .with_tooltip_fractions([300. / 1280., 240. / 720., 465. / 1280., 380. / 720.])
            .unwrap();
        assert!(cache.update_tooltip(mask, &positions, &[], &reg, size));
        assert!(cache.update_tooltip(TreeSurface::default(), &positions, &[], &reg, size));
        let reopened = cache.project(&positions, &reg, size, now);
        assert_eq!(reopened.iter().map(|n| n.id).collect::<Vec<_>>(), vec![2]);
    }

    #[test]
    fn closed_tree_and_stale_jobs_cannot_restore_old_allocation_evidence() {
        let now = Instant::now();
        let positions = HashMap::from([(1, (100., 100.))]);
        let mut cache = AllocationCache::default();
        let response = ComparisonResult {
            epoch: cache.epoch,
            captured_at: now,
            size: (800, 600),
            surface: TreeSurface::default(),
            registration: registration(100., 100.),
            nodes: vec![VisibleNode {
                id: 1,
                x: 200.,
                y: 200.,
                allocation: Allocation::Allocated,
            }],
            partial_dim: HashSet::new(),
            elapsed: Duration::from_millis(30),
        };
        cache.reset();
        assert!(!cache.accept(response, &positions, now));
        assert!(cache
            .project(&positions, &registration(100., 100.), (800, 600), now)
            .is_empty());
        let old = ComparisonResult {
            epoch: cache.epoch,
            captured_at: now - Duration::from_secs(2),
            size: (800, 600),
            surface: TreeSurface::default(),
            registration: registration(100., 100.),
            nodes: vec![VisibleNode {
                id: 1,
                x: 200.,
                y: 200.,
                allocation: Allocation::Allocated,
            }],
            partial_dim: HashSet::new(),
            elapsed: Duration::from_millis(30),
        };
        assert!(!cache.accept(old, &positions, now));
    }

    #[test]
    fn one_uncertain_pan_sample_does_not_flash_but_confirmed_changes_win() {
        let now = Instant::now();
        let positions = HashMap::from([(1, (100., 100.))]);
        let mut cache = AllocationCache::default();
        let result = |epoch, at, allocation| ComparisonResult {
            epoch,
            captured_at: at,
            size: (800, 600),
            surface: TreeSurface::default(),
            registration: registration(100., 100.),
            nodes: vec![VisibleNode {
                id: 1,
                x: 200.,
                y: 200.,
                allocation,
            }],
            partial_dim: HashSet::new(),
            elapsed: Duration::from_millis(25),
        };
        cache.accept(
            result(cache.epoch, now, Allocation::Unallocated),
            &positions,
            now,
        );
        let uncertain = now + Duration::from_millis(90);
        cache.accept(
            result(cache.epoch, uncertain, Allocation::Unknown),
            &positions,
            uncertain,
        );
        assert_eq!(
            cache.project(&positions, &registration(110., 100.), (800, 600), uncertain)[0]
                .allocation,
            Allocation::Unallocated
        );
        // A short wheel transition can span multiple allocation scans.
        // The icon is still verified but one edge can be too thin to
        // classify for several hundred milliseconds.
        let during_zoom = now + Duration::from_millis(500);
        cache.accept(
            result(cache.epoch, during_zoom, Allocation::Unknown),
            &positions,
            during_zoom,
        );
        assert_eq!(
            cache.project(
                &positions,
                &registration(110., 100.),
                (800, 600),
                during_zoom
            )[0]
            .allocation,
            Allocation::Unallocated
        );
        let later = now + Duration::from_millis(800);
        assert_eq!(
            cache.project(&positions, &registration(110., 100.), (800, 600), later)[0].allocation,
            Allocation::Unknown
        );
        cache.accept(
            result(cache.epoch, later, Allocation::Allocated),
            &positions,
            later,
        );
        assert_eq!(
            cache.project(&positions, &registration(110., 100.), (800, 600), later)[0].allocation,
            Allocation::Allocated
        );
    }

    #[test]
    fn current_partial_dim_edges_keep_a_confirmed_missing_node_stable_across_zoom() {
        let now = Instant::now();
        let positions = HashMap::from([(1, (100., 100.))]);
        let mut cache = AllocationCache::default();
        let sample = |at, allocation, partial| ComparisonResult {
            epoch: 0,
            captured_at: at,
            size: (800, 600),
            surface: TreeSurface::default(),
            registration: registration(100., 100.),
            nodes: vec![VisibleNode {
                id: 1,
                x: 200.,
                y: 200.,
                allocation,
            }],
            partial_dim: if partial {
                HashSet::from([1])
            } else {
                HashSet::new()
            },
            elapsed: Duration::from_millis(30),
        };
        // Partial evidence alone must never invent a new missing node.
        cache.accept(sample(now, Allocation::Unknown, true), &positions, now);
        assert_eq!(
            cache.project(&positions, &registration(100., 100.), (800, 600), now)[0].allocation,
            Allocation::Unknown
        );
        let strong = now + Duration::from_millis(10);
        cache.accept(
            sample(strong, Allocation::Unallocated, false),
            &positions,
            strong,
        );
        // A higher zoom can hide some adjacent endpoints for a long time.
        // Continually observe an independently muted icon and dim visible
        // edges without changing the original strong confirmation time.
        for i in 1..=10 {
            let at = strong + Duration::from_millis(i * 150);
            cache.accept(sample(at, Allocation::Unknown, true), &positions, at);
            assert_eq!(
                cache.project(&positions, &registration(100., 100.), (800, 600), at)[0].allocation,
                Allocation::Unallocated
            );
        }
        assert_eq!(cache.nodes[&1].confirmed_at, Some(strong));
        let unsupported = strong + Duration::from_millis(1650);
        cache.accept(
            sample(unsupported, Allocation::Unknown, false),
            &positions,
            unsupported,
        );
        assert_eq!(
            cache.project(
                &positions,
                &registration(100., 100.),
                (800, 600),
                unsupported
            )[0]
            .allocation,
            Allocation::Unknown
        );
        let partial_again = unsupported + Duration::from_millis(150);
        cache.accept(
            sample(partial_again, Allocation::Unknown, true),
            &positions,
            partial_again,
        );
        assert_eq!(
            cache.project(
                &positions,
                &registration(100., 100.),
                (800, 600),
                partial_again
            )[0]
            .allocation,
            Allocation::Unknown
        );
        let contrary = partial_again + Duration::from_millis(150);
        cache.accept(
            sample(contrary, Allocation::Allocated, false),
            &positions,
            contrary,
        );
        assert_eq!(
            cache.project(&positions, &registration(100., 100.), (800, 600), contrary)[0]
                .allocation,
            Allocation::Allocated
        );
    }

    #[test]
    fn transient_missing_icon_is_held_briefly_and_not_forever() {
        let now = Instant::now();
        let positions = HashMap::from([(1, (100., 100.))]);
        let mut cache = AllocationCache::default();
        let make = |at, tx, nodes| ComparisonResult {
            epoch: 0,
            captured_at: at,
            size: (800, 600),
            surface: TreeSurface::default(),
            registration: registration(tx, 100.),
            nodes,
            partial_dim: HashSet::new(),
            elapsed: Duration::from_millis(15),
        };
        let first = VisibleNode {
            id: 1,
            x: 200.,
            y: 200.,
            allocation: Allocation::Unallocated,
        };
        cache.accept(make(now, 100., vec![first]), &positions, now);
        let brief = now + Duration::from_millis(90);
        cache.accept(make(brief, 110., vec![]), &positions, brief);
        assert_eq!(
            cache
                .project(&positions, &registration(110., 100.), (800, 600), brief)
                .len(),
            1
        );
        let expired = now + Duration::from_millis(180);
        cache.accept(make(expired, 110., vec![]), &positions, expired);
        assert!(cache
            .project(&positions, &registration(110., 100.), (800, 600), expired)
            .is_empty());

        // A previously observed node can leave the viewport on a quick
        // drag and re-enter without waiting for a new allocation scan.
        cache.accept(make(expired, 100., vec![first]), &positions, expired);
        let offscreen = expired + Duration::from_millis(90);
        cache.accept(make(offscreen, -900., vec![]), &positions, offscreen);
        assert!(cache
            .project(
                &positions,
                &registration(-900., 100.),
                (800, 600),
                offscreen
            )
            .is_empty());
        assert_eq!(
            cache
                .project(&positions, &registration(100., 100.), (800, 600), offscreen)
                .len(),
            1
        );
        assert!(cache
            .project(
                &positions,
                &registration(100., 100.),
                (800, 600),
                expired + Duration::from_secs(1)
            )
            .is_empty());
    }
}
