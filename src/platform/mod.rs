//! Desktop-only window tracking/capture and native input-region adapters.
use image::RgbImage;
use overexile::overlay::{Rect, Viewport};
use tao::window::Window;

#[derive(Clone, Debug)]
pub struct GameTarget {
    pub id: u64,
    pub viewport: Viewport,
    pub focused: bool,
}

pub struct GameFrame {
    pub target: GameTarget,
    pub image: RgbImage,
}

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::*;
#[cfg(any(target_os = "windows", target_os = "macos"))]
mod portable;
#[cfg(any(target_os = "windows", target_os = "macos"))]
pub use portable::*;

pub fn game_title(title: &str) -> bool {
    let title = title.trim();
    title == "Path of Exile 2" || title.starts_with("Path of Exile 2 (")
}

pub fn logical_size(window: &Window) -> (f64, f64) {
    let size = window.inner_size();
    let scale = window.scale_factor().max(0.5);
    (size.width as f64 / scale, size.height as f64 / scale)
}

#[allow(dead_code)]
pub fn cursor_in_regions(window: &Window, regions: &[Rect]) -> bool {
    let Ok(cursor) = window.cursor_position() else {
        return false;
    };
    let Ok(origin) = window.inner_position() else {
        return false;
    };
    let scale = window.scale_factor().max(0.5);
    let x = (cursor.x - origin.x as f64) / scale;
    let y = (cursor.y - origin.y as f64) / scale;
    regions.iter().any(|r| r.contains(x, y))
}
