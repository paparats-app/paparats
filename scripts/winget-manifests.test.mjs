import assert from "node:assert/strict";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { generateWingetManifests } from "./winget-manifests.mjs";

test("generates x64 + arm64 winget manifests in winget-pkgs layout", () => {
  const dir = mkdtempSync(join(tmpdir(), "paparats-winget-test-"));
  try {
    const x64 = "a".repeat(64);
    const arm64 = "b".repeat(64);
    const { target } = generateWingetManifests({
      version: "1.0.0",
      x64Sha256: x64,
      arm64Sha256: arm64,
      outDir: dir,
    });
    assert.ok(target);
    const installer = readFileSync(join(target, "Paparats.Paparats.installer.yaml"), "utf8");
    assert.match(installer, /Architecture: x64/);
    assert.match(installer, /Architecture: arm64/);
    assert.match(installer, new RegExp(x64.toUpperCase()));
    assert.match(installer, new RegExp(arm64.toUpperCase()));
    const versionYaml = readFileSync(join(target, "Paparats.Paparats.yaml"), "utf8");
    assert.match(versionYaml, /PackageVersion: 1\.0\.0/);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});
