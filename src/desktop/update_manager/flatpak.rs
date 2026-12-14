//! Install only this application's signed deployment through the Flatpak portal.
use anyhow::{bail, ensure, Context, Result};
use glib::{prelude::*, VariantDict};
use gtk::{gio, glib};
use std::{cell::RefCell, process::Command, rc::Rc, time::Duration};

const PORTAL: &str = "org.freedesktop.portal.Flatpak";
const MONITOR: &str = "org.freedesktop.portal.Flatpak.UpdateMonitor";
const PORTAL_PATH: &str = "/org/freedesktop/portal/Flatpak";

pub(in crate::desktop) const APP_ID: &str = "io.github.badhex.OverExile";

pub(in crate::desktop) fn is_stable_install(info: &std::path::Path) -> bool {
    let file = glib::KeyFile::new();
    file.load_from_file(info, glib::KeyFileFlags::NONE).is_ok()
        && file
            .string("Application", "name")
            .is_ok_and(|name| name == APP_ID)
        && file
            .string("Instance", "branch")
            .is_ok_and(|branch| branch == "stable")
}

pub(in crate::desktop) fn latest_command(
    target: Option<super::super::GameWindow>,
) -> Result<Command> {
    let mut command = Command::new("/usr/bin/flatpak-spawn");
    command.arg("--latest-version");
    if let Some(window) = target {
        command.arg(format!(
            "--env={}={}",
            super::super::RELOAD_TARGET,
            serde_json::to_string(&window)?
        ));
    }
    command.arg("/app/bin/overexile");
    Ok(command)
}

pub(super) fn stage(expected: &str) -> Result<()> {
    // The desktop software manager may already have installed the update.
    let deployed = || -> Result<bool> {
        let output = latest_command(None)?
            .arg("--version")
            .output()
            .context("check the installed Flatpak version")?;
        ensure!(
            output.status.success(),
            "Flatpak could not start its installed version: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
        Ok(String::from_utf8(output.stdout)?.trim() == format!("OverExile {expected}"))
    };
    if !deployed()? {
        let context = glib::MainContext::new();
        context.with_thread_default(|| install(&context))??;
        ensure!(
            deployed()?,
            "Flatpak has not deployed v{expected} yet. Check for updates again."
        );
    }
    Ok(())
}

fn progress(info: &VariantDict) -> Result<Option<()>> {
    match info.lookup::<u32>("status")? {
        Some(0) => Ok(None),
        Some(1 | 2) => Ok(Some(())), // Empty (updated elsewhere) or Done
        Some(3) => bail!(
            "{}",
            info.lookup::<String>("error_message")?
                .unwrap_or_else(|| "Flatpak refused the update. Try flatpak update.".into())
        ),
        _ => bail!("Invalid Flatpak update status"),
    }
}

fn install(context: &glib::MainContext) -> Result<()> {
    let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE)?;
    let call = |path: &str, interface: &str, method: &str, args: Option<&glib::Variant>| {
        bus.call_sync(
            Some(PORTAL),
            path,
            interface,
            method,
            args,
            None,
            gio::DBusCallFlags::NONE,
            5000,
            gio::Cancellable::NONE,
        )
    };
    let response = call(
        PORTAL_PATH,
        PORTAL,
        "CreateUpdateMonitor",
        Some(&(VariantDict::new(None),).to_variant()),
    )?;
    let path = response.child_value(0);
    let path = path.str().context("missing Flatpak monitor path")?;
    let wait = glib::MainLoop::new(Some(context), false);
    let finished = Rc::new(RefCell::new(None));
    let subscription = bus.signal_subscribe(
        Some(PORTAL),
        Some(MONITOR),
        Some("Progress"),
        Some(path),
        None,
        gio::DBusSignalFlags::NONE,
        {
            let finished = finished.clone();
            let wait = wait.clone();
            move |_, _, _, _, _, parameters| {
                let result = parameters
                    .get::<(VariantDict,)>()
                    .context("missing Flatpak progress information")
                    .and_then(|(info,)| progress(&info));
                if !matches!(result, Ok(None)) {
                    *finished.borrow_mut() = Some(result.map(|_| ()));
                    wait.quit();
                }
            }
        },
    );
    let timeout =
        glib::timeout_source_new(Duration::from_secs(300), None, glib::Priority::DEFAULT, {
            let wait = wait.clone();
            move || {
                wait.quit();
                glib::ControlFlow::Break
            }
        });
    timeout.attach(Some(context));
    let result = call(
        path,
        MONITOR,
        "Update",
        Some(&("", VariantDict::new(None)).to_variant()),
    )
    .map_err(anyhow::Error::from)
    .and_then(|_| {
        wait.run();
        finished.take().context("Flatpak update timed out")?
    });
    timeout.destroy();
    bus.signal_unsubscribe(subscription);
    let _ = call(path, MONITOR, "Close", None);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_overexile_stable_ref_uses_its_update_channel() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(".flatpak-info");
        for (name, branch, expected) in [
            (APP_ID, "stable", true),
            (APP_ID, "beta", false),
            ("com.valvesoftware.Steam", "stable", false),
        ] {
            std::fs::write(
                &path,
                format!("[Application]\nname={name}\n[Instance]\nbranch={branch}\n"),
            )
            .unwrap();
            assert_eq!(is_stable_install(&path), expected);
        }
    }

    // In the integration test this binary runs inside a real, disposable Flatpak.
    #[test]
    #[ignore = "requires the signed Flatpak update fixture"]
    fn installed_update() {
        let expected = std::env::var("OE_TEST_FLATPAK_VERSION").unwrap();
        stage(&expected).unwrap();
        // A plain Reload must also select a deployment installed by another updater.
        let output = crate::desktop::reload_command(std::env::current_exe(), None)
            .unwrap()
            .arg("--version")
            .output()
            .unwrap();
        assert!(output.status.success());
        assert_eq!(
            String::from_utf8(output.stdout).unwrap().trim(),
            format!("OverExile {expected}")
        );
    }

    #[test]
    fn incomplete_or_failed_updates_do_not_offer_a_restart() {
        let info = VariantDict::new(None);
        assert!(progress(&info).is_err());
        for status in [0u32, 1, 2, 3] {
            info.insert("status", status);
            match status {
                0 => assert_eq!(progress(&info).unwrap(), None),
                1 | 2 => assert_eq!(progress(&info).unwrap(), Some(())),
                _ => assert!(progress(&info).is_err()),
            }
        }
    }
}
