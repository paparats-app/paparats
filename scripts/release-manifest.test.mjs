import assert from "node:assert/strict";
import { mkdtempSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { buildReleaseManifest } from "./release-manifest.mjs";

test("merges x64 and arm64 installers into latest.json and SHA256SUMS", () => {
  const dir = mkdtempSync(join(tmpdir(), "paparats-release-test-"));
  try {
    const x64Dir = join(dir, "x64");
    const arm64Dir = join(dir, "arm64");
    const outDir = join(dir, "out");
    mkdirSync(x64Dir, { recursive: true });
    mkdirSync(arm64Dir, { recursive: true });

    writeFileSync(join(x64Dir, "Paparats_1.0.0_x64-setup.exe"), "x64-binary");
    writeFileSync(join(x64Dir, "Paparats_1.0.0_x64-setup.exe.sig"), "sig-x64\n");
    writeFileSync(join(arm64Dir, "Paparats_1.0.0_arm64-setup.exe"), "arm64-binary");
    writeFileSync(join(arm64Dir, "Paparats_1.0.0_arm64-setup.exe.sig"), "sig-arm64\n");
    const notesPath = join(dir, "v1.0.0.md");
    writeFileSync(notesPath, "# Paparats 1.0.0\n\nFirst stable release.\n");

    const { latest, assets } = buildReleaseManifest({
      version: "1.0.0",
      repo: "paparats-app/paparats",
      notesPath,
      bundleDirs: [x64Dir, arm64Dir],
      outDir,
    });

    assert.equal(latest.version, "1.0.0");
    assert.equal(latest.notes, "First stable release.");
    assert.deepEqual(Object.keys(latest.platforms).sort(), ["windows-aarch64", "windows-x86_64"]);
    assert.equal(latest.platforms["windows-x86_64"].signature, "sig-x64");
    assert.equal(
      latest.platforms["windows-x86_64"].url,
      "https://github.com/paparats-app/paparats/releases/download/v1.0.0/Paparats_1.0.0_x64-setup.exe",
    );
    assert.equal(latest.platforms["windows-aarch64"].signature, "sig-arm64");
    assert.equal(
      latest.platforms["windows-aarch64"].url,
      "https://github.com/paparats-app/paparats/releases/download/v1.0.0/Paparats_1.0.0_arm64-setup.exe",
    );
    assert.equal(assets.length, 5);
    const sums = readFileSync(join(outDir, "SHA256SUMS"), "utf8");
    assert.match(sums, /Paparats_1\.0\.0_x64-setup\.exe/);
    assert.match(sums, /Paparats_1\.0\.0_arm64-setup\.exe/);
    assert.match(sums, /latest\.json/);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});
