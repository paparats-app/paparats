# Security Policy

Paparats installs software on Windows machines, so security is a first-class invariant of the
project rather than a feature.

## Supported Versions

| Version | Supported |
| --- | --- |
| `1.0.x` | Yes |
| `< 1.0.0` | No — please update to the latest release |

## Reporting a Vulnerability

**Please do not open a public GitHub issue for security vulnerabilities.**

Report vulnerabilities privately through GitHub Security Advisories:

- <https://github.com/paparats-app/paparats/security/advisories/new>

Include, where possible:

- The affected Paparats version and Windows build (`winver`).
- Reproduction steps or a minimal proof of concept.
- Which trust boundary is affected (manifest verification, download allowlist, installer execution,
  IPC capability, deep links, or third-party channels).

### Response Targets

- **Acknowledgement:** within 72 hours.
- **Triage & severity assessment:** within 7 days.
- **Fix & coordinated disclosure:** critical issues (remote code execution, signature bypass,
  allowlist escape) are prioritized for an immediate patch release; medium/low issues ship in the
  next maintenance release.

## Security Model

Paparats enforces **verify before trusting** at every stage:

1. **Signed catalog manifests.** Official manifests (`channels.json`, `catalog.json`,
   `platform.json`, `official.json`) are wrapped in Ed25519 `ManifestEnvelope`s verified against
   compiled-in pinned keys (`crates/paparats-catalog/src/remote/mod.rs`), with rollback protection
   (`generated` date must not move backwards).
2. **Strict network allowlist.** Only first-party hosts (`crates/paparats-core/src/hosts.rs`),
   verified channel manifest hosts, and explicitly followed channel download hosts are contacted.
   Redirects are checked hop by hop. Plain HTTP is refused except on loopback in tests/dev.
3. **Hash + Authenticode before execution.** Downloaded binaries are opened with read-only sharing
   (preventing TOCTOU modification), verified against the manifest's SHA-256, and verified via
   Windows `WinVerifyTrust` (embedded or catalog Authenticode signatures, full chain revocation).
   Signers pinned by the catalog must match. Unsigned binaries are rejected unless explicitly pinned
   by the official catalog or explicitly confirmed per version/hash by the user for a community
   channel.
4. **No shell execution & process isolation.** Installers and uninstallers are spawned with
   explicit argument vectors (`CreateProcessW` / `ShellExecuteExW`), never through `cmd.exe` or
   PowerShell, and wrapped in Windows Job Objects (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`) to prevent
   orphaned child processes on timeout or cancellation.
5. **Archive safety.** Portable `.zip` and `.7z` extractors validate every path against zip-slip,
   drive prefixes, NTFS streams, reserved device names, symlinks, encrypted entries, and entry/size
   limits before writing a single byte.
6. **Least-privilege UI & zero telemetry.** Tauri capabilities grant explicit per-command
   permissions only (`apps/desktop/src-tauri/capabilities/default.json`), CSP restricts script and
   image origins, and Paparats collects no telemetry or personal data (see [PRIVACY.md](PRIVACY.md)).
