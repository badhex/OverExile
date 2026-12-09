//! Download public guide data without following a page-supplied URL off its publisher.
use anyhow::{bail, ensure, Context, Result};
use std::io::Write;
use std::process::{Command, Stdio};
use url::Url;

pub(super) fn allowed(url: &Url, hosts: &[&str]) -> bool {
    url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none()
        && url.host_str().is_some_and(|h| hosts.contains(&h))
}

pub(crate) fn get_text(url: &Url, hosts: &[&str]) -> Result<String> {
    get_text_limit(url, hosts, 8 * 1024 * 1024)
}

pub(crate) fn get_text_limit(url: &Url, hosts: &[&str], max_bytes: usize) -> Result<String> {
    download(url, hosts, None, max_bytes, "25")
}

pub(crate) fn download(
    url: &Url,
    hosts: &[&str],
    request: Option<&[u8]>,
    max_bytes: usize,
    seconds: &str,
) -> Result<String> {
    let mut url = url.clone();
    url.set_fragment(None);
    let body = tempfile::NamedTempFile::new().context("Could not prepare the guide download.")?;
    for _ in 0..4 {
        ensure!(
            allowed(&url, hosts),
            "The publisher redirected outside its supported guide service."
        );
        #[cfg(windows)]
        let mut curl = {
            use std::os::windows::process::CommandExt;
            let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
            let mut cmd = Command::new(
                std::path::Path::new(&root)
                    .join("System32")
                    .join("curl.exe"),
            );
            cmd.creation_flags(0x08000000);
            cmd
        };
        #[cfg(not(windows))]
        let mut curl = Command::new("/usr/bin/curl");
        curl.args([
            "--disable",
            "--silent",
            "--globoff",
            "--compressed",
            "--proto",
            "=https",
            "--connect-timeout",
            "5",
            "--max-time",
            seconds,
            "--max-filesize",
            &max_bytes.to_string(),
            "--user-agent",
            concat!("OverExile/", env!("CARGO_PKG_VERSION")),
        ]);
        if request.is_some() {
            curl.args([
                "--header",
                "Content-Type: application/json",
                "--data-binary",
                "@-",
            ]);
        }
        let mut child = curl
            .arg("--output")
            .arg(body.path())
            .args([
                "--write-out",
                "%{http_code}\n%{redirect_url}",
                "--url",
                url.as_str(),
            ])
            .stdin(if request.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .context("Could not start curl to load the guide.")?;
        let written = if let Some(request) = request {
            child
                .stdin
                .take()
                .context("Could not send the guide request.")?
                .write_all(request)
        } else {
            Ok(())
        };
        let result = child
            .wait_with_output()
            .context("Could not finish the guide request.")?;
        let meta = std::str::from_utf8(&result.stdout).unwrap_or_default();
        let (status, location) = meta.split_once('\n').unwrap_or((meta, ""));
        match status {
            "200" => {
                ensure!(
                    written.is_ok()
                        && result.status.success()
                        && body.as_file().metadata()?.len() <= max_bytes as u64,
                    "The guide exceeded the download limit or its transfer was interrupted."
                );
                return std::fs::read_to_string(body.path())
                    .context("The guide did not contain readable text.");
            }
            "301" | "302" | "303" | "307" | "308" if request.is_none() && !location.is_empty() => {
                url = url.join(location)?;
            }
            "401" | "403" | "429" => bail!(
                "{} restricted this guide request. Try again later.",
                url.host_str().unwrap_or("The publisher")
            ),
            "404" => bail!("The published guide could not be found."),
            _ => bail!("Could not reach the public guide service. Try again later."),
        }
    }
    bail!("The guide redirected too many times.")
}
