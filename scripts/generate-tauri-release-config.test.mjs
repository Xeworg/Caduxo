/**
 * Behavioural checks for scripts/generate-tauri-release-config.mjs (T8 / S6).
 *
 * Run with Node:
 *   node scripts/generate-tauri-release-config.test.mjs
 *
 * Uses synthetic non-secret base64 values and a fresh system temp directory
 * removed in teardown. Never generates or uses real signing material.
 */

import { test, after } from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const scriptPath = path.join(
  path.dirname(fileURLToPath(import.meta.url)),
  "generate-tauri-release-config.mjs",
);
const scratchRoot = mkdtempSync(path.join(os.tmpdir(), "caduxo-release-config-test-"));

after(() => {
  rmSync(scratchRoot, { recursive: true, force: true });
});

let caseCounter = 0;
function makeCase() {
  const dir = path.join(scratchRoot, `case-${++caseCounter}`);
  mkdirSync(dir, { recursive: true });
  return dir;
}

function cleanEnv(extra = {}) {
  const env = { ...process.env };
  for (const name of [
    "CADUXO_UPDATER_PUBKEY",
    "TAURI_SIGNING_PRIVATE_KEY",
    "TAURI_SIGNING_PRIVATE_KEY_PASSWORD",
  ]) {
    delete env[name];
  }
  return { ...env, ...extra };
}

function runConfigGenerator(args, env) {
  return spawnSync(process.execPath, [scriptPath, ...args], { encoding: "utf8", env });
}

const SYNTHETIC_PUBKEY = Buffer.from("synthetic-minisign-public-key-fixture", "utf8").toString("base64");
const SYNTHETIC_SECRET = "synthetic-private-key-sentinel";
const SYNTHETIC_PASSWORD = "synthetic-password-sentinel";

test("fails fast when the public key variable is missing, blank or malformed", () => {
  const dir = makeCase();
  const out = path.join(dir, "release.conf.json");

  const missing = runConfigGenerator(["--output", out], cleanEnv());
  assert.equal(missing.status, 1);
  assert.equal(missing.stdout, "");
  assert.equal(missing.stderr, "error: CADUXO_UPDATER_PUBKEY is required for a release build\n");
  assert.equal(existsSync(out), false);

  for (const blank of ["", "   ", "\n\t"]) {
    const result = runConfigGenerator(
      ["--output", out],
      cleanEnv({ CADUXO_UPDATER_PUBKEY: blank }),
    );
    assert.equal(result.status, 1);
    assert.equal(result.stdout, "");
    assert.equal(result.stderr, "error: CADUXO_UPDATER_PUBKEY must not be empty\n");
    assert.equal(existsSync(out), false);
  }

  for (const malformed of ["not base64!!", "AAAA AAAA", "dGVzdA", "!!!!"]) {
    const result = runConfigGenerator(
      ["--output", out],
      cleanEnv({ CADUXO_UPDATER_PUBKEY: malformed }),
    );
    assert.equal(result.status, 1);
    assert.equal(result.stdout, "");
    assert.equal(
      result.stderr,
      "error: CADUXO_UPDATER_PUBKEY must be a single base64-encoded public key\n",
    );
    assert.equal(existsSync(out), false);
  }
});

test("writes only the release overlay config with the trimmed public key and never logs secrets", () => {
  const dir = makeCase();
  const out = path.join(dir, "release.conf.json");
  const env = cleanEnv({
    CADUXO_UPDATER_PUBKEY: `  ${SYNTHETIC_PUBKEY}\n`,
    TAURI_SIGNING_PRIVATE_KEY: SYNTHETIC_SECRET,
    TAURI_SIGNING_PRIVATE_KEY_PASSWORD: SYNTHETIC_PASSWORD,
  });

  const result = runConfigGenerator(["--output", out], env);
  assert.equal(result.status, 0, result.stderr);
  assert.equal(result.stderr, "");
  assert.equal(result.stdout, `release config written to ${out}\n`);
  assert.equal(result.stdout.includes(SYNTHETIC_PUBKEY), false);
  assert.equal(result.stdout.includes(SYNTHETIC_SECRET), false);
  assert.equal(result.stdout.includes(SYNTHETIC_PASSWORD), false);
  assert.equal(result.stderr.includes(SYNTHETIC_PUBKEY), false);

  const content = readFileSync(out, "utf8");
  assert.equal(content.includes(SYNTHETIC_SECRET), false);
  assert.equal(content.includes(SYNTHETIC_PASSWORD), false);
  assert.equal(
    content,
    `${JSON.stringify(
      {
        bundle: { createUpdaterArtifacts: true },
        plugins: { updater: { pubkey: SYNTHETIC_PUBKEY } },
      },
      null,
      2,
    )}\n`,
  );
});

test("fails closed on missing or unknown arguments", () => {
  const dir = makeCase();
  const out = path.join(dir, "release.conf.json");
  const env = cleanEnv({ CADUXO_UPDATER_PUBKEY: SYNTHETIC_PUBKEY });

  const missingOutput = runConfigGenerator([], env);
  assert.equal(missingOutput.status, 1);
  assert.equal(missingOutput.stdout, "");
  assert.equal(missingOutput.stderr, "error: missing required --output <path>\n");

  const unknown = runConfigGenerator(["--output", out, "--extra"], env);
  assert.equal(unknown.status, 1);
  assert.equal(unknown.stdout, "");
  assert.equal(unknown.stderr, "error: unexpected argument: --extra\n");
  assert.equal(existsSync(out), false);
});
