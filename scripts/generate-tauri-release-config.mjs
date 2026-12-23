#!/usr/bin/env node
/**
 * Generate a release-only Tauri config overlay for signed updater builds
 * (T8 / S6).
 *
 * Usage:
 *   CADUXO_UPDATER_PUBKEY=<base64 public key> \
 *     node scripts/generate-tauri-release-config.mjs --output <path>
 *
 * The public key is read only from the CADUXO_UPDATER_PUBKEY environment
 * variable (in CI: the repository variable of the same name) and is never
 * printed. Private signing material is never read by this script. The output
 * is a partial config overlay so the committed src-tauri/tauri.conf.json
 * keeps its non-secret empty updater placeholder for normal builds.
 */

import { writeFileSync } from "node:fs";

const BASE64_RE = /^[A-Za-z0-9+/]+={0,2}$/;

class CliError extends Error {}

function usage() {
  return "usage: CADUXO_UPDATER_PUBKEY=<base64 public key> node scripts/generate-tauri-release-config.mjs --output <path>";
}

function parseArgs(argv) {
  let output = null;
  for (let index = 0; index < argv.length; index += 1) {
    const arg = argv[index];
    if (arg === "--help" || arg === "-h") {
      process.stdout.write(`${usage()}\n`);
      process.exit(0);
    }
    if (arg === "--output") {
      if (output !== null) throw new CliError("duplicate argument: --output");
      const value = argv[index + 1];
      if (value === undefined || value.startsWith("--")) {
        throw new CliError("missing value for --output");
      }
      output = value;
      index += 1;
      continue;
    }
    throw new CliError(`unexpected argument: ${arg}`);
  }
  if (output === null) throw new CliError("missing required --output <path>");
  return { output };
}

function readPublicKey() {
  const raw = process.env.CADUXO_UPDATER_PUBKEY;
  if (raw === undefined) {
    throw new CliError("CADUXO_UPDATER_PUBKEY is required for a release build");
  }
  const key = raw.trim();
  if (key.length === 0) {
    throw new CliError("CADUXO_UPDATER_PUBKEY must not be empty");
  }
  if (
    /\s/.test(key) ||
    !BASE64_RE.test(key) ||
    key.length % 4 !== 0 ||
    Buffer.from(key, "base64").length === 0 ||
    Buffer.from(key, "base64").toString("base64") !== key
  ) {
    throw new CliError("CADUXO_UPDATER_PUBKEY must be a single base64-encoded public key");
  }
  return key;
}

function main() {
  const { output } = parseArgs(process.argv.slice(2));
  const pubkey = readPublicKey();
  const config = {
    bundle: { createUpdaterArtifacts: true },
    plugins: { updater: { pubkey } },
  };
  writeFileSync(output, `${JSON.stringify(config, null, 2)}\n`, { encoding: "utf8", mode: 0o600 });
  process.stdout.write(`release config written to ${output}\n`);
}

try {
  main();
} catch (error) {
  if (error instanceof CliError) {
    process.stderr.write(`error: ${error.message}\n`);
  } else {
    process.stderr.write(`error: ${error instanceof Error ? error.message : String(error)}\n`);
  }
  process.exitCode = 1;
}
