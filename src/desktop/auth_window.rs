//! A separate native browser for the site's own authentication flow. The
//! WebView shares the isolated site profile, but has no IPC, initialization
//! scripts, game input handling, or access to the overlay bridge.
use super::*;
use overexile::auth;
use std::{cell::RefCell, rc::Rc};
use tao::event_loop::EventLoopWindowTarget;

pub(super) struct AuthWindow {
    // Drop the browser before its owning top-level window.
    view: WebView,
    pub(super) window: Window,
    last_check: Instant,
    return_gate: Rc<RefCell<auth::ReturnGate>>,
    last_origin: String,
    locale: Locale,
}

fn title(locale: Locale, origin: &str) -> String {
    locale
        .text("OverExile sign-in — {origin}")
        .replace("{origin}", locale.text(origin))
}

impl AuthWindow {
    pub(super) fn open(
        target: &EventLoopWindowTarget<UserEvent>,
        context: &mut WebContext,
        url: &str,
        locale: Locale,
    ) -> Result<Self> {
        if !auth::starts_site_authentication(url) {
            bail!("Unrecognized authentication destination");
        }
        let origin = auth::authentication_origin(url);
        let window = WindowBuilder::new()
            .with_title(title(locale, &origin))
            .with_inner_size(PhysicalSize::new(920, 760))
            .with_min_inner_size(PhysicalSize::new(560, 440))
            .with_visible(false)
            .with_decorations(true)
            .build(target)?;
        let return_gate = Rc::new(RefCell::new(auth::ReturnGate::default()));
        let page_gate = return_gate.clone();
        let builder = WebViewBuilder::new_with_web_context(context)
            .with_url(url)
            .with_transparent(false)
            .with_background_color((255, 255, 255, 255))
            .with_clipboard(false)
            .with_on_page_load_handler(move |event, _| {
                let mut gate = page_gate.borrow_mut();
                match event {
                    wry::PageLoadEvent::Started => gate.load_started(),
                    wry::PageLoadEvent::Finished => gate.load_finished(),
                }
            })
            .with_navigation_handler(|url| auth::authentication_navigation(&url))
            .with_new_window_req_handler(|_, _| NewWindowResponse::Deny);
        #[cfg(target_os = "linux")]
        let view = {
            use tao::platform::unix::WindowExtUnix;
            use wry::WebViewBuilderExtUnix;
            builder.build_gtk(
                window
                    .default_vbox()
                    .context("GTK sign-in container unavailable")?,
            )?
        };
        #[cfg(any(target_os = "windows", target_os = "macos"))]
        let view = builder.build(&window)?;
        window.set_visible(true);
        window.set_focus();
        Ok(Self {
            view,
            window,
            last_check: Instant::now(),
            return_gate,
            last_origin: origin,
            locale,
        })
    }

    pub(super) fn set_locale(&mut self, locale: Locale) {
        self.locale = locale;
        self.window.set_title(&title(locale, &self.last_origin));
    }

    /// Wait for the provider's callback to return to a clean site route.
    /// Do not inspect page contents, localStorage, cookies or URL secrets.
    pub(super) fn returned(&mut self) -> bool {
        let now = Instant::now();
        if now.saturating_duration_since(self.last_check) < Duration::from_millis(150) {
            return false;
        }
        self.last_check = now;
        let Ok(url) = self.view.url() else {
            self.return_gate.borrow_mut().observe(false, now);
            return false;
        };
        let origin = auth::authentication_origin(&url);
        if self.last_origin != origin {
            self.window.set_title(&title(self.locale, &origin));
            self.last_origin = origin;
        }
        self.return_gate
            .borrow_mut()
            .observe(auth::authentication_returned(&url), now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translated_titles_keep_the_provider_origin_intact() {
        let locale = Locale::parse("de").unwrap();
        let origin = "https://www.pathofexile.com";
        let translated = title(locale, origin);
        assert_ne!(translated, title(Locale::default(), origin));
        assert!(translated.contains(origin));
        assert!(!translated.contains("{origin}"));
        assert!(title(locale, "Preparing sign-in…").contains(locale.text("Preparing sign-in…")));
    }
}
