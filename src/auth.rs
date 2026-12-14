//! Restrict native sign-in windows to Solved Exile's observed public OAuth
//! endpoints and the official identity providers. No credentials, tokens or
//! authorization codes are read, copied, or logged by this policy.
use std::time::{Duration, Instant};
use url::Url;

const SITE: &str = "app.solvedexile.com";
const AUTH_HOST: &str = "xsvkijktgptxcqkndetf.supabase.co";

fn secure(url: &Url) -> bool {
    url.scheme() == "https"
        && url.host_str().is_some()
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && url.as_str().len() <= 16_384
}

fn site(url: &Url) -> bool {
    secure(url) && url.host_str() == Some(SITE)
}

pub fn starts_site_authentication(raw: &str) -> bool {
    let Ok(url) = Url::parse(raw) else {
        return false;
    };
    if !secure(&url) {
        return false;
    }
    let poe = url.host_str() == Some("www.pathofexile.com") && url.path() == "/oauth/authorize";
    let supabase = url.host_str() == Some(AUTH_HOST) && url.path() == "/auth/v1/authorize";
    if !poe && !supabase {
        return false;
    }
    let key = if poe { "redirect_uri" } else { "redirect_to" };
    let returns: Vec<_> = url
        .query_pairs()
        .filter(|(k, _)| k == key)
        .map(|(_, v)| v.into_owned())
        .collect();
    if returns.len() != 1 || !Url::parse(&returns[0]).is_ok_and(|return_url| site(&return_url)) {
        return false;
    }
    if poe {
        return true;
    }
    let providers: Vec<_> = url
        .query_pairs()
        .filter(|(k, _)| k == "provider")
        .map(|(_, v)| v.into_owned())
        .collect();
    providers.len() == 1 && matches!(providers[0].as_str(), "google" | "discord" | "twitch")
}

pub fn authentication_navigation(raw: &str) -> bool {
    if raw == "about:blank" {
        return true;
    }
    let Ok(url) = Url::parse(raw) else {
        return false;
    };
    secure(&url)
        && matches!(
            url.host_str(),
            Some(
                SITE | AUTH_HOST
                    | "www.pathofexile.com"
                    | "pathofexile.com"
                    | "accounts.google.com"
                    | "discord.com"
                    | "id.twitch.tv"
                    | "passport.twitch.tv"
                    | "www.twitch.tv"
            )
        )
}

pub fn authentication_returned(raw: &str) -> bool {
    Url::parse(raw).is_ok_and(|url| {
        site(&url)
            && url.query().is_none()
            && url.fragment().is_none()
            && matches!(url.path().split('/').nth(1), Some("poe1" | "poe2"))
    })
}

pub fn authentication_origin(raw: &str) -> String {
    Url::parse(raw)
        .ok()
        .filter(secure)
        .and_then(|url| url.host_str().map(|host| format!("https://{host}")))
        .unwrap_or_else(|| "Preparing sign-in…".into())
}

/// Wait for a completed document load as well as a stable clean return.
/// The portable webview may report the destination URL before it has
/// loaded the callback's final document.
#[derive(Default)]
pub struct ReturnGate {
    loaded: bool,
    clean_since: Option<Instant>,
}

impl ReturnGate {
    pub fn load_started(&mut self) {
        self.loaded = false;
        self.clean_since = None;
    }

    pub fn load_finished(&mut self) {
        self.loaded = true;
        self.clean_since = None;
    }

    pub fn observe(&mut self, clean_return: bool, now: Instant) -> bool {
        if !self.loaded || !clean_return {
            self.clean_since = None;
            return false;
        }
        now.saturating_duration_since(*self.clean_since.get_or_insert(now))
            >= Duration::from_millis(1600)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clean_authentication_return_must_finish_loading_before_the_dwell() {
        use std::time::{Duration, Instant};
        let now = Instant::now();
        let mut gate = ReturnGate::default();
        assert!(!gate.observe(true, now));
        assert!(!gate.observe(true, now + Duration::from_secs(4)));
        gate.load_finished();
        let done = now + Duration::from_secs(5);
        assert!(!gate.observe(true, done));
        assert!(!gate.observe(true, done + Duration::from_millis(1599)));
        assert!(gate.observe(true, done + Duration::from_millis(1600)));
        gate.load_started();
        assert!(!gate.observe(true, done + Duration::from_secs(6)));
        gate.load_finished();
        assert!(!gate.observe(true, done + Duration::from_secs(7)));
        assert!(!gate.observe(false, done + Duration::from_secs(10)));
        assert!(!gate.observe(true, done + Duration::from_secs(11)));
    }
    #[test]
    fn permits_only_the_sites_observed_authorization_requests_and_return_origin() {
        assert!(starts_site_authentication("https://www.pathofexile.com/oauth/authorize?redirect_uri=https%3A%2F%2Fapp.solvedexile.com%2Fauth%2Fcallback"));
        assert!(starts_site_authentication("https://xsvkijktgptxcqkndetf.supabase.co/auth/v1/authorize?provider=twitch&redirect_to=https%3A%2F%2Fapp.solvedexile.com%2Fpoe2"));
        for invalid in [
            "https://other.supabase.co/auth/v1/authorize?provider=twitch&redirect_to=https://app.solvedexile.com/poe2",
            "https://www.pathofexile.com/oauth/authorize?redirect_uri=https://example.invalid/",
            "https://www.pathofexile.com/oauth/authorize?redirect_uri=https://app.solvedexile.com&redirect_uri=https://example.invalid/",
            "https://www.pathofexile.com.example.invalid/oauth/authorize?redirect_uri=https://app.solvedexile.com/",
        ] { assert!(!starts_site_authentication(invalid), "{invalid}"); }
    }
    #[test]
    fn external_provider_navigation_isolated_and_clean_site_return_only() {
        assert!(authentication_navigation("https://discord.com/login"));
        assert!(authentication_navigation(
            "https://app.solvedexile.com/auth/callback?code=placeholder"
        ));
        for invalid in [
            "http://discord.com/login",
            "https://discord.com.example.invalid/",
            "https://discord.com:8443/",
            "https://app.solvedexile.com@example.invalid/",
        ] {
            assert!(!authentication_navigation(invalid));
        }
        assert!(!authentication_returned(
            "https://app.solvedexile.com/poe2?code=placeholder"
        ));
        assert!(!authentication_returned(
            "https://app.solvedexile.com/poe2#pending"
        ));
        assert!(authentication_returned("https://app.solvedexile.com/poe2"));
        assert!(authentication_returned("https://app.solvedexile.com/poe1"));
        assert_eq!(
            authentication_origin("https://discord.com/login?state=private"),
            "https://discord.com"
        );
    }
}
