//! PoE2 uses red and green metal for passives spent on a weapon set.
use super::{
    luminance, sample_rgb, LinkCenter, LinkEvidence, LinkPath, Point, TreeSurface, RING_DIRECTIONS,
};
use image::RgbImage;
use std::collections::{HashMap, HashSet};

#[derive(Default)]
pub(super) struct WeaponSetScan {
    icons: HashMap<u32, Option<WeaponIcon>>,
    pub(super) allocated: HashSet<u32>,
}

impl WeaponSetScan {
    pub(super) fn has_green_metal(&self, edge: (u32, u32)) -> bool {
        [edge.0, edge.1].iter().any(|id| {
            self.icons
                .get(id)
                .copied()
                .flatten()
                .is_some_and(|icon| icon.tint == WeaponTint::Green && icon.inner >= 8)
        })
    }

    pub(super) fn connection(
        &mut self,
        image: &RgbImage,
        scale: f64,
        unit: f64,
        surface: TreeSurface,
        ends: [(u32, Point, f64); 2],
        center: Option<LinkCenter>,
        state: LinkEvidence,
    ) -> LinkEvidence {
        let icons = ends.map(|(id, p, separation)| {
            *self
                .icons
                .entry(id)
                .or_insert_with(|| weapon_icon(image, p, scale, separation, unit, surface))
        });
        let [Some(a), Some(b)] = icons else {
            return state;
        };
        if a.tint != b.tint {
            return state;
        }
        // Both icons can be verified when a jewel flare covers their connection.
        // Only evidence along the actual path can promote the edge itself.
        if state == LinkEvidence::Unknown && a.inner.min(b.inner) >= 8 && a.inner.max(b.inner) >= 12
        {
            self.allocated.extend(ends.map(|(id, _, _)| id));
        }
        if LinkPath::new(ends[0].1, ends[1].1, center).is_some_and(|path| {
            weapon_link(image, path, a.tint, (a.radius, b.radius), unit, surface)
        }) {
            LinkEvidence::Bright
        } else {
            state
        }
    }
}

// A shared attribute has no matching weapon-set rim. Once both nodes are
// independently allocated, look for the green stroke down the middle of
// the link. The cyan guide darkens it, and green guide rails sit outside it.
pub(super) fn green_stroke(image: &RgbImage, samples: &[(Point, Point)], unit: f64) -> bool {
    let mut hits = 0;
    let mut gap = 0;
    for &(p, normal) in samples {
        let green = [-0.75, 0., 0.75].into_iter().any(|offset| {
            let d = offset * unit;
            let rgb = sample_rgb(image, p.x + normal.x * d, p.y + normal.y * d);
            let [r, g, b] = rgb.map(i32::from);
            (WeaponTint::Green.metal(rgb) && 2 * g <= 3 * r)
                || (g >= 26 && g - r >= 14 && g - b >= 14 && r <= b + 3)
        });
        if !green {
            gap += 1;
            continue;
        }
        // The sampled rim can extend into either end of the path. Only
        // interior gaps break continuity, but all misses reduce coverage.
        if hits > 0 && gap > (samples.len() / 8).max(2) {
            return false;
        }
        hits += 1;
        gap = 0;
    }
    hits * 5 >= samples.len() * 4
}

#[derive(Clone, Copy, PartialEq)]
enum WeaponTint {
    Red,
    Green,
}

#[derive(Clone, Copy)]
struct WeaponIcon {
    tint: WeaponTint,
    radius: f64,
    inner: u8,
}

impl WeaponTint {
    // The spent icon retains this muted metal inside its outline even after
    // the game removes the guide. Jewel light can wash out part of the rim.
    fn inner(self, rgb: [u8; 3]) -> bool {
        let [r, g, b] = rgb.map(i32::from);
        match self {
            Self::Red => {
                (53..=140).contains(&r) && (18..=58).contains(&(r - g)) && g >= 30 && g - b >= 8
            }
            Self::Green => {
                (26..=97).contains(&r)
                    && g >= 30
                    && r - b >= 11
                    && g - b >= 14
                    && (-3..=16).contains(&(g - r))
            }
        }
    }
    fn rim(self, rgb: [u8; 3]) -> bool {
        let [r, g, b] = rgb.map(i32::from);
        match self {
            Self::Red => r >= 88 && r - g >= 44 && r - b >= 44 && 2 * (g - b) < r - g,
            Self::Green => g >= 55 && g - r >= 18 && g - b >= 29 && r >= b + 4,
        }
    }

    // The guide paints colored outlines around both spent and unspent paths.
    // Spent metal has a lit, less saturated core underneath those outlines.
    fn metal(self, rgb: [u8; 3]) -> bool {
        let [r, g, b] = rgb.map(i32::from);
        match self {
            Self::Red => r >= 78 && g >= 45 && r - g >= 28 && g - b >= 8,
            Self::Green => g >= 57 && r >= 39 && g - r >= 6 && g - b >= 22 && g * 5 <= r * 9,
        }
    }
}

fn weapon_icon(
    image: &RgbImage,
    p: Point,
    scale: f64,
    separation: f64,
    unit: f64,
    surface: TreeSurface,
) -> Option<WeaponIcon> {
    let max = (scale * 105.).min(separation * 0.46);
    if max < 3. * unit
        || !surface.contains(
            p.x,
            p.y,
            image.width() as f64,
            image.height() as f64,
            max * 1.35 + unit,
        )
    {
        return None;
    }
    // A planned-only icon has the same red or green outline with dim artwork.
    // Inspect its interior separately so that the bright outline cannot vote.
    let radius = (scale * 37.).clamp(1.6 * unit, 10. * unit).min(max * 0.6);
    let mut count = 0;
    let mut bright = 0;
    let mut vivid = 0;
    for y in (p.y - radius).ceil() as u32..=(p.y + radius).floor() as u32 {
        for x in (p.x - radius).ceil() as u32..=(p.x + radius).floor() as u32 {
            if (x as f64 - p.x).powi(2) + (y as f64 - p.y).powi(2) > radius * radius {
                continue;
            }
            count += 1;
            let rgb = image.get_pixel(x, y).0;
            let peak = *rgb.iter().max().unwrap();
            bright += usize::from(luminance(rgb) >= 91 && peak >= 126);
            vivid += usize::from(peak >= 195);
        }
    }
    // Thin lightning glyphs can lose a few bright pixels to sampling.
    // Accept a smaller vivid core only with strong native metal below.
    let sparse = bright * 10 < count * 3;
    if bright < 3 || (sparse && (bright * 4 < count || vivid * 20 < count * 3)) {
        return None;
    }
    let mut candidate: Option<WeaponIcon> = None;
    let mut radius = (scale * 32.).max(2. * unit);
    while radius <= max {
        let mut rim = [0u8; 2];
        let mut native = [0u8; 2];
        let mut visible = [0u8; 2];
        for (dx, dy) in RING_DIRECTIONS {
            let pixel = |r| sample_rgb(image, p.x + r * dx, p.y + r * dy);
            let rgb = pixel(radius);
            let band = [
                pixel(radius - 0.45 * unit),
                rgb,
                pixel(radius + 0.45 * unit),
            ];
            let washed = luminance(pixel(radius * 1.35 + unit)) >= 110;
            for (i, tint) in [WeaponTint::Red, WeaponTint::Green].into_iter().enumerate() {
                let inner = band.into_iter().any(|c| tint.inner(c));
                native[i] += u8::from(inner);
                visible[i] += u8::from(inner || washed);
                rim[i] += u8::from(tint.rim(rgb));
            }
        }
        for (i, tint) in [WeaponTint::Red, WeaponTint::Green].into_iter().enumerate() {
            if native[i] >= 12 {
                return Some(WeaponIcon {
                    tint,
                    radius,
                    inner: native[i],
                });
            }
            if sparse {
                continue;
            }
            let inner = if native[i] >= 8 && visible[i] >= 12 {
                native[i]
            } else {
                0
            };
            if (rim[i] >= 12 || inner > 0) && candidate.is_none_or(|c| inner > c.inner) {
                candidate = Some(WeaponIcon {
                    tint,
                    radius,
                    inner,
                });
            }
        }
        radius += (0.375 * unit).max(scale * 3.);
    }
    candidate
}

fn weapon_link(
    image: &RgbImage,
    path: LinkPath,
    tint: WeaponTint,
    ends: (f64, f64),
    unit: f64,
    surface: TreeSurface,
) -> bool {
    let start = ends.0 + 0.5 * unit;
    let end = path.length() - ends.1 - 0.5 * unit;
    let w = image.width() as f64;
    let h = image.height() as f64;
    if end - start < unit
        || path.length() > h * 0.8
        || path.touches_tooltip(surface, w, h, 3. * unit)
    {
        return false;
    }
    let count = (((end - start) / unit).ceil() as u32 + 1).clamp(4, 80);
    let mut colored = 0;
    let mut metal = 0;
    for i in 0..count {
        let (p, n) = path.sample(start + (end - start) * f64::from(i) / f64::from(count - 1));
        if !surface.contains(p.x, p.y, w, h, 2. * unit) {
            return false;
        }
        let band = [-1.5, -1., -0.5, 0., 0.5, 1., 1.5]
            .map(|offset| sample_rgb(image, p.x + n.x * offset * unit, p.y + n.y * offset * unit));
        colored += u32::from(band.iter().any(|&rgb| tint.rim(rgb)));
        metal += u32::from(band.iter().any(|&rgb| tint.metal(rgb)));
    }
    colored * 5 >= count * 4 && metal * 3 >= count
}
