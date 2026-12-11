use super::{platform, Game, GameTarget, TargetMonitor, Viewport};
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
    Sample(u64, Viewport),
}

#[derive(Default)]
struct Schedule {
    target: Option<Target>,
    epoch: u64,
    due: Option<Instant>,
}

impl Schedule {
    fn clear(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
        self.due = None;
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
        if self.target == Some(target) {
            // Several button/key releases from the same gesture need one frame.
            self.due = Some(now + SETTLE);
        }
    }

    fn next(&mut self, seen: &mut u64, now: Instant) -> CaptureStep {
        if *seen != self.epoch {
            *seen = self.epoch;
            return CaptureStep::Clear;
        }
        if let Some((id, viewport)) = self.target {
            if self.due.is_some_and(|due| now >= due) {
                self.due = None;
                return CaptureStep::Sample(id, viewport);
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
                        if source.poll(foreground.map(|t| t.id))? {
                            if let Some(t) = foreground {
                                releases.request(t);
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

    pub(super) fn current(&self, epoch: u64) -> bool {
        self.schedule.lock().unwrap().epoch == epoch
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
            CaptureStep::Sample(7, view)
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
