//! Which strategy serves each service: the real inventory, installer and catalog (the default,
//! [`RealFlags::RELEASE`]), the simulated demo world (`--demo`) or, per `PAPARATS_REAL` flag
//! ([`crate::flags`]), any mix including real sign-in.
//! A real strategy that cannot be set up (no pinned catalog key, no Credential Manager) is logged
//! and replaced by its simulated counterpart, so the app always starts; [`Strategies::flags`]
//! then tells what actually runs.

use std::path::PathBuf;
use std::sync::Arc;

use paparats_account::Auth;
use paparats_catalog::{CatalogBackend, CatalogSource, EmbeddedCatalog, rules};
use paparats_core::{InstallStrategy, Package, TrustLevel};
use paparats_download::{
    DownloadError, HttpTransfer, HttpTransferConfig, Job, ProgressFn, SimulatedTransfer, Transfer,
    TransferOutput,
};
use paparats_install::{BoxFuture, Gate, Installer, PackageTrust, SimulatedInstaller, TrustSource};
use paparats_inventory::{Inventory, KnownFolders};
use paparats_storage::Storage;

/// Resolves each package's source channel trust level and checks whether the user explicitly
/// approved an unsigned binary for that exact community package hash and version.
pub struct CatalogTrustSource {
    catalog: CatalogBackend,
    storage: Arc<Storage>,
}

impl CatalogTrustSource {
    pub fn new(catalog: CatalogBackend, storage: Arc<Storage>) -> Self {
        Self { catalog, storage }
    }
}

impl TrustSource for CatalogTrustSource {
    fn trust(&self, package: &Package) -> PackageTrust {
        let Ok(catalog) = self.catalog.catalog() else {
            return PackageTrust::STRICT;
        };
        let Some(app) = catalog.apps.iter().find(|a| a.id == package.app_id) else {
            return PackageTrust::STRICT;
        };
        let Ok(subscriptions) = self.storage.subscriptions() else {
            return PackageTrust::STRICT;
        };
        let Ok(channels) = self.catalog.channels() else {
            return PackageTrust::STRICT;
        };
        let source_id = rules::resolve_source(app, &subscriptions, &channels);
        let channel_trust = channels
            .iter()
            .find(|c| c.id == source_id)
            .map_or(TrustLevel::Official, |c| c.trust);
        let unsigned_accepted = if channel_trust == TrustLevel::Community {
            package.sha256.as_deref().is_some_and(|sha| {
                self.storage
                    .is_unsigned_approved(&package.app_id, &source_id, &package.version, sha)
                    .unwrap_or(false)
            })
        } else {
            false
        };
        PackageTrust {
            channel: channel_trust,
            unsigned_accepted,
            pinned_unsigned: false,
        }
    }
}

use crate::error::AppResult;
use crate::flags::{CatalogEnv, RealFlags};

/// Opens a URL in the user's browser (the OAuth authorization page).
pub trait Browser: Send + Sync + 'static {
    fn open(&self, url: &str) -> Result<(), String>;
}

/// A browser that opens nothing (tests).
#[cfg(test)]
#[derive(Debug, Default, Clone, Copy)]
pub struct NoBrowser;

#[cfg(test)]
impl Browser for NoBrowser {
    fn open(&self, _url: &str) -> Result<(), String> {
        Err("no browser in this environment".into())
    }
}

/// What the app runs on.
pub struct Strategies {
    /// The real strategies actually running (a flag whose strategy failed to start is off).
    pub flags: RealFlags,
    pub catalog: CatalogBackend,
    pub inventory: Arc<dyn Inventory>,
    pub installer: Arc<dyn Installer>,
    pub transfer: Arc<dyn Transfer>,
    /// Live handle to the real HTTP transfer so runtime proxy changes apply without restart.
    pub http_transfer: Option<HttpTransfer>,
    pub auth: Auth,
    pub browser: Arc<dyn Browser>,
    /// Where "Open" looks for an app's Start-menu shortcut: this user's folders with the real
    /// inventory, none in the demo world and in tests.
    pub folders: KnownFolders,
}

impl std::fmt::Debug for Strategies {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Strategies")
            .field("flags", &self.flags)
            .finish_non_exhaustive()
    }
}

/// Where real strategies keep their files.
#[derive(Debug, Clone)]
pub struct RealPaths {
    /// Partial and verified downloads (`app_local_data_dir()/downloads`).
    pub downloads: PathBuf,
}

impl Strategies {
    /// The mock world with the given transfer and installer (tests: faster timings, fixed
    /// randomness). The app builds the same world through [`Strategies::from_flags`] with no flag.
    #[cfg(test)]
    pub fn simulated(
        storage: &Arc<Storage>,
        transfer: Arc<dyn Transfer>,
        installer: Arc<dyn Installer>,
    ) -> AppResult<Self> {
        Ok(Self {
            flags: RealFlags::default(),
            catalog: CatalogBackend::Embedded(Arc::new(EmbeddedCatalog::load()?)),
            inventory: Arc::new(paparats_inventory::StoredInventory::new(Arc::clone(
                storage,
            ))),
            installer,
            transfer,
            http_transfer: None,
            auth: Auth::Simulated,
            browser: Arc::new(NoBrowser),
            folders: KnownFolders::default(),
        })
    }

    /// The strategies `flags` asks for (everything simulated when no flag is set: the demo
    /// world).
    pub fn from_flags(
        flags: RealFlags,
        catalog_env: &CatalogEnv,
        storage: &Arc<Storage>,
        paths: &RealPaths,
        browser: Arc<dyn Browser>,
    ) -> AppResult<Self> {
        let mut running = flags;

        // Downloads use the same proxy rule as the catalog (none for a loopback development CDN).
        let mut use_env_proxy = true;
        let catalog = if flags.catalog {
            let remote = catalog_env.remote_config().and_then(|config| {
                use_env_proxy = config.use_env_proxy;
                paparats_catalog::from_flags(true, Arc::clone(storage), config)
            });
            match remote {
                Ok(backend) => backend,
                Err(e) => {
                    tracing::error!(error = %e, "PAPARATS_REAL=catalog: the remote catalog cannot start; using the embedded catalog");
                    running.catalog = false;
                    CatalogBackend::Embedded(Arc::new(EmbeddedCatalog::load()?))
                }
            }
        } else {
            CatalogBackend::Embedded(Arc::new(EmbeddedCatalog::load()?))
        };

        // The remote catalog may have nothing cached yet: the inventory learns the apps after
        // the first refresh (`Inventory::set_catalog`).
        let apps = catalog.catalog().map(|c| c.apps).unwrap_or_default();
        let inventory = paparats_inventory::from_flags(flags.inventory, Arc::clone(storage), &apps);

        let trust: Arc<dyn TrustSource> = Arc::new(CatalogTrustSource::new(
            catalog.clone(),
            Arc::clone(storage),
        ));
        let installer = match paparats_install::from_flags(flags.install, trust) {
            Ok(installer) => installer,
            Err(e) => {
                tracing::error!(error = %e, "PAPARATS_REAL=install: the installer cannot start; installs stay simulated");
                running.install = false;
                Arc::new(SimulatedInstaller::new())
            }
        };

        let http = match catalog.remote() {
            Some(remote) => match HttpTransfer::new(HttpTransferConfig {
                work_dir: paths.downloads.clone(),
                allowlist: remote.allowlist(),
                use_env_proxy,
            }) {
                Ok(http) => Some(http),
                Err(e) => {
                    tracing::error!(error = %e, "real downloads cannot start; downloads stay simulated");
                    None
                }
            },
            None => None,
        };
        let http_transfer = http.clone();
        let transfer: Arc<dyn Transfer> = Arc::new(RoutedTransfer {
            simulated: Arc::new(SimulatedTransfer::new()),
            http,
        });

        let auth = match paparats_account::from_flags(flags.account, Arc::clone(storage)) {
            Ok(auth) => auth,
            Err(e) => {
                tracing::error!(error = %e, "PAPARATS_REAL=account: real sign-in cannot start; sign-in stays simulated");
                running.account = false;
                Auth::Simulated
            }
        };

        Ok(Self {
            flags: running,
            catalog,
            inventory,
            installer,
            transfer,
            http_transfer,
            auth,
            browser,
            folders: if flags.inventory {
                KnownFolders::from_env()
            } else {
                KnownFolders::default()
            },
        })
    }
}

/// Moves simulated packages with the simulated transfer and packages from a verified manifest
/// (a URL and a real strategy) over HTTP.
pub struct RoutedTransfer {
    pub simulated: Arc<dyn Transfer>,
    /// `None` without the remote catalog: then no job carries a real package.
    pub http: Option<HttpTransfer>,
}

impl RoutedTransfer {
    fn is_real(job: &Job) -> bool {
        job.package.url.is_some() && job.package.strategy != InstallStrategy::Simulated
    }
}

impl Transfer for RoutedTransfer {
    fn run<'a>(
        &'a self,
        job: &'a Job,
        gate: &'a mut Gate,
        progress: ProgressFn<'a>,
    ) -> BoxFuture<'a, Result<TransferOutput, DownloadError>> {
        if !Self::is_real(job) {
            return self.simulated.run(job, gate, progress);
        }
        match &self.http {
            Some(http) => http.run(job, gate, progress),
            None => Box::pin(async {
                Err(DownloadError::Network(
                    "real downloads are not available".into(),
                ))
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use paparats_core::{DownloadKind, DownloadRequest, Package};
    use paparats_install::{GateState, gate};

    use super::*;

    #[derive(Default)]
    struct Counting(AtomicUsize);

    impl Transfer for Counting {
        fn run<'a>(
            &'a self,
            _job: &'a Job,
            _gate: &'a mut Gate,
            _progress: ProgressFn<'a>,
        ) -> BoxFuture<'a, Result<TransferOutput, DownloadError>> {
            self.0.fetch_add(1, Ordering::Relaxed);
            Box::pin(async { Ok(TransferOutput::default()) })
        }
    }

    fn request(app: &str) -> DownloadRequest {
        DownloadRequest {
            app_id: app.into(),
            version: "1.0".into(),
            size_mb: 1.0,
            kind: DownloadKind::Install,
        }
    }

    #[tokio::test]
    async fn simulated_packages_never_touch_the_network() {
        let counting = Arc::new(Counting::default());
        let routed = RoutedTransfer {
            simulated: Arc::clone(&counting) as Arc<dyn Transfer>,
            http: None,
        };
        let (_ctl, mut g) = gate(GateState::OPEN);
        let progress = |_| {};
        routed
            .run(&Job::simulated(request("vlc")), &mut g, &progress)
            .await
            .unwrap();
        assert_eq!(counting.0.load(Ordering::Relaxed), 1);

        // A real package without an HTTP transfer (no remote catalog) fails instead of faking it.
        let real = Job {
            request: request("tool"),
            package: Package {
                url: Some("https://downloads.example.org/tool.zip".into()),
                sha256: Some("ab".repeat(32)),
                strategy: InstallStrategy::PortableZip,
                ..Package::simulated("tool", "1.0", 1.0)
            },
        };
        assert!(matches!(
            routed.run(&real, &mut g, &progress).await,
            Err(DownloadError::Network(_))
        ));
        assert_eq!(counting.0.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn no_flags_is_the_mock_world() {
        let storage = Arc::new(Storage::open_in_memory().unwrap());
        storage.seed_from_fixtures().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let paths = RealPaths {
            downloads: dir.path().join("downloads"),
        };
        let s = Strategies::from_flags(
            RealFlags::default(),
            &CatalogEnv::default(),
            &storage,
            &paths,
            Arc::new(NoBrowser),
        )
        .unwrap();
        assert!(s.flags.is_simulated());
        assert!(!s.catalog.is_remote());
        assert!(!s.auth.is_real());
        assert_eq!(s.inventory.installed().unwrap().len(), 14);
        assert!(!paths.downloads.exists(), "nothing written");
    }

    #[test]
    fn a_catalog_with_bad_keys_falls_back_to_the_embedded_one() {
        let storage = Arc::new(Storage::open_in_memory().unwrap());
        let dir = tempfile::tempdir().unwrap();
        let flags = RealFlags {
            catalog: true,
            ..RealFlags::default()
        };
        let broken = CatalogEnv {
            base_url: None,
            keys: Some("dev:???".into()),
        };
        let s = Strategies::from_flags(
            flags,
            &broken,
            &storage,
            &RealPaths {
                downloads: dir.path().to_path_buf(),
            },
            Arc::new(NoBrowser),
        )
        .unwrap();
        assert!(!s.flags.catalog, "the remote catalog could not start");
        assert!(!s.catalog.is_remote());
        assert_eq!(s.catalog.catalog().unwrap().apps.len(), 32);
    }

    #[test]
    fn the_release_flags_run_the_remote_catalog() {
        let storage = Arc::new(Storage::open_in_memory().unwrap());
        let dir = tempfile::tempdir().unwrap();
        let s = Strategies::from_flags(
            RealFlags::RELEASE,
            &CatalogEnv::default(),
            &storage,
            &RealPaths {
                downloads: dir.path().to_path_buf(),
            },
            Arc::new(NoBrowser),
        )
        .unwrap();
        assert!(s.flags.catalog, "the pinned keys start the remote catalog");
        assert!(s.catalog.is_remote());
        assert!(!s.auth.is_real());
        // No network here: the built-in snapshot, verified with the pinned keys, is the catalog.
        let catalog = s.catalog.catalog().unwrap();
        assert!(catalog.apps.len() >= 50, "{} apps", catalog.apps.len());
        assert!(catalog.apps.iter().all(|app| app.source.is_some()));
        assert!(!s.catalog.platform().unwrap().features.pro);
    }

    #[test]
    fn catalog_trust_source_honours_community_unsigned_approvals_only() {
        let storage = Arc::new(Storage::open_in_memory().unwrap());
        storage.seed_from_fixtures().unwrap();
        let catalog = CatalogBackend::Embedded(Arc::new(EmbeddedCatalog::load().unwrap()));
        let trust_source = CatalogTrustSource::new(catalog, Arc::clone(&storage));
        let hash = "ab".repeat(32);

        // Subscribe to every community channel and pick an app that actually resolves to one
        // (apps also offered by Official/Verified channels stay on those per the source rule).
        let channels = trust_source.catalog.channels().unwrap();
        for ch in channels.iter().filter(|c| c.trust == TrustLevel::Community) {
            storage.subscribe(&ch.id).unwrap();
        }
        let subs = storage.subscriptions().unwrap();
        let (community_app, community_ch_id) = trust_source
            .catalog
            .catalog()
            .unwrap()
            .apps
            .into_iter()
            .find_map(|a| {
                let src = paparats_catalog::rules::resolve_source(&a, &subs, &channels);
                channels
                    .iter()
                    .find(|c| c.id == src && c.trust == TrustLevel::Community)
                    .map(|c| (a, c.id.clone()))
            })
            .unwrap();

        let pkg = Package {
            app_id: community_app.id.clone(),
            version: community_app.version.clone(),
            sha256: Some(hash.clone()),
            ..Package::simulated(&community_app.id, &community_app.version, 1.0)
        };
        assert!(!trust_source.trust(&pkg).allows_unsigned());
        storage
            .approve_unsigned(
                &community_app.id,
                &community_ch_id,
                &community_app.version,
                &hash,
            )
            .unwrap();
        let resolved = trust_source.trust(&pkg);
        assert_eq!(resolved.channel, TrustLevel::Community);
        assert!(resolved.allows_unsigned());

        // Official apps never get the community waiver even if someone inserts an approval row.
        let official_pkg = Package {
            app_id: "obsidian".into(),
            version: "1.8.10".into(),
            sha256: Some(hash.clone()),
            ..Package::simulated("obsidian", "1.8.10", 1.0)
        };
        storage
            .approve_unsigned("obsidian", "paparats", "1.8.10", &hash)
            .unwrap();
        assert!(!trust_source.trust(&official_pkg).allows_unsigned());
    }
}
