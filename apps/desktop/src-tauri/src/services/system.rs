//! SystemService (the parts with a Rust side). The client's own update check runs through
//! tauri-plugin-updater in the UI (`services/tauri/system.ts`).

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

use paparats_catalog::CatalogSource;
use paparats_core::{DownloadKind, DownloadRequest, IsoDate, Locale, RuntimeSettings};
use paparats_install::InstallTarget;

use super::AppState;
use crate::error::{AppError, AppResult};
use crate::shell::StoredSettings;

/// Result of a background auto-update pass after a catalog refresh.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct BackgroundUpdateSummary {
    /// Safe updates automatically queued for silent installation.
    pub auto_enqueued: usize,
    /// Updates still waiting for user confirmation (UAC / unsigned / auto off / metered).
    pub pending_manual: usize,
}

/// Maximum tail lines copied from the latest rolling log into a diagnostic report.
const MAX_LOG_LINES: usize = 200;

impl AppState {
    pub fn system_today(&self) -> IsoDate {
        self.today()
    }

    /// Writes a local, redacted diagnostic report (Paparats version, OS/arch, active flags,
    /// installed catalog app versions, and the tail of the latest rolling log) to the diagnostics
    /// folder — never sent anywhere — and returns the saved file's path.
    pub async fn save_diagnostic_report(&self) -> AppResult<String> {
        let paths = self.diagnostics.clone();
        let today = self.today();
        let flags = self.flags;
        let installed = self
            .read_inventory(|inventory| inventory.installed())
            .await
            .unwrap_or_default();
        let out_path = tokio::task::spawn_blocking(move || -> AppResult<PathBuf> {
            let (log_dir, out_dir) = match paths {
                Some(p) => (Some(p.logs), p.diagnostics),
                None => (None, std::env::temp_dir().join("paparats-diagnostics")),
            };
            std::fs::create_dir_all(&out_dir)
                .map_err(|e| AppError::internal_message(&format!("diagnostics folder: {e}")))?;
            let report = build_report(
                &today,
                flags.names(),
                &installed,
                log_dir.as_deref().and_then(read_latest_log_tail).as_deref(),
            );
            let file_name = format!("paparats-diagnostic-{today}.txt");
            let file_path = out_dir.join(file_name);
            std::fs::write(&file_path, report)
                .map_err(|e| AppError::internal_message(&format!("write report: {e}")))?;
            Ok(file_path)
        })
        .await
        .map_err(|_| AppError::internal_message("diagnostic report worker stopped"))??;

        #[cfg(not(test))]
        reveal_in_explorer(&out_path);

        Ok(out_path.display().to_string())
    }

    /// Applies runtime settings (keep downloads, install target, custom portable scan root,
    /// portable preference, HTTP proxy) live without restarting.
    pub fn apply_runtime_settings(&self, settings: &RuntimeSettings) -> AppResult<()> {
        let trimmed = settings.proxy.trim();
        let proxy = (!trimmed.is_empty()).then_some(trimmed);
        if let Some(url) = proxy {
            let parsed =
                url::Url::parse(url).map_err(|_| AppError::invalid("Proxy must be a valid URL"))?;
            if !matches!(parsed.scheme(), "http" | "https" | "socks5" | "socks5h") {
                return Err(AppError::invalid(
                    "Proxy URL must use http://, https:// or socks5://",
                ));
            }
        }
        if let Some(remote) = self.catalog.remote() {
            remote
                .set_proxy(proxy)
                .map_err(|e| AppError::invalid(e.to_string()))?;
        }
        if let Some(http) = &self.http_transfer {
            http.set_proxy(proxy)
                .map_err(|e| AppError::invalid(e.to_string()))?;
        }
        self.engine.set_keep_downloads(settings.keep);
        let target = InstallTarget {
            location: PathBuf::from(&settings.location),
            per_user: settings.per_user,
            desktop_shortcut: settings.shortcuts,
        };
        self.inventory
            .set_extra_portable_root(target.custom_portable_dir().map(Path::to_path_buf));
        self.engine.set_target(target);
        self.prefer_portable
            .store(settings.portable, Ordering::Relaxed);
        Ok(())
    }

    /// Whether Windows currently reports the internet connection as metered.
    pub fn system_is_metered(&self) -> bool {
        paparats_install::is_metered_network()
    }

    /// Opens the native folder picker dialog on the blocking pool.
    pub async fn system_pick_folder(&self, initial: Option<String>) -> AppResult<Option<String>> {
        let start = initial.map(PathBuf::from);
        let picked =
            tokio::task::spawn_blocking(move || paparats_install::pick_folder(start.as_deref()))
                .await
                .map_err(|_| AppError::internal_message("folder picker stopped"))?
                .map_err(|e| AppError::internal_message(&e.to_string()))?;
        Ok(picked.map(|p| p.display().to_string()))
    }

    /// Sends a native Windows toast notification (best effort: never fails the UI flow if toast
    /// hosting is unavailable).
    pub async fn system_notify(&self, title: String, body: String, sound: bool) -> AppResult<()> {
        let result = tokio::task::spawn_blocking(move || {
            paparats_install::send_notification(&title, &body, sound)
        })
        .await;
        if let Ok(Err(e)) = result {
            tracing::debug!(error = %e, "could not display Windows notification");
        }
        Ok(())
    }

    /// Checks installed apps against the refreshed catalog and automatically enqueues safe
    /// silent updates when `stored.auto` is enabled and the network is unmetered (or
    /// `stored.metered` allows it).
    pub async fn run_background_updates(&self, stored: &StoredSettings) -> BackgroundUpdateSummary {
        let Ok(catalog) = self.catalog.catalog() else {
            return BackgroundUpdateSummary::default();
        };
        let Ok(installed) = self.read_inventory(|inv| inv.installed()).await else {
            return BackgroundUpdateSummary::default();
        };
        let metered = !stored.metered && paparats_install::is_metered_network();
        let allow_auto = stored.auto && !metered;
        if stored.auto && metered {
            tracing::info!("skipping background auto-updates on a metered connection");
        }
        let mut to_enqueue = Vec::new();
        let mut pending_manual = 0usize;
        for item in installed {
            let Some(app) = catalog.apps.iter().find(|a| a.id == item.app_id) else {
                continue;
            };
            if !paparats_inventory::is_newer(&app.version, &item.version) {
                continue;
            }
            let safe = self.source_package(&app.id).is_some_and(|pkg| {
                pkg.warnings.is_empty() && pkg.package.is_safe_for_background_update()
            });
            if allow_auto && safe {
                to_enqueue.push(DownloadRequest {
                    app_id: app.id.clone(),
                    version: app.version.clone(),
                    size_mb: app.size_mb,
                    kind: DownloadKind::Update,
                });
            } else {
                pending_manual += 1;
            }
        }
        let auto_enqueued = to_enqueue.len();
        if !to_enqueue.is_empty() {
            tracing::info!(count = auto_enqueued, "enqueuing safe background updates");
            self.enqueue_downloads(to_enqueue);
        }
        BackgroundUpdateSummary {
            auto_enqueued,
            pending_manual,
        }
    }

    /// Dispatches localized native notifications after a background catalog refresh.
    pub async fn notify_background_refresh(
        &self,
        stored: &StoredSettings,
        summary: BackgroundUpdateSummary,
        new_apps: usize,
    ) {
        if stored.notify_ready && summary.pending_manual > 0 {
            let (title, body) = updates_ready_copy(stored.locale, summary.pending_manual);
            let _ = self.system_notify(title, body, stored.n_sound).await;
        }
        if stored.n_new && new_apps > 0 {
            let (title, body) = new_apps_copy(stored.locale, new_apps);
            let _ = self.system_notify(title, body, stored.n_sound).await;
        }
    }
}

fn updates_ready_copy(locale: Locale, count: usize) -> (String, String) {
    match locale {
        Locale::Be => (
            "Даступныя абнаўленні".into(),
            format!("Гатовых да ўсталёўкі праграм: {count}"),
        ),
        Locale::Ru => (
            "Доступны обновления".into(),
            format!("Готово к установке обновлений: {count}"),
        ),
        Locale::En => (
            "Updates ready".into(),
            if count == 1 {
                "1 app update is ready to install.".into()
            } else {
                format!("{count} app updates are ready to install.")
            },
        ),
    }
}

fn new_apps_copy(locale: Locale, count: usize) -> (String, String) {
    match locale {
        Locale::Be => (
            "Новыя праграмы ў каталогу".into(),
            format!("Дададзена праграм у каталог Paparats: {count}"),
        ),
        Locale::Ru => (
            "Новые приложения в каталоге".into(),
            format!("Добавлено приложений в каталог Paparats: {count}"),
        ),
        Locale::En => (
            "New apps in the catalog".into(),
            if count == 1 {
                "1 new app was added to Paparats.".into()
            } else {
                format!("{count} new apps were added to Paparats.")
            },
        ),
    }
}

fn build_report(
    today: &str,
    real_flags: Vec<&'static str>,
    installed: &[paparats_core::InstalledApp],
    log_tail: Option<&str>,
) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "Paparats diagnostic report");
    let _ = writeln!(out, "Date: {today}");
    let _ = writeln!(out, "Version: {}", env!("CARGO_PKG_VERSION"));
    let _ = writeln!(
        out,
        "Platform: {}/{}",
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    let _ = writeln!(
        out,
        "Strategies: {}",
        if real_flags.is_empty() {
            "simulated (demo)".to_owned()
        } else {
            real_flags.join(", ")
        }
    );
    let _ = writeln!(out, "Installed catalog apps: {}", installed.len());
    for app in installed {
        let _ = writeln!(out, "  - {} {}", app.app_id, app.version);
    }
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "--- Recent log (last {MAX_LOG_LINES} lines, redacted) ---"
    );
    match log_tail {
        Some(tail) if !tail.is_empty() => out.push_str(&redact(tail)),
        _ => {
            let _ = writeln!(out, "(no log entries found)");
        }
    }
    out
}

fn read_latest_log_tail(log_dir: &Path) -> Option<String> {
    let mut files: Vec<_> = std::fs::read_dir(log_dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .collect();
    files.sort();
    let latest = files.pop()?;
    let contents = std::fs::read_to_string(latest).ok()?;
    let lines: Vec<&str> = contents.lines().collect();
    let start = lines.len().saturating_sub(MAX_LOG_LINES);
    Some(lines[start..].join("\n") + "\n")
}

/// Removes local user profile paths and user names from log lines before saving a report.
fn redact(text: &str) -> String {
    let mut result = text.to_owned();
    for var in ["USERPROFILE", "HOME"] {
        if let Ok(profile) = std::env::var(var)
            && profile.len() > 3
        {
            result = result.replace(&profile, "[USER]");
        }
    }
    if let Ok(user) = std::env::var("USERNAME")
        && user.len() > 1
    {
        result = result.replace(&format!(r"\Users\{user}\"), r"\Users\[USER]\");
        result = result.replace(&format!("/Users/{user}/"), "/Users/[USER]/");
    }
    result
}

#[cfg(not(test))]
fn reveal_in_explorer(path: &Path) {
    let mut arg = std::ffi::OsString::from("/select,");
    arg.push(path.as_os_str());
    let _ = std::process::Command::new("explorer.exe").arg(arg).spawn();
}

#[cfg(test)]
mod tests {
    use super::super::DiagnosticPaths;
    use super::super::testing::{TODAY, state};

    #[tokio::test]
    async fn today() {
        let (s, _) = state();
        assert_eq!(s.system_today(), TODAY);
    }

    #[test]
    fn system_clock_is_a_valid_date() {
        let today = super::super::system_clock()();
        assert!(paparats_core::dates::parse(&today).is_ok(), "{today}");
    }

    #[tokio::test]
    async fn diagnostic_report_writes_redacted_summary() {
        let dir = tempfile::tempdir().unwrap();
        let logs = dir.path().join("logs");
        let diagnostics = dir.path().join("diagnostics");
        std::fs::create_dir_all(&logs).unwrap();
        let profile = std::env::var("USERPROFILE").unwrap_or_else(|_| r"C:\Users\alice".into());
        std::fs::write(
            logs.join("paparats.2026-09-15.log"),
            format!("INFO started in {profile}\\AppData\\Paparats\nWARN test\n"),
        )
        .unwrap();
        let (s, _) = state();
        let s = s.with_diagnostics(DiagnosticPaths {
            logs,
            diagnostics: diagnostics.clone(),
        });
        let saved = s.save_diagnostic_report().await.unwrap();
        let text = std::fs::read_to_string(&saved).unwrap();
        assert!(text.contains("Paparats diagnostic report"));
        assert!(text.contains(TODAY));
        assert!(text.contains("WARN test"));
        if std::env::var("USERPROFILE").is_ok() {
            assert!(!text.contains(&profile), "profile path must be redacted");
            assert!(text.contains("[USER]"));
        }
    }

    #[tokio::test]
    async fn runtime_settings_validate_proxy_urls() {
        let (s, _) = state();
        let mut settings = paparats_core::RuntimeSettings {
            keep: true,
            per_user: false,
            shortcuts: true,
            location: r"D:\Apps\Paparats".into(),
            portable: true,
            proxy: "http://127.0.0.1:8080".into(),
        };
        assert!(s.apply_runtime_settings(&settings).is_ok());
        settings.proxy = "ftp://127.0.0.1:21".into();
        assert!(s.apply_runtime_settings(&settings).is_err());
        settings.proxy = "not a url".into();
        assert!(s.apply_runtime_settings(&settings).is_err());
        settings.proxy = String::new();
        assert!(s.apply_runtime_settings(&settings).is_ok());
    }
}
