use super::{flatpak_install, open_external, Game, Mode, Snapshot, BUG_REPORT_URL};

const TEMPLATE: &str = include_str!("../../.github/ISSUE_TEMPLATE/bug_report.md");

pub(super) fn system_webview() -> String {
    let name = if cfg!(target_os = "windows") {
        "WebView2"
    } else if cfg!(target_os = "macos") {
        "WKWebView"
    } else {
        "GTK / WebKitGTK"
    };
    match wry::webview_version()
        .ok()
        .filter(|v| identifier(Some(v)).is_some())
    {
        Some(version) => format!("{name} {version}"),
        None => name.to_owned(),
    }
}

pub(super) fn open(
    versions: &overexile::overlay::BugReportVersions,
    game: Game,
    snapshot: Option<&Snapshot>,
    standalone: bool,
    backend: &str,
) {
    open_external(report_url(versions, game, snapshot, standalone, backend).as_str());
}

fn identifier(value: Option<&str>) -> Option<&str> {
    value.filter(|v| {
        !v.is_empty()
            && v.len() <= 64
            && v.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".-_+".contains(&b))
    })
}

fn template_body(template: &str) -> String {
    let normalized = template.replace("\r\n", "\n");
    normalized
        .split_once("\n---\n")
        .map_or(normalized.as_str(), |(_, body)| body)
        .trim()
        .to_owned()
}

fn report_url(
    versions: &overexile::overlay::BugReportVersions,
    game: Game,
    snapshot: Option<&Snapshot>,
    standalone: bool,
    backend: &str,
) -> url::Url {
    let mut url = url::Url::parse(BUG_REPORT_URL).expect("fixed issue template URL");
    let package = if flatpak_install() {
        "Flatpak"
    } else {
        "native"
    };
    let mut body = template_body(TEMPLATE).replace(
        "- OverExile version:",
        &format!(
            "- OverExile version: {} ({package})",
            env!("CARGO_PKG_VERSION")
        ),
    );
    let mut site = identifier(versions.solved_version.as_deref())
        .unwrap_or("unavailable")
        .to_owned();
    if let Some(build) = identifier(versions.web_build.as_deref()) {
        site = format!("loaded web build `{build}`");
    }
    if let Some(version) = identifier(versions.published_version.as_deref()) {
        site.push_str(&format!(" (published release `{version}`)"));
    }
    let mode = if standalone {
        "Standalone planner"
    } else {
        match snapshot.map(|s| s.mode) {
            Some(Mode::Game) => "Game tree",
            Some(Mode::Planning) => "Planning",
            Some(Mode::Planner) => "Planner",
            Some(Mode::Guide) => "Guide",
            Some(Mode::Collapsed) => "Collapsed",
            None => "Unknown",
        }
    };
    let realm = match snapshot.and_then(|s| s.planner_ptr) {
        Some(true) => "PTR",
        Some(false) => "Live",
        None => "Unknown realm",
    };
    let mut host = format!(
        "{} / {} / {backend}",
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    if cfg!(target_os = "linux") {
        if let Ok(protocol) = std::env::var("XDG_SESSION_TYPE") {
            if matches!(protocol.as_str(), "x11" | "wayland") {
                host.push_str(&format!(" ({protocol})"));
            }
        }
    }
    body = body
        .replace(
            "- Solved Exile version:",
            &format!("- Solved Exile version: {site}"),
        )
        .replace(
            "- Platform and overlay backend:",
            &format!("- Platform and overlay backend: {host}"),
        )
        .replace(
            "- Game and planner realm:",
            &format!("- Game and planner realm: {game}, {realm}"),
        )
        .replace("- Overlay mode:", &format!("- Overlay mode: {mode}"));
    if let Some([width, height]) = snapshot
        .and_then(|s| s.viewport)
        .filter(|size| size.iter().all(|n| (1.0..=32768.0).contains(n)))
    {
        body = body.replace(
            "- Planner viewport:",
            &format!("- Planner viewport: {width:.0} × {height:.0} CSS pixels"),
        );
    }
    url.query_pairs_mut().append_pair("body", &body);
    url
}

#[cfg(test)]
mod tests {
    use super::*;
    use overexile::overlay::BugReportVersions;

    #[test]
    fn windows_and_unix_issue_templates_create_the_same_draft() {
        let unix = TEMPLATE.replace("\r\n", "\n");
        let windows = unix.replace('\n', "\r\n");
        let draft = template_body(&windows);
        assert_eq!(draft, template_body(&unix));
        assert!(draft.contains("## Describe the bug") && !draft.contains("labels: bug"));
    }

    #[test]
    fn both_report_buttons_open_an_editable_template_with_bounded_environment_fields() {
        let versions = BugReportVersions {
            solved_version: Some("abc12345".into()),
            web_build: None,
            published_version: Some("\n@everyone?token=secret".into()),
        };
        let url = report_url(&versions, Game::Poe2, None, true, "WebView2");
        assert_eq!(url.host_str(), Some("github.com"));
        assert!(url.as_str().len() < 4096);
        let body = url.query_pairs().find(|(key, _)| key == "body").unwrap().1;
        for expected in [
            env!("CARGO_PKG_VERSION"),
            "abc12345",
            "WebView2",
            "Standalone planner",
            "## Steps to reproduce",
        ] {
            assert!(body.contains(expected));
        }
        assert!(!body.contains("secret"));
        assert!(!body.contains("name: Bug report"));
    }
}
