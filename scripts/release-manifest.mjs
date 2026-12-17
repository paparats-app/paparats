#!/usr/bin/env node
// Writes the release files next to the NSIS installers the release job built:
//   latest.json  — the updater manifest Tauri reads from releases/latest/download/latest.json
//   SHA256SUMS   — hashes of every installer, its .sig and latest.json
//
// node scripts/release-manifest.mjs --version 1.0.0 --repo paparats-app/paparats \
//   --notes docs/releases/v1.0.0.md --out <dir> [--bundles dir1,dir2]
//
// Discovers x64 (`windows-x86_64`) and arm64 (`windows-aarch64`) installers and their minisign
// `.sig` files across `--bundles` (comma-separated, default `target/release/bundle/nsis`).
import { createHash } from "node:crypto";
import {
  copyFileSync,
  existsSync,
  mkdirSync,
  readdirSync,
  readFileSync,
  writeFileSync,
} from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const PLATFORMS = [
  { key: "windows-x86_64", archSuffix: "x64" },
  { key: "windows-aarch64", archSuffix: "arm64" },
];

export function buildReleaseManifest({ version, repo, notesPath, bundleDirs, outDir }) {
  const tag = `v${version}`;
  const found = [];

  for (const dir of bundleDirs) {
    if (!existsSync(dir)) continue;
    const files = readdirSync(dir);
    for (const platform of PLATFORMS) {
      if (found.some((entry) => entry.platform === platform.key)) continue;
      const suffix = `_${version}_${platform.archSuffix}-setup.exe`;
      const installer = files.find((f) => f.endsWith(suffix));
      if (!installer) continue;
      const sigPath = join(dir, `${installer}.sig`);
      if (!existsSync(sigPath)) {
        throw new Error(
          `${installer}.sig is missing in ${dir}: build with TAURI_SIGNING_PRIVATE_KEY and the updater config`,
        );
      }
      found.push({
        platform: platform.key,
        dir,
        installer,
        sigPath,
      });
    }
  }

  if (found.length === 0) {
    throw new Error(`no ${version} installer found in ${bundleDirs.join(", ")}`);
  }

  // Notes: the release notes file without its heading (the updater shows them as "What's new").
  let notes = `Paparats ${version}`;
  if (notesPath && existsSync(notesPath)) {
    const text = readFileSync(notesPath, "utf8").replace(/\r\n/g, "\n");
    notes = text.replace(/^#.*\n+/, "").trim();
  }

  mkdirSync(outDir, { recursive: true });
  const platforms = {};
  const assetNames = [];

  for (const item of found) {
    // GitHub stores release assets under their file names with spaces turned into dots; keep the
    // Tauri name, which has none.
    copyFileSync(join(item.dir, item.installer), join(outDir, item.installer));
    copyFileSync(item.sigPath, join(outDir, `${item.installer}.sig`));
    assetNames.push(item.installer, `${item.installer}.sig`);
    platforms[item.platform] = {
      signature: readFileSync(item.sigPath, "utf8").trim(),
      url: `https://github.com/${repo}/releases/download/${tag}/${item.installer}`,
    };
  }

  const latest = {
    version,
    notes,
    pub_date: new Date().toISOString().replace(/\.\d{3}Z$/, "Z"),
    platforms,
  };
  writeFileSync(join(outDir, "latest.json"), JSON.stringify(latest, null, 2) + "\n");
  assetNames.push("latest.json");

  const sums = assetNames
    .map(
      (name) =>
        `${createHash("sha256")
          .update(readFileSync(join(outDir, name)))
          .digest("hex")}  ${name}`,
    )
    .join("\n");
  writeFileSync(join(outDir, "SHA256SUMS"), sums + "\n");
  return { latest, sums, assets: assetNames };
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const root = join(dirname(fileURLToPath(import.meta.url)), "..");
  const args = Object.fromEntries(
    process.argv
      .slice(2)
      .reduce(
        (pairs, arg, i, all) =>
          arg.startsWith("--") ? [...pairs, [arg.slice(2), all[i + 1]]] : pairs,
        [],
      ),
  );
  for (const key of ["version", "repo", "out"]) {
    if (!args[key]) throw new Error(`--${key} is required`);
  }
  const bundleDirs = args.bundles
    ? args.bundles
        .split(",")
        .map((d) => d.trim())
        .filter(Boolean)
    : [args.bundle ?? join(root, "target/release/bundle/nsis")];

  const { sums } = buildReleaseManifest({
    version: args.version,
    repo: args.repo,
    notesPath: args.notes,
    bundleDirs,
    outDir: args.out,
  });
  console.log(`release files for v${args.version} in ${args.out}:\n${sums}`);
}
