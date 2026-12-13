use super::{platform, FrameUpdate, Game, GameTarget, TargetMonitor, Viewport};
use overexile::vision::{GuidePanelPosition, GuidePanels};
use platform::{tree_shortcut::BindingSettings, ReleaseActivity};
use std::{
    sync::{Arc, Condvar, Mutex},
    thread,
    time::{Duration, Instant},
};

// Sample after the game has had a chance to present the released input.
const SETTLE: Duration = Duration::from_millis(40);
// A new or reopened panel may still be loading when the game receives the release.
const PANEL_OPEN_SETTLE: Duration = Duration::from_millis(650);
// Wait for the zoom animation and successive detents before taking one frame.
const ZOOM_SETTLE: Duration = Duration::from_millis(140);
type Target = (u64, Viewport);

#[derive(Debug, PartialEq)]
pub(super) enum CaptureStep {
    Closed,
    Reproject,
    Wait,
    Clear,
    Sample { target: Target, camera_epoch: u64 },
}

#[derive(Clone, Copy)]
struct TreeHint {
    open: bool,
    generation: u64,
    opening: u64,
    at: Instant,
}

#[derive(Default)]
struct Schedule {
    closed: bool,
    reproject: bool,
    target: Option<Target>,
    epoch: u64,
    due: Option<Instant>,
    // First and latest game releases waiting for a panel to finish opening.
    // Holding the first deadline keeps repeated input from postponing it forever.
    opening: Option<(Instant, Instant)>,
    tree_open: bool,
    hint: Option<TreeHint>,
    guide_hint: Option<(u64, Instant, usize)>,
    guide_open: [bool; 2],
    guide_transition: [u64; 2],
    guide_positions: [Option<GuidePanelPosition>; 2],
    last_opening: u64,
    game_dragging: bool,
    planner_dragging: bool,
    corner_hidden: bool,
    camera_epoch: u64,
}

impl Schedule {
    fn clear(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
        self.due = None;
        self.opening = None;
        self.reproject = false;
        self.tree_open = false;
        self.hint = None;
        self.guide_hint = None;
        self.guide_open = [false; 2];
        self.guide_positions = [None; 2];
        self.game_dragging = false;
        self.planner_dragging = false;
        self.corner_hidden = false;
        self.camera_epoch = self.camera_epoch.wrapping_add(1);
    }

    fn observe(&mut self, target: Option<Target>) -> bool {
        if self.target == target {
            return false;
        }
        self.target = target;
        self.clear();
        true
    }

    fn release(&mut self, target: Target, now: Instant, wheel: bool) {
        if self.target == Some(target) && !(self.tree_open && self.dragging()) {
            let due = now + if wheel { ZOOM_SETTLE } else { SETTLE };
            if wheel {
                // An older frame may still be registering in the previous camera.
                self.camera_epoch = self.camera_epoch.wrapping_add(1);
                if let Some((first, latest)) = &mut self.opening {
                    *first = (*first).max(due);
                    *latest = (*latest).max(due);
                }
            }
            self.due = Some(self.due.map_or(due, |pending| due.max(pending)));
        }
    }

    fn dragging(&self) -> bool {
        self.game_dragging || self.planner_dragging
    }

    fn invalidate_camera(&mut self) {
        self.camera_epoch = self.camera_epoch.wrapping_add(1);
        if self.tree_open {
            self.due = None;
            self.opening = None;
        }
    }

    fn resume_after_corner(&mut self, target: Target) {
        if self.target == Some(target) && self.corner_hidden && !self.dragging() {
            // A capture already in flight, or a cached tree reprojected by
            // the planner, cannot reveal marks from before this new input.
            self.invalidate_camera();
            self.corner_hidden = false;
        }
    }

    fn game_input(&mut self, target: Target, activity: ReleaseActivity, now: Instant) {
        if self.target != Some(target) {
            return;
        }
        if self.tree_open && activity.entered_pan_corner {
            self.corner_hidden = true;
        }
        if let Some(action) = activity.tree_action {
            let open = action.apply(self.tree_open);
            self.camera_epoch = self.camera_epoch.wrapping_add(1);
            self.due = None;
            self.opening = None;
            self.reproject = false;
            self.tree_open = open;
            self.corner_hidden = open && activity.in_pan_corner;
            if open {
                self.last_opening = self.last_opening.wrapping_add(1);
            }
            self.hint = Some(TreeHint {
                open,
                generation: self.camera_epoch,
                opening: self.last_opening,
                at: now,
            });
            self.guide_hint = None;
        }
        for (open, action) in self.guide_open.iter_mut().zip(activity.guide_actions) {
            if let Some(action) = action {
                *open = action.apply(*open);
            }
        }
        if let Some(last) = activity.last_guide {
            self.hint = None;
            self.camera_epoch = self.camera_epoch.wrapping_add(1);
            self.due = None;
            self.opening = None;
            self.reproject = false;
            self.guide_hint = Some((self.camera_epoch, now, last));
        }
        for (i, action) in activity.guide_actions.iter().enumerate() {
            if action.is_some() || activity.last_guide == Some(i) {
                self.guide_transition[i] = self.camera_epoch;
            }
        }
        let ending_drag = self.game_dragging || activity.drag_started;
        if activity.drag_started || (activity.dragging && !self.game_dragging) {
            self.invalidate_camera();
        }
        self.game_dragging = activity.dragging;
        if (activity.released || activity.wheel) && !activity.corner_blocks_refresh {
            self.resume_after_corner(target);
        }
        // Either a key or a click can reopen a panel while the last frame
        // still shows the previous tree. Only a known tree pan can settle early.
        let settle_panel = activity.key_released || !ending_drag || !self.tree_open;
        if activity.released && !self.dragging() && settle_panel {
            // A known shortcut starts opening the panel on key-down. Count time
            // already spent holding the key in the game's drawing allowance.
            let pressed = self
                .hint
                .filter(|h| h.open)
                .map(|h| h.at)
                .or_else(|| self.guide_hint.map(|(_, at, _)| at))
                .filter(|_| activity.key_released);
            let due = now.max(pressed.unwrap_or(now) + PANEL_OPEN_SETTLE);
            let (_, latest) = self.opening.get_or_insert((due, due));
            *latest = (*latest).max(due);
        } else if activity.released && !activity.wheel {
            self.release(target, now, false);
        }
        if activity.wheel {
            self.release(target, now, true);
        }
    }

    fn planner_drag(&mut self, target: Target, active: bool) {
        if self.target == Some(target) {
            if active && !self.planner_dragging {
                self.invalidate_camera();
            }
            self.planner_dragging = active;
        }
    }

    fn stale_camera(&self, captured_camera_epoch: u64) -> bool {
        self.dragging() || self.camera_epoch != captured_camera_epoch
    }

    fn deadline(&self) -> Option<Instant> {
        self.due
            .into_iter()
            .chain(self.opening.map(|(first, _)| first))
            .min()
    }

    fn next(&mut self, seen: &mut u64, now: Instant) -> CaptureStep {
        if self.closed {
            return CaptureStep::Closed;
        }
        if *seen != self.epoch {
            *seen = self.epoch;
            return CaptureStep::Clear;
        }
        if let Some(target) = self.target {
            if self.deadline().is_some_and(|due| now >= due) {
                if self.due.is_some_and(|due| now >= due) {
                    self.due = None;
                }
                if let Some((_, latest)) = self.opening.filter(|(first, _)| now >= *first) {
                    self.opening = (latest > now).then_some((latest, latest));
                }
                self.reproject = false;
                return CaptureStep::Sample {
                    target,
                    camera_epoch: self.camera_epoch,
                };
            }
        }
        if self.deadline().is_none()
            && !self.dragging()
            && !self.corner_hidden
            && std::mem::take(&mut self.reproject)
        {
            return CaptureStep::Reproject;
        }
        CaptureStep::Wait
    }
}

#[derive(Default)]
pub(super) struct ReleaseCapture {
    schedule: Mutex<Schedule>,
    changed: Condvar,
}

/// The UI owns the session. Closing it wakes an idle capture worker immediately.
pub(super) struct ReleaseSession(Arc<ReleaseCapture>);
impl std::ops::Deref for ReleaseSession {
    type Target = Arc<ReleaseCapture>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
impl Drop for ReleaseSession {
    fn drop(&mut self) {
        self.0.schedule.lock().unwrap().closed = true;
        self.0.changed.notify_all();
    }
}

impl ReleaseCapture {
    pub(super) fn start(
        game: Game,
        monitor: TargetMonitor,
        mut bindings: BindingSettings,
    ) -> ReleaseSession {
        eprintln!("Input-triggered capture enabled. Release a key or mouse button, or turn the wheel in the game or overlay, to refresh the guides.");
        let releases = Arc::new(Self::default());
        let owner = Arc::downgrade(&releases);
        thread::spawn(move || {
            let mut input = None;
            let mut retry = Instant::now();
            let mut last_error = String::new();
            while let Some(releases) = owner.upgrade() {
                if releases.schedule.lock().unwrap().closed {
                    break;
                }
                let target = super::preload_target(&monitor, game);
                let key = target.as_ref().map(|t| (t.id, t.viewport));
                let pan_view = {
                    let mut schedule = releases.schedule.lock().unwrap();
                    if schedule.observe(key) {
                        releases.changed.notify_one();
                    }
                    key.filter(|_| schedule.tree_open).map(|(_, view)| view)
                };
                let foreground = target.as_ref().filter(|t| t.focused);
                let result = (|| -> anyhow::Result<()> {
                    if target.is_some() && input.is_none() && Instant::now() >= retry {
                        input = Some(platform::ReleaseInput::new()?);
                    }
                    if let Some(source) = input.as_mut() {
                        let activity = source.poll(
                            target.as_ref().map(|t| t.id),
                            bindings.current(Instant::now()),
                            pan_view,
                        )?;
                        if let Some(key) = key {
                            let mut state = releases.schedule.lock().unwrap();
                            let was_dragging = state.game_dragging;
                            state.game_input(key, activity, Instant::now());
                            if activity.tree_action.is_some()
                                || activity.last_guide.is_some()
                                || activity.released
                                || activity.wheel
                                || activity.drag_started
                                || was_dragging != activity.dragging
                            {
                                releases.changed.notify_one();
                            }
                        }
                        last_error.clear();
                    }
                    Ok(())
                })();
                if let Err(error) = result {
                    let message = format!("{error:#}");
                    if last_error != message {
                        eprintln!("Safe mode is waiting for game input: {message}");
                        last_error = message;
                    }
                    input = None;
                    releases.schedule.lock().unwrap().game_dragging = false;
                    retry = Instant::now() + Duration::from_secs(2);
                }
                thread::sleep(Duration::from_millis(if foreground.is_some() {
                    12
                } else {
                    45
                }));
            }
        });
        ReleaseSession(releases)
    }

    /// Hide the old tree immediately on a transition. An opening is never
    /// presented until this gesture supplies an image with the real title.
    pub(super) fn preview(
        &self,
        target: Option<&GameTarget>,
        measured: &FrameUpdate,
    ) -> Option<FrameUpdate> {
        let mut state = self.schedule.lock().unwrap();
        let target = target.filter(|t| state.target == Some((t.id, t.viewport)))?;
        if let Some((generation, at, last)) = state.guide_hint {
            if measured.release_generation.is_some_and(|g| g >= generation)
                && measured.captured_at >= at
            {
                state.guide_hint = None;
            } else {
                // Warm the site's guide immediately on key-down. The single release
                // image settles actual geometry, including a binding consumed by chat.
                let mut history = super::ScreenHistory::new(target.game);
                let width = f64::from(target.viewport.width);
                let height = f64::from(target.viewport.height);
                let width_fraction = (height * (444. / 720.) / width).min(0.5);
                let mut panels = GuidePanels::default();
                for i in [1 - last, last] {
                    if !state.guide_open[i] {
                        continue;
                    }
                    let left = i == 1;
                    let pos = state.guide_positions[i].unwrap_or(GuidePanelPosition {
                        edge: if left {
                            width_fraction
                        } else {
                            1. - width_fraction
                        },
                        anchor: [
                            if left {
                                0.975 * width_fraction
                            } else {
                                1. - 0.975 * width_fraction
                            },
                            if target.game == Game::Poe1 {
                                0.884
                            } else {
                                0.84
                            },
                        ],
                    });
                    if left {
                        panels.skills = Some(pos);
                    } else {
                        panels.inventory = Some(pos);
                    }
                    history.observe(false, panels);
                }
                return Some(FrameUpdate {
                    target: Some(target.clone()),
                    game_panel: history.observe(false, panels).1,
                    release_generation: Some(generation),
                    captured_at: at,
                    ..FrameUpdate::absent(false)
                });
            }
        }
        let hint = state.hint?;
        if measured
            .release_generation
            .is_some_and(|g| g >= hint.generation)
            && measured.captured_at >= hint.at
        {
            state.hint = None;
            return None;
        }
        Some(FrameUpdate {
            target: Some(target.clone()),
            tree: false,
            captured_at: hint.at,
            release_generation: Some(hint.generation),
            ..FrameUpdate::absent(false)
        })
    }

    pub(super) fn request(&self, target: &GameTarget, wheel: bool) {
        let mut state = self.schedule.lock().unwrap();
        let key = (target.id, target.viewport);
        state.resume_after_corner(key);
        state.release(key, Instant::now(), wheel);
        self.changed.notify_one();
    }

    pub(super) fn reset_changed_guides(
        &self,
        generation: u64,
        seen: &mut [u64; 2],
        panels: &mut overexile::vision::GuidePanelTracker,
    ) {
        let transitions = self.schedule.lock().unwrap().guide_transition;
        // Even if an entire close/reopen happened between captures, the first
        // image for the new panel must have its title. Preserve the other panel.
        let changed = std::array::from_fn(|i| {
            if transitions[i] > seen[i] && transitions[i] <= generation {
                seen[i] = transitions[i];
                true
            } else {
                false
            }
        });
        panels.reset_guide_headers(changed);
    }

    pub(super) fn continuing_tree(
        &self,
        generation: u64,
        screens: &mut super::ScreenHistory,
    ) -> bool {
        let hint = self
            .schedule
            .lock()
            .unwrap()
            .hint
            .filter(|h| generation >= h.generation);
        if let Some(hint) = hint {
            if hint.open {
                screens.expect_opening(hint.opening);
            } else {
                screens.close_passives();
            }
            return false;
        }
        screens.foreground_tree_opening().is_some()
    }

    pub(super) fn reproject_tree(&self) {
        self.schedule.lock().unwrap().reproject = true;
        self.changed.notify_one();
    }

    pub(super) fn invalidate(&self) {
        self.schedule.lock().unwrap().clear();
        self.changed.notify_one();
    }

    pub(super) fn planner_drag(&self, target: &GameTarget, active: bool) {
        self.schedule
            .lock()
            .unwrap()
            .planner_drag((target.id, target.viewport), active);
        self.changed.notify_one();
    }

    pub(super) fn planner_corner(&self, target: &GameTarget) {
        let mut state = self.schedule.lock().unwrap();
        if state.target == Some((target.id, target.viewport)) {
            state.corner_hidden |= state.tree_open;
        }
    }

    pub(super) fn hides_passives(&self, frame: &FrameUpdate) -> bool {
        frame.tree
            && frame.release_generation.is_some_and(|generation| {
                let state = self.schedule.lock().unwrap();
                frame.pan_corner || state.corner_hidden || state.stale_camera(generation)
            })
    }

    pub(super) fn accept(&self, epoch: u64, frame: &FrameUpdate) -> bool {
        let mut state = self.schedule.lock().unwrap();
        if state.epoch != epoch
            || state.guide_hint.is_some_and(|(generation, _, _)| {
                frame.release_generation.is_none_or(|g| g < generation)
            })
            || state
                .hint
                .is_some_and(|h| frame.release_generation.is_some_and(|g| g < h.generation))
            || ((frame.tree || state.tree_open)
                && frame
                    .release_generation
                    .is_some_and(|generation| state.stale_camera(generation)))
        {
            return false;
        }
        if frame.release_generation.is_some() || state.hint.is_none() {
            if frame.release_generation.is_some() {
                let positions = [frame.guide_panels.inventory, frame.guide_panels.skills];
                state.guide_open = positions.map(|p| p.is_some());
                for (prior, new) in state.guide_positions.iter_mut().zip(positions) {
                    if new.is_some() {
                        *prior = new;
                    }
                }
            }
            state.tree_open = frame.tree;
            state.corner_hidden = frame.tree && (state.corner_hidden || frame.pan_corner);
            if let Some(opening) = frame.tree_opening {
                state.last_opening = state.last_opening.max(opening);
            }
        }
        true
    }

    pub(super) fn next(&self, epoch: &mut u64) -> CaptureStep {
        let mut state = self.schedule.lock().unwrap();
        loop {
            let now = Instant::now();
            let step = state.next(epoch, now);
            if step != CaptureStep::Wait {
                return step;
            }
            state = if let Some(due) = state.deadline() {
                self.changed
                    .wait_timeout(state, due.saturating_duration_since(now))
                    .unwrap()
                    .0
            } else {
                self.changed.wait(state).unwrap()
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rapid_guide_keys_preview_immediately_and_only_the_last_release_can_settle() {
        use overexile::overlay::GuideKind;
        use platform::tree_shortcut::TreeAction;
        let gate = ReleaseCapture::default();
        let target = GameTarget {
            id: 3,
            game: Game::Poe2,
            focused: true,
            viewport: Viewport {
                x: 0,
                y: 0,
                width: 1280,
                height: 720,
            },
        };
        let key = (target.id, target.viewport);
        let mut epoch = 0;
        let mut now = Instant::now();
        let measured = FrameUpdate::absent(false);
        let mut state = gate.schedule.lock().unwrap();
        state.observe(Some(key));
        assert_eq!(state.next(&mut epoch, now), CaptureStep::Clear);
        drop(state);
        for (i, expected) in [GuideKind::Inventory, GuideKind::Skills]
            .into_iter()
            .enumerate()
        {
            let mut previous = None;
            for press in 0..10 {
                let activity = ReleaseActivity {
                    last_guide: Some(i),
                    guide_actions: std::array::from_fn(|index| {
                        (i == index).then_some(TreeAction::Toggle)
                    }),
                    ..Default::default()
                };
                let mut state = gate.schedule.lock().unwrap();
                state.game_input(key, activity, now);
                assert_eq!(state.next(&mut epoch, now), CaptureStep::Wait);
                drop(state);
                let view = gate.preview(Some(&target), &measured).unwrap();
                assert_eq!(
                    view.game_panel.map(|p| p.kind),
                    (press % 2 == 0).then_some(expected)
                );
                if let Some(old) = previous {
                    assert!(!gate.accept(epoch, &old));
                }
                previous = Some(view);
                now += Duration::from_millis(8);
                gate.schedule.lock().unwrap().game_input(
                    key,
                    ReleaseActivity {
                        key_released: true,
                        released: true,
                        ..Default::default()
                    },
                    now,
                );
            }
            let mut state = gate.schedule.lock().unwrap();
            assert!(matches!(
                state.next(&mut epoch, now + PANEL_OPEN_SETTLE),
                CaptureStep::Sample { .. }
            ));
            assert_eq!(
                state.next(&mut epoch, now + PANEL_OPEN_SETTLE),
                CaptureStep::Wait
            );
            now += PANEL_OPEN_SETTLE;
        }
    }

    #[test]
    fn a_shortcut_waits_for_a_verified_image_and_escape_discards_the_old_camera() {
        use platform::tree_shortcut::TreeAction;
        let gate = ReleaseCapture::default();
        let target = GameTarget {
            id: 14,
            game: Game::Poe2,
            focused: true,
            viewport: Viewport {
                x: 0,
                y: 0,
                width: 1280,
                height: 720,
            },
        };
        let key = (target.id, target.viewport);
        let now = Instant::now();
        let mut measured = FrameUpdate::absent(false);
        let mut epoch = 0;
        let press = |action| ReleaseActivity {
            tree_action: Some(action),
            ..Default::default()
        };
        {
            let mut s = gate.schedule.lock().unwrap();
            s.observe(Some(key));
            assert_eq!(s.next(&mut epoch, now), CaptureStep::Clear);
            s.game_input(key, press(TreeAction::Toggle), now);
            assert_eq!(s.next(&mut epoch, now), CaptureStep::Wait);
        }
        let open = gate.preview(Some(&target), &measured).unwrap();
        assert!(!open.tree && open.tree_opening.is_none() && open.nodes.is_empty());
        let mut screens = super::super::ScreenHistory::new(Game::Poe2);
        assert!(!gate.continuing_tree(open.release_generation.unwrap(), &mut screens));
        assert!(gate.preview(None, &measured).is_none());
        gate.schedule
            .lock()
            .unwrap()
            .game_input(key, press(TreeAction::Close), now);
        assert!(!gate.preview(Some(&target), &measured).unwrap().tree);
        assert!(!gate.accept(epoch, &open));
        gate.schedule
            .lock()
            .unwrap()
            .game_input(key, press(TreeAction::Toggle), now);
        let reopened = gate.preview(Some(&target), &measured).unwrap();
        assert!(!reopened.tree);
        assert!(!gate.continuing_tree(reopened.release_generation.unwrap(), &mut screens));
        let mut state = gate.schedule.lock().unwrap();
        state.game_input(
            key,
            ReleaseActivity {
                released: true,
                key_released: true,
                ..Default::default()
            },
            now,
        );
        let CaptureStep::Sample { camera_epoch, .. } =
            state.next(&mut epoch, now + PANEL_OPEN_SETTLE)
        else {
            panic!("single release capture")
        };
        assert_eq!(
            state.next(&mut epoch, now + PANEL_OPEN_SETTLE),
            CaptureStep::Wait
        );
        drop(state);
        measured.release_generation = Some(camera_epoch);
        measured.captured_at = now + PANEL_OPEN_SETTLE;
        assert!(gate.accept(epoch, &measured));
        assert!(gate.preview(Some(&target), &measured).is_none());
        gate.schedule.lock().unwrap().game_input(
            key,
            ReleaseActivity {
                released: true,
                ..Default::default()
            },
            Instant::now(),
        );
        assert!(
            gate.preview(Some(&target), &measured).is_none(),
            "mouse needs pixels"
        );
    }

    #[test]
    fn opening_the_tree_waits_for_a_slow_panel_and_spends_only_the_released_input() {
        let target = (
            7,
            Viewport {
                x: 0,
                y: 0,
                width: 900,
                height: 600,
            },
        );
        let now = Instant::now();
        let mut schedule = Schedule::default();
        let mut epoch = 0;
        schedule.observe(Some(target));
        assert_eq!(schedule.next(&mut epoch, now), CaptureStep::Clear);
        schedule.game_input(
            target,
            ReleaseActivity {
                released: true,
                ..Default::default()
            },
            now,
        );
        // The old game scene is still on screen during the opening animation.
        assert_eq!(
            schedule.next(&mut epoch, now + Duration::from_millis(300)),
            CaptureStep::Wait
        );
        assert!(matches!(
            schedule.next(&mut epoch, now + Duration::from_millis(700)),
            CaptureStep::Sample { .. }
        ));
        assert_eq!(
            schedule.next(&mut epoch, now + Duration::from_secs(30)),
            CaptureStep::Wait
        );
    }

    #[test]
    fn rapid_tree_key_reopens_use_the_last_press_even_if_the_previous_frame_was_open() {
        let target = (
            9,
            Viewport {
                x: 0,
                y: 0,
                width: 1280,
                height: 720,
            },
        );
        let mut schedule = Schedule::default();
        let mut epoch = 0;
        let now = Instant::now();
        schedule.observe(Some(target));
        assert_eq!(schedule.next(&mut epoch, now), CaptureStep::Clear);
        schedule.tree_open = true;
        let key = ReleaseActivity {
            released: true,
            key_released: true,
            ..Default::default()
        };
        schedule.game_input(target, key, now);
        let reopened = now + Duration::from_millis(190);
        schedule.game_input(target, key, reopened);
        assert_eq!(
            schedule.next(&mut epoch, reopened + SETTLE),
            CaptureStep::Wait
        );
        assert!(matches!(
            schedule.next(&mut epoch, now + PANEL_OPEN_SETTLE),
            CaptureStep::Sample { .. }
        ));
        assert!(matches!(
            schedule.next(&mut epoch, reopened + PANEL_OPEN_SETTLE),
            CaptureStep::Sample { .. }
        ));
        assert_eq!(
            schedule.next(&mut epoch, reopened + Duration::from_secs(5)),
            CaptureStep::Wait
        );
    }

    #[test]
    fn a_reopen_click_gets_a_settled_frame_even_when_the_last_frame_showed_an_open_tree() {
        let target = (
            7,
            Viewport {
                x: 0,
                y: 0,
                width: 1280,
                height: 720,
            },
        );
        let now = Instant::now();
        let click = ReleaseActivity {
            released: true,
            ..Default::default()
        };
        for interval in [Duration::from_millis(160), Duration::from_secs(2)] {
            let mut schedule = Schedule::default();
            let mut epoch = 0;
            schedule.observe(Some(target));
            assert_eq!(schedule.next(&mut epoch, now), CaptureStep::Clear);
            schedule.tree_open = true;
            schedule.game_input(target, click, now);
            let reopened = now + interval;
            // The frame authorized by the close can still show the old tree.
            schedule.next(&mut epoch, reopened - Duration::from_millis(1));
            schedule.game_input(target, click, reopened);
            assert_eq!(
                schedule.next(&mut epoch, reopened + SETTLE),
                CaptureStep::Wait
            );
            assert!(matches!(
                schedule.next(&mut epoch, reopened + PANEL_OPEN_SETTLE),
                CaptureStep::Sample { .. }
            ));
            assert_eq!(
                schedule.next(&mut epoch, reopened + Duration::from_secs(3)),
                CaptureStep::Wait
            );
        }
    }

    #[test]
    fn a_wheel_turn_while_the_tree_opens_waits_for_the_zoom() {
        let target = (
            7,
            Viewport {
                x: 0,
                y: 0,
                width: 900,
                height: 600,
            },
        );
        let mut state = Schedule::default();
        let mut epoch = 0;
        let now = Instant::now();
        state.observe(Some(target));
        assert_eq!(state.next(&mut epoch, now), CaptureStep::Clear);
        state.game_input(
            target,
            ReleaseActivity {
                released: true,
                ..Default::default()
            },
            now,
        );
        let zoom = now + PANEL_OPEN_SETTLE - Duration::from_millis(20);
        state.game_input(
            target,
            ReleaseActivity {
                wheel: true,
                ..Default::default()
            },
            zoom,
        );
        assert_eq!(
            state.next(&mut epoch, now + PANEL_OPEN_SETTLE),
            CaptureStep::Wait
        );
        assert!(matches!(
            state.next(&mut epoch, zoom + ZOOM_SETTLE),
            CaptureStep::Sample { .. }
        ));
        assert_eq!(
            state.next(&mut epoch, now + Duration::from_secs(2)),
            CaptureStep::Wait
        );
    }

    #[test]
    fn repeated_releases_keep_an_opening_deadline_and_target_changes_cancel_it() {
        let target = (
            9,
            Viewport {
                x: 0,
                y: 0,
                width: 900,
                height: 600,
            },
        );
        let now = Instant::now();
        let release = ReleaseActivity {
            released: true,
            ..Default::default()
        };
        let mut state = Schedule::default();
        let mut epoch = 0;
        state.observe(Some(target));
        assert_eq!(state.next(&mut epoch, now), CaptureStep::Clear);
        for elapsed in [0, 100, 350, 600] {
            state.game_input(target, release, now + Duration::from_millis(elapsed));
        }
        assert!(matches!(
            state.next(&mut epoch, now + PANEL_OPEN_SETTLE),
            CaptureStep::Sample { .. }
        ));
        // The last release can be the one that opened the tree just before that capture.
        assert!(matches!(
            state.next(
                &mut epoch,
                now + Duration::from_millis(600) + PANEL_OPEN_SETTLE
            ),
            CaptureStep::Sample { .. }
        ));
        assert_eq!(
            state.next(&mut epoch, now + Duration::from_secs(2)),
            CaptureStep::Wait
        );
        state.game_input(target, release, now + Duration::from_secs(3));
        state.observe(None);
        assert_eq!(
            state.next(&mut epoch, now + Duration::from_secs(4)),
            CaptureStep::Clear
        );
        assert_eq!(
            state.next(&mut epoch, now + Duration::from_secs(5)),
            CaptureStep::Wait
        );
    }

    #[test]
    fn corner_panning_waits_for_a_new_input_and_its_own_camera() {
        let gate = ReleaseCapture::default();
        let target = (
            5,
            Viewport {
                x: -1920,
                y: 120,
                width: 1920,
                height: 1080,
            },
        );
        let now = Instant::now();
        let mut epoch = 0;
        let mut tree = FrameUpdate {
            tree: true,
            ..FrameUpdate::absent(false)
        };
        let activity = |event| gate.schedule.lock().unwrap().game_input(target, event, now);
        let next = |epoch: &mut u64, delay| gate.schedule.lock().unwrap().next(epoch, now + delay);
        let sample = |epoch: &mut u64, delay| match next(epoch, delay) {
            CaptureStep::Sample { camera_epoch, .. } => Some(camera_epoch),
            other => panic!("expected a released input to supply a camera, got {other:?}"),
        };
        gate.schedule.lock().unwrap().observe(Some(target));
        assert_eq!(next(&mut epoch, Duration::ZERO), CaptureStep::Clear);
        tree.release_generation = Some(gate.schedule.lock().unwrap().camera_epoch);
        assert!(gate.accept(epoch, &tree));
        let corner = ReleaseActivity {
            entered_pan_corner: true,
            in_pan_corner: true,
            corner_blocks_refresh: true,
            ..Default::default()
        };
        activity(corner);
        assert!(gate.hides_passives(&tree));
        assert!(
            gate.accept(epoch, &tree),
            "earlier capture can still report the open panel"
        );
        assert!(
            gate.hides_passives(&tree),
            "earlier capture cannot reveal its path"
        );
        gate.reproject_tree();
        assert_eq!(next(&mut epoch, PANEL_OPEN_SETTLE), CaptureStep::Wait);
        // A click at the corner can close the game panel. If it is still open,
        // the sampled pointer position keeps its moving projection hidden.
        activity(ReleaseActivity {
            in_pan_corner: true,
            released: true,
            ..Default::default()
        });
        tree.release_generation = sample(&mut epoch, PANEL_OPEN_SETTLE);
        tree.pan_corner = true;
        assert!(gate.accept(epoch, &tree));
        activity(ReleaseActivity::default());
        assert_eq!(next(&mut epoch, PANEL_OPEN_SETTLE), CaptureStep::Wait);
        assert!(gate.hides_passives(&tree), "leaving the corner alone");
        activity(ReleaseActivity {
            wheel: true,
            ..Default::default()
        });
        assert!(
            !gate.accept(epoch, &tree),
            "late results from before the wheel"
        );
        assert!(gate.hides_passives(&tree), "waiting for zoom to settle");
        tree.release_generation = sample(&mut epoch, ZOOM_SETTLE);
        tree.pan_corner = false;
        assert_eq!(next(&mut epoch, PANEL_OPEN_SETTLE), CaptureStep::Wait);
        assert!(gate.accept(epoch, &tree));
        assert!(!gate.hides_passives(&tree));
        activity(corner);
        tree.tree = false;
        assert!(
            gate.accept(epoch, &tree),
            "a close at the corner still updates the UI"
        );
        assert!(!gate.hides_passives(&tree));
        assert!(!gate.schedule.lock().unwrap().corner_hidden);
    }

    #[test]
    fn a_drag_retires_in_flight_geometry_until_its_mouse_up_is_captured() {
        let gate = ReleaseCapture::default();
        let target = (
            5,
            Viewport {
                x: 0,
                y: 0,
                width: 1000,
                height: 700,
            },
        );
        let now = Instant::now();
        let mut frame = FrameUpdate::absent(false);
        frame.tree = true;
        let mut epoch = 0;
        {
            let mut state = gate.schedule.lock().unwrap();
            state.observe(Some(target));
            state.next(&mut epoch, now);
            frame.release_generation = Some(state.camera_epoch);
        }
        assert!(gate.accept(epoch, &frame));
        let drag = ReleaseActivity {
            drag_started: true,
            dragging: true,
            ..Default::default()
        };
        {
            let mut state = gate.schedule.lock().unwrap();
            state.release(target, now, false);
            state.game_input(target, drag, now);
            state.game_input(
                target,
                ReleaseActivity {
                    drag_started: false,
                    dragging: true,
                    released: true,
                    ..Default::default()
                },
                now,
            );
            assert_eq!(state.next(&mut epoch, now + SETTLE), CaptureStep::Wait);
        }
        assert!(gate.hides_passives(&frame));
        assert!(!gate.accept(epoch, &frame));
        let mut failed_sample = FrameUpdate::absent(false);
        failed_sample.release_generation = frame.release_generation;
        assert!(!gate.accept(epoch, &failed_sample));
        {
            let mut state = gate.schedule.lock().unwrap();
            state.game_input(
                target,
                ReleaseActivity {
                    released: true,
                    ..Default::default()
                },
                now,
            );
            let CaptureStep::Sample { camera_epoch, .. } = state.next(&mut epoch, now + SETTLE)
            else {
                panic!("mouse-up must authorize a new screenshot");
            };
            assert!(state.stale_camera(frame.release_generation.unwrap()));
            frame.release_generation = Some(camera_epoch);
            // Another drag starts while the previous release is still registering.
            state.game_input(target, drag, now);
        }
        assert!(!gate.accept(epoch, &frame));
        {
            let mut state = gate.schedule.lock().unwrap();
            state.game_input(
                target,
                ReleaseActivity {
                    released: true,
                    ..Default::default()
                },
                now,
            );
            let CaptureStep::Sample { camera_epoch, .. } = state.next(&mut epoch, now + SETTLE)
            else {
                panic!("second drag finished");
            };
            frame.release_generation = Some(camera_epoch);
        }
        assert!(gate.accept(epoch, &frame));
        assert!(!gate.hides_passives(&frame));
    }

    #[test]
    fn a_drag_over_the_web_tree_keeps_mouse_up_in_charge_of_the_next_tree_capture() {
        let target = (
            7,
            Viewport {
                x: 0,
                y: 0,
                width: 900,
                height: 600,
            },
        );
        let gate = ReleaseCapture::default();
        let mut state = gate.schedule.lock().unwrap();
        let mut epoch = 0;
        let now = Instant::now();
        state.observe(Some(target));
        state.next(&mut epoch, now);
        state.tree_open = true;
        state.planner_drag(target, true);
        state.game_input(
            target,
            ReleaseActivity {
                released: true,
                ..Default::default()
            },
            now,
        );
        assert_eq!(state.next(&mut epoch, now + SETTLE), CaptureStep::Wait);
        state.planner_drag(target, false);
        assert_eq!(state.next(&mut epoch, now + SETTLE), CaptureStep::Wait);
        state.release(target, now, false);
        assert!(matches!(
            state.next(&mut epoch, now + SETTLE),
            CaptureStep::Sample { .. }
        ));

        // On the Items or Skills screen each input release still refreshes the guide.
        state.tree_open = false;
        state.game_input(
            target,
            ReleaseActivity {
                drag_started: true,
                dragging: true,
                released: true,
                ..Default::default()
            },
            now,
        );
        assert!(matches!(
            state.next(&mut epoch, now + SETTLE),
            CaptureStep::Sample { .. }
        ));
        let mut guide_frame = FrameUpdate::absent(false);
        guide_frame.release_generation = Some(state.camera_epoch);
        drop(state);
        assert!(gate.accept(epoch, &guide_frame));
        assert!(!gate.hides_passives(&guide_frame));
    }

    #[test]
    fn wheel_bursts_spend_one_frame_after_the_last_zoom() {
        let target = (
            7,
            Viewport {
                x: 0,
                y: 0,
                width: 900,
                height: 600,
            },
        );
        let mut state = Schedule::default();
        let mut epoch = 0;
        let now = Instant::now();
        state.observe(Some(target));
        assert_eq!(state.next(&mut epoch, now), CaptureStep::Clear);
        let old = state.camera_epoch;
        let wheel = ReleaseActivity {
            wheel: true,
            ..Default::default()
        };
        state.game_input(target, wheel, now);
        let last = now + Duration::from_millis(35);
        state.game_input(target, wheel, last);
        state.release(target, last, false);
        assert!(state.stale_camera(old));
        assert_eq!(state.next(&mut epoch, now + ZOOM_SETTLE), CaptureStep::Wait);
        let sample = state.next(&mut epoch, last + ZOOM_SETTLE);
        assert_eq!(
            sample,
            CaptureStep::Sample {
                target,
                camera_epoch: state.camera_epoch
            }
        );
        assert_eq!(
            state.next(&mut epoch, last + Duration::from_secs(20)),
            CaptureStep::Wait
        );
    }

    #[test]
    fn tree_data_changes_only_reprocess_cached_pixels_and_a_close_wakes_the_worker() {
        let gate = Arc::new(ReleaseCapture::default());
        let session = ReleaseSession(gate.clone());
        let mut epoch = 0;
        gate.reproject_tree();
        assert_eq!(gate.next(&mut epoch), CaptureStep::Reproject);
        drop(session);
        assert_eq!(gate.next(&mut epoch), CaptureStep::Closed);
    }

    #[test]
    fn only_a_release_for_the_current_window_spends_a_capture() {
        let mut schedule = Schedule::default();
        let mut epoch = 0;
        let now = Instant::now();
        let view = Viewport {
            x: 0,
            y: 0,
            width: 900,
            height: 600,
        };
        let target = (7, view);
        schedule.observe(Some(target));
        assert_eq!(schedule.next(&mut epoch, now), CaptureStep::Clear);
        schedule.release((8, view), now, false);
        assert_eq!(schedule.next(&mut epoch, now + SETTLE), CaptureStep::Wait);
        schedule.release(target, now, false);
        let last_release = now + Duration::from_millis(12);
        schedule.release(target, last_release, false);
        assert_eq!(schedule.next(&mut epoch, now + SETTLE), CaptureStep::Wait);
        assert_eq!(
            schedule.next(&mut epoch, last_release + SETTLE),
            CaptureStep::Sample {
                target,
                camera_epoch: schedule.camera_epoch
            }
        );
        assert_eq!(
            schedule.next(&mut epoch, now + Duration::from_secs(30)),
            CaptureStep::Wait
        );
        schedule.release(target, now, false);
        schedule.observe(None);
        schedule.observe(Some(target));
        assert_eq!(schedule.next(&mut epoch, now + SETTLE), CaptureStep::Clear);
        assert_eq!(schedule.next(&mut epoch, now + SETTLE), CaptureStep::Wait);
    }
}
