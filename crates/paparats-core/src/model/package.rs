//! Installable packages: what a (signed) channel manifest declares for one release of an app, and
//! how the installer should run it. Used by the download and install crates; the UI only sees it
//! on [`UpdateManifest::package`](super::catalog::UpdateManifest::package) and never acts on it.

use serde::{Deserialize, Serialize};
use specta::Type;

use super::catalog::AppId;

/// How a downloaded package is installed. The real strategies run with `PAPARATS_REAL=install`
/// (M7); `Simulated` drives the mock world and tests with the prototype's timings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum InstallStrategy {
    /// `msiexec /i <file> /qn` (arguments passed as a vector, never through a shell).
    Msi,
    /// Inno/NSIS/other installer with silent arguments taken verbatim from the manifest.
    ExeSilent { args: Vec<String> },
    /// MSIX via `Windows.Management.Deployment.PackageManager`.
    Msix,
    /// Extract a ZIP archive to the per-user apps directory and create a shortcut.
    PortableZip,
    /// Extract a 7z archive to the per-user apps directory and create a shortcut.
    Portable7z,
    /// A program that is a single `.exe`: copied to the per-user apps directory, with a
    /// Start-menu shortcut. Signature-checked like an installer.
    PortableExe,
    /// No file-system side effects: holds in "installing" for a few ticks, then succeeds.
    Simulated,
}

/// An alternative build of the same release (e.g. ARM64 or portable variant alongside the
/// primary x64 installer).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PackageVariant {
    pub url: String,
    pub sha256: String,
    #[specta(type = crate::Num)]
    pub size_bytes: u64,
    pub strategy: InstallStrategy,
    pub signer: Option<String>,
    #[serde(default)]
    pub unsigned: bool,
    #[serde(default)]
    pub machine_wide: bool,
    #[serde(default)]
    pub launch: Option<String>,
    /// Target CPU architecture (`"x64"` or `"arm64"`); `None` matches any Windows architecture.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arch: Option<String>,
}

/// One release of an app as the queue downloads and installs it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Package {
    pub app_id: AppId,
    pub version: String,
    /// Download URL from the verified manifest; `None` for simulated packages.
    pub url: Option<String>,
    /// Lower-case hex SHA-256 of the file, from the verified manifest.
    pub sha256: Option<String>,
    /// Exact file size in bytes (0 = unknown).
    #[specta(type = crate::Num)]
    pub size_bytes: u64,
    pub strategy: InstallStrategy,
    /// Expected Authenticode signer of an EXE/MSI package, from the verified manifest: the
    /// certificate's common name (`Microsoft Corporation`) or its full subject
    /// (`CN=…, O=…, C=…`), compared case-insensitively. `None` (null or absent) = any valid
    /// signature.
    pub signer: Option<String>,
    /// The author does not sign this file. An EXE/MSI from the official catalog may still run:
    /// the signed catalog pins its SHA-256, and the UI says the installer is unsigned. Absent =
    /// `false`.
    #[serde(default)]
    pub unsigned: bool,
    /// The installer writes for all users (Program Files, HKLM): it runs elevated and Windows asks
    /// for administrator rights. Absent = `false` (per-user).
    #[serde(default)]
    pub machine_wide: bool,
    /// The program to start, relative to where the package lands: the file a portable package
    /// copies or links from the Start menu, and the first guess for "Open". `None` = found by name.
    #[serde(default)]
    pub launch: Option<String>,
    /// Target CPU architecture of the primary package (`"x64"` or `"arm64"`); `None` = any/x64.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arch: Option<String>,
    /// Alternative builds (portable build, ARM64 build) for this same app release.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub variants: Vec<PackageVariant>,
}

impl InstallStrategy {
    /// Whether this strategy extracts/copies into the per-user portable folder (no installer).
    pub fn is_portable(&self) -> bool {
        matches!(
            self,
            Self::PortableZip | Self::Portable7z | Self::PortableExe
        )
    }
}

impl Package {
    /// Whether this package is safe to install silently in the background without prompting for
    /// elevation or running unverified unsigned installers.
    pub fn is_safe_for_background_update(&self) -> bool {
        if self.machine_wide || self.url.is_none() || self.sha256.is_none() {
            return false;
        }
        match self.strategy {
            InstallStrategy::Simulated => false,
            InstallStrategy::PortableZip | InstallStrategy::Portable7z | InstallStrategy::Msix => {
                true
            }
            InstallStrategy::Msi
            | InstallStrategy::ExeSilent { .. }
            | InstallStrategy::PortableExe => !self.unsigned && self.signer.is_some(),
        }
    }

    /// Selects the best matching build for `host_arch` (`"x64"` or `"arm64"`) and the user's
    /// "Prefer portable builds" preference.
    pub fn select_for(&self, host_arch: &str, prefer_portable: bool) -> Self {
        if self.variants.is_empty() {
            return self.clone();
        }
        let mut best_score = variant_score(
            self.arch.as_deref(),
            self.strategy.is_portable(),
            host_arch,
            prefer_portable,
        );
        let mut chosen: Option<&PackageVariant> = None;
        for variant in &self.variants {
            let score = variant_score(
                variant.arch.as_deref(),
                variant.strategy.is_portable(),
                host_arch,
                prefer_portable,
            );
            if score > best_score {
                best_score = score;
                chosen = Some(variant);
            }
        }
        match chosen {
            Some(v) => Self {
                app_id: self.app_id.clone(),
                version: self.version.clone(),
                url: Some(v.url.clone()),
                sha256: Some(v.sha256.clone()),
                size_bytes: v.size_bytes,
                strategy: v.strategy.clone(),
                signer: v.signer.clone(),
                unsigned: v.unsigned,
                machine_wide: v.machine_wide,
                launch: v.launch.clone().or_else(|| self.launch.clone()),
                arch: v.arch.clone(),
                variants: Vec::new(),
            },
            None => self.clone(),
        }
    }

    /// A package with no file behind it (mock world, tests).
    pub fn simulated(app_id: impl Into<AppId>, version: impl Into<String>, size_mb: f64) -> Self {
        Self {
            app_id: app_id.into(),
            version: version.into(),
            url: None,
            sha256: None,
            size_bytes: mb_to_bytes(size_mb),
            strategy: InstallStrategy::Simulated,
            signer: None,
            unsigned: false,
            machine_wide: false,
            launch: None,
            arch: None,
            variants: Vec::new(),
        }
    }
}

fn variant_score(
    pkg_arch: Option<&str>,
    is_portable: bool,
    host_arch: &str,
    prefer_portable: bool,
) -> i32 {
    let arch_score = match pkg_arch {
        Some(a) if a.eq_ignore_ascii_case(host_arch) => 4,
        None => 2,
        Some(a) if a.eq_ignore_ascii_case("x64") && host_arch.eq_ignore_ascii_case("arm64") => 1,
        Some(_) => -10,
    };
    let portable_score = if prefer_portable && is_portable {
        2
    } else if !prefer_portable && !is_portable {
        1
    } else {
        0
    };
    arch_score + portable_score
}

/// Megabytes as shown in the catalog (MiB) → bytes. Negative or non-finite sizes count as 0.
pub fn mb_to_bytes(mb: f64) -> u64 {
    if mb.is_finite() && mb > 0.0 {
        // Catalog sizes are small (≤ a few GB), far below u64/f64 precision limits; `as`
        // saturates on overflow.
        (mb * 1_048_576.0).round() as u64
    } else {
        0
    }
}

/// Bytes → megabytes (MiB), the unit of every size in the UI.
pub fn bytes_to_mb(bytes: u64) -> f64 {
    bytes as f64 / 1_048_576.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strategy_wire_shape() {
        let s = InstallStrategy::ExeSilent {
            args: vec!["/S".into()],
        };
        let json = serde_json::to_value(&s).unwrap();
        assert_eq!(
            json,
            serde_json::json!({"kind": "exeSilent", "args": ["/S"]})
        );
        let back: InstallStrategy = serde_json::from_value(json).unwrap();
        assert_eq!(back, s);
        assert_eq!(
            serde_json::to_value(InstallStrategy::PortableZip).unwrap(),
            serde_json::json!({"kind": "portableZip"})
        );
    }

    #[test]
    fn package_wire_shape_is_symmetric() {
        let mut p = Package::simulated("shell", "1.9.15", 3.2);
        let json = serde_json::to_value(&p).unwrap();
        assert_eq!(json["signer"], serde_json::Value::Null);
        assert_eq!(serde_json::from_value::<Package>(json.clone()).unwrap(), p);
        // Manifests written before the field existed still parse.
        let mut older = json;
        older.as_object_mut().unwrap().remove("signer");
        assert_eq!(serde_json::from_value::<Package>(older).unwrap(), p);

        p.strategy = InstallStrategy::Msi;
        p.sha256 = Some("ab".repeat(32));
        p.signer = Some("Kvetka Ltd".into());
        let json = serde_json::to_value(&p).unwrap();
        assert_eq!(json["signer"], "Kvetka Ltd");
        assert_eq!(json["strategy"], serde_json::json!({"kind": "msi"}));
        assert_eq!(serde_json::from_value::<Package>(json).unwrap(), p);
    }

    #[test]
    fn simulated_package_sizes() {
        let p = Package::simulated("vlc", "3.0.21", 41.0);
        assert_eq!(p.size_bytes, 41 * 1_048_576);
        assert!((bytes_to_mb(p.size_bytes) - 41.0).abs() < f64::EPSILON);
        assert_eq!(mb_to_bytes(-1.0), 0);
        assert_eq!(mb_to_bytes(f64::NAN), 0);
    }
}
