import assert from "node:assert/strict";
import test from "node:test";
import { assertZbusAbsent, auditWindows } from "./audit-windows.mjs";

const windowsGraph = "paparats-desktop v1.0.0 (/repo/apps/desktop)\nwindows v0.61.3\n";
const auditArgs = ["audit", "--target-os", "windows", "--ignore", "RUSTSEC-2026-0724"];

function fakeCargo(graphs, auditStatus = 0) {
  const calls = [];
  const run = (command, args) => {
    assert.equal(command, "cargo");
    calls.push(args);
    if (args[0] === "audit") return { status: auditStatus };
    assert.equal(args[0], "tree");
    return graphs[calls.length - 1];
  };
  return { calls, run };
}

const clean = { status: 0, stdout: windowsGraph };
const affected = { status: 0, stdout: windowsGraph + "zbus v5.13.2 (*)\n" };

test("runs the single-advisory audit only after both locked Windows graphs pass", () => {
  const { calls, run } = fakeCargo([clean, clean]);
  auditWindows(run);
  assert.equal(calls.length, 3);
  for (const [i, target] of ["x86_64-pc-windows-msvc", "aarch64-pc-windows-msvc"].entries()) {
    assert.deepEqual(calls[i], [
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
    ]);
  }
  assert.deepEqual(calls[2], auditArgs);
});

test("rejects zbus on either architecture before running audit with the exception", () => {
  for (const graphs of [
    [affected, clean],
    [clean, affected],
  ]) {
    const { calls, run } = fakeCargo(graphs);
    assert.throws(() => auditWindows(run), /zbus is present/);
    assert.ok(calls.every((args) => args[0] === "tree"));
  }
});

test("fails closed on command failure, missing root, empty or unexpected tree output", () => {
  for (const broken of [
    { status: 101, stdout: windowsGraph },
    { status: null, error: new Error("spawn failed") },
    { status: 0, stdout: "" },
    { status: 0, stdout: "windows v0.61.3\n" },
    { status: 0, stdout: windowsGraph + "unexpected-format\n" },
  ]) {
    const { calls, run } = fakeCargo([clean, broken]);
    assert.throws(() => auditWindows(run));
    assert.ok(calls.every((args) => args[0] === "tree"));
  }
});

test("does not suppress other RustSec failures", () => {
  const { calls, run } = fakeCargo([clean, clean], 1);
  assert.throws(() => auditWindows(run), /RustSec audit failed/);
  assert.deepEqual(calls[2], auditArgs);
});

test("recognizes the exact package, including repeated entries and CRLF", () => {
  assert.doesNotThrow(() => assertZbusAbsent(windowsGraph + "zbus_macros v5.13.2\n", "test"));
  assert.throws(
    () => assertZbusAbsent("paparats-desktop v1.0.0\r\nzbus v6.9.0 (*)\r\n", "all"),
    /zbus is present/,
  );
});
