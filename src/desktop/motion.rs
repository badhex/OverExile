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

/// Verify the remembered camera or acquire a new one from these pixels.
pub(super) fn register_snapshot(
    image: &RgbImage,
    world: &[WorldNode],
    prior: Option<Registration>,
    game: Game,
) -> (Option<Registration>, Option<vision::QuickTracker>) {
    if let Some(mut tracker) =
        prior.and_then(|reg| vision::QuickTracker::new_for_game(image, world, reg, game))
    {
        if let Some(reg) = tracker.track(image) {
            return (Some(reg), Some(tracker));
        }
    }
    let registration = prior
        .as_ref()
        .and_then(|reg| vision::recover_tree_registration_for_game(image, world, reg, game))
        .or_else(|| vision::register_for_game(image, world, prior.as_ref(), game));
    let tracker =
        registration.and_then(|reg| vision::QuickTracker::new_for_game(image, world, reg, game));
    (registration, tracker)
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
    pub(super) fn new(world: Arc<Vec<WorldNode>>, game: Game) -> Self {
        let (sender, jobs) = mpsc::sync_channel::<RegistrationJob>(1);
        let (results, receiver) = mpsc::channel();
        let history = Arc::new(Mutex::new(AcquisitionHistory::default()));
        let snapshots = Arc::clone(&history);
        thread::spawn(move || {
            while let Ok(job) = jobs.recv() {
                let start = Instant::now();
                let (mut baseline, mut tracker) =
                    register_snapshot(&job.image, &world, job.prior, game);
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
                            tracker =
                                vision::QuickTracker::new_for_game(&job.image, &world, reg, game);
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
                        if let Some(reg) =
                            vision::recover_tree_registration_for_game(latest, &world, &prior, game)
                        {
                            baseline = Some(reg);
                            tracker = vision::QuickTracker::new_for_game(latest, &world, reg, game);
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
const MOVING_COMPARISON_INTERVAL: Duration = Duration::from_millis(30);
const EVIDENCE_TTL: Duration = Duration::from_millis(750);
// The same open tree can temporarily move outside the viewport or be
// covered by native UI. Its confirmed allocations are still useful for
// clipping/re-entry, but never remain indefinitely without new evidence.
const CROPPED_EVIDENCE_TTL: Duration = Duration::from_secs(10);
const TOOLTIP_STABILITY_MIN: Duration = Duration::from_millis(180);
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
    links: HashMap<(u32, u32), vision::LinkEvidence>,
    elapsed: Duration,
}

type ScannedFrame = (ComparisonResult, Option<Arc<GuideEvidence>>);

struct AllocationScanner {
    guide: Option<NativeGuideScan>,
    world: Arc<Vec<WorldNode>>,
    graph: Option<Arc<TreeGraph>>,
    edges: Vec<WorldEdge>,
}

impl AllocationScanner {
    fn scan(
        &self,
        image: &RgbImage,
        registration: &Registration,
        surface: TreeSurface,
        captured_at: Instant,
        epoch: u64,
    ) -> ScannedFrame {
        let start = Instant::now();
        let scan = vision::scan_tree_allocations(
            image,
            &self.world,
            &self.edges,
            registration,
            surface,
            self.graph.as_deref(),
        );
        let guide = self
            .guide
            .as_ref()
            .zip(self.graph.as_deref())
            .map(|(guide, graph)| {
                Arc::new(guide.observe(
                    image,
                    registration,
                    surface,
                    epoch,
                    graph,
                    &self.world,
                    &scan,
                ))
            });
        let partial_dim = scan
            .observations
            .iter()
            .filter(|n| n.partial_dim)
            .map(|n| n.node.id)
            .collect();
        (
            ComparisonResult {
                epoch,
                captured_at,
                size: image.dimensions(),
                surface,
                registration: *registration,
                nodes: scan.observations.into_iter().map(|n| n.node).collect(),
                partial_dim,
                links: scan.links,
                elapsed: start.elapsed(),
            },
            guide,
        )
    }
}

#[derive(Clone, Copy)]
struct AllocationEvidence {
    allocation: Allocation,
    seen_at: Instant,
    confirmed_at: Option<Instant>,
    partial_at: Option<Instant>,
    stable_since: Option<Instant>,
    confirmations: u8,
    crop_until: Option<Instant>,
    cropped: bool,
    returned_at: Option<Instant>,
    masked: bool,
}

impl AllocationEvidence {
    fn observed(previous: Option<Self>, allocation: Allocation, at: Instant) -> Self {
        let strong = allocation != Allocation::Unknown;
        let same = previous.filter(|e| {
            strong
                && e.allocation_at(at) == allocation
                && e.confirmed_at.is_some_and(|last| last < at)
        });
        Self {
            allocation,
            seen_at: at,
            confirmed_at: strong.then_some(at),
            partial_at: None,
            stable_since: strong.then(|| same.and_then(|e| e.stable_since).unwrap_or(at)),
            confirmations: if strong {
                same.map_or(1, |e| e.confirmations.saturating_add(1))
            } else {
                0
            },
            crop_until: None,
            cropped: false,
            returned_at: None,
            masked: false,
        }
    }

    fn crop_hold(&self, now: Instant) -> bool {
        self.allocation != Allocation::Unknown
            && self.crop_until.is_some_and(|until| now <= until)
            && (self.cropped
                || self
                    .returned_at
                    .is_some_and(|at| now.saturating_duration_since(at) <= UNKNOWN_GRACE))
    }

    fn recent(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.seen_at) <= EVIDENCE_TTL || self.crop_hold(now)
    }

    fn allocation_at(&self, now: Instant) -> Allocation {
        if self.crop_hold(now) {
            return self.allocation;
        }
        if !self.recent(now)
            || (self.confirmed_at.is_some_and(|at| {
                self.seen_at > at && now.saturating_duration_since(at) > UNKNOWN_GRACE
            }) && !self
                .partial_at
                .is_some_and(|at| now.saturating_duration_since(at) <= PARTIAL_EVIDENCE_TTL))
        {
            Allocation::Unknown
        } else {
            self.allocation
        }
    }

    fn established_before_tooltip(&self, now: Instant) -> bool {
        self.confirmations >= 2
            && self
                .stable_since
                .zip(self.confirmed_at)
                .is_some_and(|(first, last)| {
                    last.saturating_duration_since(first) >= TOOLTIP_STABILITY_MIN
                })
            && self.allocation_at(now) != Allocation::Unknown
    }

    fn begin_crop(&mut self, now: Instant) {
        if self.cropped || self.allocation_at(now) == Allocation::Unknown {
            return;
        }
        // Returning and leaving again without a confirmed scan must not
        // continually renew the original hold deadline.
        if self.crop_until.is_none_or(|until| now > until) {
            self.crop_until = Some(now + CROPPED_EVIDENCE_TTL);
        }
        self.cropped = true;
        self.returned_at = None;
    }

    fn end_crop(&mut self, now: Instant) {
        if self.cropped {
            self.cropped = false;
            self.returned_at = Some(now);
        }
    }

    fn update_mask(&mut self, affected: bool, now: Instant) -> bool {
        if !affected {
            self.masked = false;
            return true;
        }
        // A recent classification could have sampled the tooltip rim
        // before the complete tooltip was recognizable.
        if !self.masked && !self.established_before_tooltip(now) {
            return false;
        }
        self.masked = true;
        self.begin_crop(now);
        true
    }
}

fn icon_sampling_pad(reg: &Registration, height: u32) -> f64 {
    let unit = (f64::from(height) / 720.0).clamp(0.75, 3.0);
    // The allocation detector must see the icon plus its outer rim, not
    // merely the center. A partially clipped confirmed icon is not a
    // disappeared interior icon.
    (reg.scale * 110.0).clamp(3.0 * unit, 45.0 * unit) * 1.3 + 2.0 * unit
}

fn tooltip_affected_nodes(
    surface: TreeSurface,
    positions: &HashMap<u32, (f64, f64)>,
    edges: &[WorldEdge],
    reg: &Registration,
    size: (u32, u32),
) -> HashSet<u32> {
    if surface.tooltip_bounds(1., 1.).is_none() {
        return HashSet::new();
    }
    let (w, h) = (f64::from(size.0), f64::from(size.1));
    let pad = vision::allocation_icon_sample_extent(reg.scale, size.1);
    let link_pad = vision::allocation_link_sample_extent(reg.scale, size.1);
    let pixel = |id: &u32| positions.get(id).map(|&(x, y)| reg.position(x, y));
    let mut affected: HashSet<u32> = positions
        .iter()
        .filter_map(|(&id, &(wx, wy))| {
            let (x, y) = reg.position(wx, wy);
            surface.tooltip_occludes(x, y, w, h, pad).then_some(id)
        })
        .collect();
    // Even if both endpoint icons remain clear, the tooltip rim can
    // imitate a connecting link. Use the public line/arc geometry.
    for edge in edges {
        if affected.contains(&edge.from) && affected.contains(&edge.to) {
            continue;
        }
        let (Some(a), Some(b)) = (pixel(&edge.from), pixel(&edge.to)) else {
            continue;
        };
        let center = edge.center.map(|(x, y)| reg.position(x, y));
        if vision::edge_touches_tooltip(surface, a, b, center, edge.shared_orbit, size, link_pad) {
            affected.insert(edge.from);
            affected.insert(edge.to);
        }
    }
    affected
}

#[derive(Default)]
struct AllocationCache {
    epoch: u64,
    nodes: BTreeMap<u32, AllocationEvidence>,
    // Actual lit connections have their own proof. Allocated nodes
    // supplied by jewels may have no lit connections at all.
    active_links: BTreeMap<(u32, u32), AllocationEvidence>,
    tooltip: Option<[f64; 4]>,
    tooltip_registration: Option<Registration>,
    tooltip_affected: HashSet<u32>,
}

impl AllocationCache {
    fn reset(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
        self.nodes.clear();
        self.active_links.clear();
        self.tooltip = None;
        self.tooltip_registration = None;
        self.tooltip_affected.clear();
    }

    /// Discard evidence potentially established by a newly recognized
    /// tooltip, but keep established pre-hover allocations: only their
    /// exposed portions may be rendered while the mask is active.
    /// Older scans must not repopulate the cache after the tooltip closes.
    fn update_tooltip(
        &mut self,
        surface: TreeSurface,
        positions: &HashMap<u32, (f64, f64)>,
        edges: &[WorldEdge],
        reg: &Registration,
        size: (u32, u32),
        now: Instant,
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
        let moved = current.is_some()
            && self.tooltip_registration.as_ref().is_none_or(|previous| {
                comparison_interval(Some(previous), reg, size) == MOVING_COMPARISON_INTERVAL
            });
        if !changed && !moved {
            return false;
        }
        self.tooltip = current;
        // A mask transition invalidates pending work. Camera movement
        // beneath the same mask does not: a delayed scan has its own
        // registration and must be judged in that historical frame.
        if changed {
            self.epoch = self.epoch.wrapping_add(1);
        }
        self.tooltip_registration = current.map(|_| *reg);
        self.tooltip_affected = tooltip_affected_nodes(surface, positions, edges, reg, size);
        let affected = &self.tooltip_affected;
        self.nodes
            .retain(|id, evidence| evidence.update_mask(affected.contains(id), now));
        self.active_links.retain(|(a, b), evidence| {
            evidence.update_mask(affected.contains(a) || affected.contains(b), now)
        });
        changed
    }

    fn refresh_visibility(
        &mut self,
        positions: &HashMap<u32, (f64, f64)>,
        reg: &Registration,
        size: (u32, u32),
        surface: TreeSurface,
        now: Instant,
    ) {
        let (w, h) = (f64::from(size.0), f64::from(size.1));
        let pad = icon_sampling_pad(reg, size.1);
        let tooltip_pad = vision::allocation_icon_sample_extent(reg.scale, size.1);
        let has_tooltip = surface.tooltip_bounds(1., 1.).is_some();
        let affected = &self.tooltip_affected;
        self.nodes.retain(|id, evidence| {
            let Some(&(wx, wy)) = positions.get(id) else {
                return false;
            };
            let (x, y) = reg.position(wx, wy);
            // Recheck the icon footprint even between significant camera
            // movements; the cached mask also includes incident links.
            let masked = has_tooltip
                && (affected.contains(id) || surface.tooltip_occludes(x, y, w, h, tooltip_pad));
            if masked && !evidence.masked && !evidence.established_before_tooltip(now) {
                return false;
            }
            evidence.masked = masked;
            if evidence.masked || !surface.contains(x, y, w, h, pad) {
                evidence.begin_crop(now);
            } else {
                evidence.end_crop(now);
            }
            evidence.recent(now)
        });
        let nodes = &self.nodes;
        self.active_links.retain(|(a, b), evidence| {
            let (Some(a), Some(b)) = (nodes.get(a), nodes.get(b)) else {
                return false;
            };
            if a.allocation_at(now) != Allocation::Allocated
                || b.allocation_at(now) != Allocation::Allocated
                || !evidence.update_mask(a.masked || b.masked, now)
            {
                return false;
            }
            if a.cropped || b.cropped || evidence.masked {
                evidence.begin_crop(now);
            } else {
                evidence.end_crop(now);
            }
            evidence.recent(now)
        });
    }

    fn camera_lost(&mut self, now: Instant) {
        // Do not expose any points while registration is absent. Preserve
        // ID-based evidence only for the next independently verified
        // camera in this same tree/window, never old camera coordinates.
        self.epoch = self.epoch.wrapping_add(1);
        self.tooltip = None;
        self.tooltip_registration = None;
        self.tooltip_affected.clear();
        self.nodes.retain(|_, e| {
            if e.allocation_at(now) == Allocation::Unknown {
                return false;
            }
            e.masked = false;
            e.begin_crop(now);
            e.recent(now)
        });
        self.active_links.retain(|_, e| {
            if e.allocation_at(now) == Allocation::Unknown {
                return false;
            }
            e.masked = false;
            e.begin_crop(now);
            e.recent(now)
        });
    }

    #[cfg(test)]
    fn accept(
        &mut self,
        result: ComparisonResult,
        positions: &HashMap<u32, (f64, f64)>,
        now: Instant,
    ) -> bool {
        self.accept_with_edges(result, positions, &[], now)
    }

    fn accept_with_edges(
        &mut self,
        result: ComparisonResult,
        positions: &HashMap<u32, (f64, f64)>,
        edges: &[WorldEdge],
        now: Instant,
    ) -> bool {
        if result.epoch != self.epoch
            || now.saturating_duration_since(result.captured_at) > EVIDENCE_TTL
        {
            return false;
        }
        let observed: HashSet<_> = result.nodes.iter().map(|n| n.id).collect();
        let masked_in_result = tooltip_affected_nodes(
            result.surface,
            positions,
            edges,
            &result.registration,
            result.size,
        );
        self.nodes.retain(|id, e| {
            if !e.recent(now) {
                return false;
            }
            if masked_in_result.contains(id) {
                return true;
            }
            // Retain recently observed off-screen nodes so a short reverse
            // pan can use them immediately. A disappeared on-screen icon
            // expires much faster and is not treated as newly verified.
            let visible = positions.get(id).is_some_and(|&(wx, wy)| {
                let (x, y) = result.registration.position(wx, wy);
                result.surface.contains(
                    x,
                    y,
                    f64::from(result.size.0),
                    f64::from(result.size.1),
                    icon_sampling_pad(&result.registration, result.size.1),
                )
            });
            !visible
                || observed.contains(id)
                || now.saturating_duration_since(e.seen_at) <= ICON_GRACE
                || (e.cropped && e.crop_hold(now))
                || (e.crop_hold(now)
                    && e.returned_at
                        .is_some_and(|at| now.saturating_duration_since(at) <= ICON_GRACE))
        });
        for node in result.nodes {
            let old = self.nodes.get(&node.id).copied();
            // Judge the historical scan in its own camera and mask, not
            // the current camera. It may have completed after panning.
            if masked_in_result.contains(&node.id) {
                continue;
            }
            let partial = result.partial_dim.contains(&node.id);
            let retained = old.filter(|e| {
                node.allocation == Allocation::Unknown
                    && e.allocation != Allocation::Unknown
                    && (e
                        .confirmed_at
                        .is_some_and(|at| now.saturating_duration_since(at) <= UNKNOWN_GRACE)
                        || (e.allocation == Allocation::Unallocated && partial)
                        || e.crop_hold(now))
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
                AllocationEvidence::observed(old, node.allocation, result.captured_at)
            };
            self.nodes.insert(node.id, evidence);
        }
        for (key, state) in result.links {
            if masked_in_result.contains(&key.0) || masked_in_result.contains(&key.1) {
                continue;
            }
            match state {
                vision::LinkEvidence::Bright => {
                    let previous = self.active_links.get(&key).copied();
                    self.active_links.insert(
                        key,
                        AllocationEvidence::observed(
                            previous,
                            Allocation::Allocated,
                            result.captured_at,
                        ),
                    );
                }
                vision::LinkEvidence::Dim => {
                    // Both endpoint frames can remain allocated after a
                    // path stops glowing (for example a jewel allocation).
                    self.active_links.remove(&key);
                }
                vision::LinkEvidence::Unknown => {}
            }
        }
        // Unknown or absent links do not refresh old positive evidence.
        // Keep clipped paths only while both their endpoint allocations
        // and their own connection evidence remain valid.
        let nodes = &self.nodes;
        self.active_links.retain(|(a, b), evidence| {
            evidence.recent(now)
                && [a, b].into_iter().all(|id| {
                    nodes
                        .get(id)
                        .is_some_and(|n| n.allocation_at(now) == Allocation::Allocated)
                })
        });
        true
    }

    fn allocated_links(&self, now: Instant) -> std::collections::BTreeSet<(u32, u32)> {
        self.active_links
            .iter()
            .filter_map(|(&key, evidence)| {
                (evidence.allocation_at(now) == Allocation::Allocated
                    && [key.0, key.1].into_iter().all(|id| {
                        self.nodes
                            .get(&id)
                            .is_some_and(|n| n.allocation_at(now) == Allocation::Allocated)
                    }))
                .then_some(key)
            })
            .collect()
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
        self.refresh_visibility(positions, reg, size, surface, now);
        self.nodes
            .iter()
            .filter_map(|(&id, e)| {
                let &(wx, wy) = positions.get(&id)?;
                let (x, y) = reg.position(wx, wy);
                if !surface.content_position(x, y, size.0, size.1) {
                    return None;
                }
                let allocation = e.allocation_at(now);
                Some(VisibleNode {
                    id,
                    x,
                    y,
                    allocation,
                })
            })
            .collect()
    }

    fn known_endpoints(
        &self,
        positions: &HashMap<u32, (f64, f64)>,
        reg: &Registration,
        size: (u32, u32),
        surface: TreeSurface,
        now: Instant,
    ) -> Vec<VisibleNode> {
        self.nodes
            .iter()
            .filter_map(|(&id, evidence)| {
                let &(wx, wy) = positions.get(&id)?;
                let (x, y) = reg.position(wx, wy);
                let allocation = evidence.allocation_at(now);
                if allocation == Allocation::Unknown
                    || surface.content_position(x, y, size.0, size.1)
                    || (surface.tooltip_occludes(x, y, f64::from(size.0), f64::from(size.1), 0.)
                        && !evidence.masked)
                {
                    return None;
                }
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

/// Continuous tracking queues at most one scan and polls its evidence.
/// A single capture runs the same scanner before publishing its projection.
pub(super) struct ComparisonWorker {
    sender: mpsc::SyncSender<ComparisonJob>,
    receiver: mpsc::Receiver<ScannedFrame>,
    pub(super) guide_evidence: Option<Arc<GuideEvidence>>,
    cache: AllocationCache,
    scanner: Arc<AllocationScanner>,
    pending: bool,
    last_request: Option<Instant>,
    last_registration: Option<Registration>,
    pub(super) last_elapsed: Duration,
}

impl ComparisonWorker {
    pub(super) fn new(
        world: Arc<Vec<WorldNode>>,
        graph: Option<Arc<TreeGraph>>,
        reference: Option<TreeGeometry>,
    ) -> Self {
        let (sender, jobs) = mpsc::sync_channel::<ComparisonJob>(1);
        let (results, receiver) = mpsc::channel();
        let edges = graph
            .as_ref()
            .map(|g| g.edges.iter().map(WorldEdge::from).collect())
            .unwrap_or_default();
        let guide = graph
            .as_deref()
            .zip(reference)
            .and_then(|(g, r)| NativeGuideScan::new(g, r));
        let scanner = Arc::new(AllocationScanner {
            guide,
            world,
            graph,
            edges,
        });
        let background = Arc::clone(&scanner);
        thread::spawn(move || {
            while let Ok(job) = jobs.recv() {
                let result = background.scan(
                    &job.image,
                    &job.registration,
                    job.surface,
                    job.captured_at,
                    job.epoch,
                );
                if results.send(result).is_err() {
                    break;
                }
            }
        });
        Self {
            sender,
            receiver,
            cache: AllocationCache::default(),
            guide_evidence: None,
            scanner,
            pending: false,
            last_request: None,
            last_registration: None,
            last_elapsed: Duration::ZERO,
        }
    }

    pub(super) fn reset(&mut self) {
        self.cache.reset();
        self.guide_evidence = None;
        self.last_request = None;
        self.last_registration = None;
        // A previously queued scan may finish, but its epoch no longer
        // matches. Do not queue a second unbounded job while it runs.
    }

    pub(super) fn camera_lost(&mut self) {
        self.cache.camera_lost(Instant::now());
        self.last_request = None;
        self.last_registration = None;
    }

    fn accept_result(
        &mut self,
        (result, guide): ScannedFrame,
        positions: &HashMap<u32, (f64, f64)>,
        reg: &Registration,
        size: (u32, u32),
        surface: TreeSurface,
        at: Instant,
    ) {
        self.last_elapsed = result.elapsed;
        // A historical scan's missing endpoint may already be cropped in
        // this camera. Update its visibility before merging the evidence.
        self.cache
            .refresh_visibility(positions, reg, size, surface, at);
        if self
            .cache
            .accept_with_edges(result, positions, &self.scanner.edges, at)
        {
            self.guide_evidence = guide;
        }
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
        if self.cache.update_tooltip(
            surface,
            positions,
            &self.scanner.edges,
            reg,
            image.dimensions(),
            captured_at,
        ) {
            self.last_request = None;
        }
        while let Ok(result) = self.receiver.try_recv() {
            self.pending = false;
            self.accept_result(result, positions, reg, image.dimensions(), surface, now);
        }
        let due = acquired
            || self.last_request.is_none_or(|at| {
                now.saturating_duration_since(at)
                    >= comparison_interval(self.last_registration.as_ref(), reg, image.dimensions())
            });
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
                self.last_registration = Some(*reg);
            }
        }
        self.cache
            .project_in(positions, reg, image.dimensions(), surface, now)
    }

    /// A release owns this frame through registration, scan and projection.
    /// Its capture time ages prior evidence even after a long idle interval.
    pub(super) fn project_once(
        &mut self,
        image: &RgbImage,
        reg: &Registration,
        surface: TreeSurface,
        captured_at: Instant,
        positions: &HashMap<u32, (f64, f64)>,
    ) -> Vec<VisibleNode> {
        let size = image.dimensions();
        self.cache.update_tooltip(
            surface,
            positions,
            &self.scanner.edges,
            reg,
            size,
            captured_at,
        );
        let result = self
            .scanner
            .scan(image, reg, surface, captured_at, self.cache.epoch);
        self.accept_result(result, positions, reg, size, surface, captured_at);
        self.cache
            .project_in(positions, reg, size, surface, captured_at)
    }

    pub(super) fn poe2_tooltip_node(
        &self,
        image: &RgbImage,
        world: &[WorldNode],
        reg: &Registration,
        surface: TreeSurface,
        pointer: [f64; 2],
    ) -> Option<VisibleNode> {
        vision::poe2_tooltip_node(image, world, &self.scanner.edges, reg, surface, pointer)
    }

    /// Additional ID-based evidence for clipped path/glow rendering only.
    /// Hit testing and fresh visible node observations keep the normal,
    /// conservative content-area contract above.
    pub(super) fn known_endpoints(
        &mut self,
        positions: &HashMap<u32, (f64, f64)>,
        reg: &Registration,
        size: (u32, u32),
        surface: TreeSurface,
        now: Instant,
    ) -> Vec<VisibleNode> {
        self.cache
            .known_endpoints(positions, reg, size, surface, now)
    }

    pub(super) fn allocated_links(&self, now: Instant) -> std::collections::BTreeSet<(u32, u32)> {
        self.cache.allocated_links(now)
    }
}

fn comparison_interval(
    previous: Option<&Registration>,
    current: &Registration,
    size: (u32, u32),
) -> Duration {
    let Some(previous) = previous else {
        return COMPARISON_INTERVAL;
    };
    // Measure camera movement in viewport pixels (also detects centered
    // zoom) rather than treating tiny fractional registration jitter as
    // a new pan. At most one bounded scan stays in flight.
    let ratio = current.scale / previous.scale;
    let dx = current.tx - previous.tx * ratio;
    let dy = current.ty - previous.ty * ratio;
    let movement = [0., f64::from(size.0)]
        .into_iter()
        .flat_map(|x| {
            [0., f64::from(size.1)]
                .into_iter()
                .map(move |y| ((ratio - 1.) * x + dx).hypot((ratio - 1.) * y + dy))
        })
        .fold(0., f64::max);
    let unit = (f64::from(size.1) / 720.).clamp(0.75, 3.);
    if movement >= 2. * unit {
        MOVING_COMPARISON_INTERVAL
    } else {
        COMPARISON_INTERVAL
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
        let mut worker = RegistrationWorker::new(world, Game::Poe2);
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
        let mut worker = RegistrationWorker::new(Arc::new(Vec::new()), Game::Poe2);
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
        let edges: Vec<_> = graph.edges.iter().map(WorldEdge::from).collect();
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
                            links: HashMap::new(),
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
    fn single_capture_projects_its_own_evidence_after_slow_registration_and_long_idle() {
        let world = Arc::new(vec![
            WorldNode {
                id: 1,
                x: 0.,
                y: 0.,
                neighbors: vec![2],
            },
            WorldNode {
                id: 2,
                x: 62.,
                y: 0.,
                neighbors: vec![1],
            },
        ]);
        let positions = world.iter().map(|n| (n.id, (n.x, n.y))).collect();
        let mut worker = ComparisonWorker::new(world, None, None);
        let reg = registration(100., 100.);
        let surface = TreeSurface::default();
        let background = image::Rgb([10, 12, 16]);
        let mut pixels = RgbImage::from_fn(700, 500, |x, y| {
            let dx = x.abs_diff(100).min(x.abs_diff(162));
            let radius_squared = dx * dx + y.abs_diff(100).pow(2);
            match radius_squared {
                0..=4 => image::Rgb([42, 36, 30]),
                5..=16 => image::Rgb([85, 72, 60]),
                _ if y == 100 && (100..=162).contains(&x) => image::Rgb([220, 184, 124]),
                _ => background,
            }
        });

        // Both captures took longer to register than the live evidence TTL.
        let second = Instant::now() - Duration::from_secs(2);
        let first = second - Duration::from_secs(30);
        let nodes = worker.project_once(&pixels, &reg, surface, first, &positions);
        assert_eq!(nodes.len(), 2);
        assert!(nodes.iter().all(|n| n.allocation == Allocation::Allocated));
        assert_eq!(
            worker.allocated_links(first),
            [(1, 2)].into_iter().collect()
        );

        // The next release sees the same icons with their connection gone.
        for x in 105..158 {
            pixels.put_pixel(x, 100, background);
        }
        let nodes = worker.project_once(&pixels, &reg, surface, second, &positions);
        assert_eq!(nodes.len(), 2);
        assert!(nodes.iter().all(|n| n.allocation == Allocation::Unknown));
        assert!(worker.allocated_links(second).is_empty());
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
            links: HashMap::new(),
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
                links: HashMap::new(),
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
                links: HashMap::new(),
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
                shared_orbit: false,
            },
            WorldEdge {
                from: 3,
                to: 4,
                center: Some((575., 20.)),
                shared_orbit: false,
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
            links: HashMap::new(),
            elapsed: Duration::ZERO,
        };
        assert!(cache.accept(response(cache.epoch), &positions, now));
        let old_epoch = cache.epoch;
        let mask = TreeSurface::default()
            .with_tooltip_fractions([0.35, 0.35, 0.55, 0.55])
            .unwrap();
        assert!(cache.update_tooltip(mask, &positions, &edges, &reg, size, now));
        // Both ends of the line and arc are outside the padded rectangle.
        // The arc bows into the tooltip even though its chord never crosses.
        assert_eq!(cache.nodes.keys().copied().collect::<Vec<_>>(), vec![5]);
        assert!(!cache.accept(response(old_epoch), &positions, now));
        assert!(
            !cache.update_tooltip(mask, &positions, &edges, &reg, size, now),
            "stationary hover does not churn evidence"
        );
        let slight = TreeSurface::default()
            .with_tooltip_fractions([0.35 + 1. / 1280., 0.35, 0.55, 0.55])
            .unwrap();
        assert!(
            !cache.update_tooltip(slight, &positions, &edges, &reg, size, now),
            "one-pixel edge jitter is harmless"
        );
        assert!(cache.update_tooltip(TreeSurface::default(), &positions, &edges, &reg, size, now));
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
                links: HashMap::new(),
                elapsed: Duration::ZERO,
            },
            &positions,
            now
        ));
        let mask = TreeSurface::default()
            .with_tooltip_fractions([300. / 1280., 240. / 720., 465. / 1280., 380. / 720.])
            .unwrap();
        assert!(cache.update_tooltip(mask, &positions, &[], &reg, size, now));
        assert!(cache.update_tooltip(TreeSurface::default(), &positions, &[], &reg, size, now));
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
            links: HashMap::new(),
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
            links: HashMap::new(),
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
            links: HashMap::new(),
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
            links: HashMap::new(),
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
            links: HashMap::new(),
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

    #[test]
    fn confirmed_allocations_reappear_immediately_after_leaving_the_viewport() {
        let now = Instant::now();
        let positions = HashMap::from([(1, (100., 100.))]);
        let size = (800, 600);
        let start = registration(100., 100.);
        let away = registration(-900., 100.);
        let mut cache = AllocationCache::default();
        let scan = |at, reg: Registration, allocation: Option<Allocation>| ComparisonResult {
            epoch: 0,
            captured_at: at,
            size,
            surface: TreeSurface::default(),
            registration: reg,
            nodes: allocation
                .map(|allocation| {
                    let (x, y) = reg.position(100., 100.);
                    VisibleNode {
                        id: 1,
                        x,
                        y,
                        allocation,
                    }
                })
                .into_iter()
                .collect(),
            partial_dim: HashSet::new(),
            links: HashMap::new(),
            elapsed: Duration::from_millis(30),
        };
        cache.accept(
            scan(now, start, Some(Allocation::Allocated)),
            &positions,
            now,
        );
        let leave = now + Duration::from_millis(100);
        assert!(cache.project(&positions, &away, size, leave).is_empty());
        let offscreen = now + Duration::from_secs(2);
        cache.accept(scan(offscreen, away, None), &positions, offscreen);
        assert!(cache.project(&positions, &away, size, offscreen).is_empty());
        let endpoints =
            cache.known_endpoints(&positions, &away, size, TreeSurface::default(), offscreen);
        assert_eq!(endpoints.len(), 1);
        assert_eq!(
            (endpoints[0].x, endpoints[0].allocation),
            (-800., Allocation::Allocated)
        );
        let return_at = offscreen + Duration::from_millis(50);
        let current = cache.project(&positions, &start, size, return_at);
        assert_eq!(
            current.len(),
            1,
            "a previously confirmed node must reappear without waiting for a scan"
        );
        assert_eq!(current[0].allocation, Allocation::Allocated);
        assert!(cache
            .known_endpoints(&positions, &start, size, TreeSurface::default(), return_at)
            .is_empty());
        let confirmed_change = return_at + Duration::from_millis(60);
        cache.accept(
            scan(confirmed_change, start, Some(Allocation::Unallocated)),
            &positions,
            confirmed_change,
        );
        assert_eq!(
            cache.project(&positions, &start, size, confirmed_change)[0].allocation,
            Allocation::Unallocated,
            "fresh contrary evidence must take effect immediately"
        );
    }

    #[test]
    fn an_icon_without_sampling_room_at_screen_edge_does_not_blink() {
        let now = Instant::now();
        let positions = HashMap::from([(1, (100., 100.))]);
        let size = (1280, 720);
        let center = registration(200., 210.);
        let edge = registration(-95., 210.);
        let mut cache = AllocationCache::default();
        let (x, y) = center.position(100., 100.);
        cache.accept(
            ComparisonResult {
                epoch: 0,
                captured_at: now,
                size,
                surface: TreeSurface::default(),
                registration: center,
                nodes: vec![VisibleNode {
                    id: 1,
                    x,
                    y,
                    allocation: Allocation::Unallocated,
                }],
                partial_dim: HashSet::new(),
                links: HashMap::new(),
                elapsed: Duration::ZERO,
            },
            &positions,
            now,
        );
        let first_edge = now + Duration::from_millis(40);
        assert_eq!(cache.project(&positions, &edge, size, first_edge).len(), 1);
        let clipped = now + Duration::from_millis(300);
        cache.accept(
            ComparisonResult {
                epoch: 0,
                captured_at: clipped,
                size,
                surface: TreeSurface::default(),
                registration: edge,
                nodes: vec![],
                partial_dim: HashSet::new(),
                links: HashMap::new(),
                elapsed: Duration::ZERO,
            },
            &positions,
            clipped,
        );
        assert_eq!(
            cache
                .project(&positions, &edge, size, clipped)
                .first()
                .map(|n| n.allocation),
            Some(Allocation::Unallocated),
            "the rendered portion of a confirmed icon is still at the screen edge"
        );
        assert!(cache
            .project(&positions, &edge, size, now + Duration::from_secs(12))
            .is_empty());
    }

    #[test]
    fn tooltip_does_not_discard_twice_confirmed_pre_hover_path() {
        let now = Instant::now();
        let size = (1280, 720);
        let reg = registration(0., 0.);
        let positions = HashMap::from([(1, (400., 310.)), (2, (850., 310.))]);
        let edges = [WorldEdge {
            from: 1,
            to: 2,
            center: None,
            shared_orbit: false,
        }];
        let mut cache = AllocationCache::default();
        for at in [now, now + Duration::from_millis(180)] {
            cache.accept(
                ComparisonResult {
                    epoch: 0,
                    captured_at: at,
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
                    links: HashMap::new(),
                    elapsed: Duration::ZERO,
                },
                &positions,
                at,
            );
        }
        let opened = now + Duration::from_millis(200);
        let mask = TreeSurface::default()
            .with_tooltip_fractions([0.25, 0.33, 0.5, 0.6])
            .unwrap();
        assert!(cache.update_tooltip(mask, &positions, &edges, &reg, size, opened));
        assert_eq!(
            cache
                .project_in(&positions, &reg, size, mask, opened)
                .iter()
                .map(|n| n.id)
                .collect::<Vec<_>>(),
            vec![2],
            "the visible endpoint's confirmed evidence must survive the tooltip"
        );
        let hidden = cache.known_endpoints(&positions, &reg, size, mask, opened);
        assert_eq!(hidden.iter().map(|n| n.id).collect::<Vec<_>>(), vec![1]);
        assert_eq!(hidden[0].allocation, Allocation::Allocated);
        // An active tooltip cannot turn an earlier known allocation into a
        // new classification or refresh its confirmation deadline.
        let scanned = opened + Duration::from_millis(250);
        assert!(cache.accept_with_edges(
            ComparisonResult {
                epoch: cache.epoch,
                captured_at: scanned,
                size,
                surface: mask,
                registration: reg,
                nodes: vec![VisibleNode {
                    id: 2,
                    x: 850.,
                    y: 310.,
                    allocation: Allocation::Unallocated
                }],
                partial_dim: HashSet::new(),
                links: HashMap::new(),
                elapsed: Duration::ZERO,
            },
            &positions,
            &edges,
            scanned
        ));
        assert_eq!(
            cache.project_in(&positions, &reg, size, mask, scanned)[0].allocation,
            Allocation::Allocated
        );
        let closed = opened + Duration::from_secs(2);
        assert!(cache.update_tooltip(
            TreeSurface::default(),
            &positions,
            &edges,
            &reg,
            size,
            closed
        ));
        assert_eq!(
            cache
                .project(&positions, &reg, size, closed)
                .iter()
                .map(|n| n.id)
                .collect::<Vec<_>>(),
            vec![1, 2],
            "pre-hover allocation evidence can return before the next scan"
        );
    }

    #[test]
    fn poe2_tooltip_reads_fresh_allocations_on_cold_and_long_hovers() {
        let now = Instant::now();
        let reg = Registration {
            scale: 0.072,
            tx: 500.,
            ty: 340.,
            confidence: 1.,
        };
        let bare = TreeSurface::default();
        let mask = bare.with_tooltip_fractions([0.3, 0.2, 0.55, 0.44]).unwrap();
        let world = Arc::new(vec![
            WorldNode {
                id: 1,
                x: 0.,
                y: 0.,
                neighbors: vec![2],
            },
            WorldNode {
                id: 2,
                x: 50. / reg.scale,
                y: 0.,
                neighbors: vec![1],
            },
        ]);
        let positions = world.iter().map(|n| (n.id, (n.x, n.y))).collect();
        let pointer = [500. / 1280., 340. / 720.];
        let mut worker = ComparisonWorker::new(world.clone(), None, None);
        for expected in [Allocation::Allocated, Allocation::Unallocated] {
            let image = RgbImage::from_fn(1280, 720, |x, y| {
                let radius = f64::from(x.abs_diff(500).min(x.abs_diff(550)))
                    .hypot(f64::from(y.abs_diff(340)));
                let rgb = if radius <= 5. {
                    [70, 62, 50]
                } else if y == 340 && (500..550).contains(&x) {
                    if expected == Allocation::Allocated {
                        [225, 184, 123]
                    } else {
                        [55, 47, 35]
                    }
                } else {
                    [10, 12, 16]
                };
                image::Rgb(rgb)
            });
            worker.reset();
            let read = |worker: &ComparisonWorker| {
                worker
                    .poe2_tooltip_node(&image, &world, &reg, mask, pointer)
                    .map(|n| (n.id, n.allocation))
            };
            assert_eq!(
                read(&worker),
                Some((1, expected)),
                "hover already open on acquisition"
            );
            worker.cache.nodes.insert(
                1,
                AllocationEvidence::observed(
                    Some(AllocationEvidence::observed(None, expected, now)),
                    expected,
                    now + TOOLTIP_STABILITY_MIN,
                ),
            );
            let opened = now + TOOLTIP_STABILITY_MIN;
            worker
                .cache
                .update_tooltip(mask, &positions, &[], &reg, image.dimensions(), opened);
            assert_eq!(
                worker
                    .cache
                    .project_in(&positions, &reg, image.dimensions(), mask, opened)[0]
                    .allocation,
                expected
            );
            let expired = opened + CROPPED_EVIDENCE_TTL + Duration::from_millis(1);
            assert!(worker
                .cache
                .project_in(&positions, &reg, image.dimensions(), mask, expired)
                .is_empty());
            assert_eq!(
                read(&worker),
                Some((1, expected)),
                "held hover survives comparison expiry"
            );
        }
    }

    #[test]
    fn tooltip_does_not_preserve_classifications_established_during_opening_animation() {
        let now = Instant::now();
        let size = (1280, 720);
        let reg = registration(0., 0.);
        let positions = HashMap::from([(1, (400., 310.))]);
        let mask = TreeSurface::default()
            .with_tooltip_fractions([0.25, 0.33, 0.5, 0.6])
            .unwrap();
        let mut cache = AllocationCache::default();
        for at in [now, now + Duration::from_millis(30)] {
            cache.accept(
                ComparisonResult {
                    epoch: cache.epoch,
                    captured_at: at,
                    size,
                    surface: TreeSurface::default(),
                    registration: reg,
                    nodes: vec![VisibleNode {
                        id: 1,
                        x: 400.,
                        y: 310.,
                        allocation: Allocation::Allocated,
                    }],
                    partial_dim: HashSet::new(),
                    links: HashMap::new(),
                    elapsed: Duration::ZERO,
                },
                &positions,
                at,
            );
        }
        // Merely waiting after a pair of rapid votes is not independent
        // confirmation across the required observation span.
        let opened = now + Duration::from_millis(250);
        assert!(cache.update_tooltip(mask, &positions, &[], &reg, size, opened));
        assert!(cache
            .project_in(&positions, &reg, size, mask, opened)
            .is_empty());
        assert!(cache
            .known_endpoints(&positions, &reg, size, mask, opened)
            .is_empty());
    }

    #[test]
    fn temporary_camera_loss_preserves_only_recent_confirmed_ids() {
        let start = Instant::now();
        let size = (1280, 720);
        let old = registration(0., 0.);
        let current = registration(100., 20.);
        let positions = HashMap::from([(1, (300., 310.)), (2, (400., 310.))]);
        let mut cache = AllocationCache::default();
        let response = |epoch, at| ComparisonResult {
            epoch,
            captured_at: at,
            size,
            surface: TreeSurface::default(),
            registration: old,
            nodes: vec![
                VisibleNode {
                    id: 1,
                    x: 300.,
                    y: 310.,
                    allocation: Allocation::Allocated,
                },
                VisibleNode {
                    id: 2,
                    x: 400.,
                    y: 310.,
                    allocation: Allocation::Unknown,
                },
            ],
            partial_dim: HashSet::new(),
            links: HashMap::new(),
            elapsed: Duration::ZERO,
        };
        cache.accept(response(cache.epoch, start), &positions, start);
        let old_epoch = cache.epoch;
        let lost = start + Duration::from_millis(250);
        cache.camera_lost(lost);
        assert_ne!(cache.epoch, old_epoch);
        assert!(!cache.accept(response(old_epoch, lost), &positions, lost));
        let reacquired = start + Duration::from_secs(2);
        let nodes = cache.project(&positions, &current, size, reacquired);
        assert_eq!(nodes.len(), 1);
        assert_eq!(
            (nodes[0].id, nodes[0].x, nodes[0].y, nodes[0].allocation),
            (1, 400., 330., Allocation::Allocated)
        );
        cache.reset();
        assert!(cache
            .project(&positions, &current, size, reacquired)
            .is_empty());
    }

    #[test]
    fn allocation_scan_cadence_accelerates_for_meaningful_pan_or_zoom() {
        let size = (1280, 720);
        let center = registration(0., 0.);
        assert_eq!(
            comparison_interval(Some(&center), &center, size),
            COMPARISON_INTERVAL
        );
        let jitter = registration(0.25, -0.5);
        assert_eq!(
            comparison_interval(Some(&center), &jitter, size),
            COMPARISON_INTERVAL
        );
        let pan = registration(8., 0.);
        assert_eq!(
            comparison_interval(Some(&center), &pan, size),
            MOVING_COMPARISON_INTERVAL
        );
        let zoom = Registration {
            scale: 1.1,
            tx: -64.,
            ty: -36.,
            confidence: 1.,
        };
        assert_eq!(
            comparison_interval(Some(&center), &zoom, size),
            MOVING_COMPARISON_INTERVAL
        );
    }

    #[test]
    fn pan_updates_incident_masks_and_historical_scans_use_their_own_camera() {
        let start = Instant::now();
        let size = (1280, 720);
        let clear = registration(0., 0.);
        let crossing = registration(0., 220.);
        let positions = HashMap::from([(1, (350., 100.)), (2, (850., 100.))]);
        let edges = [WorldEdge {
            from: 1,
            to: 2,
            center: None,
            shared_orbit: false,
        }];
        let mask = TreeSurface::default()
            .with_tooltip_fractions([0.4, 0.3, 0.6, 0.6])
            .unwrap();
        let mut cache = AllocationCache::default();
        let scan = |epoch, at, reg: Registration, surface, allocation| ComparisonResult {
            epoch,
            captured_at: at,
            size,
            surface,
            registration: reg,
            nodes: positions
                .iter()
                .map(|(&id, &(wx, wy))| {
                    let (x, y) = reg.position(wx, wy);
                    VisibleNode {
                        id,
                        x,
                        y,
                        allocation,
                    }
                })
                .collect(),
            partial_dim: HashSet::new(),
            links: HashMap::new(),
            elapsed: Duration::ZERO,
        };
        for at in [start, start + Duration::from_millis(180)] {
            cache.accept(
                scan(
                    cache.epoch,
                    at,
                    clear,
                    TreeSurface::default(),
                    Allocation::Allocated,
                ),
                &positions,
                at,
            );
        }
        let opened = start + Duration::from_millis(200);
        cache.update_tooltip(mask, &positions, &edges, &clear, size, opened);
        assert!(!cache.nodes[&1].masked && !cache.nodes[&2].masked);
        let crossed = opened + Duration::from_millis(70);
        // Both icons remain outside the tooltip as their connecting line
        // crosses it. Camera movement must update the affected endpoints.
        cache.update_tooltip(mask, &positions, &edges, &crossing, size, crossed);
        assert!(cache.nodes[&1].masked && cache.nodes[&2].masked);
        let delayed = scan(
            cache.epoch,
            crossed,
            crossing,
            mask,
            Allocation::Unallocated,
        );
        let returned = crossed + Duration::from_millis(40);
        cache.update_tooltip(mask, &positions, &edges, &clear, size, returned);
        cache.project_in(&positions, &clear, size, mask, returned);
        assert!(!cache.nodes[&1].masked && !cache.nodes[&2].masked);
        assert!(cache.accept_with_edges(delayed, &positions, &edges, returned));
        assert!(cache
            .project_in(&positions, &clear, size, mask, returned)
            .iter()
            .all(|n| n.allocation == Allocation::Allocated));
        let fresh = returned + Duration::from_millis(30);
        cache.accept_with_edges(
            scan(cache.epoch, fresh, clear, mask, Allocation::Unallocated),
            &positions,
            &edges,
            fresh,
        );
        assert!(cache
            .project_in(&positions, &clear, size, mask, fresh)
            .iter()
            .all(|n| n.allocation == Allocation::Unallocated));
    }

    #[test]
    fn dim_connection_removes_only_its_path_not_the_allocated_endpoints() {
        let start = Instant::now();
        let size = (1280, 720);
        let reg = registration(0., 0.);
        let positions = HashMap::from([(1, (350., 300.)), (2, (650., 300.))]);
        let mut cache = AllocationCache::default();
        let scan = |epoch, at, state| ComparisonResult {
            epoch,
            captured_at: at,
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
            links: HashMap::from([((1, 2), state)]),
            elapsed: Duration::ZERO,
        };
        cache.accept(
            scan(cache.epoch, start, vision::LinkEvidence::Bright),
            &positions,
            start,
        );
        assert_eq!(cache.allocated_links(start), [(1, 2)].into_iter().collect());
        let dim = start + Duration::from_millis(90);
        cache.accept(
            scan(cache.epoch, dim, vision::LinkEvidence::Dim),
            &positions,
            dim,
        );
        assert!(cache.allocated_links(dim).is_empty());
        assert!(cache
            .project(&positions, &reg, size, dim)
            .iter()
            .all(|node| node.allocation == Allocation::Allocated));
    }

    #[test]
    fn clipped_connections_keep_established_proof_but_not_recent_tooltip_edges() {
        let start = Instant::now();
        let size = (1280, 720);
        let reg = registration(0., 0.);
        let surface = TreeSurface::default();
        let positions = HashMap::from([
            (1, (250., 300.)),
            (2, (750., 300.)),
            (3, (250., 380.)),
            (4, (750., 380.)),
        ]);
        let edges = [
            WorldEdge {
                from: 1,
                to: 2,
                center: None,
                shared_orbit: false,
            },
            WorldEdge {
                from: 3,
                to: 4,
                center: None,
                shared_orbit: false,
            },
        ];
        let mut cache = AllocationCache::default();
        let scan = |epoch, at, second| ComparisonResult {
            epoch,
            captured_at: at,
            size,
            surface,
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
            links: HashMap::from([
                ((1, 2), vision::LinkEvidence::Bright),
                (
                    (3, 4),
                    if second {
                        vision::LinkEvidence::Bright
                    } else {
                        vision::LinkEvidence::Dim
                    },
                ),
            ]),
            elapsed: Duration::ZERO,
        };
        for (at, second) in [(start, false), (start + Duration::from_millis(200), true)] {
            cache.accept_with_edges(scan(cache.epoch, at, second), &positions, &edges, at);
        }
        let opened = start + Duration::from_millis(210);
        let masked = surface
            .with_tooltip_fractions([0.35, 0.30, 0.48, 0.60])
            .unwrap();
        cache.update_tooltip(masked, &positions, &edges, &reg, size, opened);
        cache.project_in(&positions, &reg, size, masked, opened);
        assert_eq!(
            cache.allocated_links(opened),
            [(1, 2)].into_iter().collect()
        );
        // An established clipped path follows a pan, without generating
        // fresh evidence from the hidden endpoint.
        let panned = registration(-400., 0.);
        let moved = opened + Duration::from_millis(100);
        cache.update_tooltip(surface, &positions, &edges, &panned, size, moved);
        cache.project_in(&positions, &panned, size, surface, moved);
        assert_eq!(cache.allocated_links(moved), [(1, 2)].into_iter().collect());
        let expired = moved + CROPPED_EVIDENCE_TTL + Duration::from_millis(1);
        cache.project_in(&positions, &panned, size, surface, expired);
        assert!(cache.allocated_links(expired).is_empty());
    }
}
