//! Geometry-only camera handoff. The game camera is observed, never moved.

use super::*;

// Measured with the live site's ordinary wheel handler: a delta of -120
// multiplies its scale by exp(0.120). The prediction is only a search seed;
// the renderer must still be registered after every camera adjustment.
const WHEEL_GAIN: f64 = 0.001;
const MAX_WHEEL: f64 = 1800.;

#[derive(Clone, Copy, Debug)]
pub(super) struct Camera {
    pub scale: f64,
    pub tx: f64,
    pub ty: f64,
}

impl Camera {
    fn valid(self) -> bool {
        self.scale.is_finite()
            && self.scale > 0.
            && self.scale < 32.
            && [self.tx, self.ty]
                .iter()
                .all(|x| x.is_finite() && x.abs() < 1e7)
    }

    fn pixel_scale(rect: Rect, size: (u32, u32)) -> Option<(f64, f64)> {
        if size.0 == 0 || size.1 == 0 || !rect.x.is_finite() || !rect.y.is_finite() {
            return None;
        }
        let sx = rect.width / f64::from(size.0);
        let sy = rect.height / f64::from(size.1);
        (sx.is_finite() && sy.is_finite() && sx > 0. && sy > 0. && (sx / sy - 1.).abs() <= 0.025)
            .then_some((sx, sy))
    }

    pub(super) fn from_registration(
        reg: Registration,
        rect: Rect,
        size: (u32, u32),
    ) -> Option<Self> {
        let (sx, sy) = Self::pixel_scale(rect, size)?;
        let camera = Self {
            scale: reg.scale * (sx + sy) * 0.5,
            tx: rect.x + reg.tx * sx,
            ty: rect.y + reg.ty * sy,
        };
        camera.valid().then_some(camera)
    }

    /// Convert a logical camera, including a predicted movement, into a
    /// registration seed for a newly captured bitmap. It is not draw evidence.
    pub(super) fn registration_for(self, rect: Rect, size: (u32, u32)) -> Option<Registration> {
        let (sx, sy) = Self::pixel_scale(rect, size)?;
        self.valid().then_some(Registration {
            scale: self.scale / ((sx + sy) * 0.5),
            tx: (self.tx - rect.x) / sx,
            ty: (self.ty - rect.y) / sy,
            confidence: 0.85,
        })
    }

    /// Check scale and the farthest corresponding screen point. A close
    /// centre alone could still leave visible nodes misaligned at edges.
    pub(super) fn error(self, target: Self, stage: Rect) -> (f64, f64) {
        let ratio = self.scale / target.scale;
        let mut maximum = 0f64;
        for x in [stage.x, stage.x + stage.width] {
            for y in [stage.y, stage.y + stage.height] {
                let dx = (x - target.tx) * ratio + self.tx - x;
                let dy = (y - target.ty) * ratio + self.ty - y;
                maximum = maximum.max(dx.hypot(dy));
            }
        }
        (ratio.ln().abs(), maximum)
    }

    pub(super) fn matches(self, target: Self, stage: Rect) -> bool {
        if !self.valid() || !target.valid() {
            return false;
        }
        let (zoom, pan) = self.error(target, stage);
        zoom <= 0.009 && pan <= 4.
    }
}

pub(super) struct CameraMove {
    pub delta: f64,
    pub anchor: [f64; 2],
    pub pan: [f64; 2],
    pub predicted: Camera,
}

pub(super) fn alignment_move(
    from: Camera,
    target: Camera,
    stage: Rect,
    blocked: &[Rect],
) -> Option<CameraMove> {
    if !from.valid()
        || !target.valid()
        || stage.width < 100.
        || stage.height < 100.
        || from.matches(target, stage)
    {
        return None;
    }
    let clear =
        |p: [f64; 2]| stage.contains(p[0], p[1]) && !blocked.iter().any(|r| r.contains(p[0], p[1]));
    let anchor = [
        [0.5, 0.55],
        [0.5, 0.7],
        [0.35, 0.6],
        [0.65, 0.6],
        [0.5, 0.4],
        [0.3, 0.4],
        [0.7, 0.4],
    ]
    .into_iter()
    .map(|[x, y]| [stage.x + stage.width * x, stage.y + stage.height * y])
    .find(|p| clear(*p))?;
    let ratio = (target.scale / from.scale).ln();
    let delta = if ratio.abs() < 0.0005 {
        0.
    } else {
        (-ratio / WHEEL_GAIN).clamp(-MAX_WHEEL, MAX_WHEEL)
    };
    let factor = (-delta * WHEEL_GAIN).exp();
    let mut predicted = Camera {
        scale: from.scale * factor,
        tx: anchor[0] + (from.tx - anchor[0]) * factor,
        ty: anchor[1] + (from.ty - anchor[1]) * factor,
    };
    // If the website cannot reach the exact game zoom in one bounded
    // adjustment, still centre the same world point at the nearest scale.
    let x = stage.x + stage.width * 0.5;
    let y = stage.y + stage.height * 0.5;
    let k = predicted.scale / target.scale;
    let dx = x - ((x - target.tx) * k + predicted.tx);
    let dy = y - ((y - target.ty) * k + predicted.ty);
    // At most four drags; the browser revalidates each path against its HUD.
    let limit = (stage.width * 0.7 * 4. / dx.abs().max(1.))
        .min(stage.height * 0.7 * 4. / dy.abs().max(1.))
        .min(1.);
    let pan = if dx.hypot(dy) < 2. {
        [0., 0.]
    } else {
        [dx * limit, dy * limit]
    };
    predicted.tx += pan[0];
    predicted.ty += pan[1];
    predicted.valid().then_some(CameraMove {
        delta,
        anchor,
        pan,
        predicted,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f64, y: f64, width: f64, height: f64) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn sampled_game_and_downsampled_site_cameras_share_logical_coordinates() {
        let game = Camera::from_registration(
            Registration {
                scale: 0.0719915,
                tx: 492.33775,
                ty: 998.83475,
                confidence: 0.9,
            },
            rect(0., 0., 2560., 1440.),
            (1280, 720),
        )
        .unwrap();
        let site = Camera::from_registration(
            Registration {
                scale: 0.0625,
                tx: 719.8125,
                ty: 403.2125,
                confidence: 0.8,
            },
            rect(0., 0., 2560., 1440.),
            (1600, 900),
        )
        .unwrap();
        assert!((game.scale - 0.143983).abs() < 1e-8);
        assert!((site.scale - 0.1).abs() < 1e-8);
        assert!((game.ty - 1997.6695).abs() < 1e-6);
        let plan = alignment_move(site, game, rect(334., 95., 1828., 1287.), &[]).unwrap();
        assert!((plan.delta + 364.5).abs() < 3.);
        assert!(plan.predicted.matches(game, rect(334., 95., 1828., 1287.)));
        let seed = plan
            .predicted
            .registration_for(rect(0., 0., 2560., 1440.), (1920, 1080))
            .unwrap();
        assert!((seed.scale - game.scale * 0.75).abs() < 1e-8);
    }

    #[test]
    fn align_world_at_same_screen_location_even_with_offset_canvas() {
        let area = rect(120., 60., 1400., 900.);
        let camera = Camera::from_registration(
            Registration {
                scale: 0.2,
                tx: 20.,
                ty: -50.,
                confidence: 0.9,
            },
            area,
            (700, 450),
        )
        .unwrap();
        assert_eq!((camera.scale, camera.tx, camera.ty), (0.4, 160., -40.));
        let restored = camera.registration_for(area, (700, 450)).unwrap();
        assert_eq!((restored.scale, restored.tx, restored.ty), (0.2, 20., -50.));
    }

    #[test]
    fn alignment_does_not_move_an_already_matching_camera() {
        let camera = Camera {
            scale: 0.15,
            tx: 700.,
            ty: 1200.,
        };
        let stage = rect(320., 80., 1800., 1300.);
        assert!(camera.matches(camera, stage));
        assert!(alignment_move(camera, camera, stage, &[]).is_none());
    }

    #[test]
    fn a_matching_centre_does_not_hide_zoom_error_at_visible_edges() {
        let stage = rect(0., 0., 2000., 1000.);
        let target = Camera {
            scale: 0.1,
            tx: 1000.,
            ty: 500.,
        };
        let from = Camera {
            scale: 0.1007,
            ..target
        };
        assert!(!from.matches(target, stage));
        let plan = alignment_move(from, target, stage, &[]).unwrap();
        assert!(plan.delta > 0. && plan.predicted.matches(target, stage));
    }

    #[test]
    fn large_camera_changes_are_bounded_and_no_blocked_anchor_is_used() {
        let from = Camera {
            scale: 0.02,
            tx: 500.,
            ty: 500.,
        };
        let to = Camera {
            scale: 0.6,
            tx: 12000.,
            ty: -15000.,
        };
        let stage = rect(100., 100., 800., 600.);
        let plan = alignment_move(from, to, stage, &[]).unwrap();
        assert!(plan.delta.abs() <= 1800.);
        assert!(plan.pan[0].abs() <= stage.width * 0.7 * 4.);
        assert!(plan.pan[1].abs() <= stage.height * 0.7 * 4.);
        assert!(stage.contains(plan.anchor[0], plan.anchor[1]));
        assert!(alignment_move(from, to, stage, &[stage]).is_none());
        assert!(!plan.predicted.matches(to, stage));
    }
}
