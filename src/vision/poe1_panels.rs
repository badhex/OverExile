//! PoE1's 12 by 5 backpack and the Character window containing the skill row.
//! Both use the same gold plaque and red close medallion as the other side menus.
use super::{in_bounds, locate, Frame, GuidePanels, Rail, Rails, Side};
use image::RgbImage;

/// Native cell pitch and rail offsets are expressed in measured panel widths.
/// A tooltip or equipped item can interrupt individual lines of the grid.
fn backpack(image: &RgbImage, frame: Frame) -> bool {
    let rails = Rails::across(image, frame, 0.07, 0.96);
    let tolerance = 0.013 * frame.width;
    let rows = (0..=5).filter(|&row| {
        let y = frame.y(0.781 + f64::from(row) * 0.079);
        rails.near(y, tolerance, 6).is_some()
    });
    if rows.take(3).count() < 3 {
        return false;
    }
    let (w, h) = image.dimensions();
    let depth = (frame.width * 0.005).round().max(1.) as u32;
    // A backpack boundary runs the height of a slot. Bronze passive rims
    // and links also hit scattered samples in these columns during a pan.
    let columns = (1..12).filter(|&column| {
        let x = frame.x(0.027 + f64::from(column) * 0.079);
        (in_bounds(x - tolerance, w)..=in_bounds(x + tolerance, w)).any(|x| {
            (0..5)
                .filter(|&row| {
                    (0..3).all(|sample| {
                        let slot = f64::from(row) + (f64::from(sample) + 0.5) / 3.;
                        let y = in_bounds(frame.y(0.781 + slot * 0.079), h);
                        let [r, g, b] = image.get_pixel(x, y).0.map(i16::from);
                        let neighbor = image.get_pixel(x.saturating_sub(depth), y)[0]
                            .min(image.get_pixel((x + depth).min(w - 1), y)[0]);
                        r >= 24 && r >= g + 2 && g >= b + 2 && r >= i16::from(neighbor) + 8
                    })
                })
                .take(2)
                .count()
                >= 2
        })
    });
    columns.take(4).count() >= 4
}

/// The Strength, Intelligence and Dexterity medallions form a triangle above
/// the scrollable skill row on every Character tab, even with no gems equipped.
fn attributes(image: &RgbImage, frame: Frame) -> bool {
    let (w, h) = image.dimensions();
    [(0.800, 0.136, 2), (0.727, 0.256, 0), (0.873, 0.256, 1)]
        .into_iter()
        .filter(|&(x, y, channel)| {
            let mut vivid = 0;
            let cx = frame.x(x);
            let cy = frame.y(y);
            let radius = 0.051 * frame.width;
            let stride = (frame.width / 180.).round().max(1.) as usize;
            for y in (in_bounds(cy - radius, h)..=in_bounds(cy + radius, h)).step_by(stride) {
                for x in (in_bounds(cx - radius, w)..=in_bounds(cx + radius, w)).step_by(stride) {
                    let rgb = image.get_pixel(x, y).0.map(i16::from);
                    let other = rgb[(channel + 1) % 3].max(rgb[(channel + 2) % 3]);
                    vivid += usize::from(rgb[channel] >= 42 && rgb[channel] - other >= 17);
                }
            }
            vivid >= 10
        })
        .count()
        >= 2
}

fn character(image: &RgbImage, frame: Frame) -> bool {
    let mut rails = Rails::across(image, frame, 0.075, 0.925);
    rails.kind = Rail::Divider;
    // Upper and lower borders of the skill list, its scroll track, and tabs.
    let borders = [0.406, 0.548, 0.583, 0.633]
        .into_iter()
        .filter(|&y| rails.near(frame.y(y), 0.016 * frame.width, 10).is_some())
        .count();
    if borders < 2 {
        return false;
    }
    if attributes(image, frame) {
        return true;
    }
    // Hovering a Character skill covers the heading and the three attribute
    // medallions. Require the skill slots and their surrounding rails instead.
    let (w, h) = image.dimensions();
    borders >= 3
        && (0..8).any(|slot| {
            let mut saturated = 0;
            for i in 1..8 {
                for j in 1..8 {
                    let x = frame.x(0.095 + f64::from(slot) * 0.101 + f64::from(i) * 0.011);
                    let y = frame.y(0.43 + f64::from(j) * 0.011);
                    let p = image.get_pixel(in_bounds(x, w), in_bounds(y, h)).0;
                    let high = p.into_iter().max().unwrap();
                    saturated += u32::from(high >= 80 && high - p.into_iter().min().unwrap() >= 30);
                }
            }
            saturated >= 12
        })
}

fn panel(
    image: &RgbImage,
    side: Side,
    previous: Option<Frame>,
    body: fn(&RgbImage, Frame) -> bool,
) -> Option<Frame> {
    previous
        .filter(|&f| body(image, f))
        .or_else(|| {
            // Prefer the scaled, edge-anchored frame when its contents are
            // visible. This keeps the launchers aligned and also works when
            // a card covers the heading on the first capture.
            let width = f64::from(image.height()) * (444. / 720.);
            let left = match side {
                Side::Inventory => f64::from(image.width()) - width,
                Side::Skills => 0.,
            };
            let frame = Frame {
                left,
                width,
                close_y: f64::from(image.height()) * (45. / 720.),
            };
            (left >= 0. && body(image, frame)).then_some(frame)
        })
        .or_else(|| locate(image, side, |f| body(image, f).then_some(f)))
}

pub(super) fn inventory(image: &RgbImage, previous: Option<Frame>) -> Option<Frame> {
    panel(image, Side::Inventory, previous, backpack)
}

pub(super) fn detect(
    image: &RgbImage,
    inventory: Option<Frame>,
    skills: &mut Option<Frame>,
    presented: bool,
) -> GuidePanels {
    *skills = panel(image, Side::Skills, *skills, character).or_else(|| {
        presented
            .then(|| {
                super::side_heading(image, Side::Skills, *skills, super::Heading::Poe1Character)
            })
            .flatten()
    });
    let (w, h) = image.dimensions();
    // The Inventory pair starts below both rows of lock controls.
    let position =
        |f: Frame, side, offset| f.launcher(w, side, (f.y(offset) / f64::from(h)).clamp(0., 1.));
    GuidePanels {
        gemcutting: None,
        inventory: inventory.map(|f| position(f, Side::Inventory, 1.33)),
        skills: skills.map(|f| position(f, Side::Skills, 1.30)),
    }
}
