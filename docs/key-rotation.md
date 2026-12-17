# Key Rotation Runbook

Paparats pins two independent root key sets in every release binary:

1. **Catalog Ed25519 keys** (`crates/paparats-catalog/src/remote/mod.rs › OFFICIAL_KEYS`): verify
   `channels.json`, `catalog.json`, `platform.json`, and `official.json`.
   - Primary key ID: `bcf96ab55a435d41` (used daily by `paparats-app/catalog` CI).
   - Offline backup key ID: `ab4411fc923bfada` (stored offline; never loaded in normal CI runs).
2. **Client updater minisign key** (`apps/desktop/src-tauri/tauri.conf.json › plugins.updater.pubkey`):
   verifies `latest.json` signatures for self-updates.

---

## 1. Rotating the Official Catalog Key (Zero-Downtime Cutover)

Because every shipped client already pins both `bcf96ab55a435d41` (primary) and
`ab4411fc923bfada` (backup), switching the catalog pipeline from primary to backup requires **no
client update first**.

### Planned rotation or primary compromise

1. **Verify the backup key locally.**
   ```powershell
   $env:PAPARATS_SIGNING_KEY = "<backup-seed-from-offline-vault>"
   node scripts/sign-manifest.mjs --public-key
   # Must output: ab4411fc923bfada:I8xGkSBBXScfuWVs2fJ2+I2F564q/ioNwYHTyArximE=
   ```
2. **Update the `catalog` environment secret in `paparats-app/catalog`.**
   - Replace `PAPARATS_CATALOG_SIGNING_KEY` with the backup key seed.
   - Trigger the catalog publish workflow manually (`workflow_dispatch`).
   - Confirm the published `v1/catalog.json`, `v1/channels.json`, `v1/platform.json`, and
     `v1/official.json` envelopes carry `"keyId": "ab4411fc923bfada"` and a `generated` date ≥
     the previous build.
3. **Generate a brand-new offline backup key pair.**
   ```powershell
   $seed = node scripts/sign-manifest.mjs --generate-key
   # Store $seed in the offline vault immediately; never commit or paste into CI logs.
   $env:PAPARATS_SIGNING_KEY = $seed
   node scripts/sign-manifest.mjs --public-key
   # Output: <new-id>:<new-pubkey-base64>
   ```
4. **Ship a client release updating `OFFICIAL_KEYS`.**
   - In `crates/paparats-catalog/src/remote/mod.rs`:
     - Remove the retired/compromised primary (`bcf96ab55a435d41`).
     - Keep the now-active key (`ab4411fc923bfada`) as the first entry.
     - Add the newly generated offline backup key (`<new-id>`, `<new-pubkey-base64>`) as the second
       entry.
   - Refresh the embedded offline snapshot (`node scripts/catalog-snapshot.mjs`).
   - Run `cargo test -p paparats-catalog` — `official_key_ids_are_their_fingerprints` verifies every
     key ID matches its SHA-256 fingerprint, and
     `official_key_rotation_from_primary_to_backup_and_revocation` verifies the cutover and
     revocation semantics.
   - Tag and release the new Paparats version. Clients on the new version automatically drop any
     cached manifests signed by the revoked key on load.

### Emergency compromise checklist

If the primary catalog signing key is suspected compromised:

1. Immediately rotate the `catalog` GitHub Environment secret to the offline backup key and
   re-publish the catalog (steps 1–2 above).
2. Audit recent commits in `paparats-app/catalog` (`lock.json` and `apps/*.toml`) for unauthorized
   URL/hash/signer edits.
3. Ship an emergency client patch removing the compromised key from `OFFICIAL_KEYS` (step 4 above).
4. Publish a GitHub Security Advisory detailing the rotated key ID and minimum safe client version.

---

## 2. Rotating the Client Updater Key (Minisign)

Tauri's updater verifies each new release against the **installed** client's `plugins.updater.pubkey`.
Therefore a planned updater key rotation uses a **bridge release**:

1. Generate the new minisign pair offline:
   ```powershell
   pnpm tauri signer generate -w "$HOME\.tauri\paparats-updater-v2.key"
   ```
2. **Bridge release (`vX.Y.Z`):**
   - Commit the **new** public key into `apps/desktop/src-tauri/tauri.conf.json`.
   - Build and sign `vX.Y.Z` using the **old** `TAURI_SIGNING_PRIVATE_KEY` secret, so existing
     installations trust and install the bridge release.
   - Verify with `.github/workflows/self-update.yml`.
3. **Cutover release (`vX.Y.(Z+1)`):**
   - Replace `TAURI_SIGNING_PRIVATE_KEY` and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` in the GitHub
     `release` environment with the new key.
   - All subsequent releases are signed with the new key and trusted by clients on `≥ vX.Y.Z`.
   - Users on versions older than the bridge release update manually via the GitHub Releases page or
     `winget upgrade Paparats.Paparats`.
