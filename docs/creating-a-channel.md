# Creating a Paparats Channel

Paparats lets independent developers and communities publish their own signed app channels hosted on static infrastructure such as GitHub Pages — no central server required.

## 1. Scaffold a channel repository

Run the starter-kit generator from this workspace (or install `paparats-catalog-bot`):

```powershell
cargo run -p paparats-catalog-bot -- init-channel .\my-channel
```

This creates:

- `channel.toml` — channel metadata (`id`, `name`, `@handle`, `url`, `author`, trilingual `about`)
- `apps/example-tool.toml` — sample app specification
- `editorial.toml` — featured list and default notes
- `.github/workflows/publish-channel.yml` — automated GitHub Actions build & GitHub Pages deployment
- `README.md` — quick setup checklist

## 2. Generate an Ed25519 signing key

```powershell
cargo run -p paparats-catalog --bin sign-manifest -- --generate-key
```

Store the private seed in your GitHub repository secrets as `PAPARATS_SIGNING_KEY`. Never commit private keys to Git.

## 3. Add your apps

Create one `apps/<id>.toml` per app. Supported strategies:

| Strategy | Format | Elevation | Notes |
| --- | --- | --- | --- |
| `portableZip` | `.zip` | Never | Extracted to `%LOCALAPPDATA%\Paparats\apps`, Start-menu & optional Desktop shortcut |
| `portable7z` | `.7z` | Never | Pure-Rust 7z extraction with zip-slip protection |
| `portableExe` | single `.exe` | Never | Copied into portable folder; Authenticode-checked |
| `msi` | `.msi` | Per-user or UAC | Runs `msiexec /i <file> /qn /norestart` |
| `exeSilent` | `.exe` | Per-user or UAC | Explicit silent argument vector from manifest (never shell-interpolated) |
| `msix` | `.msix` / `.msixbundle` | Never | Installed via `PackageManager.AddPackageAsync` |

Validate locally before committing:

```powershell
cargo run -p paparats-catalog-bot -- validate .\my-channel
```

## 4. Publish and subscribe

Enable **GitHub Pages → Source: GitHub Actions** on your repository. Once the workflow publishes to `https://<owner>.github.io/<repo>/v1/`, users can subscribe in **Paparats → Settings → Sources → Add channel** by entering:

- `https://<owner>.github.io/<repo>/v1/channel.json`, or
- `https://<owner>.github.io/<repo>/`, or
- `github.com/<owner>/<repo>`

## 5. Trust levels and security

- **Community channels** (added directly by URL): always start at `TrustLevel::Community`. Users confirm before subscribing. Paparats still enforces HTTPS, SHA-256 verification, and Authenticode signatures (unsigned community installers require explicit per-version/per-hash user approval).
- **Verified channels**: channels reviewed by the Paparats maintainers and pinned with their Ed25519 public key in the official `channels.json` directory.
- **Install source rule**: if an app is offered by multiple channels, Paparats always installs and updates from the highest-trust active channel (`Official > Verified > Community`).
