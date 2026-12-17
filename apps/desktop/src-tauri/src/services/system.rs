//! SystemService (the parts with a Rust side). The client's own update check runs through
//! tauri-plugin-updater in the UI (`services/tauri/system.ts`).

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use paparats_core::IsoDate;

use super::AppState;
use crate::error::{AppError, AppResult};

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
}
