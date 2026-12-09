//! Shared passive-connection geometry in either world or screen coordinates.
use std::f64::consts::{FRAC_PI_2, PI, TAU};

const HALF_TURN_TOLERANCE: f64 = 0.003;

#[derive(Clone, Copy, Debug)]
pub struct CircularArc {
    pub center: (f64, f64),
    pub radius: f64,
    pub angle: f64,
    pub turn: f64,
}

impl CircularArc {
    pub fn new(
        a: (f64, f64),
        b: (f64, f64),
        center: (f64, f64),
        shared_orbit: bool,
    ) -> Option<Self> {
        let (cx, cy) = center;
        let r1 = (a.0 - cx).hypot(a.1 - cy);
        let r2 = (b.0 - cx).hypot(b.1 - cy);
        let radius = (r1 + r2) * 0.5;
        if !radius.is_finite() || radius <= 0. || (r1 - r2).abs() > (0.02 * radius).max(0.8) {
            return None;
        }
        let angle = (a.1 - cy).atan2(a.0 - cx);
        let end = (b.1 - cy).atan2(b.0 - cx);
        let mut turn = (end - angle + PI).rem_euclid(TAU) - PI;
        if !turn.is_finite() || turn.abs() < 0.0001 {
            return None;
        }
        if shared_orbit && (PI - turn.abs()).abs() < HALF_TURN_TOLERANCE {
            // The game measures orbit angles clockwise from the top. For
            // opposite slots it uses the wrapping half of the circle.
            // Rounded export coordinates must not flip that half, and
            // reversing the endpoints must trace the same physical arc.
            let game_angle = |a: f64| {
                let value = (a + FRAC_PI_2).rem_euclid(TAU);
                if value < HALF_TURN_TOLERANCE || value > TAU - HALF_TURN_TOLERANCE {
                    0.
                } else {
                    value
                }
            };
            let direction = if game_angle(angle) < game_angle(end) {
                -1.
            } else {
                1.
            };
            if turn.signum() != direction {
                turn -= turn.signum() * TAU;
            }
        }
        Some(Self {
            center,
            radius,
            angle,
            turn,
        })
    }

    pub fn near_half_turn(self) -> bool {
        (PI - self.turn.abs()).abs() < HALF_TURN_TOLERANCE
    }

    pub fn point(self, fraction: f64) -> (f64, f64) {
        let (sin, cos) = (self.angle + self.turn * fraction).sin_cos();
        (
            self.center.0 + self.radius * cos,
            self.center.1 + self.radius * sin,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_half_turn_traces_the_same_arc_in_either_direction() {
        let center = (2898.16, -5489.12);
        let a = (3040.19, -5571.12);
        let b = (2756.14, -5407.12);
        let forward = CircularArc::new(a, b, center, true).unwrap();
        let reverse = CircularArc::new(b, a, center, true).unwrap();
        assert!(forward.near_half_turn() && reverse.near_half_turn());
        assert!(forward.turn < 0. && reverse.turn > 0.);
        for i in 0..=30 {
            let fraction = f64::from(i) / 30.;
            let p = forward.point(fraction);
            let q = reverse.point(1. - fraction);
            assert!((p.0 - q.0).hypot(p.1 - q.1) < 1e-8);
        }
        // An explicit connector does not inherit the group-specific tie.
        assert!(CircularArc::new(a, b, center, false).unwrap().turn > 0.);
    }
}
