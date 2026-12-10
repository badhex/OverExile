//! The classic client uses bronze metal on unspent passives and a cream
//! illuminated rim on spent ones. The inset artwork can be gold in either state.
use super::{
    allocation_icon_sample_extent, luminance, sample_rgb, FrameEvidence, Point, TreeSurface,
    RING_DIRECTIONS,
};
use crate::build::TreeNode;
use image::RgbImage;

pub(super) fn frame(
    image: &RgbImage,
    center: Point,
    scale: f64,
    separation: f64,
    surface: TreeSurface,
    node: Option<&TreeNode>,
) -> FrameEvidence {
    // Frame radii in public tree coordinates. Include the light and dark
    // bands of the sprite, but exclude its inset emblem and outer flourishes.
    let (inner, outer) = match node {
        Some(n) if n.is_keystone => (75., 105.),
        Some(n) if n.is_notable || n.is_jewel_socket => (48., 75.),
        Some(_) => (34., 49.),
        None => (34., 105.),
    };
    let (w, h) = (f64::from(image.width()), f64::from(image.height()));
    let unit = (h / 720.).clamp(0.75, 3.);
    let end = (outer * scale).min(separation * 0.44);
    let max_reach = allocation_icon_sample_extent(scale, image.height());
    let mut radius = (inner * scale).max(2. * unit);
    let mut bronze = None;
    let mut partially_lit = false;
    while radius <= end {
        let spread = (radius * 0.095).max(0.75 * unit);
        let beyond = radius + spread + (radius * 0.30).max(1.5 * unit);
        if beyond + 0.5 * unit > max_reach
            || !surface.contains(center.x, center.y, w, h, beyond + 0.5 * unit)
        {
            return FrameEvidence::Unknown;
        }
        let mut rim = [0; 4];
        let mut light = [0; 4];
        let mut highlights = 0;
        let mut relief = 0;
        for (i, (ux, uy)) in RING_DIRECTIONS.into_iter().enumerate() {
            let sample = |r: f64| sample_rgb(image, center.x + r * ux, center.y + r * uy);
            let outside = luminance(sample(beyond));
            let inside = luminance(sample(radius * 0.68));
            let metal = [-1., -0.5, 0., 0.5, 1.]
                .into_iter()
                .filter_map(|offset| {
                    let rgb = sample(radius + spread * offset);
                    let [r, g, b] = rgb.map(i32::from);
                    (r + 12 >= g && g + 4 >= b && r >= b + 8).then(|| luminance(rgb))
                })
                .max()
                .unwrap_or(0);
            if metal >= 28 && metal - outside >= 7 {
                rim[i / 4] += 1;
                relief += usize::from(metal - inside >= 12);
                if metal >= 112 && metal - outside >= 20 {
                    light[i / 4] += 1;
                    highlights += usize::from(metal >= 142);
                }
            }
        }
        let lit = light.iter().sum::<usize>();
        if lit >= 12 && light.iter().all(|&n| n >= 2) && highlights >= 8 && relief >= 7 {
            return FrameEvidence::Allocated;
        }
        // A few glints on the upper edge are normal on inactive keystones.
        // More widespread but inconclusive light cannot prove an unspent node.
        partially_lit |= lit >= 8 && highlights >= 6;
        if rim.iter().sum::<usize>() >= 12 && rim.iter().all(|&n| n >= 2) && relief >= 6 {
            bronze = Some(radius);
        }
        radius += (scale * 2.).clamp(0.35 * unit, unit);
    }
    if partially_lit {
        FrameEvidence::Unknown
    } else {
        bronze.map_or(FrameEvidence::Unknown, FrameEvidence::Unallocated)
    }
}
