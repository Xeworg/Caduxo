#!/usr/bin/env node
/**
 * Build and validate the Tauri updater `latest.json` manifest for a GitHub
 * Release (T8 / S6).
 *
 * Usage:
 *   node scripts/generate-updater-manifest.mjs \
 *     --tag v0.2.2 \
 *     --notes-file <path> \
 *     --pub-date 2026-12-22T20:00:00Z \
 *     --repo Xeworg/Caduxo \
 *     --verify-repo . \
 *     --platform windows-x86_64-nsis=<artifact>=<signature> \
 *     --platform windows-x86_64=<artifact>=<signature> \
 *     [--require-platform <target-key>]... \
 *     [--output release-assets/latest.json]
 *
 *   node scripts/generate-updater-manifest.mjs \
 *     --check-tag-only --tag v0.2.2 --verify-repo .
 *
 *   node scripts/generate-updater-manifest.mjs \
 *     --tag-notes --tag v0.2.2 --repo-root . --output <path>
 *
 * Only Node builtins are used. Release asset URLs are always derived from the
 * validated GitHub owner/repo, tag and artifact basename; no arbitrary URL can
 * be supplied. Signatures are read from the `.sig` files produced by the Tauri
 * bundler and trimmed only at their edges because the locked
 * `tauri-plugin-updater 2.12.0` decodes them with strict standard base64
 * (`base64::engine::general_purpose::STANDARD`), which rejects whitespace.
 * The generator requires a non-empty trimmed signature; strict decoding is
 * enforced by the plugin at install time.
 *
 * `--tag-notes` resolves release notes from the git tag object: annotated
 * tags (object type `tag`) use their tag message; lightweight tags (object
 * type `commit`) and annotated tags with an empty/whitespace-only message fall
 * back to `Caduxo <tag>`. The tag is validated as `v<semver>` before being
 * passed to git without a shell.
 */

import { spawnSync } from "node:child_process";
import { readFileSync, statSync, writeFileSync } from "node:fs";
import path from "node:path";

const SEMVER_RE =
  /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?(?:\+[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?$/;
const REPO_RE = /^[A-Za-z0-9][A-Za-z0-9-]*\/[A-Za-z0-9][A-Za-z0-9._-]*$/;
const PLATFORM_KEY_RE =
  /^(windows|linux|darwin)-(x86_64|i686|aarch64|armv7|riscv64)(?:-(?:nsis|msi|appimage|deb|rpm|app))?$/;
const ASSET_NAME_RE = /^[A-Za-z0-9][A-Za-z0-9._-]*$/;
const PUB_DATE_RE = /^(\d{4})-(\d{2})-(\d{2})T(\d{2}):(\d{2}):(\d{2})(?:\.(\d{1,9}))?Z$/;

class CliError extends Error {}

function usage() {
  return [
    "usage: node scripts/generate-updater-manifest.mjs --tag <vX.Y.Z> (--notes <text> | --notes-file <path>) --pub-date <ISO8601-UTC> [--repo <owner/repo>] [--verify-repo <root>] --platform <target-key>=<artifact>=<signature>... [--require-platform <target-key>]... [--output <path>]",
    "       node scripts/generate-updater-manifest.mjs --check-tag-only --tag <vX.Y.Z> --verify-repo <root>",
    "       node scripts/generate-updater-manifest.mjs --tag-notes --tag <vX.Y.Z> [--repo-root <root>] [--output <path>]",
  ].join("\n");
}

function parseArgs(argv) {
  const options = {
    tag: null,
    notes: null,
    notesFile: null,
    pubDate: null,
    repo: "Xeworg/Caduxo",
    repoSet: false,
    verifyRepo: null,
    platforms: [],
    requirePlatforms: [],
    output: null,
    checkTagOnly: false,
    tagNotes: false,
    repoRoot: null,
  };

  const setSingle = (name, value) => {
    if (options[name] !== null) throw new CliError(`duplicate option: ${name}`);
    options[name] = value;
  };

  for (let index = 0; index < argv.length; index += 1) {
    const arg = argv[index];
    if (arg === "--help" || arg === "-h") {
      process.stdout.write(`${usage()}\n`);
      process.exit(0);
    }
    if (arg === "--check-tag-only") {
      if (options.checkTagOnly) throw new CliError("duplicate option: --check-tag-only");
      options.checkTagOnly = true;
      continue;
    }
    if (arg === "--tag-notes") {
      if (options.tagNotes) throw new CliError("duplicate option: --tag-notes");
      options.tagNotes = true;
      continue;
    }
    if (
      arg === "--tag" ||
      arg === "--notes" ||
      arg === "--notes-file" ||
      arg === "--pub-date" ||
      arg === "--repo" ||
      arg === "--verify-repo" ||
      arg === "--repo-root" ||
      arg === "--platform" ||
      arg === "--require-platform" ||
      arg === "--output"
    ) {
      const value = argv[index + 1];
      if (value === undefined || value.startsWith("--")) {
        throw new CliError(`missing value for ${arg}`);
      }
      index += 1;
      switch (arg) {
        case "--tag":
          setSingle("tag", value);
          break;
        case "--notes":
          setSingle("notes", value);
          break;
        case "--notes-file":
          setSingle("notesFile", value);
          break;
        case "--pub-date":
          setSingle("pubDate", value);
          break;
        case "--repo":
          if (options.repoSet) throw new CliError("duplicate option: --repo");
          options.repo = value;
          options.repoSet = true;
          break;
        case "--verify-repo":
          setSingle("verifyRepo", value);
          break;
        case "--repo-root":
          setSingle("repoRoot", value);
          break;
        case "--platform":
          options.platforms.push(value);
          break;
        case "--require-platform":
          options.requirePlatforms.push(value);
          break;
        case "--output":
          setSingle("output", value);
          break;
      }
      continue;
    }
    throw new CliError(`unexpected argument: ${arg}`);
  }
  return options;
}

function parseTag(tag) {
  if (typeof tag !== "string" || !tag.startsWith("v")) {
    throw new CliError("invalid tag: expected v<semver>");
  }
  const version = tag.slice(1);
  if (!SEMVER_RE.test(version)) {
    throw new CliError("invalid tag: expected v<semver>");
  }
  return version;
}

function validateRepo(repo) {
  if (typeof repo !== "string" || !REPO_RE.test(repo)) {
    throw new CliError("invalid repo: expected GitHub owner/repo");
  }
  return repo;
}

function runGit(repoRoot, args) {
  const result = spawnSync("git", ["-C", repoRoot, ...args], { encoding: "utf8" });
  if (result.error) {
    throw new CliError("git is required to resolve tag notes");
  }
  return result;
}

function resolveTagNotes(tag, repoRoot) {
  const ref = `refs/tags/${tag}`;
  const typeResult = runGit(repoRoot, ["cat-file", "-t", ref]);
  if (typeResult.status !== 0) {
    throw new CliError(`cannot resolve tag ${tag} in repository`);
  }
  if (typeResult.stdout.trim() !== "tag") {
    return `Caduxo ${tag}`;
  }
  const contentResult = runGit(repoRoot, ["cat-file", "-p", ref]);
  if (contentResult.status !== 0) {
    throw new CliError(`cannot read annotated tag ${tag}`);
  }
  const separator = contentResult.stdout.indexOf("\n\n");
  const rawMessage = separator >= 0 ? contentResult.stdout.slice(separator + 2) : "";
  const notes = rawMessage.replace(/\r\n?/g, "\n").trim();
  return notes.length > 0 ? notes : `Caduxo ${tag}`;
}

function validatePlatformKey(key) {
  if (!PLATFORM_KEY_RE.test(key)) {
    throw new CliError(`invalid platform key: ${key}`);
  }
}

function readJsonVersion(filePath, displayName) {
  let parsed;
  try {
    parsed = JSON.parse(readFileSync(filePath, "utf8"));
  } catch (error) {
    if (error && error.code === "ENOENT") {
      throw new CliError(`cannot read ${displayName} under verify-repo`);
    }
    throw new CliError(`cannot read ${displayName} under verify-repo`);
  }
  if (typeof parsed.version !== "string") {
    throw new CliError(`missing version in ${displayName} under verify-repo`);
  }
  return parsed.version;
}

function readCargoPackageVersion(filePath) {
  let content;
  try {
    content = readFileSync(filePath, "utf8");
  } catch {
    throw new CliError("cannot read src-tauri/Cargo.toml under verify-repo");
  }
  let section = "";
  for (const rawLine of content.split(/\r?\n/)) {
    const line = rawLine.replace(/#.*$/, "").trim();
    if (line.length === 0) continue;
    const sectionMatch = /^\[([^\]]+)\]$/.exec(line);
    if (sectionMatch) {
      section = sectionMatch[1].trim();
      continue;
    }
    if (section !== "package") continue;
    const versionMatch = /^version\s*=\s*(?:"([^"]*)"|'([^']*)')\s*$/.exec(line);
    if (versionMatch) {
      return versionMatch[1] ?? versionMatch[2] ?? "";
    }
  }
  throw new CliError("missing package version in src-tauri/Cargo.toml under verify-repo");
}

function verifyRepoVersions(repoRoot, tag, version) {
  if (repoRoot === null) return;
  const packageVersion = readJsonVersion(path.join(repoRoot, "package.json"), "package.json");
  const tauriVersion = readJsonVersion(
    path.join(repoRoot, "src-tauri", "tauri.conf.json"),
    "src-tauri/tauri.conf.json",
  );
  const cargoVersion = readCargoPackageVersion(path.join(repoRoot, "src-tauri", "Cargo.toml"));
  if (packageVersion !== version || tauriVersion !== version || cargoVersion !== version) {
    throw new CliError(
      `tag ${tag} does not match repository versions (package.json=${packageVersion}, src-tauri/tauri.conf.json=${tauriVersion}, src-tauri/Cargo.toml=${cargoVersion})`,
    );
  }
}

function validatePubDate(pubDate) {
  if (typeof pubDate !== "string") {
    throw new CliError("invalid pub_date: expected ISO8601 UTC");
  }
  const match = PUB_DATE_RE.exec(pubDate);
  if (!match) throw new CliError("invalid pub_date: expected ISO8601 UTC");
  const year = Number(match[1]);
  const month = Number(match[2]);
  const day = Number(match[3]);
  const hour = Number(match[4]);
  const minute = Number(match[5]);
  const second = Number(match[6]);
  if (
    month < 1 ||
    month > 12 ||
    day < 1 ||
    day > 31 ||
    hour > 23 ||
    minute > 59 ||
    second > 59
  ) {
    throw new CliError("invalid pub_date: expected ISO8601 UTC");
  }
  const date = new Date(Date.UTC(year, month - 1, day, hour, minute, second));
  if (
    date.getUTCFullYear() !== year ||
    date.getUTCMonth() !== month - 1 ||
    date.getUTCDate() !== day ||
    date.getUTCHours() !== hour ||
    date.getUTCMinutes() !== minute ||
    date.getUTCSeconds() !== second
  ) {
    throw new CliError("invalid pub_date: expected ISO8601 UTC");
  }
  return pubDate;
}

function readNotes(options) {
  if (options.notes !== null && options.notesFile !== null) {
    throw new CliError("use either --notes or --notes-file, not both");
  }
  if (options.notes === null && options.notesFile === null) {
    throw new CliError("release notes are required (--notes or --notes-file)");
  }
  let raw = options.notes;
  if (options.notesFile !== null) {
    try {
      raw = readFileSync(options.notesFile, "utf8");
    } catch {
      throw new CliError("cannot read notes file");
    }
  }
  const notes = raw.replace(/\r\n?/g, "\n").trim();
  if (notes.length === 0) {
    throw new CliError("release notes must not be empty");
  }
  return notes;
}

function parsePlatformSpec(spec) {
  const first = spec.indexOf("=");
  const last = spec.lastIndexOf("=");
  if (first <= 0 || last <= first) {
    throw new CliError("invalid --platform value: expected <key>=<artifact>=<signature>");
  }
  const key = spec.slice(0, first);
  const artifactPath = spec.slice(first + 1, last);
  const signaturePath = spec.slice(last + 1);
  if (key.length === 0 || artifactPath.length === 0 || signaturePath.length === 0) {
    throw new CliError("invalid --platform value: expected <key>=<artifact>=<signature>");
  }
  return { key, artifactPath, signaturePath };
}

function assetNameIsValidForPlatform(key, assetName) {
  const parts = key.split("-");
  const suffix = parts.length === 3 ? parts[2] : null;
  const os = parts[0];
  if (suffix === "nsis") return assetName.endsWith(".exe");
  if (suffix === "msi") return assetName.endsWith(".msi");
  if (suffix === "appimage") {
    return assetName.endsWith(".AppImage") || assetName.endsWith(".AppImage.tar.gz");
  }
  if (suffix === "deb") return assetName.endsWith(".deb");
  if (suffix === "rpm") return assetName.endsWith(".rpm");
  if (suffix === "app") return assetName.endsWith(".app.tar.gz");
  if (os === "windows") {
    return assetName.endsWith(".exe") || assetName.endsWith(".msi");
  }
  if (os === "linux") {
    return (
      assetName.endsWith(".AppImage") ||
      assetName.endsWith(".AppImage.tar.gz") ||
      assetName.endsWith(".deb") ||
      assetName.endsWith(".rpm")
    );
  }
  return true;
}

function readArtifactAssetName(artifactPath, key) {
  let stat;
  try {
    stat = statSync(artifactPath);
  } catch {
    throw new CliError(`missing artifact file: ${artifactPath}`);
  }
  if (!stat.isFile()) {
    throw new CliError(`artifact file is not a regular file: ${artifactPath}`);
  }
  if (stat.size === 0) {
    throw new CliError(`artifact file is empty: ${artifactPath}`);
  }
  const assetName = path.basename(artifactPath);
  if (!ASSET_NAME_RE.test(assetName)) {
    throw new CliError('invalid asset name: expected ASCII letters, digits, ".", "_" and "-"');
  }
  if (!assetNameIsValidForPlatform(key, assetName)) {
    throw new CliError(`asset name is not valid for platform ${key}`);
  }
  return assetName;
}

function readSignature(signaturePath) {
  let raw;
  try {
    raw = readFileSync(signaturePath, "utf8");
  } catch {
    throw new CliError(`missing signature file: ${signaturePath}`);
  }
  const signature = raw.trim();
  if (signature.length === 0) {
    throw new CliError(`signature file is empty: ${signaturePath}`);
  }
  return signature;
}

function buildAssetUrl(repo, tag, assetName) {
  const url = `https://github.com/${repo}/releases/download/${encodeURIComponent(tag)}/${encodeURIComponent(assetName)}`;
  let parsed;
  try {
    parsed = new URL(url);
  } catch {
    throw new CliError("invalid release asset URL: must be a GitHub HTTPS release URL");
  }
  const expectedPath = `/${repo}/releases/download/${encodeURIComponent(tag)}/${encodeURIComponent(assetName)}`;
  if (
    parsed.protocol !== "https:" ||
    parsed.hostname !== "github.com" ||
    parsed.port !== "" ||
    parsed.username !== "" ||
    parsed.password !== "" ||
    parsed.search !== "" ||
    parsed.hash !== "" ||
    parsed.pathname !== expectedPath
  ) {
    throw new CliError("invalid release asset URL: must be a GitHub HTTPS release URL");
  }
  return url;
}

function main() {
  const options = parseArgs(process.argv.slice(2));
  if (options.tag === null) throw new CliError("missing required --tag <vX.Y.Z>");
  const version = parseTag(options.tag);

  if (options.tagNotes) {
    if (options.checkTagOnly) {
      throw new CliError("--tag-notes cannot be combined with --check-tag-only");
    }
    if (
      options.verifyRepo !== null ||
      options.notes !== null ||
      options.notesFile !== null ||
      options.pubDate !== null ||
      options.repoSet ||
      options.platforms.length > 0 ||
      options.requirePlatforms.length > 0
    ) {
      throw new CliError("--tag-notes cannot be combined with manifest options");
    }
    const notes = resolveTagNotes(options.tag, options.repoRoot ?? ".");
    const output = `${notes}\n`;
    if (options.output !== null) {
      writeFileSync(options.output, output, "utf8");
    } else {
      process.stdout.write(output);
    }
    return;
  }

  if (options.repoRoot !== null) {
    throw new CliError("--repo-root is only valid with --tag-notes");
  }

  if (options.checkTagOnly) {
    if (options.verifyRepo === null) {
      throw new CliError("--check-tag-only requires --verify-repo <root>");
    }
    verifyRepoVersions(options.verifyRepo, options.tag, version);
    process.stdout.write(
      `ok: tag ${options.tag} matches package.json, src-tauri/tauri.conf.json and src-tauri/Cargo.toml\n`,
    );
    return;
  }

  const repo = validateRepo(options.repo);
  if (options.pubDate === null) throw new CliError("missing required --pub-date <ISO8601-UTC>");
  const pubDate = validatePubDate(options.pubDate);
  const notes = readNotes(options);
  verifyRepoVersions(options.verifyRepo, options.tag, version);

  if (options.platforms.length === 0) {
    throw new CliError("at least one --platform is required");
  }
  for (const required of options.requirePlatforms) {
    validatePlatformKey(required);
  }

  const platformMap = new Map();
  for (const spec of options.platforms) {
    const { key, artifactPath, signaturePath } = parsePlatformSpec(spec);
    validatePlatformKey(key);
    if (platformMap.has(key)) {
      throw new CliError(`duplicate platform: ${key}`);
    }
    const assetName = readArtifactAssetName(artifactPath, key);
    const signature = readSignature(signaturePath);
    platformMap.set(key, {
      signature,
      url: buildAssetUrl(repo, options.tag, assetName),
    });
  }

  for (const required of options.requirePlatforms) {
    if (!platformMap.has(required)) {
      throw new CliError(`missing required platform: ${required}`);
    }
  }

  const platforms = {};
  for (const key of [...platformMap.keys()].sort()) {
    platforms[key] = platformMap.get(key);
  }

  const manifest = {
    version,
    notes,
    pub_date: pubDate,
    platforms,
  };
  const output = `${JSON.stringify(manifest, null, 2)}\n`;
  if (options.output !== null) {
    writeFileSync(options.output, output, "utf8");
  } else {
    process.stdout.write(output);
  }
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
