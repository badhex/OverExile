mod release_input;
pub use release_input::ReleaseInput;

use super::{Game, GameFrame, GameTarget, TargetTracker};
use anyhow::{anyhow, bail, Context, Result};
use gtk::{gdk, prelude::*};
use image::RgbImage;
use overexile::overlay::{Rect, Viewport};
use std::{
    cell::{Cell, RefCell},
    fs::File,
    os::unix::fs::FileExt,
};
use tao::{
    dpi::{PhysicalPosition, PhysicalSize},
    platform::unix::WindowExtUnix,
    window::Window,
};
use x11rb::protocol::{
    render::{self, ConnectionExt as RenderConnectionExt},
    shm::{self, ConnectionExt as ShmConnectionExt},
};
use x11rb::{
    connection::Connection,
    protocol::xproto::{
        Atom, AtomEnum, ConnectionExt, Drawable, ImageFormat, ImageOrder, MapState, Pixmap,
        Window as XWindow,
    },
    rust_connection::RustConnection,
};

x11rb::atom_manager! {
    Atoms: AtomsCookie {
        _NET_CLIENT_LIST,
        _NET_CLIENT_LIST_STACKING,
        _NET_ACTIVE_WINDOW,
        _NET_CURRENT_DESKTOP,
        _NET_WM_DESKTOP,
        _NET_WM_NAME,
        _NET_WM_STATE,
        _NET_WM_STATE_HIDDEN,
        UTF8_STRING,
    }
}

/// Screen capture reads the X11 window's public metadata and rendered pixels.
/// On Plasma Wayland the Proton game is an XWayland client.
struct SharedPixels {
    segment: shm::Seg,
    file: File,
    bytes: Vec<u8>,
}

/// XRender scales the ordinary window drawable before MIT-SHM copies it out.
/// Reusing these resources avoids copying four times as many pixels into
/// the client just to discard three of every four.
struct ScaledPixels {
    key: CaptureKey,
    visual: u32,
    width: u16,
    height: u16,
    pixmap: Pixmap,
    source: render::Picture,
    destination: render::Picture,
}

type CaptureKey = (u64, u32, u32, u32, bool);

impl ScaledPixels {
    fn release(self, connection: &RustConnection) {
        if let Ok(cookie) = connection.render_free_picture(self.destination) {
            cookie.ignore_error();
        }
        if let Ok(cookie) = connection.render_free_picture(self.source) {
            cookie.ignore_error();
        }
        if let Ok(cookie) = connection.free_pixmap(self.pixmap) {
            cookie.ignore_error();
        }
    }
}

pub struct Capture {
    pub(super) tracker: TargetTracker,
    shared: RefCell<Option<SharedPixels>>,
    shared_disabled: Cell<bool>,
    scaled: RefCell<Option<ScaledPixels>>,
    scaled_disabled: Cell<bool>,
    scaled_failed: Cell<Option<CaptureKey>>,
    shared_failed: Cell<Option<CaptureKey>>,
    connection: RustConnection,
    root: XWindow,
    atoms: Atoms,
}
impl Capture {
    pub fn new() -> Result<Self> {
        let (connection, screen_no) = x11rb::connect(None).context("connect to X11/XWayland")?;
        let root = connection.setup().roots[screen_no].root;
        let atoms = Atoms::new(&connection)?.reply()?;
        let shm_ok = connection
            .shm_query_version()
            .ok()
            .and_then(|c| c.reply().ok())
            .is_some_and(|v| v.major_version > 1 || (v.major_version == 1 && v.minor_version >= 2));
        Ok(Self {
            tracker: TargetTracker::default(),
            shared: RefCell::new(None),
            shared_disabled: Cell::new(!shm_ok),
            scaled: RefCell::new(None),
            scaled_disabled: Cell::new(
                !shm_ok || std::env::var_os("OVEREXILE_DISABLE_SCALED_CAPTURE").is_some(),
            ),
            scaled_failed: Cell::new(None),
            shared_failed: Cell::new(None),
            connection,
            root,
            atoms,
        })
    }

    fn property_words(
        &self,
        window: XWindow,
        property: Atom,
        kind: impl Into<Atom>,
    ) -> Result<Vec<u32>> {
        let reply = self
            .connection
            .get_property(false, window, property, kind, 0, 8192)?
            .reply()?;
        Ok(reply.value32().map(|v| v.collect()).unwrap_or_default())
    }

    fn window_title(&self, window: XWindow) -> String {
        for (name, kind) in [
            (self.atoms._NET_WM_NAME, self.atoms.UTF8_STRING),
            (u32::from(AtomEnum::WM_NAME), u32::from(AtomEnum::ANY)),
        ] {
            if let Ok(cookie) = self
                .connection
                .get_property(false, window, name, kind, 0, 512)
            {
                if let Ok(reply) = cookie.reply() {
                    if !reply.value.is_empty() {
                        return String::from_utf8_lossy(&reply.value)
                            .trim_end_matches('\0')
                            .to_owned();
                    }
                }
            }
        }
        String::new()
    }

    pub fn target(&self) -> Result<Option<GameTarget>> {
        // A missing root property is normal. Propagate failed reads so the
        // target monitor replaces a dead connection after XWayland restarts.
        let focused = self
            .property_words(self.root, self.atoms._NET_ACTIVE_WINDOW, AtomEnum::WINDOW)?
            .first()
            .copied()
            .unwrap_or_default();
        let mut candidates = self.property_words(
            self.root,
            self.atoms._NET_CLIENT_LIST_STACKING,
            AtomEnum::WINDOW,
        )?;
        if candidates.is_empty() {
            candidates =
                self.property_words(self.root, self.atoms._NET_CLIENT_LIST, AtomEnum::WINDOW)?;
        }
        let desktop = self
            .property_words(
                self.root,
                self.atoms._NET_CURRENT_DESKTOP,
                AtomEnum::CARDINAL,
            )?
            .first()
            .copied();
        self.tracker.select(
            candidates
                .into_iter()
                .rev()
                .filter_map(|xid| self.window_target(xid, focused, desktop).transpose()),
        )
    }

    fn window_target(
        &self,
        xid: XWindow,
        focused: XWindow,
        desktop: Option<u32>,
    ) -> Result<Option<GameTarget>> {
        let Some(game) = Game::from_window_title(&self.window_title(xid)) else {
            return Ok(None);
        };
        // Individual windows can disappear between enumeration and lookup.
        if let (Some(current), Some(window_desktop)) = (
            desktop,
            self.property_words(xid, self.atoms._NET_WM_DESKTOP, AtomEnum::CARDINAL)
                .unwrap_or_default()
                .first()
                .copied(),
        ) {
            if window_desktop != current && window_desktop != u32::MAX {
                return Ok(None);
            }
        }
        let Ok(attr) = self.connection.get_window_attributes(xid)?.reply() else {
            return Ok(None);
        };
        if attr.map_state != MapState::VIEWABLE
            || self
                .property_words(xid, self.atoms._NET_WM_STATE, AtomEnum::ATOM)
                .unwrap_or_default()
                .contains(&self.atoms._NET_WM_STATE_HIDDEN)
        {
            return Ok(None);
        }
        let Ok(geometry) = self.connection.get_geometry(xid)?.reply() else {
            return Ok(None);
        };
        if !(640..=8192).contains(&geometry.width) || !(400..=8192).contains(&geometry.height) {
            return Ok(None);
        }
        let Ok(position) = self
            .connection
            .translate_coordinates(xid, self.root, 0, 0)?
            .reply()
        else {
            return Ok(None);
        };
        Ok(Some(GameTarget {
            id: u64::from(xid),
            game,
            viewport: Viewport {
                x: i32::from(position.dst_x),
                y: i32::from(position.dst_y),
                width: u32::from(geometry.width),
                height: u32::from(geometry.height),
            },
            focused: xid == focused,
        }))
    }

    fn decode_frame(
        &self,
        target: &GameTarget,
        depth: u8,
        visual_id: u32,
        pixels: &[u8],
        sample: u32,
    ) -> Result<RgbImage> {
        let setup = self.connection.setup();
        let fmt = setup
            .pixmap_formats
            .iter()
            .find(|f| f.depth == depth)
            .context("unrecognized X11 pixel format")?;
        let visual_id = if visual_id == 0 {
            self.connection
                .get_window_attributes(u32::try_from(target.id)?)?
                .reply()?
                .visual
        } else {
            visual_id
        };
        let visual = setup
            .roots
            .iter()
            .flat_map(|r| r.allowed_depths.iter())
            .flat_map(|d| d.visuals.iter())
            .find(|v| v.visual_id == visual_id)
            .context("unrecognized X11 game's visual")?;
        decode_pixels_sampled(
            target.viewport.width,
            target.viewport.height,
            fmt.bits_per_pixel,
            fmt.scanline_pad,
            setup.image_byte_order == ImageOrder::LSB_FIRST,
            [visual.red_mask, visual.green_mask, visual.blue_mask],
            pixels,
            sample,
        )
    }

    /// Use the ordinary desktop MIT-SHM screenshot extension when the X
    /// server supports local FD-backed shared segments. The server writes
    /// the requested window pixels, then we read them only after its reply.
    /// No game process address space or privileged memory is accessed.
    fn shared_image(&self, target: &GameTarget, sample: u32) -> Result<RgbImage> {
        self.shared_image_drawable(target, u32::try_from(target.id)?, None, sample)
    }

    fn shared_image_drawable(
        &self,
        target: &GameTarget,
        drawable: Drawable,
        visual: Option<u32>,
        sample: u32,
    ) -> Result<RgbImage> {
        let timing = std::env::var_os("OVEREXILE_DEBUG_CAPTURE").is_some();
        let bytes = usize::try_from(
            u64::from(target.viewport.width) * u64::from(target.viewport.height) * 4 + 4096,
        )?;
        if bytes > 128 * 1024 * 1024 {
            bail!("shared screenshot exceeds size limit");
        }
        let mut slot = self.shared.borrow_mut();
        if slot.as_ref().is_none_or(|s| s.bytes.len() < bytes) {
            if let Some(old) = slot.take() {
                let _ = self.connection.shm_detach(old.segment);
            }
            let id = self.connection.generate_id()?;
            let reply = self
                .connection
                .shm_create_segment(id, bytes as u32, false)?
                .reply()?;
            let file = File::from(reply.shm_fd);
            *slot = Some(SharedPixels {
                segment: id,
                file,
                bytes: vec![0; bytes],
            });
        }
        let shared = slot.as_mut().context("missing screenshot segment")?;
        let server_started = std::time::Instant::now();
        let reply = self
            .connection
            .shm_get_image(
                drawable,
                0,
                0,
                target.viewport.width as u16,
                target.viewport.height as u16,
                u32::MAX,
                u8::from(ImageFormat::Z_PIXMAP),
                shared.segment,
                0,
            )?
            .reply()?;
        let server_elapsed = server_started.elapsed();
        let size = reply.size as usize;
        if size == 0 || size > shared.bytes.len() {
            bail!("invalid shared screenshot length");
        }
        // pread avoids any unsynchronized Rust reference to writable
        // compositor memory and reuses the allocated buffer between frames.
        let read_started = std::time::Instant::now();
        shared.file.read_exact_at(&mut shared.bytes[..size], 0)?;
        let read_elapsed = read_started.elapsed();
        let decode_started = std::time::Instant::now();
        let image = self.decode_frame(
            target,
            reply.depth,
            visual.unwrap_or(reply.visual),
            &shared.bytes[..size],
            sample,
        );
        if timing {
            eprintln!(
                "SHM server {:.2}ms read {:.2}ms decode {:.2}ms",
                server_elapsed.as_secs_f64() * 1000.,
                read_elapsed.as_secs_f64() * 1000.,
                decode_started.elapsed().as_secs_f64() * 1000.
            );
        }
        image
    }

    fn new_scaled(&self, target: &GameTarget, sample: u32, average: bool) -> Result<ScaledPixels> {
        let c = &self.connection;
        let window = u32::try_from(target.id)?;
        let attributes = c.get_window_attributes(window)?.reply()?;
        let geometry = c.get_geometry(window)?.reply()?;
        if u32::from(geometry.width) != target.viewport.width
            || u32::from(geometry.height) != target.viewport.height
        {
            bail!("window resized during scaled capture");
        }
        let formats = c.render_query_pict_formats()?.reply()?;
        let format = formats
            .screens
            .iter()
            .flat_map(|s| &s.depths)
            .flat_map(|d| &d.visuals)
            .find(|v| v.visual == attributes.visual)
            .map(|v| v.format)
            .context("XRender format unavailable for window visual")?;
        let width = u16::try_from(target.viewport.width.div_ceil(sample))?;
        let height = u16::try_from(target.viewport.height.div_ceil(sample))?;
        let (pixmap, source, destination) = (c.generate_id()?, c.generate_id()?, c.generate_id()?);
        c.create_pixmap(geometry.depth, pixmap, window, width, height)?
            .check()?;
        let mut source_created = false;
        let mut destination_created = false;
        let setup = (|| -> Result<()> {
            c.render_create_picture(source, window, format, &render::CreatePictureAux::new())?
                .check()?;
            source_created = true;
            c.render_create_picture(
                destination,
                pixmap,
                format,
                &render::CreatePictureAux::new(),
            )?
            .check()?;
            destination_created = true;
            // Render's nearest filter samples pixel centers. Shift by
            // (1-sample)/2 to select exactly pixels 0, sample, 2*sample…
            // matching the normal client-side decoder, even at odd sizes.
            let factor = (sample as i32) << 16;
            // Bilinear at the center of a 2×2 block averages the four original pixels.
            let offset = if average {
                0
            } else {
                (1 - sample as i32) << 15
            };
            c.render_set_picture_transform(
                source,
                render::Transform {
                    matrix11: factor,
                    matrix12: 0,
                    matrix13: offset,
                    matrix21: 0,
                    matrix22: factor,
                    matrix23: offset,
                    matrix31: 0,
                    matrix32: 0,
                    matrix33: 1 << 16,
                },
            )?
            .check()?;
            c.render_set_picture_filter(
                source,
                if average { b"bilinear" } else { b"nearest" },
                &[],
            )?
            .check()?;
            Ok(())
        })();
        if let Err(error) = setup {
            if destination_created {
                let _ = c.render_free_picture(destination);
            }
            if source_created {
                let _ = c.render_free_picture(source);
            }
            let _ = c.free_pixmap(pixmap);
            return Err(error);
        }
        Ok(ScaledPixels {
            key: (
                target.id,
                target.viewport.width,
                target.viewport.height,
                sample,
                average,
            ),
            visual: attributes.visual,
            width,
            height,
            pixmap,
            source,
            destination,
        })
    }

    fn scaled_image(&self, target: &GameTarget, sample: u32, average: bool) -> Result<RgbImage> {
        let mut slot = self.scaled.borrow_mut();
        let key = (
            target.id,
            target.viewport.width,
            target.viewport.height,
            sample,
            average,
        );
        if slot.as_ref().is_none_or(|s| s.key != key) {
            if let Some(old) = slot.take() {
                old.release(&self.connection);
            }
            *slot = Some(self.new_scaled(target, sample, average)?);
        }
        let scaled = slot
            .as_ref()
            .context("missing scaled screenshot resources")?;
        let composite = self.connection.render_composite(
            render::PictOp::SRC,
            scaled.source,
            0u32,
            scaled.destination,
            0,
            0,
            0,
            0,
            0,
            0,
            scaled.width,
            scaled.height,
        )?;
        let mut sampled_target = target.clone();
        sampled_target.viewport.width = u32::from(scaled.width);
        sampled_target.viewport.height = u32::from(scaled.height);
        // The SHM reply follows the composite on the same connection.
        // Check for a server error even if the pixmap still exists, so a
        // failed composite cannot accidentally return an old screenshot.
        let image =
            self.shared_image_drawable(&sampled_target, scaled.pixmap, Some(scaled.visual), 1);
        composite.check()?;
        image
    }

    pub fn pointer_in_game(&self, target: &GameTarget) -> Option<[f64; 2]> {
        let reply = self
            .connection
            .query_pointer(target.id.try_into().ok()?)
            .ok()?
            .reply()
            .ok()?;
        reply.same_screen.then(|| {
            [
                f64::from(reply.win_x) / f64::from(target.viewport.width),
                f64::from(reply.win_y) / f64::from(target.viewport.height),
            ]
        })
    }

    pub fn capture(&self, target: GameTarget) -> Result<GameFrame> {
        self.capture_sampled(target, 1, false)
    }
    pub fn capture_sampled(
        &self,
        target: GameTarget,
        sample: u32,
        average: bool,
    ) -> Result<GameFrame> {
        let sample = sample.clamp(1, 4);
        let average = average && sample == 2;
        // On servers without XRender, filter the same single captured image locally.
        let decode_step = if average { 1 } else { sample };
        let finish = |image: RgbImage| {
            if average {
                super::average_half(&image)
            } else {
                image
            }
        };
        let key = (
            target.id,
            target.viewport.width,
            target.viewport.height,
            sample,
            average,
        );
        // XRender treats a sample beyond a window drawable as black, even with
        // RepeatPad. The software path replicates the last odd row or column.
        let can_scale = sample > 1
            && (!average
                || (target.viewport.width.is_multiple_of(2)
                    && target.viewport.height.is_multiple_of(2)));
        if !self.shared_disabled.get() && self.shared_failed.get() != Some(key) {
            if can_scale && !self.scaled_disabled.get() && self.scaled_failed.get() != Some(key) {
                match self.scaled_image(&target, sample, average) {
                    Ok(image) => {
                        self.scaled_failed.set(None);
                        return Ok(GameFrame { target, image });
                    }
                    Err(error) => {
                        if std::env::var_os("OVEREXILE_DEBUG_CAPTURE").is_some() {
                            eprintln!("Scaled screenshot unavailable: {error:#}");
                        }
                        // Unsupported formats or a transient resize can
                        // fail this drawable. Retry once its geometry or
                        // window changes instead of disabling acceleration.
                        self.scaled_failed.set(Some(key));
                        if let Some(old) = self.scaled.borrow_mut().take() {
                            old.release(&self.connection);
                        }
                        return Err(error.context("try shared-memory capture on the next input"));
                    }
                }
            }
            match self.shared_image(&target, decode_step) {
                Ok(image) => {
                    self.shared_failed.set(None);
                    return Ok(GameFrame {
                        target,
                        image: finish(image),
                    });
                }
                Err(error) => {
                    if std::env::var_os("OVEREXILE_DEBUG_CAPTURE").is_some() {
                        eprintln!("SHM capture unavailable: {error:#}");
                    }
                    self.shared_failed.set(Some(key));
                    if let Some(old) = self.shared.borrow_mut().take() {
                        let _ = self.connection.shm_detach(old.segment);
                    }
                    return Err(error.context("try plain X11 capture on the next input"));
                }
            }
        }
        let frame = self
            .connection
            .get_image(
                ImageFormat::Z_PIXMAP,
                u32::try_from(target.id)?,
                0,
                0,
                target.viewport.width as u16,
                target.viewport.height as u16,
                u32::MAX,
            )?
            .reply()?;
        let image =
            self.decode_frame(&target, frame.depth, frame.visual, &frame.data, decode_step)?;
        Ok(GameFrame {
            target,
            image: finish(image),
        })
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        if let Some(scaled) = self.scaled.get_mut().take() {
            scaled.release(&self.connection);
        }
        if let Some(shared) = self.shared.get_mut().take() {
            let _ = self.connection.shm_detach(shared.segment);
            let _ = self.connection.flush();
        }
    }
}

#[cfg(test)]
fn decode_pixels(
    width: u32,
    height: u32,
    bpp: u8,
    pad: u8,
    little_endian: bool,
    masks: [u32; 3],
    data: &[u8],
) -> Result<RgbImage> {
    decode_pixels_sampled(width, height, bpp, pad, little_endian, masks, data, 1)
}

fn decode_pixels_sampled(
    width: u32,
    height: u32,
    bpp: u8,
    pad: u8,
    little_endian: bool,
    masks: [u32; 3],
    data: &[u8],
    sample: u32,
) -> Result<RgbImage> {
    if !matches!(bpp, 16 | 24 | 32)
        || !matches!(pad, 8 | 16 | 32)
        || width == 0
        || height == 0
        || width > 8192
        || height > 8192
        || masks.contains(&0)
    {
        bail!("unsupported X11 pixel format");
    }
    let bits_per_row = width as usize * usize::from(bpp);
    let pad = usize::from(pad);
    let stride = bits_per_row.div_ceil(pad) * (pad / 8);
    let expected = stride
        .checked_mul(height as usize)
        .context("pixel buffer overflow")?;
    if data.len() < expected {
        bail!("incomplete X11 image");
    }
    let bytes_per_pixel = usize::from(bpp) / 8;
    let sample = sample.clamp(1, 4) as usize;
    let out_width = (width as usize).div_ceil(sample);
    let out_height = (height as usize).div_ceil(sample);
    let mut rgb = vec![0; out_width * out_height * 3];
    if bpp == 32 && little_endian && masks == [0xff0000, 0x00ff00, 0x0000ff] && sample == 1 {
        for (row, out) in data[..expected]
            .chunks_exact(stride)
            .zip(rgb.chunks_exact_mut(width as usize * 3))
        {
            for (src, dst) in row[..width as usize * 4]
                .chunks_exact(4)
                .zip(out.chunks_exact_mut(3))
            {
                dst.copy_from_slice(&[src[2], src[1], src[0]]);
            }
        }
    } else if bpp == 32 && little_endian && masks == [0xff0000, 0x00ff00, 0x0000ff] {
        for oy in 0..out_height {
            let y = oy * sample;
            for ox in 0..out_width {
                let start = y * stride + ox * sample * 4;
                let dst = (oy * out_width + ox) * 3;
                rgb[dst..dst + 3].copy_from_slice(&[data[start + 2], data[start + 1], data[start]]);
            }
        }
    } else {
        let shifts = masks.map(u32::trailing_zeros);
        for y in 0..out_height {
            for x in 0..out_width {
                let start = y * sample * stride + x * sample * bytes_per_pixel;
                let src = &data[start..start + bytes_per_pixel];
                let value = if little_endian {
                    src.iter().rev().fold(0u32, |a, b| (a << 8) | u32::from(*b))
                } else {
                    src.iter().fold(0u32, |a, b| (a << 8) | u32::from(*b))
                };
                for c in 0..3 {
                    let max = masks[c] >> shifts[c];
                    let value = (value & masks[c]) >> shifts[c];
                    rgb[(y * out_width + x) * 3 + c] =
                        (u64::from(value) * 255 / u64::from(max)) as u8;
                }
            }
        }
    }
    RgbImage::from_raw(out_width as u32, out_height as u32, rgb)
        .ok_or_else(|| anyhow!("invalid pixel buffer dimensions"))
}

/// The game is an X11 or XWayland window. Use the same display for GTK so
/// the window manager can keep the overlay together with that game.
pub fn prepare_gtk_overlay() -> Result<()> {
    gdk::set_allowed_backends("x11");
    gtk::init().context("the GTK overlay needs the game's X11 display (GDK_BACKEND=x11)")?;
    Ok(())
}

pub struct NativeSurface {
    native: gdk::Window,
    owner: Cell<Option<u32>>,
}
impl NativeSurface {
    pub fn new(window: &Window) -> Result<Self> {
        let gtk_window = window.gtk_window();
        gtk_window.set_skip_taskbar_hint(true);
        gtk_window.set_skip_pager_hint(true);
        gtk_window.set_focus_on_map(false);
        // Install the owner before the first map, without showing the window.
        gtk_window.realize();
        let native = gtk_window.window().context("realize the GTK overlay")?;
        Ok(Self {
            native,
            owner: Cell::new(None),
        })
    }

    pub fn follow_game(&self, _: &Window, target: Option<&GameTarget>) {
        let owner = target.and_then(|game| u32::try_from(game.id).ok());
        if self.owner.replace(owner) == owner {
            return;
        }
        let property = gdk::Atom::intern("WM_TRANSIENT_FOR");
        if let Some(xid) = owner {
            gdk::property_change(
                &self.native,
                &property,
                &gdk::SELECTION_TYPE_WINDOW,
                32,
                gdk::PropMode::Replace,
                gdk::ChangeData::ULongs(&[xid.into()]),
            );
        } else {
            gdk::property_delete(&self.native, &property);
        }
    }
    pub fn configure(&self, window: &Window, viewport: Viewport) {
        window.set_outer_position(PhysicalPosition::new(viewport.x, viewport.y));
        // Lock the GTK overlay to the game client. A non-resizable GTK window
        // locks its first mapped size, which can differ from the game viewport.
        let size = PhysicalSize::new(viewport.width, viewport.height);
        window.set_min_inner_size(Some(size));
        window.set_max_inner_size(Some(size));
        window.set_inner_size(size);
        // GTK defers normal child allocations until map. Size the realized
        // browser container while hidden so WebKit can measure the first layout.
        if !window.gtk_window().is_mapped() {
            if let Some(container) = window.default_vbox() {
                container.show_all();
                let logical = size.to_logical::<i32>(window.scale_factor());
                container.size_allocate(&gtk::Allocation::new(0, 0, logical.width, logical.height));
            }
        }
    }
    pub fn apply_input(&self, window: &Window, regions: &[Rect]) {
        let Some(native) = window.gtk_window().window() else {
            return;
        };
        let rects: Vec<_> = regions
            .iter()
            .map(|r| {
                let x = r.x.floor() as i32;
                let y = r.y.floor() as i32;
                let width = (r.x + r.width).ceil() as i32 - x;
                let height = (r.y + r.height).ceil() as i32 - y;
                gtk::cairo::RectangleInt::new(x, y, width, height)
            })
            .collect();
        let region = gtk::cairo::Region::create_rectangles(&rects);
        native.input_shape_combine_region(&region, 0, 0);
    }
    pub fn set_ready(&self, window: &Window, ready: bool) {
        window
            .gtk_window()
            .set_opacity(if ready { 1.0 } else { 0.0 });
        if std::env::var_os("OVEREXILE_DEBUG_SURFACE").is_some() {
            let w = window.gtk_window();
            eprintln!(
                "Surface ready={ready} mapped={} realized={} opacity={} allocation={}x{}",
                w.is_mapped(),
                w.is_realized(),
                w.opacity(),
                w.allocated_width(),
                w.allocated_height()
            );
        }
    }
    pub fn focused(&self, window: &Window) -> bool {
        window.gtk_window().is_active() || window.is_focused()
    }
    pub fn show(&self, window: &Window, show: bool) {
        if show {
            window.gtk_window().show_all();
            if std::env::var_os("OVEREXILE_DEBUG_SURFACE").is_some() {
                let w = window.gtk_window();
                eprintln!(
                    "Surface show mapped={} realized={} allocation={}x{} opacity={}",
                    w.is_mapped(),
                    w.is_realized(),
                    w.allocated_width(),
                    w.allocated_height(),
                    w.opacity()
                );
            }
        } else {
            window.gtk_window().hide();
        }
    }
}

pub fn screen_locked() -> bool {
    // KDE's screen locker is a normal public session service. Do not access
    // any credentials or attempt to inhibit the lock.
    std::process::Command::new("gdbus")
        .args([
            "call",
            "--session",
            "--dest",
            "org.freedesktop.ScreenSaver",
            "--object-path",
            "/ScreenSaver",
            "--method",
            "org.freedesktop.ScreenSaver.GetActive",
            "--timeout",
            "1",
        ])
        .output()
        .ok()
        .is_some_and(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).contains("true"))
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "run with xvfb-run -a"]
    fn tracks_the_foreground_game_across_overlay_focus_and_minimization() -> Result<()> {
        use x11rb::protocol::xproto::{CreateWindowAux, PropMode, WindowClass};
        use x11rb::wrapper::ConnectionExt as _;

        // This fixture supplies the window manager's root properties on its own display.
        assert!(std::env::var_os("XAUTHORITY")
            .and_then(|path| std::path::Path::new(&path)
                .parent()?
                .file_name()
                .map(|n| n.to_owned()))
            .is_some_and(|name| name.to_string_lossy().starts_with("xvfb-run.")));
        let capture = Capture::new()?;
        let c = &capture.connection;
        let root = capture.root;
        let window = |title: &str, width: u16, height: u16| -> Result<XWindow> {
            let id = c.generate_id()?;
            c.create_window(
                x11rb::COPY_DEPTH_FROM_PARENT,
                id,
                root,
                0,
                0,
                width,
                height,
                0,
                WindowClass::INPUT_OUTPUT,
                x11rb::COPY_FROM_PARENT,
                &CreateWindowAux::new(),
            )?
            .check()?;
            c.change_property8(
                PropMode::REPLACE,
                id,
                capture.atoms._NET_WM_NAME,
                capture.atoms.UTF8_STRING,
                title.as_bytes(),
            )?
            .check()?;
            c.map_window(id)?.check()?;
            Ok(id)
        };
        let one = window("Path of Exile", 2560, 1440)?;
        let two = window("Path of Exile 2 (Vulkan)", 1920, 1080)?;
        let overlay = window("OverExile", 2560, 1440)?;
        let browser = window("Path of Exile 2 (Vulkan) — Firefox", 1920, 1080)?;
        c.change_property32(
            PropMode::REPLACE,
            root,
            capture.atoms._NET_CLIENT_LIST_STACKING,
            AtomEnum::WINDOW,
            &[one, two, overlay, browser],
        )?
        .check()?;
        let observe = |active: XWindow| -> Result<_> {
            c.change_property32(
                PropMode::REPLACE,
                root,
                capture.atoms._NET_ACTIVE_WINDOW,
                AtomEnum::WINDOW,
                &[active],
            )?
            .check()?;
            Ok(capture
                .target()?
                .map(|t| (t.game, t.id, t.focused, t.viewport.width, t.viewport.height)))
        };

        assert_eq!(
            observe(one)?,
            Some((Game::Poe1, one.into(), true, 2560, 1440))
        );
        assert_eq!(
            observe(overlay)?,
            Some((Game::Poe1, one.into(), false, 2560, 1440))
        );
        // The replacement browser can start while its outgoing Leave dialog
        // still owns focus. Revalidate the selected XID against current windows.
        let previous = capture.target()?.unwrap().window();
        let resumed = Capture::following(Some(previous))?;
        assert_eq!(resumed.target()?.unwrap().window(), previous);
        assert_eq!(
            observe(two)?,
            Some((Game::Poe2, two.into(), true, 1920, 1080))
        );
        assert_eq!(resumed.target()?.unwrap().id, u64::from(two));
        // Simulate XWayland going away on the monitor's connection only.
        // The controller retries on an error, but keeps an idle connection.
        use std::os::{fd::AsFd, unix::net::UnixStream};
        let socket = resumed.connection.stream().as_fd().try_clone_to_owned()?;
        UnixStream::from(socket).shutdown(std::net::Shutdown::Both)?;
        assert!(
            resumed.target().is_err(),
            "disconnected monitor looked idle"
        );
        let reconnected = Capture::following(Some(previous))?;
        assert_eq!(reconnected.target()?.unwrap().id, u64::from(two));
        assert_eq!(
            observe(browser)?,
            Some((Game::Poe2, two.into(), false, 1920, 1080))
        );
        c.change_property32(
            PropMode::REPLACE,
            two,
            capture.atoms._NET_WM_STATE,
            AtomEnum::ATOM,
            &[capture.atoms._NET_WM_STATE_HIDDEN],
        )?
        .check()?;
        assert_eq!(
            observe(overlay)?,
            Some((Game::Poe1, one.into(), false, 2560, 1440))
        );
        c.unmap_window(one)?.check()?;
        assert_eq!(observe(overlay)?, None);
        Ok(())
    }

    #[test]
    #[ignore = "run on an isolated Xvfb display"]
    fn scaled_shm_matches_software_for_nearest_and_averaged_samples() {
        use x11rb::protocol::xproto::{CreateGCAux, CreateWindowAux, WindowClass};
        let capture = Capture::new().unwrap();
        assert!(!capture.shared_disabled.get(), "test needs MIT-SHM");
        let c = &capture.connection;
        let root = &c.setup().roots[0];
        let window = c.generate_id().unwrap();
        let gc = c.generate_id().unwrap();
        c.create_window(
            root.root_depth,
            window,
            root.root,
            0,
            0,
            37,
            29,
            0,
            WindowClass::INPUT_OUTPUT,
            root.root_visual,
            &CreateWindowAux::new(),
        )
        .unwrap()
        .check()
        .unwrap();
        c.create_gc(gc, window, &CreateGCAux::new())
            .unwrap()
            .check()
            .unwrap();
        c.map_window(window).unwrap().check().unwrap();
        let pixels: Vec<_> = (0..29u8)
            .flat_map(|y| {
                (0..37u8).flat_map(move |x| {
                    [
                        x.wrapping_mul(19),
                        y.wrapping_mul(31),
                        x.wrapping_mul(7).wrapping_add(y),
                        0,
                    ]
                })
            })
            .collect();
        c.put_image(
            ImageFormat::Z_PIXMAP,
            window,
            gc,
            37,
            29,
            0,
            0,
            0,
            root.root_depth,
            &pixels,
        )
        .unwrap()
        .check()
        .unwrap();
        let target = GameTarget {
            id: u64::from(window),
            game: Game::Poe2,
            viewport: Viewport {
                x: 0,
                y: 0,
                width: 37,
                height: 29,
            },
            focused: true,
        };
        let full = capture.shared_image(&target, 1).unwrap();
        assert_eq!(full.get_pixel(14, 18).0, [116, 46, 10]);
        for sample in [2, 2, 3, 4] {
            let expected = capture.shared_image(&target, sample).unwrap();
            let actual = capture.scaled_image(&target, sample, false).unwrap();
            assert_eq!(actual, expected, "sample factor {sample}");
        }
        let filtered = capture
            .capture_sampled(target.clone(), 2, true)
            .unwrap()
            .image;
        let software = super::super::average_half(&full);
        assert_eq!(filtered.dimensions(), software.dimensions());
        assert_eq!(filtered, software);
        // A monitor observation can briefly describe the old size during a
        // resize. That error must not disable acceleration for later sizes.
        let mut old_size = target.clone();
        old_size.viewport.width -= 1;
        assert!(capture.capture_sampled(old_size.clone(), 2, false).is_err());
        assert!(capture.capture_sampled(old_size, 2, false).is_ok());
        let recovered = capture.capture_sampled(target.clone(), 2, false).unwrap();
        assert!(
            capture.scaled.borrow().is_some(),
            "scaled capture did not recover"
        );
        assert_eq!(recovered.image, capture.shared_image(&target, 2).unwrap());
        c.configure_window(
            window,
            &x11rb::protocol::xproto::ConfigureWindowAux::new()
                .width(36)
                .height(28),
        )
        .unwrap()
        .check()
        .unwrap();
        let mut even = target;
        even.viewport.width = 36;
        even.viewport.height = 28;
        let expected = super::super::average_half(&capture.shared_image(&even, 1).unwrap());
        let filtered = capture.scaled_image(&even, 2, true).unwrap();
        assert_eq!(filtered.dimensions(), expected.dimensions());
        assert!(
            filtered
                .as_raw()
                .iter()
                .zip(expected.as_raw())
                .all(|(a, b)| a.abs_diff(*b) <= 1),
            "XRender and software averaging agree within one color level"
        );
        c.free_gc(gc).unwrap().check().unwrap();
        c.destroy_window(window).unwrap().check().unwrap();
    }
    #[test]
    fn decode_little_endian_bgrx_pixels_without_alpha() {
        let img = decode_pixels(
            2,
            1,
            32,
            32,
            true,
            [0xff0000, 0x00ff00, 0x0000ff],
            &[30, 20, 10, 255, 8, 7, 6, 0],
        )
        .unwrap();
        assert_eq!(img.get_pixel(0, 0).0, [10, 20, 30]);
        assert_eq!(img.get_pixel(1, 0).0, [6, 7, 8]);
    }
    #[test]
    fn reject_incomplete_buffers() {
        assert!(
            decode_pixels(2, 2, 32, 32, true, [0xff0000, 0x00ff00, 0x0000ff], &[0; 15]).is_err()
        );
    }
}
