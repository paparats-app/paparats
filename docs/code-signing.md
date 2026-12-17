# Windows Code Signing Guide

To eliminate Windows Defender SmartScreen warnings for end users, release binaries (`Paparats.exe`,
the NSIS installer, and its uninstaller) must be signed with an Authenticode certificate.

Paparats' build hook (`apps/desktop/src-tauri/scripts/sign-windows.mjs`) is invoked automatically
by `pnpm tauri build` for every binary (`tauri.conf.json › bundle.windows.signCommand`).

---

## Supported Signing Backends

### Option A — Azure Trusted Signing (Recommended for Microsoft SmartScreen reputation)

Azure Trusted Signing signs directly in CI via OIDC/service-principal credentials with immediate
SmartScreen trust (when eligible) and no `.pfx` file handling.

Set these secrets in the GitHub `release` environment:

| Secret | Description |
| --- | --- |
| `AZURE_TENANT_ID` | Microsoft Entra tenant ID |
| `AZURE_CLIENT_ID` | Service principal / app registration client ID |
| `AZURE_CLIENT_SECRET` | Service principal secret |
| `TRUSTED_SIGNING_ENDPOINT` | Regional endpoint, e.g. `https://weu.codesigning.azure.net` |
| `TRUSTED_SIGNING_ACCOUNT` | Trusted Signing account name |
| `TRUSTED_SIGNING_PROFILE` | Certificate profile name |

CI automatically runs `cargo install trusted-signing-cli --locked` when `AZURE_CLIENT_ID` is set.

### Option B — OV / EV Certificate (`.pfx` via `signtool.exe`, e.g. Certum / DigiCert / Sectigo)

Encode your `.pfx` certificate to base64:

```powershell
[Convert]::ToBase64String([IO.File]::ReadAllBytes("C:\path\to\paparats.pfx")) | Set-Clipboard
```

Set these secrets in the GitHub `release` environment:

| Secret | Description |
| --- | --- |
| `WINDOWS_CERTIFICATE_PFX_BASE64` | Base64-encoded `.pfx` file |
| `WINDOWS_CERTIFICATE_PASSWORD` | Password protecting the `.pfx` |
| `WINDOWS_TIMESTAMP_URL` | Optional RFC 3161 timestamp server (default: `http://timestamp.digicert.com`) |

CI decodes the `.pfx` into `$RUNNER_TEMP` (never into the repo) and signs with SHA-256 + RFC 3161
timestamping.

### Option C — SignPath Foundation (Free for Open Source)

For open-source projects accepted into [SignPath Foundation](https://signpath.org/):

1. Configure a SignPath GitHub Actions artifact-signing policy bound to the `release` environment
   and `v*` tags.
2. Upload the unsigned NSIS bundle from the build job and submit it to SignPath before generating
   the `.sig` updater signatures and `SHA256SUMS` (note: minisign `.sig` must be created **after**
   Authenticode signing, because Authenticode modifies the PE file bytes).

---

## Enforcing Signed Releases

By default, local builds without signing secrets succeed unsigned so contributors can build locally.
Once production signing secrets are configured in the GitHub `release` environment, set the
repository variable:

```text
PAPARATS_REQUIRE_SIGNING = 1
```

With `PAPARATS_REQUIRE_SIGNING=1`, `sign-windows.mjs` fails the release workflow if any binary
would otherwise be left unsigned or if a signing method is only partially configured.

## Verifying a Signed Installer

On any Windows machine with Windows SDK installed:

```powershell
signtool verify /pa /v target\release\bundle\nsis\Paparats_1.0.0_x64-setup.exe
```

Confirm:

- Signature status is **Successfully verified**.
- Digest algorithm is **SHA256**.
- A valid RFC 3161 timestamp is present so the signature remains valid after certificate expiry.
- Both the outer `*-setup.exe` and the installed `Paparats.exe` carry the signature.
