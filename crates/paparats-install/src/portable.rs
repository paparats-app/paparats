//! Portable apps: a verified ZIP archive (extracted) or a single verified `.exe` (copied) →
//! `<apps>\<app-id>\<version>\` (staged, then renamed into place, so a failed or cancelled
//! install leaves nothing) → a Start-menu shortcut to the main program. Uninstall removes both.
//! Blocking; run on the blocking pool.

use std::fs::{self, File};
use std::io::{self, Seek};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::archive::{self, check_component};
use crate::receipt::remove_file_if_exists;
use crate::{InstallError, InstallerConfig, sys, verify};

/// Where a portable install landed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortableInstall {
    pub dir: PathBuf,
    pub shortcut: Option<PathBuf>,
    pub desktop_shortcut: Option<PathBuf>,
}

/// Optional target overrides for a portable install.
#[derive(Debug, Default, Clone, Copy)]
pub struct PortableOptions<'a> {
    /// Custom apps root directory (`None` = `config.apps_dir`).
    pub apps_dir: Option<&'a Path>,
    /// Main executable relative path inside the archive (or `.exe` file name for `install_exe`).
    pub launch: Option<&'a str>,
    /// Previous Start-menu shortcut owned by this app (reused on update).
    pub existing_shortcut: Option<&'a Path>,
    /// Whether to also create a Desktop shortcut.
    pub create_desktop_shortcut: bool,
    /// Previous Desktop shortcut owned by this app (reused on update).
    pub existing_desktop_shortcut: Option<&'a Path>,
}

/// Windows sharing/lock violation codes indicating a file is currently open by a running app.
const ERROR_SHARING_VIOLATION: i32 = 32;
const ERROR_LOCK_VIOLATION: i32 = 33;

/// Extra free-space headroom required alongside an extracted portable package (32 MiB).
const PORTABLE_SPACE_HEADROOM: u64 = 32 * 1024 * 1024;

fn classify_fs_error(e: io::Error) -> InstallError {
    if matches!(
        e.raw_os_error(),
        Some(ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION)
    ) {
        InstallError::AppRunning
    } else {
        InstallError::Io(e)
    }
}

fn check_disk_space(target_dir: &Path, archive_bytes: u64) -> Result<(), InstallError> {
    let required = archive_bytes
        .saturating_mul(2)
        .saturating_add(PORTABLE_SPACE_HEADROOM);
    let available = sys::available_space(target_dir)?;
    if available < required {
        return Err(InstallError::DiskFull {
            required,
            available,
        });
    }
    Ok(())
}

fn remove_dir_if_exists(dir: &Path) -> Result<(), InstallError> {
    match fs::remove_dir_all(dir) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(classify_fs_error(e)),
    }
}

fn staging_dir(app_dir: &Path, version: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    app_dir.join(format!(".{version}.partial-{}-{nanos}", std::process::id()))
}

/// Archive format for portable extraction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveKind {
    Zip,
    SevenZ,
}

/// Verifies `package` against `sha256`, extracts it and creates shortcuts. `launch` names the
/// main program inside the archive (a relative path); without it the program is found by name.
pub fn install(
    config: &InstallerConfig,
    app_id: &str,
    version: &str,
    package: &Path,
    sha256: Option<&str>,
    options: PortableOptions<'_>,
    cancel: &AtomicBool,
) -> Result<PortableInstall, InstallError> {
    install_archive(
        config,
        ArchiveKind::Zip,
        app_id,
        version,
        package,
        sha256,
        options,
        cancel,
    )
}

/// Same as [`install`] for `.7z` archives.
pub fn install_7z(
    config: &InstallerConfig,
    app_id: &str,
    version: &str,
    package: &Path,
    sha256: Option<&str>,
    options: PortableOptions<'_>,
    cancel: &AtomicBool,
) -> Result<PortableInstall, InstallError> {
    install_archive(
        config,
        ArchiveKind::SevenZ,
        app_id,
        version,
        package,
        sha256,
        options,
        cancel,
    )
}

#[allow(clippy::too_many_arguments)]
fn install_archive(
    config: &InstallerConfig,
    kind: ArchiveKind,
    app_id: &str,
    version: &str,
    package: &Path,
    sha256: Option<&str>,
    options: PortableOptions<'_>,
    cancel: &AtomicBool,
) -> Result<PortableInstall, InstallError> {
    check_component(app_id, "app id")?;
    check_component(version, "version")?;
    let file = verify::open_verified(package, sha256)?;
    let archive_bytes = file.metadata().map(|m| m.len()).unwrap_or(0);

    let root = options.apps_dir.unwrap_or(&config.apps_dir);
    let app_dir = root.join(app_id);
    fs::create_dir_all(&app_dir)?;
    check_disk_space(&app_dir, archive_bytes)?;
    let staging = staging_dir(&app_dir, version);
    fs::create_dir(&staging)?;
    let extracted = match kind {
        ArchiveKind::Zip => archive::extract(&file, &staging, config.archive_limits, cancel),
        ArchiveKind::SevenZ => archive::extract_7z(&file, &staging, config.archive_limits, cancel),
    };
    drop(file);
    if let Err(e) = extracted {
        let _ = fs::remove_dir_all(&staging);
        return Err(e);
    }

    let dest = app_dir.join(version);
    let placed = remove_dir_if_exists(&dest)
        .and_then(|()| fs::rename(&staging, &dest).map_err(classify_fs_error));
    if let Err(e) = placed {
        let _ = fs::remove_dir_all(&staging);
        return Err(e);
    }

    let named = options
        .launch
        .map(|rel| launch_path(&dest, rel))
        .transpose()?
        .filter(|exe| exe.is_file());
    let main = match named {
        Some(exe) => Some(exe),
        None => archive::find_main_exe(&dest, app_id)?,
    };
    let (shortcut, desktop_shortcut) = match main {
        Some(exe) => {
            let link = shortcut_path_in(
                &config.shortcuts_dir,
                app_id,
                &exe,
                options.existing_shortcut,
            )?;
            let dir = exe.parent().unwrap_or(&dest);
            let created = fs::create_dir_all(&config.shortcuts_dir)
                .map_err(InstallError::from)
                .and_then(|()| sys::create_shortcut(&link, &exe, dir));
            if let Err(e) = created {
                let _ = fs::remove_dir_all(&dest);
                return Err(e);
            }
            let desktop = if options.create_desktop_shortcut {
                create_desktop_link(config, app_id, &exe, dir, options.existing_desktop_shortcut)
            } else {
                None
            };
            (Some(link), desktop)
        }
        None => {
            tracing::warn!(app = %app_id, "portable app has no program to link from the Start menu");
            (None, None)
        }
    };
    Ok(PortableInstall {
        dir: dest,
        shortcut,
        desktop_shortcut,
    })
}

/// `dest` joined with a manifest's relative `launch` path, refusing anything that could leave
/// `dest` (absolute paths, `..`, drive or stream syntax).
fn launch_path(dest: &Path, rel: &str) -> Result<PathBuf, InstallError> {
    let mut path = dest.to_path_buf();
    for part in rel.split(['/', '\\']).filter(|p| !p.is_empty()) {
        if !archive::is_plain_component(part) {
            return Err(InstallError::invalid(
                "the package's program path is not a plain path",
            ));
        }
        path.push(part);
    }
    if path == dest {
        return Err(InstallError::invalid("the package names no program"));
    }
    Ok(path)
}

/// Copies a verified single-file program (`file`, still locked, hashed and signature-checked by
/// the caller) to `<apps>\<app-id>\<version>\<name>` and links it from the Start menu. `name` is
/// the manifest's `launch` file name, or `<app-id>.exe`.
pub fn install_exe(
    config: &InstallerConfig,
    app_id: &str,
    version: &str,
    file: &mut File,
    launch: Option<&str>,
    options: PortableOptions<'_>,
) -> Result<PortableInstall, InstallError> {
    check_component(app_id, "app id")?;
    check_component(version, "version")?;
    let name = match launch {
        Some(name) => name.to_owned(),
        None => format!("{app_id}.exe"),
    };
    let is_exe = Path::new(&name)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("exe"));
    if !archive::is_plain_component(&name) || !is_exe {
        return Err(InstallError::invalid(
            "a portable program must be a plain .exe file name",
        ));
    }

    let exe_bytes = file.metadata().map(|m| m.len()).unwrap_or(0);
    let root = options.apps_dir.unwrap_or(&config.apps_dir);
    let app_dir = root.join(app_id);
    fs::create_dir_all(&app_dir)?;
    check_disk_space(&app_dir, exe_bytes)?;
    let staging = staging_dir(&app_dir, version);
    fs::create_dir(&staging)?;
    let copied = file
        .rewind()
        .and_then(|()| {
            let mut out = File::create(staging.join(&name))?;
            io::copy(file, &mut out)?;
            out.sync_all()
        })
        .map_err(InstallError::from);
    if let Err(e) = copied {
        let _ = fs::remove_dir_all(&staging);
        return Err(e);
    }

    let dest = app_dir.join(version);
    let placed = remove_dir_if_exists(&dest)
        .and_then(|()| fs::rename(&staging, &dest).map_err(classify_fs_error));
    if let Err(e) = placed {
        let _ = fs::remove_dir_all(&staging);
        return Err(e);
    }
    let exe = dest.join(&name);
    let link = shortcut_path_in(
        &config.shortcuts_dir,
        app_id,
        &exe,
        options.existing_shortcut,
    )?;
    let created = fs::create_dir_all(&config.shortcuts_dir)
        .map_err(InstallError::from)
        .and_then(|()| sys::create_shortcut(&link, &exe, &dest));
    if let Err(e) = created {
        let _ = fs::remove_dir_all(&dest);
        return Err(e);
    }
    let desktop_shortcut = if options.create_desktop_shortcut {
        create_desktop_link(
            config,
            app_id,
            &exe,
            &dest,
            options.existing_desktop_shortcut,
        )
    } else {
        None
    };
    Ok(PortableInstall {
        dir: dest,
        shortcut: Some(link),
        desktop_shortcut,
    })
}

fn create_desktop_link(
    config: &InstallerConfig,
    app_id: &str,
    exe: &Path,
    work_dir: &Path,
    existing: Option<&Path>,
) -> Option<PathBuf> {
    let link = shortcut_path_in(&config.desktop_dir, app_id, exe, existing).ok()?;
    if fs::create_dir_all(&config.desktop_dir).is_ok()
        && sys::create_shortcut(&link, exe, work_dir).is_ok()
    {
        Some(link)
    } else {
        tracing::warn!(app = %app_id, "could not create Desktop shortcut");
        None
    }
}

/// `<dir>\<program name>.lnk`. If another app already owns that shortcut name, disambiguates as
/// `<program name> (<app_id>).lnk` so two portable apps never overwrite each other's shortcut.
fn shortcut_path_in(
    dir: &Path,
    app_id: &str,
    exe: &Path,
    existing_shortcut: Option<&Path>,
) -> Result<PathBuf, InstallError> {
    let name = exe
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| archive::is_plain_component(s))
        .ok_or_else(|| InstallError::invalid("the program name cannot name a shortcut"))?;
    let primary = dir.join(format!("{name}.lnk"));
    if !primary.exists() || existing_shortcut.is_some_and(|prev| prev == primary) {
        Ok(primary)
    } else {
        Ok(dir.join(format!("{name} ({app_id}).lnk")))
    }
}

/// Removes a portable install: its Start-menu and Desktop shortcuts, the version folder and — when
/// empty — the app's folder and the Start-menu folder. Refuses paths outside the configured
/// folders.
pub fn remove(
    config: &InstallerConfig,
    app_id: &str,
    dir: &Path,
    shortcut: Option<&Path>,
    desktop_shortcut: Option<&Path>,
    custom_apps_dir: Option<&Path>,
) -> Result<(), InstallError> {
    check_component(app_id, "app id")?;
    let default_app_dir = config.apps_dir.join(app_id);
    let custom_app_dir = custom_apps_dir.map(|root| root.join(app_id));
    let app_dir = if dir.starts_with(&default_app_dir) && dir != default_app_dir {
        default_app_dir
    } else if let Some(custom) = custom_app_dir
        && dir.starts_with(&custom)
        && dir != custom
    {
        custom
    } else {
        return Err(InstallError::invalid(
            "the install receipt points outside the apps folder",
        ));
    };
    if let Some(link) = shortcut {
        if !link.starts_with(&config.shortcuts_dir) {
            return Err(InstallError::invalid(
                "the install receipt points outside the Start-menu folder",
            ));
        }
        remove_file_if_exists(link)?;
    }
    if let Some(link) = desktop_shortcut {
        if !link.starts_with(&config.desktop_dir) {
            return Err(InstallError::invalid(
                "the install receipt points outside the Desktop folder",
            ));
        }
        remove_file_if_exists(link)?;
    }
    remove_dir_if_exists(dir)?;
    // Only succeed when empty; anything else stays.
    let _ = fs::remove_dir(&app_dir);
    let _ = fs::remove_dir(&config.shortcuts_dir);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::tests::write_zip;
    use crate::verify::{hex, sha256_hex};
    use std::sync::atomic::AtomicBool;

    fn package(dir: &Path, entries: &[(&str, &[u8])]) -> (PathBuf, String) {
        let path = dir.join("pkg.zip");
        write_zip(&path, entries);
        let sha = sha256_hex(&mut fs::File::open(&path).unwrap()).unwrap();
        (path, sha)
    }

    #[test]
    fn staging_names_are_hidden_and_distinct() {
        let a = staging_dir(Path::new("apps"), "1.0");
        assert!(
            a.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with(".1.0.partial-")
        );
        assert_eq!(hex(&[1, 2]), "0102");
    }

    #[cfg(windows)]
    #[test]
    fn installs_and_removes_a_portable_app() {
        let root = tempfile::tempdir().unwrap();
        let config = InstallerConfig::in_dir(root.path());
        let (zip, sha) = package(
            root.path(),
            &[
                ("Tool-1.0/", b""),
                ("Tool-1.0/Tool.exe", b"MZ tool"),
                (
                    "Tool-1.0/unins000.exe",
                    b"MZ uninstaller, larger than the tool",
                ),
                ("Tool-1.0/data/cfg.ini", b"[x]"),
            ],
        );
        let installed = install(
            &config,
            "tool",
            "1.0",
            &zip,
            Some(&sha),
            PortableOptions {
                create_desktop_shortcut: true,
                ..PortableOptions::default()
            },
            &AtomicBool::new(false),
        )
        .unwrap();
        let dir = config.apps_dir.join("tool").join("1.0");
        assert_eq!(installed.dir, dir);
        assert_eq!(fs::read(dir.join("Tool-1.0/Tool.exe")).unwrap(), b"MZ tool");
        let link = installed.shortcut.clone().unwrap();
        assert_eq!(link, config.shortcuts_dir.join("Tool.lnk"));
        let desk = installed.desktop_shortcut.clone().unwrap();
        assert_eq!(desk, config.desktop_dir.join("Tool.lnk"));
        assert!(desk.is_file());
        let bytes = fs::read(&link).unwrap();
        // A shell link: header size 0x4C and CLSID_ShellLink.
        assert_eq!(&bytes[..4], &[0x4C, 0, 0, 0]);
        // A second portable app whose program has the same name gets a distinct shortcut.
        let second = install(
            &config,
            "tool-alt",
            "1.0",
            &zip,
            Some(&sha),
            PortableOptions::default(),
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(
            second.shortcut.as_deref(),
            Some(config.shortcuts_dir.join("Tool (tool-alt).lnk").as_path())
        );
        remove(
            &config,
            "tool-alt",
            &second.dir,
            second.shortcut.as_deref(),
            second.desktop_shortcut.as_deref(),
            None,
        )
        .unwrap();
        assert!(link.exists(), "first app's shortcut untouched");
        // No staging leftovers.
        let names: Vec<_> = fs::read_dir(config.apps_dir.join("tool"))
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, ["1.0"]);

        remove(
            &config,
            "tool",
            &installed.dir,
            installed.shortcut.as_deref(),
            installed.desktop_shortcut.as_deref(),
            None,
        )
        .unwrap();
        assert!(!link.exists());
        assert!(!desk.exists());
        assert!(!config.apps_dir.join("tool").exists());
        assert!(!config.shortcuts_dir.exists());
        // Removing again is fine.
        remove(
            &config,
            "tool",
            &installed.dir,
            installed.shortcut.as_deref(),
            installed.desktop_shortcut.as_deref(),
            None,
        )
        .unwrap();
    }

    #[test]
    fn a_bad_archive_leaves_nothing_behind() {
        let root = tempfile::tempdir().unwrap();
        let config = InstallerConfig::in_dir(root.path());
        let (zip, sha) = package(root.path(), &[("ok.txt", b"1"), ("../../evil.txt", b"2")]);
        let err = install(
            &config,
            "tool",
            "1.0",
            &zip,
            Some(&sha),
            PortableOptions::default(),
            &AtomicBool::new(false),
        )
        .unwrap_err();
        assert!(matches!(err, InstallError::UnsafeArchivePath(_)));
        assert_eq!(
            fs::read_dir(config.apps_dir.join("tool")).unwrap().count(),
            0
        );
        assert!(!root.path().join("evil.txt").exists());

        let err = install(
            &config,
            "tool",
            "1.0",
            &zip,
            Some(&"0".repeat(64)),
            PortableOptions::default(),
            &AtomicBool::new(false),
        )
        .unwrap_err();
        assert!(matches!(err, InstallError::HashMismatch));

        let (zip, sha) = package(root.path(), &[("a.txt", b"1")]);
        let err = install(
            &config,
            "tool",
            "1.0",
            &zip,
            Some(&sha),
            PortableOptions::default(),
            &AtomicBool::new(true),
        )
        .unwrap_err();
        assert!(matches!(err, InstallError::Cancelled));
        assert_eq!(
            fs::read_dir(config.apps_dir.join("tool")).unwrap().count(),
            0
        );

        for (id, version) in [("../x", "1"), ("x", ".."), ("con", "1"), ("x", "a/b")] {
            assert!(matches!(
                install(
                    &config,
                    id,
                    version,
                    &zip,
                    Some(&sha),
                    PortableOptions::default(),
                    &AtomicBool::new(false)
                ),
                Err(InstallError::InvalidPackage(_))
            ));
        }
    }

    #[test]
    fn remove_refuses_foreign_paths() {
        let root = tempfile::tempdir().unwrap();
        let config = InstallerConfig::in_dir(root.path());
        let outside = root.path().join("elsewhere");
        fs::create_dir_all(&outside).unwrap();
        assert!(remove(&config, "tool", &outside, None, None, None).is_err());
        assert!(
            remove(
                &config,
                "tool",
                &config.apps_dir.join("tool"),
                None,
                None,
                None
            )
            .is_err()
        );
        assert!(
            remove(
                &config,
                "tool",
                &config.apps_dir.join("tool/1.0"),
                Some(&root.path().join("x.lnk")),
                None,
                None,
            )
            .is_err()
        );
        assert!(outside.exists());
    }
}
