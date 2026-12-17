//! Installing downloaded packages. One trait ([`Installer`]) with two implementations:
//! [`SimulatedInstaller`] (no file-system side effects, the prototype's 8-tick "Installing…"
//! hold) and [`StrategyInstaller`] (M7, behind `PAPARATS_REAL=install`), which installs each
//! package with the strategy of its verified manifest ([`paparats_core::InstallStrategy`]):
//!
//! - `Msi` — `msiexec /i <file> /qn /norestart`, per user (`MSIINSTALLPERUSER=1 ALLUSERS=2`) when
//!   the package supports it; an explicit machine-wide install elevates through UAC.
//! - `ExeSilent` — the manifest's silent arguments, verbatim, with a timeout.
//! - `Msix` — `PackageManager.AddPackageAsync` (`ForceTargetApplicationShutdown`).
//! - `PortableZip` — extracted (zip-slip safe) to `%LOCALAPPDATA%\Paparats\apps\<app>\<version>\`
//!   with a Start-menu shortcut.
//!
//! Verify before trusting: the file is checked against the manifest's SHA-256 and held locked
//! against writers until the install ends; EXE/MSI must pass Authenticode
//! ([`verify_authenticode`]) under the [`policy`]. Installers are spawned with explicit argument
//! vectors — never through a shell or a command line built from strings.
//!
//! [`from_flags`] picks the implementation for the app's `PAPARATS_REAL` flags.

mod archive;
mod args;
pub mod authenticode;
mod config;
mod error;
mod exit;
mod gate;
mod msix;
pub mod policy;
mod portable;
mod process;
mod receipt;
mod registered;
mod simulated;
mod strategy;
// The Windows API layer: the crate's only unsafe code, one SAFETY comment per block.
#[allow(unsafe_code)]
mod sys;
mod verify;

use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;

use paparats_core::{InstalledApp, Package};

pub use archive::Limits as ArchiveLimits;
pub use authenticode::{
    AuthenticodeError, SignatureSource, SignerInfo, TrustFailure, verify_authenticode,
};
pub use config::{DEFAULT_PROCESS_TIMEOUT, InstallerConfig};
pub use error::InstallError;
pub use gate::{Cancelled, Gate, GateController, GateState, gate};
pub use policy::{PackageTrust, StrictTrust, TrustSource};
pub use registered::{RegisteredUninstall, UninstallPlan, split_command_line};
pub use simulated::{HOLD_TICKS, SimulatedInstaller, TICK};
pub use strategy::{StrategyInstaller, from_flags};

/// A boxed `Send` future, so the traits stay object-safe without extra crates.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Default placeholder install location from Settings (portable installs use the per-user
/// `%LOCALAPPDATA%\Paparats\apps` folder unless the user explicitly chooses another directory).
pub const DEFAULT_INSTALL_LOCATION: &str = r"C:\Program Files\Paparats";

/// Where and for whom apps are installed (Settings › Downloads / Apps).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallTarget {
    /// Install location for custom portable installs (and installers that accept a target
    /// directory). When equal to [`DEFAULT_INSTALL_LOCATION`] or empty, portable apps use
    /// [`InstallerConfig::apps_dir`].
    pub location: PathBuf,
    /// "Install for current user only" (no elevation). `false` is an explicit machine-wide
    /// install: MSI/EXE installers then run elevated through UAC.
    pub per_user: bool,
    /// "Create desktop shortcuts" (Settings › Apps): adds a `.lnk` on the user's Desktop for
    /// portable apps and cleans it up on uninstall.
    pub desktop_shortcut: bool,
}

impl Default for InstallTarget {
    fn default() -> Self {
        Self {
            location: PathBuf::from(DEFAULT_INSTALL_LOCATION),
            per_user: true,
            desktop_shortcut: false,
        }
    }
}

impl InstallTarget {
    /// Custom folder for portable apps when the user chose a location different from the default
    /// placeholder.
    pub fn custom_portable_dir(&self) -> Option<&Path> {
        let s = self.location.as_os_str();
        if s.is_empty() || self.location == Path::new(DEFAULT_INSTALL_LOCATION) {
            None
        } else {
            Some(&self.location)
        }
    }
}

/// One install to perform.
#[derive(Debug, Clone, Copy)]
pub struct InstallRequest<'a> {
    pub package: &'a Package,
    /// The verified download (`None` for simulated packages).
    pub file: Option<&'a Path>,
    pub target: &'a InstallTarget,
    /// Stamped on the result as `last_used` (the day the app was installed).
    pub date: &'a str,
}

/// Free bytes available to the current user on the volume holding `path`.
pub fn available_disk_space(path: &Path) -> Result<u64, InstallError> {
    sys::available_space(path)
}

/// Returns `true` when Windows reports the active internet connection as metered.
pub fn is_metered_network() -> bool {
    sys::is_metered_network()
}

/// Shows a native Windows toast notification for Paparats. Best effort on platforms or
/// environments without a notification host.
pub fn send_notification(title: &str, body: &str, sound: bool) -> Result<(), InstallError> {
    sys::send_notification("com.paparats.desktop", title, body, sound)
}

/// Opens the native Windows folder picker. Returns `Ok(None)` when cancelled.
pub fn pick_folder(initial: Option<&Path>) -> Result<Option<PathBuf>, InstallError> {
    sys::pick_folder(initial)
}

/// Outcome of a completed installation.
#[derive(Debug, Clone, PartialEq)]
pub struct InstallOutcome {
    pub app: InstalledApp,
    /// `true` when the installer succeeded with exit code 3010 or 1641 (Windows restart finishes
    /// the update).
    pub restart_required: bool,
}

impl InstallOutcome {
    pub fn ok(app: InstalledApp) -> Self {
        Self {
            app,
            restart_required: false,
        }
    }
}

/// Installs and removes apps.
pub trait Installer: Send + Sync + 'static {
    /// Installs `request.package`. Long steps wait while `gate` is closed and stop with
    /// [`InstallError::Cancelled`] once it is cancelled.
    fn install<'a>(
        &'a self,
        request: InstallRequest<'a>,
        gate: &'a mut Gate,
    ) -> BoxFuture<'a, Result<InstallOutcome, InstallError>>;

    /// Removes an installed app from this PC.
    fn uninstall<'a>(&'a self, app: &'a InstalledApp) -> BoxFuture<'a, Result<(), InstallError>>;

    /// Uninstalls an app through the entry Windows keeps for it (an EXE installer's own
    /// uninstaller, or an app installed outside Paparats), silently where the uninstaller's kind
    /// is known; then forgets any receipt of `app_id`. The simulated installer cannot.
    fn uninstall_registered<'a>(
        &'a self,
        _app_id: &'a str,
        _entry: &'a RegisteredUninstall,
    ) -> BoxFuture<'a, Result<(), InstallError>> {
        Box::pin(async { Err(InstallError::Unsupported("registered uninstall")) })
    }

    /// What starts an app Paparats installed itself: the Start-menu shortcut of a portable app.
    /// `None` when there is nothing of its own to start (an installer's app: the inventory knows
    /// its program from Windows).
    fn shortcut(&self, _app_id: &str) -> Option<std::path::PathBuf> {
        None
    }
}
