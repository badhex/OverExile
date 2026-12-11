use super::{platform, FrameUpdate, Game, GameTarget, TargetMonitor, Viewport};
use platform::ReleaseActivity;
use std::{
    sync::{Arc, Condvar, Mutex},
    thread,
    time::{Duration, Instant},
};

// Sample after the game has had a chance to present the released input.
const SETTLE: Duration = Duration::from_millis(40);
type Target = (u64, Viewport);

#[derive(Debug, PartialEq)]
pub(super) enum CaptureStep {
    Wait,
    Clear,
    Sample { target: Target, drag_epoch: u64 },
}

#[derive(Default)]
struct Schedule {
    target: Option<Target>,
    epoch: u64,
    due: Option<Instant>,
    tree_open: bool,
    game_dragging: bool,
    planner_dragging: bool,
    drag_epoch: u64,
}

impl Schedule {
    fn clear(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
        self.due = None;
        self.tree_open = false;
        self.game_dragging = false;
        self.planner_dragging = false;
        self.drag_epoch = self.drag_epoch.wrapping_add(1);
    }

    fn observe(&mut self, target: Option<Target>) -> bool {
        if self.target == target {
            return false;
        }
        self.target = target;
        self.clear();
        true
    }

    fn release(&mut self, target: Target, now: Instant) {
        if self.target == Some(target) && !(self.tree_open && self.dragging()) {
            // Several button/key releases from the same gesture need one frame.
            self.due = Some(now + SETTLE);
        }
    }

    fn dragging(&self) -> bool {
        self.game_dragging || self.planner_dragging
    }

    fn start_drag(&mut self) {
        self.drag_epoch = self.drag_epoch.wrapping_add(1);
        if self.tree_open {
            self.due = None;
        }
    }

    fn game_input(&mut self, target: Target, activity: ReleaseActivity, now: Instant) {
        if self.target != Some(target) {
            return;
        }
        if activity.drag_started || (activity.dragging && !self.game_dragging) {
            self.start_drag();
        }
        self.game_dragging = activity.dragging;
        if activity.released {
            self.release(target, now);
        }
    }

    fn planner_drag(&mut self, target: Target, active: bool) {
        if self.target == Some(target) {
            if active && !self.planner_dragging {
                self.start_drag();
            }
            self.planner_dragging = active;
        }
    }

    fn hides_passives(&self, captured_drag_epoch: u64) -> bool {
        self.dragging() || self.drag_epoch != captured_drag_epoch
    }

    fn next(&mut self, seen: &mut u64, now: Instant) -> CaptureStep {
        if *seen != self.epoch {
            *seen = self.epoch;
            return CaptureStep::Clear;
        }
        if let Some(target) = self.target {
            if self.due.is_some_and(|due| now >= due) {
                self.due = None;
                return CaptureStep::Sample {
                    target,
                    drag_epoch: self.drag_epoch,
                };
            }
        }
        CaptureStep::Wait
    }
}

#[derive(Default)]
pub(super) struct ReleaseCapture {
    schedule: Mutex<Schedule>,
    changed: Condvar,
}

impl ReleaseCapture {
    pub(super) fn start(game: Game, monitor: TargetMonitor) -> Arc<Self> {
        eprintln!("Safe mode enabled. Release a key or mouse button in the game or overlay to refresh the guides.");
        let releases = Arc::new(Self::default());
        let owner = Arc::downgrade(&releases);
        thread::spawn(move || {
            let mut input = None;
            let mut retry = Instant::now();
            let mut last_error = String::new();
            while let Some(releases) = owner.upgrade() {
                let target = monitor.lock().ok().and_then(|m| {
                    if m.locked || m.observed_at.elapsed() >= Duration::from_millis(550) {
                        return None;
                    }
                    m.target.as_ref().filter(|t| t.game == game).cloned()
                });
                let key = target.as_ref().map(|t| (t.id, t.viewport));
                if releases.schedule.lock().unwrap().observe(key) {
                    releases.changed.notify_one();
                }
                let foreground = target.as_ref().filter(|t| t.focused);
                let result = (|| -> anyhow::Result<()> {
                    if foreground.is_some() && input.is_none() && Instant::now() >= retry {
                        input = Some(platform::ReleaseInput::new()?);
                    }
                    if let Some(source) = input.as_mut() {
                        let activity = source.poll(foreground.map(|t| t.id))?;
                        if let Some(key) = key {
                            let mut state = releases.schedule.lock().unwrap();
                            let was_dragging = state.game_dragging;
                            state.game_input(key, activity, Instant::now());
                            if activity.released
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
        releases
    }

    pub(super) fn request(&self, target: &GameTarget) {
        self.schedule
            .lock()
            .unwrap()
            .release((target.id, target.viewport), Instant::now());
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

    pub(super) fn hides_passives(&self, frame: &FrameUpdate) -> bool {
        frame.tree
            && frame
                .release_generation
                .is_some_and(|generation| self.schedule.lock().unwrap().hides_passives(generation))
    }

    pub(super) fn accept(&self, epoch: u64, frame: &FrameUpdate) -> bool {
        let mut state = self.schedule.lock().unwrap();
        if state.epoch != epoch
            || ((frame.tree || state.tree_open)
                && frame
                    .release_generation
                    .is_some_and(|generation| state.hides_passives(generation)))
        {
            return false;
        }
        state.tree_open = frame.tree;
        true
    }

    pub(super) fn next(&self, epoch: &mut u64) -> CaptureStep {
        let mut state = self.schedule.lock().unwrap();
        let now = Instant::now();
        let step = state.next(epoch, now);
        if step != CaptureStep::Wait {
            return step;
        }
        // Periodically release the worker when the controller closes its mailbox.
        let timeout = state.due.map_or(Duration::from_millis(150), |due| {
            due.saturating_duration_since(now)
        });
        state = self.changed.wait_timeout(state, timeout).unwrap().0;
        state.next(epoch, Instant::now())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
            frame.release_generation = Some(state.drag_epoch);
        }
        assert!(gate.accept(epoch, &frame));
        let drag = ReleaseActivity {
            drag_started: true,
            dragging: true,
            released: false,
        };
        {
            let mut state = gate.schedule.lock().unwrap();
            state.release(target, now);
            state.game_input(target, drag, now);
            state.game_input(
                target,
                ReleaseActivity {
                    drag_started: false,
                    dragging: true,
                    released: true,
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
            let CaptureStep::Sample { drag_epoch, .. } = state.next(&mut epoch, now + SETTLE)
            else {
                panic!("mouse-up must authorize a new screenshot");
            };
            assert!(state.hides_passives(frame.release_generation.unwrap()));
            frame.release_generation = Some(drag_epoch);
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
            let CaptureStep::Sample { drag_epoch, .. } = state.next(&mut epoch, now + SETTLE)
            else {
                panic!("second drag finished");
            };
            frame.release_generation = Some(drag_epoch);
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
        state.release(target, now);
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
            },
            now,
        );
        assert!(matches!(
            state.next(&mut epoch, now + SETTLE),
            CaptureStep::Sample { .. }
        ));
        let mut guide_frame = FrameUpdate::absent(false);
        guide_frame.release_generation = Some(state.drag_epoch);
        drop(state);
        assert!(gate.accept(epoch, &guide_frame));
        assert!(!gate.hides_passives(&guide_frame));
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
        schedule.release((8, view), now);
        assert_eq!(schedule.next(&mut epoch, now + SETTLE), CaptureStep::Wait);
        schedule.release(target, now);
        let last_release = now + Duration::from_millis(12);
        schedule.release(target, last_release);
        assert_eq!(schedule.next(&mut epoch, now + SETTLE), CaptureStep::Wait);
        assert_eq!(
            schedule.next(&mut epoch, last_release + SETTLE),
            CaptureStep::Sample {
                target,
                drag_epoch: schedule.drag_epoch
            }
        );
        assert_eq!(
            schedule.next(&mut epoch, now + Duration::from_secs(30)),
            CaptureStep::Wait
        );
        schedule.release(target, now);
        schedule.observe(None);
        schedule.observe(Some(target));
        assert_eq!(schedule.next(&mut epoch, now + SETTLE), CaptureStep::Clear);
        assert_eq!(schedule.next(&mut epoch, now + SETTLE), CaptureStep::Wait);
    }
}
