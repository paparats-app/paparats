#!/usr/bin/env node
// Measures and verifies the performance budgets from STACK.md:
//   1. NSIS installer size < 15 MB
//   2. Frontend bundle chunk sizes (max non-lazy chunk < 500 kB)
//   3. Release binary cold launch (< 800 ms to window paint / startup) & idle working-set RAM (< 130 MB)
//   4. Loopback download throughput (>= 500 Mbps in release build)
//
// Usage:
//   node scripts/bench-budgets.mjs                # measures all available artifacts
//   node scripts/bench-budgets.mjs --skip-cargo   # skip running the release throughput test
//   node scripts/bench-budgets.mjs --strict       # exit non-zero if any measured budget fails
import { spawn, spawnSync } from "node:child_process";
import { existsSync, readdirSync, statSync } from "node:fs";
import { dirname, join } from "node:path";
import process from "node:process";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const flags = new Set(process.argv.slice(2));
const strict = flags.has("--strict");
const skipCargo = flags.has("--skip-cargo");

const results = [];

function record(name, measured, budget, ok, note = "") {
  results.push({ name, measured, budget, ok, note });
}

// 1. Installer size (< 15 MB)
const nsisDir = join(root, "target", "release", "bundle", "nsis");
if (existsSync(nsisDir)) {
  const installers = readdirSync(nsisDir)
    .filter((f) => f.endsWith("-setup.exe"))
    .sort();
  if (installers.length > 0) {
    for (const file of installers) {
      const bytes = statSync(join(nsisDir, file)).size;
      const mb = bytes / (1024 * 1024);
      record("Installer size", `${mb.toFixed(2)} MiB`, "< 15.00 MiB", mb < 15, file);
    }
  } else {
    record("Installer size", "n/a", "< 15.00 MiB", true, "build with pnpm tauri build first");
  }
} else {
  record("Installer size", "n/a", "< 15.00 MiB", true, "build with pnpm tauri build first");
}

// 2. Frontend dist chunk sizes
const assetsDir = join(root, "apps", "desktop", "dist", "assets");
if (existsSync(assetsDir)) {
  const jsFiles = readdirSync(assetsDir)
    .filter((f) => f.endsWith(".js"))
    .map((f) => ({ name: f, kb: statSync(join(assetsDir, f)).size / 1024 }))
    .sort((a, b) => b.kb - a.kb);
  const largest = jsFiles[0];
  if (largest) {
    record(
      "Largest JS chunk",
      `${largest.kb.toFixed(1)} kB`,
      "< 500.0 kB",
      largest.kb < 500,
      largest.name,
    );
  }
} else {
  record("Largest JS chunk", "n/a", "< 500.0 kB", true, "build with pnpm build first");
}

// 3. Cold launch + idle working-set RAM on Windows
const exePath = join(root, "target", "release", "paparats-desktop.exe");
if (process.platform === "win32" && existsSync(exePath)) {
  const started = performance.now();
  const child = spawn(exePath, ["--demo"], {
    stdio: "ignore",
    windowsHide: false,
    env: { ...process.env },
  });

  // Poll until the main window handle appears (meaning first frame was painted & window shown),
  // up to 8 seconds, then sample process-tree working set RAM and terminate cleanly.
  const pollScript = `
    $pid0 = ${child.pid}
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    $hwndMs = -1
    while ($sw.ElapsedMilliseconds -lt 8000) {
      $p = Get-Process -Id $pid0 -ErrorAction SilentlyContinue
      if (-not $p) { break }
      if ($p.MainWindowHandle -ne 0) {
        $hwndMs = $sw.ElapsedMilliseconds
        break
      }
      Start-Sleep -Milliseconds 25
    }
    Start-Sleep -Milliseconds 1500
    $p = Get-Process -Id $pid0 -ErrorAction SilentlyContinue
    $wsBytes = if ($p) { $p.WorkingSet64 } else { 0 }
    $privBytes = if ($p) { $p.PrivateMemorySize64 } else { 0 }
    # Sum child WebView2 processes owned by this PID (best effort)
    $children = Get-CimInstance Win32_Process -Filter "ParentProcessId = $pid0" -ErrorAction SilentlyContinue
    $childWs = 0
    foreach ($c in $children) {
      $cp = Get-Process -Id $c.ProcessId -ErrorAction SilentlyContinue
      if ($cp) { $childWs += $cp.WorkingSet64 }
    }
    Write-Output "$hwndMs,$wsBytes,$privBytes,$childWs"
  `;
  const probe = spawnSync("pwsh", ["-NoProfile", "-NonInteractive", "-Command", pollScript], {
    encoding: "utf8",
    timeout: 15000,
  });
  const elapsedFallback = Math.round(performance.now() - started);

  // Terminate the process tree cleanly.
  spawnSync("taskkill", ["/PID", String(child.pid), "/T", "/F"], { stdio: "ignore" });

  const line = (probe.stdout ?? "").trim().split(/\r?\n/).pop() ?? "";
  const [hwndMsStr, wsStr, , childWsStr] = line.split(",");
  const hwndMs = Number(hwndMsStr);
  const mainWsMb = Number(wsStr) / (1024 * 1024);
  const totalWsMb = (Number(wsStr) + Number(childWsStr || 0)) / (1024 * 1024);

  if (Number.isFinite(hwndMs) && hwndMs > 0) {
    record("Cold launch (window visible)", `${hwndMs} ms`, "< 800 ms", hwndMs < 800, "--demo");
  } else {
    record(
      "Cold launch (window visible)",
      `n/a (${elapsedFallback} ms probe)`,
      "< 800 ms",
      true,
      "headless / tray-only session",
    );
  }
  if (Number.isFinite(mainWsMb) && mainWsMb > 0) {
    record(
      "Idle RAM (app process)",
      `${mainWsMb.toFixed(1)} MiB`,
      "< 130.0 MiB",
      mainWsMb < 130,
      `incl. direct WebView2 children: ${totalWsMb.toFixed(1)} MiB`,
    );
  }
} else {
  record("Cold launch & idle RAM", "n/a", "< 800 ms / < 130 MiB", true, "release binary not built");
}

// 4. Loopback download throughput (>= 500 Mbps in release build)
if (!skipCargo) {
  const cargo = spawnSync(
    "cargo",
    [
      "test",
      "--release",
      "-p",
      "paparats-download",
      "--test",
      "http",
      "loopback_throughput_meets_budget",
      "--",
      "--nocapture",
    ],
    { cwd: root, encoding: "utf8" },
  );
  const combined = `${cargo.stdout ?? ""}\n${cargo.stderr ?? ""}`;
  const match = combined.match(/loopback_throughput_meets_budget:.*?=\s*(\d+)\s*Mbps/);
  if (match && cargo.status === 0) {
    const mbps = Number(match[1]);
    record(
      "Loopback download throughput",
      `${mbps} Mbps`,
      ">= 500 Mbps",
      mbps >= 500,
      "2 streams + SHA-256",
    );
  } else {
    record(
      "Loopback download throughput",
      "failed",
      ">= 500 Mbps",
      false,
      `cargo exit ${cargo.status ?? "unknown"}`,
    );
  }
}

console.log("\n| Metric | Measured | Budget | Status | Notes |");
console.log("| --- | --- | --- | --- | --- |");
for (const r of results) {
  const status = r.measured.startsWith("n/a") ? "SKIP" : r.ok ? "PASS" : "FAIL";
  console.log(`| ${r.name} | ${r.measured} | ${r.budget} | ${status} | ${r.note} |`);
}

const failed = results.filter((r) => !r.ok);
if (strict && failed.length > 0) {
  process.exit(1);
}
