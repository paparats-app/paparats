//! Non-Windows builds: the real strategies do not exist there.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::{KnownFolder, MsiInfo};
use crate::InstallError;
use crate::authenticode::{AuthenticodeError, SignerInfo};

pub(crate) fn known_folder(_folder: KnownFolder) -> Result<PathBuf, InstallError> {
    Err(InstallError::Unsupported("known folders"))
}

pub(crate) fn verify_trust(_file: &File, _path: &Path) -> Result<SignerInfo, AuthenticodeError> {
    Err(AuthenticodeError::System(
        "Authenticode is only available on Windows".into(),
    ))
}

pub(crate) fn msi_info(_path: &Path) -> Result<MsiInfo, InstallError> {
    Err(InstallError::Unsupported("msi"))
}

pub(crate) fn run_elevated(
    _program: &Path,
    _params: &[u16],
    _dir: Option<&Path>,
    _timeout: Duration,
    _cancel: Option<&std::sync::atomic::AtomicBool>,
) -> Result<i32, InstallError> {
    Err(InstallError::Unsupported("elevation"))
}

pub(crate) fn create_shortcut(
    _link: &Path,
    _target: &Path,
    _dir: &Path,
) -> Result<(), InstallError> {
    Err(InstallError::Unsupported("shortcuts"))
}

pub(crate) fn msix_add(_uri: &str) -> Result<(), InstallError> {
    Err(InstallError::Unsupported("msix"))
}

pub(crate) fn msix_remove(_name: &str, _publisher: &str) -> Result<(), InstallError> {
    Err(InstallError::Unsupported("msix"))
}

pub(crate) fn available_space(_path: &Path) -> Result<u64, InstallError> {
    Ok(u64::MAX)
}

pub(crate) fn is_metered_network() -> bool {
    false
}

pub(crate) fn send_notification(
    _app_id: &str,
    _title: &str,
    _body: &str,
    _sound: bool,
) -> Result<(), InstallError> {
    Ok(())
}

pub(crate) fn pending_file_rename_bytes() -> u32 {
    0
}

pub(crate) fn pick_folder(_initial: Option<&Path>) -> Result<Option<PathBuf>, InstallError> {
    Ok(None)
}

pub(crate) struct ProcessJob;

impl ProcessJob {
    pub(crate) fn create() -> Option<Self> {
        None
    }

    pub(crate) fn assign(&self, _pid: u32) {}

    pub(crate) fn allow_children_to_finish(&self) -> Result<(), InstallError> {
        Ok(())
    }

    pub(crate) fn terminate(&self) {}
}
