import { spawnSync } from "node:child_process";
import { pathToFileURL } from "node:url";

// RUSTSEC-2026-0724 affects D-Bus (zbus); the common lockfile includes non-Windows crates.
// Ignore this one advisory only when neither shipped Windows target can resolve zbus.
const windowsTargets = ["x86_64-pc-windows-msvc", "aarch64-pc-windows-msvc"];

export function assertZbusAbsent(output, target) {
  const names = new Set();
  for (const line of output.split(/\r?\n/)) {
    if (!line.trim()) continue;
    const match = /^([\w-]+) v\S+(?:\s.*)?$/.exec(line);
    if (!match) throw new Error(`Unexpected cargo tree output for ${target}: ${line}`);
    names.add(match[1]);
  }
  if (!names.has("paparats-desktop")) {
    throw new Error(`Missing paparats-desktop in cargo tree for ${target}`);
  }
  if (names.has("zbus")) {
    throw new Error(`zbus is present for ${target}; RUSTSEC-2026-0724 cannot be ignored`);
  }
}

export function auditWindows(run = spawnSync) {
  for (const target of windowsTargets) {
    const result = run(
      "cargo",
      [
        "tree",
        "--locked",
        "--workspace",
        "--target",
        target,
        "-e",
        "normal,build,dev",
        "--prefix",
        "none",
        "--format",
        "{p}",
        "--color",
        "never",
      ],
      { encoding: "utf8", stdio: ["ignore", "pipe", "inherit"], maxBuffer: 8 * 1024 * 1024 },
    );
    if (result.error) throw result.error;
    if (result.status !== 0 || typeof result.stdout !== "string") {
      throw new Error(`cargo tree failed for ${target}`);
    }
    assertZbusAbsent(result.stdout, target);
    console.log(`Verified ${target}: zbus absent`);
  }
  console.log("Windows-only exception: RUSTSEC-2026-0724 (zbus not in either target graph)");
  const result = run(
    "cargo",
    ["audit", "--target-os", "windows", "--ignore", "RUSTSEC-2026-0724"],
    {
      stdio: "inherit",
    },
  );
  if (result.error) throw result.error;
  if (result.status !== 0) throw new Error("RustSec audit failed");
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  try {
    auditWindows();
  } catch (error) {
    console.error(error);
    process.exitCode = 1;
  }
}
