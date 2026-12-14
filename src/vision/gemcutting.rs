use super::{close_red, gold};
use image::RgbImage;

/// Native Gemcutting landmarks in fractions of the game window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GemcuttingPanel {
    pub left: f64,
    pub right: f64,
    pub top: f64,
}

#[derive(Clone, Copy)]
pub(super) struct Frame {
    center: f64,
    title_y: f64,
    unit: f64,
}

impl Frame {
    pub(super) fn panel(self, (width, height): (u32, u32)) -> GemcuttingPanel {
        GemcuttingPanel {
            left: ((self.center - 394. * self.unit) / f64::from(width)).clamp(0., 1.),
            right: ((self.center + 284. * self.unit) / f64::from(width)).clamp(0., 1.),
            top: (self.title_y / f64::from(height)).clamp(0., 1.),
        }
    }

    fn pixel(self, image: &RgbImage, x: f64, y: f64) -> [u8; 3] {
        let x = (self.center + x * self.unit).round() as i64;
        let y = (self.title_y + y * self.unit).round() as i64;
        if x < 0 || y < 0 {
            return [0; 3];
        }
        image
            .get_pixel_checked(x as u32, y as u32)
            .map_or([0; 3], |p| p.0)
    }

    pub(super) fn printed_title(self, image: &RgbImage) -> bool {
        const GEMCUTTING: &[u8] = b"\
            42244411010112312356346341114125\
            50018426162411634647148195428513\
            70268426453610533536037194359605\
            55468534544341233136026195226358";
        super::printed_panel_title(
            image,
            self.center,
            self.title_y + 4. * self.unit,
            self.unit * 472.,
            GEMCUTTING,
        ) || crate::vision::titles::printed(
            image,
            super::Heading::Gemcutting,
            self.center,
            self.title_y + 4. * self.unit,
            self.unit,
            None,
        )
        .is_some()
    }

    fn title(self, image: &RgbImage) -> bool {
        // The dark lettering sits between two exposed gold shoulders.
        if ![-1., 1.].into_iter().all(|side| {
            [48., 55., 62.]
                .into_iter()
                .filter(|x| gold(self.pixel(image, x * side, 0.)))
                .count()
                >= 2
        }) {
            return false;
        }
        let ink = (-36..=36)
            .step_by(3)
            .filter(|&x| self.pixel(image, f64::from(x), 0.)[0] < 135)
            .count();
        (2..=19).contains(&ink)
    }

    fn title_candidate(self, image: &RgbImage) -> bool {
        // Long translations can occupy both English shoulder landmarks.
        // This only proposes a row; admission still requires the full text,
        // the grid rails and the native close button or footer.
        [-1., 1.].into_iter().all(|side| {
            [14., 30., 45., 60., 70.]
                .into_iter()
                .filter(|x| gold(self.pixel(image, side * x, 0.)))
                .count()
                >= 2
        })
    }

    fn close_button(self, image: &RgbImage) -> bool {
        [-4., 0., 4.]
            .into_iter()
            .flat_map(|dx| [-4., 0., 4.].map(|dy| (dx, dy)))
            .filter(|(dx, dy)| close_red(self.pixel(image, 225. + dx, 14. + dy)))
            .count()
            >= 3
    }

    fn search_field(self, image: &RgbImage) -> bool {
        // The footer keeps its brass magnifier and clear icons even with a
        // query entered. Sample above and below the text for the dark field.
        let dark = [586., 588., 600., 602.].into_iter().any(|y| {
            [-64., -32., 0., 32., 64.]
                .into_iter()
                .filter(|&x| self.pixel(image, x, y).into_iter().all(|v| v < 35))
                .count()
                >= 4
        });
        dark && [-80., 80.].into_iter().all(|x| {
            (586..=604)
                .step_by(2)
                .flat_map(|y| [-4., -2., 0., 2., 4.].map(|dx| (x + dx, f64::from(y))))
                .filter(|&(x, y)| gold(self.pixel(image, x, y)))
                .take(4)
                .count()
                == 4
        })
    }
}

/// The two vertical metal rails run through most of the screen. Looking at
/// separated rows lets a tooltip cover part of a rail without moving the guide.
fn rail_score(image: &RgbImage, x: u32, unit: f64) -> usize {
    let delta = (3. * unit).round().max(1.) as u32;
    if x < delta || x + delta >= image.width() {
        return 0;
    }
    (0..16)
        .filter(|i| {
            let y = image.height() * (28 + i * 2) / 100;
            let [r, g, b] = image.get_pixel(x, y).0;
            let shadow = image.get_pixel(x - delta, y)[0].min(image.get_pixel(x + delta, y)[0]);
            r >= 46
                && r.saturating_add(2) >= g
                && g >= b.saturating_add(3)
                && r.saturating_sub(shadow) >= 10
        })
        .count()
}

fn rail(image: &RgbImage, expected: f64, radius: f64, unit: f64) -> Option<u32> {
    let left = (expected - radius).max(0.).round() as u32;
    let right = (expected + radius)
        .min(f64::from(image.width() - 1))
        .round() as u32;
    (left..=right)
        .map(|x| (rail_score(image, x, unit), x))
        .filter(|(score, _)| *score >= 8)
        .max_by_key(|&(score, x)| {
            (
                score,
                std::cmp::Reverse(x.abs_diff(expected.round() as u32)),
            )
        })
        .map(|(_, x)| x)
}

pub(super) fn detect_for(
    image: &RgbImage,
    previous: Option<Frame>,
    presented: bool,
) -> Option<Frame> {
    let (w, h) = image.dimensions();
    let center = f64::from(w) * 0.5;
    if let Some(frame) = previous {
        let at_rail = |side| {
            rail(
                image,
                frame.center + side * 237. * frame.unit,
                5. * frame.unit,
                frame.unit,
            )
            .is_some()
        };
        let landmarks = [
            frame.title(image),
            frame.close_button(image),
            at_rail(-1.),
            at_rail(1.),
        ];
        let visible = landmarks.into_iter().filter(|visible| *visible).count();
        if visible >= 3 || (visible == 2 && frame.search_field(image)) {
            return Some(frame);
        }
    }
    // The main grid stays centered on ultrawide windows. Its category tabs
    // extend to the left and its decorated binding extends to the right.
    for scale in [1., 0.9, 1.1, 0.8, 1.2, 0.7, 1.3] {
        let unit = f64::from(h) / 720. * scale;
        let rows = (0..h / 3).step_by(unit.round().max(1.) as usize);
        let mut candidates = rows
            .map(|y| Frame {
                center,
                title_y: f64::from(y),
                unit,
            })
            .filter(|frame| frame.title(image) || (presented && frame.title_candidate(image)))
            .peekable();
        if candidates.peek().is_none() {
            continue;
        }
        // A tall gem tooltip can hide either rail from the very first frame.
        // The exposed rail gives the scale. The footer confirms the picker
        // independently when the opposite edge or close button is covered.
        let Some((x, side)) = [-1., 1.].into_iter().find_map(|side| {
            rail(image, center + side * 237. * unit, 13. * unit, unit).map(|x| (x, side))
        }) else {
            continue;
        };
        let measured = (center - f64::from(x)).abs() / 237.;
        let opposite = rail(
            image,
            center - side * 237. * measured,
            6. * measured,
            measured,
        );
        for candidate in candidates {
            let frame = Frame {
                unit: measured,
                ..candidate
            };
            if ((opposite.is_some() && frame.close_button(image)) || frame.search_field(image))
                && if presented {
                    frame.printed_title(image)
                } else {
                    frame.title(image)
                }
            {
                return Some(frame);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    fn detect(image: &RgbImage, previous: Option<Frame>) -> Option<Frame> {
        detect_for(image, previous, false)
    }

    fn screen(width: u32, height: u32, scale: f64) -> RgbImage {
        let unit = f64::from(height) / 720. * scale;
        let center = f64::from(width) / 2.;
        let title_y = f64::from(height) / 2. - 320. * unit;
        RgbImage::from_fn(width, height, |x, y| {
            let x = ((f64::from(x) - center) / unit).round() as i32;
            let y = ((f64::from(y) - title_y) / unit).round() as i32;
            let color = if (-76..=76).contains(&x) && (-8..=8).contains(&y) {
                if x.abs() < 37 && y.abs() <= 4 && x.rem_euclid(4) < 2 {
                    [36, 25, 15]
                } else {
                    [220, 184, 111]
                }
            } else if (x - 225).pow(2) + (y - 14).pow(2) < 45 {
                [115, 37, 26]
            } else if (235..=238).contains(&x.abs()) && (26..580).contains(&y) {
                [114, 94, 68]
            } else if (77..=82).contains(&x.abs()) && (589..=599).contains(&y) {
                [143, 135, 109]
            } else {
                [15, 17, 19]
            };
            Rgb(color)
        })
    }

    #[test]
    fn opening_gemcutting_by_mouse_requires_the_printed_word() {
        use super::super::GuidePanelTracker;
        use crate::game::Game;
        use image::imageops::{resize, FilterType};
        let wrong = screen(1280, 720, 1.);
        let mut titled = wrong.clone();
        let glyphs = image::load_from_memory(include_bytes!(
            "../../tests/fixtures/gemcutting-title-ink.png"
        ))
        .unwrap()
        .to_luma8();
        for y in 32..50 {
            for x in 564..717 {
                titled.put_pixel(x, y, Rgb([220, 184, 111]));
            }
        }
        for (x, y, ink) in resize(&glyphs, 79, 10, FilterType::Triangle).enumerate_pixels() {
            titled.put_pixel(601+x,37+y,Rgb([220u8,184,111].map(|v|(u16::from(v)*u16::from(255-ink[0])/255) as u8)));
        }
        let mut tracker = GuidePanelTracker::default();
        let closed = RgbImage::new(1280, 720);
        for _ in 0..3 {
            assert!(tracker
                .detect_presented(&wrong, Game::Poe2)
                .gemcutting
                .is_none());
            assert!(tracker
                .detect_presented(&titled, Game::Poe2)
                .gemcutting
                .is_some());
            assert!(tracker
                .detect_presented(&wrong, Game::Poe2)
                .gemcutting
                .is_some());
            assert!(tracker
                .detect_presented(&closed, Game::Poe2)
                .gemcutting
                .is_none());
        }
    }

    #[test]
    fn centered_gemcutting_panel_reserves_its_tabs_and_grid() {
        for (w, h, scale) in [(1280, 720, 1.), (1720, 720, 0.8), (960, 540, 0.95)] {
            let image = screen(w, h, scale);
            let panel = detect(&image, None)
                .expect("centered Gemcutting screen")
                .panel((w, h));
            let unit = f64::from(h) * scale / 720.;
            let center = f64::from(w) / 2.;
            assert!((panel.left * f64::from(w) - (center - 394. * unit)).abs() < 12. * unit);
            assert!((panel.right * f64::from(w) - (center + 284. * unit)).abs() < 10. * unit);
            let title = f64::from(h) / 2. - 320. * unit;
            assert!((panel.top * f64::from(h) - title).abs() < 12. * unit);
            assert!(detect(&RgbImage::new(w, h), None).is_none());
        }
    }

    #[test]
    fn gemcutting_opens_with_a_support_tooltip_over_the_close_button() {
        let mut image = screen(1280, 720, 1.);
        for y in 0..265 {
            for x in 799..1280 {
                image.put_pixel(x, y, Rgb([12, 15, 16]));
            }
        }
        let frame =
            detect(&image, None).expect("Gemcutting title, rails and gem search are visible");
        assert!(detect(&image, Some(frame)).is_some());
        for y in 265..530 {
            for x in 799..1280 {
                image.put_pixel(x, y, Rgb([12, 15, 16]));
            }
        }
        assert!(
            detect(&image, None).is_some(),
            "a tall tooltip can cover the right rail"
        );
        let mut left_tooltip = screen(1280, 720, 1.);
        for y in 0..530 {
            for x in 0..535 {
                left_tooltip.put_pixel(x, y, Rgb([12, 15, 16]));
            }
        }
        assert!(
            detect(&left_tooltip, None).is_some(),
            "the right rail also locates the picker"
        );
        for y in 605..660 {
            for x in 544..736 {
                image.put_pixel(x, y, Rgb([15, 17, 19]));
            }
        }
        assert!(detect(&image, None).is_none());
    }

    #[test]
    fn tooltip_can_cover_the_gemcutting_heading_and_closing_clears_the_guide() {
        let mut image = screen(1280, 720, 1.);
        let open = detect(&image, None).expect("open panel");
        for y in 4..90 {
            for x in 520..770 {
                image.put_pixel(x, y, Rgb([7, 6, 6]));
            }
        }
        assert!(detect(&image, Some(open)).is_some());
        assert!(detect(&RgbImage::new(1280, 720), Some(open)).is_none());
    }
}
