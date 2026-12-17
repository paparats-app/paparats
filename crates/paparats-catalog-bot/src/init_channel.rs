//! `catalog-bot init-channel <dir>`: scaffolds a ready-to-publish third-party Paparats channel
//! repository (metadata, sample app spec, editorial config, GitHub Pages publishing workflow).

use std::fs;
use std::path::Path;

use crate::BotError;

const CHANNEL_TOML: &str = r##"id = "my-channel"
name = "My Channel"
handle = "@my-channel"
url = "https://your-org.github.io/my-channel/v1/channel.json"
kind = "developer"
tint = "#2f7a58"
author = "Your Name"

[about]
en = "Independent Windows tools published directly from GitHub Releases."
be = "Незалежныя інструменты для Windows наўпрост з GitHub Releases."
ru = "Независимые инструменты для Windows напрямую из GitHub Releases."
"##;

const SAMPLE_APP_TOML: &str = r##"id = "example-tool"
name = "Example Tool"
publisher = "Your Name"
category = "utilities"
tint = "#2f7a58"

[source]
repo = "your-org/example-tool"
asset = "(?i)example-tool-.*-windows-x64\\.zip$"

[install]
strategy = "portableZip"
scope = "user"
signer = "auto"

[text.en]
tagline = "A small, focused Windows utility."
long = "Replace this file with your own app metadata and run catalog-bot resolve."

[text.be]
tagline = "Невялікая ўтыліта для Windows."
long = "Заменіце гэты файл звесткамі пра вашу праграму і запусціце catalog-bot resolve."

[text.ru]
tagline = "Небольшая утилита для Windows."
long = "Замените этот файл данными о вашем приложении и запустите catalog-bot resolve."
"##;

const EDITORIAL_TOML: &str = r#"featured = ["example-tool"]
notable = []

[genericNotes]
en = ["Bug fixes and improvements."]
be = ["Выпраўленні памылак і паляпшэнні."]
ru = ["Исправления ошибок и улучшения."]
"#;

const WORKFLOW_YML: &str = r#"name: Publish Paparats channel

on:
  schedule:
    - cron: "0 */6 * * *"
  workflow_dispatch:
  push:
    branches: [main]

permissions:
  contents: write
  pages: write
  id-token: write

jobs:
  publish:
    runs-on: windows-latest
    steps:
      - uses: actions/checkout@v4
      - uses: dtolnay/rust-toolchain@stable
      - name: Build catalog-bot
        run: cargo install --git https://github.com/paparats-app/paparats paparats-catalog-bot --locked
      - name: Validate & resolve
        env:
          GITHUB_TOKEN: ${{ secrets.GITHUB_TOKEN }}
        run: |
          catalog-bot validate .
          catalog-bot resolve .
      - name: Build signed site
        env:
          PAPARATS_SIGNING_KEY: ${{ secrets.PAPARATS_SIGNING_KEY }}
        run: |
          catalog-bot build . --out site --base-url "https://${{ github.repository_owner }}.github.io/${{ github.event.repository.name }}/v1/"
      - uses: actions/upload-pages-artifact@v3
        with:
          path: site
      - uses: actions/deploy-pages@v4
"#;

const CHANNEL_README: &str = r#"# Paparats Community Channel

This repository publishes a third-party [Paparats](https://github.com/paparats-app/paparats) channel on GitHub Pages.

## Setup

1. Generate an Ed25519 signing key pair:
   ```sh
   cargo run -p paparats-catalog --bin sign-manifest -- --generate-key
   ```
2. Save the private seed as the repository secret `PAPARATS_SIGNING_KEY`.
3. Edit `channel.toml` and replace `apps/example-tool.toml` with your apps.
4. Enable GitHub Pages (Source: GitHub Actions) and push to `main`.
5. Users can subscribe in **Paparats › Settings › Sources › Add channel** by pasting your GitHub Pages URL or `github.com/<owner>/<repo>`.
"#;

/// Writes the starter kit into `dir` without overwriting existing files.
pub fn run(dir: &Path) -> Result<usize, BotError> {
    let files: &[(&str, &str)] = &[
        ("channel.toml", CHANNEL_TOML),
        ("editorial.toml", EDITORIAL_TOML),
        ("apps/example-tool.toml", SAMPLE_APP_TOML),
        (".github/workflows/publish-channel.yml", WORKFLOW_YML),
        ("README.md", CHANNEL_README),
    ];
    let mut created = 0usize;
    for (rel, contents) in files {
        let path = dir.join(rel);
        if path.exists() {
            continue;
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| BotError::io(parent, e))?;
        }
        fs::write(&path, contents).map_err(|e| BotError::io(&path, e))?;
        created += 1;
    }
    Ok(created)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spec;

    #[test]
    fn scaffolded_channel_passes_validation() {
        let dir = tempfile::tempdir().unwrap();
        let count = run(dir.path()).unwrap();
        assert_eq!(count, 5);
        // Running a second time is idempotent.
        assert_eq!(run(dir.path()).unwrap(), 0);
        let catalog = spec::load(dir.path()).unwrap();
        assert_eq!(catalog.apps.len(), 1);
        assert_eq!(catalog.apps[0].id, "example-tool");
    }
}
