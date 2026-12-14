//! Public-release updates for a self-contained, marked portable installation.
//!
//! The controller may check or stage a release, but only the separate worker
//! replaces a bundle, after the last running controller has released its lock.

mod release;

pub use release::{check_flatpak_release, check_latest, ReleaseCandidate, ReleaseCheck};

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Platform {
    #[serde(rename = "linux-x86_64")]
    LinuxX86_64,
    #[serde(rename = "windows-x86_64")]
    WindowsX86_64,
    #[serde(rename = "macos-arm64")]
    MacosArm64,
    #[serde(rename = "macos-x86_64")]
    MacosX86_64,
}

impl Platform {
    pub fn current() -> Option<Self> {
        if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
            Some(Self::LinuxX86_64)
        } else if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
            Some(Self::WindowsX86_64)
        } else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
            Some(Self::MacosArm64)
        } else if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
            Some(Self::MacosX86_64)
        } else {
            None
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::LinuxX86_64 => "linux-x86_64",
            Self::WindowsX86_64 => "windows-x86_64",
            Self::MacosArm64 => "macos-arm64",
            Self::MacosX86_64 => "macos-x86_64",
        }
    }
}

mod managed;
pub use managed::{ManagedInstall, PreparedUpdate};
pub mod latest;

mod archive;
mod paths;
mod startup;
mod worker;
pub use startup::StartupAck;
pub use worker::run_worker;

impl Platform {
    fn is_mac(self) -> bool {
        matches!(self, Self::MacosArm64 | Self::MacosX86_64)
    }

    fn main_rel(self) -> &'static str {
        match self {
            Self::LinuxX86_64 => "overexile",
            Self::WindowsX86_64 => "overexile.exe",
            _ => "Contents/MacOS/overexile",
        }
    }

    fn updater_rel(self) -> &'static str {
        match self {
            Self::LinuxX86_64 => "overexile-updater",
            Self::WindowsX86_64 => "overexile-updater.exe",
            _ => "Contents/MacOS/overexile-updater",
        }
    }

    fn marker_rel(self) -> &'static str {
        if self.is_mac() {
            "Contents/Resources/overexile-release.json"
        } else {
            "overexile-release.json"
        }
    }

    fn worker_name(self) -> &'static str {
        if self == Self::WindowsX86_64 {
            "overexile-updater.exe"
        } else {
            "overexile-updater"
        }
    }

    fn staged_name(self) -> &'static str {
        if self.is_mac() {
            "staged.app"
        } else {
            "staged"
        }
    }

    fn previous_name(self) -> &'static str {
        if self.is_mac() {
            "previous.app"
        } else {
            "previous"
        }
    }

    fn failed_name(self) -> &'static str {
        if self.is_mac() {
            "failed.app"
        } else {
            "failed"
        }
    }

    fn required_paths(self) -> &'static [&'static str] {
        match self {
            Self::LinuxX86_64 => &["overexile", "overexile-updater", "overexile-kde-host"],
            Self::WindowsX86_64 => &[
                "overexile.exe",
                "overexile-updater.exe",
                "WebView2Loader.dll",
            ],
            _ => &[
                "Contents/MacOS/overexile",
                "Contents/MacOS/overexile-updater",
                "Contents/Info.plist",
                "Contents/_CodeSignature/CodeResources",
            ],
        }
    }
}
