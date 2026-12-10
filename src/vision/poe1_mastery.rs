//! The classic tree renders a selected mastery with a white glyph inside
//! a colored button. Both inaccessible and available masteries use a bronze
//! engraving. The paths to surrounding notables do not select that button.
use super::{
    allocation_icon_sample_extent, sample_rgb, Allocation, Point, TreeSurface, RING_DIRECTIONS,
};
use image::RgbImage;

fn glyph_state(image: &RgbImage, center: Point, radius: f64) -> Allocation {
    let mut pixels = 0;
    let mut bright = 0;
    let mut bronze = 0;
    let mut dark = 0;
    let mut mixed = false;
    for y in (center.y - radius).ceil() as u32..=(center.y + radius).floor() as u32 {
        for x in (center.x - radius).ceil() as u32..=(center.x + radius).floor() as u32 {
            if (f64::from(x) - center.x).powi(2) + (f64::from(y) - center.y).powi(2)
                > radius * radius
            {
                continue;
            }
            let [r, g, b] = image.get_pixel(x, y).0.map(i32::from);
            let high = r.max(g).max(b);
            let low = r.min(g).min(b);
            pixels += 1;
            bright += i32::from(low >= 170 && high - low <= 60);
            bronze +=
                i32::from((103..=183).contains(&r) && r - g >= 7 && g - b >= 5 && r - b >= 22);
            dark += i32::from(high <= 77);
            // A vivid foreign color, such as a jewel radius crossing the
            // glyph, makes the engraved state unsafe to infer.
            mixed |= low > 168 || (high > 107 && (high - low > 65 || g - r > 8 || b - g > 8));
        }
    }
    if bright >= 2 && bright * 14 >= pixels {
        Allocation::Allocated
    } else if !mixed && bronze >= 2 && bronze * 14 >= pixels && dark * 6 >= pixels {
        Allocation::Unallocated
    } else {
        Allocation::Unknown
    }
}

pub(super) fn allocation(
    image: &RgbImage,
    center: Point,
    scale: f64,
    separation: f64,
    surface: TreeSurface,
) -> Allocation {
    // Sample the same part of the mastery button at each camera zoom.
    // Reserve half a pixel for rounding and respect the cache's mask extent.
    let reach = 98.0 * scale + 0.5;
    if !scale.is_finite()
        || scale * 80.0 < 3.0
        || separation.is_nan()
        || separation < 150.0 * scale
        || reach > allocation_icon_sample_extent(scale, image.height())
        || !surface.contains(
            center.x,
            center.y,
            f64::from(image.width()),
            f64::from(image.height()),
            reach,
        )
    {
        return Allocation::Unknown;
    }
    let glyph = glyph_state(image, center, 45.0 * scale);
    if glyph == Allocation::Unknown {
        return Allocation::Unknown;
    }
    let mut quadrants = [0; 4];
    for (i, (dx, dy)) in RING_DIRECTIONS.into_iter().enumerate() {
        let sample = |radius| {
            sample_rgb(
                image,
                center.x + dx * radius * scale,
                center.y + dy * radius * scale,
            )
        };
        let inset = [49.0, 55.0, 61.0]
            .map(|r| sample(r).into_iter().max().unwrap_or(0))
            .into_iter()
            .min()
            .unwrap_or(0);
        let rim = [68.0, 74.0, 80.0, 86.0, 92.0, 98.0]
            .into_iter()
            .any(|radius| {
                let [r, g, b] = sample(radius).map(i32::from);
                if glyph == Allocation::Allocated {
                    let high = r.max(g).max(b);
                    high >= 145 && high - r.min(g).min(b) >= 27 && high - i32::from(inset) >= 16
                } else {
                    (32..=112).contains(&r)
                        && r - g >= 2
                        && g - b >= 1
                        && r - b >= 7
                        && r - i32::from(inset) >= 7
                }
            });
        quadrants[i / 4] += usize::from(rim);
    }
    // A neighboring notable or a crossing link can light up one side.
    // The button's own frame surrounds the inset in all four quadrants.
    let required = if glyph == Allocation::Allocated {
        13
    } else {
        12
    };
    if quadrants.iter().sum::<usize>() >= required && quadrants.iter().all(|&n| n >= 2) {
        glyph
    } else {
        Allocation::Unknown
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    const CENTER: Point = Point { x: 90.25, y: 67.5 };

    // Draw just the glyph, inset and rim. These fixtures have no paths or
    // neighboring nodes from which the scanner could infer the answer.
    fn icon(scale: f64, glyph: [u8; 3], rim: [u8; 3]) -> RgbImage {
        RgbImage::from_fn(192, 144, |x, y| {
            let dx = (f64::from(x) - CENTER.x) / scale;
            let dy = (f64::from(y) - CENTER.y) / scale;
            let radius = dx.hypot(dy);
            Rgb(if radius < 39.0 && (dx.abs() < 14.0 || dy.abs() < 13.0) {
                glyph
            } else if (72.0..94.0).contains(&radius) {
                rim
            } else {
                [21, 19, 18]
            })
        })
    }

    fn read(image: &RgbImage, scale: f64) -> Allocation {
        allocation(image, CENTER, scale, 162.0 * scale, TreeSurface::default())
    }

    #[test]
    fn selected_masteries_have_a_bright_glyph_and_colored_rim_at_both_zooms() {
        for scale in [0.072, 0.144] {
            for rim in [[207, 52, 30], [87, 126, 179], [222, 154, 74]] {
                let image = icon(scale, [239, 240, 229], rim);
                assert_eq!(
                    read(&image, scale),
                    Allocation::Allocated,
                    "{scale} {rim:?}"
                );
            }
        }
    }

    #[test]
    fn bronze_engraving_with_a_muted_rim_is_unallocated_beside_a_lit_path() {
        for scale in [0.072, 0.144] {
            let mut image = icon(scale, [157, 134, 109], [72, 57, 43]);
            let y = CENTER.y as u32;
            for x in (CENTER.x + 99.0 * scale).ceil() as u32..image.width() {
                image.put_pixel(x, y, Rgb([251, 215, 148]));
            }
            assert_eq!(read(&image, scale), Allocation::Unallocated);
        }
    }

    #[test]
    fn partial_rims_and_isolated_glyphs_have_no_proven_state() {
        let scale = 0.072;
        let mut half = icon(scale, [246, 246, 245], [208, 62, 33]);
        for (x, y, p) in half.enumerate_pixels_mut() {
            if f64::from(x) > CENTER.x && (f64::from(y) - CENTER.y).abs() > 3.0 {
                *p = Rgb([21, 19, 18]);
            }
        }
        assert_eq!(read(&half, scale), Allocation::Unknown);
        for (glyph, rim) in [
            ([157, 134, 109], [21, 19, 18]),
            ([21, 19, 18], [72, 57, 43]),
            ([248, 246, 229], [72, 57, 43]),
            ([248, 246, 229], [202, 200, 198]),
            ([157, 134, 109], [208, 62, 33]),
            ([232, 214, 170], [232, 214, 170]),
        ] {
            assert_eq!(read(&icon(scale, glyph, rim), scale), Allocation::Unknown);
        }
    }

    #[test]
    fn an_occluded_or_crowded_rim_stays_unknown() {
        let image = icon(0.072, [247, 240, 231], [207, 52, 30]);
        let strip = TreeSurface::from_width_fractions(0.0, 0.5).unwrap();
        let tooltip = TreeSurface::default()
            .with_tooltip_fractions([0.5, 0.45, 0.75, 0.65])
            .unwrap();
        for surface in [strip, tooltip] {
            assert_eq!(
                allocation(&image, CENTER, 0.072, 12.0, surface),
                Allocation::Unknown
            );
        }
        assert_eq!(
            allocation(&image, CENTER, 0.072, 5.0, TreeSurface::default()),
            Allocation::Unknown
        );
    }
}
