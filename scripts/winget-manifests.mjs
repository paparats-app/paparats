#!/usr/bin/env node
// Generates ready-to-submit winget-pkgs manifests (schema 1.10.0) for a Paparats release:
//   manifests/p/Paparats/Paparats/<version>/Paparats.Paparats.yaml
//   manifests/p/Paparats/Paparats/<version>/Paparats.Paparats.installer.yaml
//   manifests/p/Paparats/Paparats/<version>/Paparats.Paparats.locale.en-US.yaml
//   manifests/p/Paparats/Paparats/<version>/Paparats.Paparats.locale.ru-RU.yaml
//
// Usage:
//   node scripts/winget-manifests.mjs \
//     --version 1.0.0 \
//     --x64-sha256 <64-hex> \
//     [--arm64-sha256 <64-hex>] \
//     [--repo paparats-app/paparats] \
//     [--out winget-out]
import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const SHA256_RE = /^[0-9a-fA-F]{64}$/;

export function generateWingetManifests({
  version,
  x64Sha256,
  arm64Sha256,
  x64Url,
  arm64Url,
  repo = "paparats-app/paparats",
  outDir,
}) {
  if (!/^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$/.test(version)) {
    throw new Error(`invalid version: ${version}`);
  }
  if (!SHA256_RE.test(x64Sha256)) {
    throw new Error(`--x64-sha256 must be a 64-character hex digest`);
  }
  if (arm64Sha256 && !SHA256_RE.test(arm64Sha256)) {
    throw new Error(`--arm64-sha256 must be a 64-character hex digest`);
  }

  const tag = `v${version}`;
  const resolvedX64Url =
    x64Url ??
    `https://github.com/${repo}/releases/download/${tag}/Paparats_${version}_x64-setup.exe`;
  const resolvedArm64Url =
    arm64Url ??
    `https://github.com/${repo}/releases/download/${tag}/Paparats_${version}_arm64-setup.exe`;

  const installers = [
    `  - Architecture: x64\n    InstallerUrl: ${resolvedX64Url}\n    InstallerSha256: ${x64Sha256.toUpperCase()}`,
  ];
  if (arm64Sha256) {
    installers.push(
      `  - Architecture: arm64\n    InstallerUrl: ${resolvedArm64Url}\n    InstallerSha256: ${arm64Sha256.toUpperCase()}`,
    );
  }

  const files = {
    "Paparats.Paparats.yaml": `# yaml-language-server: $schema=https://aka.ms/winget-manifest.version.1.10.0.schema.json
PackageIdentifier: Paparats.Paparats
PackageVersion: ${version}
DefaultLocale: en-US
ManifestType: version
ManifestVersion: 1.10.0
`,
    "Paparats.Paparats.installer.yaml": `# yaml-language-server: $schema=https://aka.ms/winget-manifest.installer.1.10.0.schema.json
PackageIdentifier: Paparats.Paparats
PackageVersion: ${version}
Platform:
  - Windows.Desktop
MinimumOSVersion: 10.0.17763.0
InstallerType: nullsoft
Scope: user
InstallModes:
  - interactive
  - silent
UpgradeBehavior: install
Protocols:
  - paparats
Installers:
${installers.join("\n")}
ManifestType: installer
ManifestVersion: 1.10.0
`,
    "Paparats.Paparats.locale.en-US.yaml": `# yaml-language-server: $schema=https://aka.ms/winget-manifest.defaultLocale.1.10.0.schema.json
PackageIdentifier: Paparats.Paparats
PackageVersion: ${version}
PackageLocale: en-US
Publisher: Paparats
PublisherUrl: https://github.com/${repo}
PublisherSupportUrl: https://github.com/${repo}/issues
PrivacyUrl: https://github.com/${repo}/blob/main/PRIVACY.md
PackageName: Paparats
PackageUrl: https://github.com/${repo}
License: MIT
LicenseUrl: https://github.com/${repo}/blob/main/LICENSE
ShortDescription: Curated app store for Windows — utilities and independent software, no ads, no telemetry.
Description: >-
  Paparats is a curated Windows desktop app store for utilities and professional open-source and
  independent software. Every release is verified via Ed25519-signed manifests, SHA-256 hashes,
  and Authenticode signatures before installation. Zero ads, zero telemetry, and support for
  third-party community channels.
Tags:
  - app-store
  - package-manager
  - installer
  - open-source
  - utilities
  - windows
ReleaseNotesUrl: https://github.com/${repo}/releases/tag/${tag}
ManifestType: defaultLocale
ManifestVersion: 1.10.0
`,
    "Paparats.Paparats.locale.ru-RU.yaml": `# yaml-language-server: $schema=https://aka.ms/winget-manifest.locale.1.10.0.schema.json
PackageIdentifier: Paparats.Paparats
PackageVersion: ${version}
PackageLocale: ru-RU
Publisher: Paparats
PublisherUrl: https://github.com/${repo}
PublisherSupportUrl: https://github.com/${repo}/issues
PrivacyUrl: https://github.com/${repo}/blob/main/PRIVACY.md
PackageName: Paparats
PackageUrl: https://github.com/${repo}
License: MIT
LicenseUrl: https://github.com/${repo}/blob/main/LICENSE
ShortDescription: Отобранный каталог приложений для Windows — утилиты и независимый софт, без рекламы и телеметрии.
Description: >-
  Paparats — курируемый магазин приложений для Windows с акцентом на полезные утилиты и
  независимое ПО. Каждый релиз проверяется по подписанному Ed25519-манифесту, хешу SHA-256 и
  подписи Authenticode до установки. Без рекламы и телеметрии, с поддержкой сторонних каналов.
Tags:
  - магазин-приложений
  - установщик
  - утилиты
  - open-source
ReleaseNotesUrl: https://github.com/${repo}/releases/tag/${tag}
ManifestType: locale
ManifestVersion: 1.10.0
`,
  };

  if (outDir) {
    const target = join(outDir, "manifests", "p", "Paparats", "Paparats", version);
    mkdirSync(target, { recursive: true });
    for (const [name, content] of Object.entries(files)) {
      writeFileSync(join(target, name), content);
    }
    return { target, files };
  }
  return { target: null, files };
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const args = Object.fromEntries(
    process.argv
      .slice(2)
      .reduce(
        (pairs, arg, i, all) =>
          arg.startsWith("--") ? [...pairs, [arg.slice(2), all[i + 1]]] : pairs,
        [],
      ),
  );
  for (const key of ["version", "x64-sha256"]) {
    if (!args[key]) throw new Error(`--${key} is required`);
  }
  const root = join(dirname(fileURLToPath(import.meta.url)), "..");
  const outDir = args.out ?? join(root, "winget-manifests");
  const { target } = generateWingetManifests({
    version: args.version,
    x64Sha256: args["x64-sha256"],
    arm64Sha256: args["arm64-sha256"],
    x64Url: args["x64-url"],
    arm64Url: args["arm64-url"],
    repo: args.repo ?? "paparats-app/paparats",
    outDir,
  });
  console.log(`winget manifests written to ${target}`);
}
