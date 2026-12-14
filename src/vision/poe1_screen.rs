//! The original game's passive title is a centered Skills plaque with two
//! orange medallions, search, and the refund/apply controls immediately below.
use super::{fraction, navy, NativeHud, TreeSurface};
use crate::vision::GuidePanels;
use image::RgbImage;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Controls {
    scale: f64,
    point_half_width: f64,
}

impl Controls {
    fn unit(self, height: f64) -> f64 {
        self.scale * height / 720.
    }

    pub(super) fn rects(self, w: f64, h: f64) -> impl Iterator<Item = [f64; 4]> {
        let u = self.unit(h);
        let center = w / 2.;
        // Use the same outline for sampling and drawing. The upper-right
        // quarter is usable canvas in PoE1. The panel at the top is centered.
        let heading = [
            [center - 218. * u, 0., 436. * u, 63. * u],
            [
                center - self.point_half_width * u,
                63. * u,
                2. * self.point_half_width * u,
                30. * u,
            ],
            [center - 132. * u, 93. * u, 264. * u, 31. * u],
        ];
        let lower = [false, true].into_iter().flat_map(move |right| {
            // Resource text, globe, upper and lower strips of the flask/skill bar.
            [
                (22., 138., 182.),
                (0., 157., 149.),
                (151., 279., 97.),
                (151., 376., 83.),
            ]
            .into_iter()
            .map(move |(start, end, rise)| {
                let x = if right { w - end * u } else { start * u };
                [x, h - rise * u, (end - start) * u, rise * u]
            })
        });
        let extra = [
            // Skill control above the action bar, and the collapsible left-side tray.
            [w - 371. * u, h - 134. * u, 47. * u, 51. * u],
            [0., h - 239. * u, 26. * u, 46. * u],
        ];
        heading.into_iter().chain(lower).chain(extra)
    }

    pub(super) fn occludes(self, x: f64, y: f64, w: f64, h: f64, pad: f64) -> bool {
        let u = self.unit(h);
        if y - pad > 124. * u && y + pad < h - 239. * u {
            return false;
        }
        self.rects(w, h).any(|[l, t, width, height]| {
            x >= l - pad && x < l + width + pad && y >= t - pad && y < t + height + pad
        })
    }
}

fn heading(image: &RgbImage, center: f64, u: f64, step: u32) -> bool {
    let region = |[l, t, r, b]: [f64; 4], color| {
        fraction(
            image,
            [center + l * u, t * u, center + r * u, b * u],
            step,
            color,
        )
    };
    fn gold(p: &[u8; 3]) -> bool {
        let [r, g, b] = p.map(i16::from);
        r >= 85 && r > g + 7 && g > b + 10
    }
    fn ember(p: &[u8; 3]) -> bool {
        let [r, g, b] = p.map(i16::from);
        r >= 75 && r * 2 > g * 3 && g > b + 5
    }
    // Inventory can cover the outer close button and leave the inner search medallion exposed.
    region([-65., 39., 65., 54.], gold) >= 0.62
        && region([-39., 9., 38., 31.], gold) >= 0.19
        && (region([84., 38., 100., 52.], ember) >= 0.16
            || region([192., 38., 205., 52.], ember) >= 0.18)
        && region([105., 39., 171., 52.], |p| {
            p.iter().copied().max().unwrap() < 56
        }) >= 0.44
}

// The centered PoE1 passive plaque reads "Skills". Measure the dark strokes
// inside the plaque before comparing their normalized positions and shapes.
fn skills_lettering(image: &RgbImage, center: f64, unit: f64) -> bool {
    const SKILLS: &[u8; 96] = b"\
        810054041053061006301434\
        472066210064080007301641\
        028367510064080007300157\
        204464242075194418643336";
    let px = |v: f64| (center + v * unit).round() as u32;
    let py = |v: f64| (v * unit).round() as u32;
    let (x0, x1) = (px(-32.), px(35.));
    if x1 >= image.width() || x0 >= x1 {
        return false;
    }
    let mut columns =
        (x0..=x1).filter(|&x| (py(43.)..=py(48.)).any(|y| image.get_pixel(x, y)[0] < 108));
    let Some(left) = columns.next() else {
        return false;
    };
    let right = columns.next_back().unwrap_or(left) + 1;
    let width = right - left;
    if !(30. * unit..=50. * unit).contains(&f64::from(width))
        || (0.5 * f64::from(left + right) - center).abs() > 5. * unit
    {
        return false;
    }
    let needed = (f64::from(width) * 0.13).round().max(2.) as usize;
    let row = |y| {
        (left..right)
            .filter(|&x| image.get_pixel(x, y)[0] < 108)
            .take(needed)
            .count()
            == needed
    };
    let mut top = py(46.);
    if !row(top) {
        return false;
    }
    let mut bottom = top;
    while top > py(37.) && row(top - 1) {
        top -= 1;
    }
    while bottom < py(53.) && row(bottom + 1) {
        bottom += 1;
    }
    let height = bottom - top + 1;
    if !(5. * unit..=15. * unit).contains(&f64::from(height)) {
        return false;
    }
    let ink = image::GrayImage::from_fn(width, height, |x, y| {
        image::Luma([170u8.saturating_sub(image.get_pixel(left + x, top + y)[0])])
    });
    crate::vision::panels::matches_title_ink(&ink, SKILLS, 0.67)
}

pub(super) fn surface(
    image: &RgbImage,
    panels: GuidePanels,
    require_title: bool,
) -> Option<TreeSurface> {
    let (w, h) = image.dimensions();
    if w < 320 || h < 220 {
        return None;
    }
    let (wf, hf) = (f64::from(w), f64::from(h));
    let step = (h / 360).max(1);
    let scales = [
        1., 0.96, 1.04, 0.92, 1.08, 0.88, 1.12, 0.84, 1.16, 0.80, 1.20, 1.24, 1.28,
    ];
    let center = wf * 0.5;
    let measured = scales.into_iter().find(|scale| {
        let unit = hf * scale / 720.;
        heading(image, center, unit, step)
            && (!require_title
                || skills_lettering(image, center, unit)
                || crate::vision::titles::printed(
                    image,
                    crate::vision::titles::Heading::Poe1Tree,
                    center,
                    46. * unit,
                    unit,
                    None,
                )
                .is_some())
    });
    if require_title && measured.is_none() {
        return None;
    }
    // Keep ordinary gameplay inexpensive even with an exceptionally dark scene.
    if measured.is_none()
        && fraction(
            image,
            [
                center - 0.12 * hf,
                0.034 * hf,
                center + 0.12 * hf,
                0.086 * hf,
            ],
            step,
            super::warm_gold,
        ) < 0.085
    {
        return None;
    }
    let left = panels.skills.map_or(0., |p| p.edge);
    let right = panels.inventory.map_or(1., |p| p.edge);
    let mut surface = TreeSurface::from_width_fractions(left, right)?;
    if (right - left) * wf < hf * 0.17 {
        return None;
    }
    // A similar plaque appears on other game menus. Corroborate the Skills
    // controls against the exposed dark-blue passive canvas.
    let inset = 0.03 * (right - left);
    if fraction(
        image,
        [
            (left + inset) * wf,
            0.20 * hf,
            (right - inset) * wf,
            0.75 * hf,
        ],
        step * 2,
        navy,
    ) < 0.42
    {
        return None;
    }
    // An equipped item or socketed gem can cover the passive controls while
    // Inventory and Character are open. Only uncovered pixels identify them.
    let card = || {
        crate::vision::guide_tooltips_for(image, panels, crate::game::Game::Poe1)
            .into_iter()
            .max_by(|a, b| (a.width * a.height).total_cmp(&(b.width * b.height)))
            .map(|r| [r.x, r.y, r.x + r.width, r.y + r.height])
    };
    let mut tooltip = None;
    let scale = if let Some(scale) = measured {
        scale
    } else {
        let mask = card()?;
        let rect = [mask[0] * wf, mask[1] * hf, mask[2] * wf, mask[3] * hf];
        let recovered = scales.into_iter().find(|scale| {
            let u = hf * scale / 720.;
            let exposed = |[l, t, r, b]: [f64; 4]| {
                super::exposed_fraction(
                    image,
                    [center + l * u, t * u, center + r * u, b * u],
                    step,
                    super::warm_gold,
                    rect,
                )
            };
            let (plaque, visible) = exposed([-65., 39., 65., 54.]);
            let (crown, crown_visible) = exposed([-39., 9., 38., 31.]);
            let (refund, buttons_visible) = exposed([-137., 71., -12., 85.]);
            (0.13..0.98).contains(&visible)
                && plaque > 0.53
                && crown_visible > 0.15
                && crown > 0.11
                && buttons_visible > 0.16
                && refund > 0.10
        })?;
        tooltip = Some(mask);
        recovered
    };
    let u = hf * scale / 720.;
    let extra_points = [-1., 1.].into_iter().any(|sign| {
        let x = center + sign * 180. * u;
        fraction(
            image,
            [x - 19. * u, 70. * u, x + 19. * u, 88. * u],
            step,
            super::warm_gold,
        ) > 0.16
    });
    let point_half_width = if extra_points { 224. } else { 146. };
    surface.hud = NativeHud::Poe1(Controls {
        scale,
        point_half_width,
    });
    surface.experience_bar_top = 1. - (15. * scale / 720.);
    let tooltip = tooltip
        .or_else(|| super::tooltip_bounds(image, surface))
        .or_else(|| {
            (panels.inventory.is_some() || panels.skills.is_some())
                .then(card)
                .flatten()
        });
    if let Some(rect) = tooltip {
        surface = surface.with_tooltip_fractions(rect)?;
    }
    Some(surface)
}
