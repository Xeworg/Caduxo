/**
 * Behavioural checks for scripts/generate-updater-manifest.mjs (T8 / S6).
 *
 * Run with Node:
 *   node scripts/generate-updater-manifest.test.mjs
 *
 * All fixture files and signature strings are synthetic and live in a fresh
 * system temp directory removed in teardown. No real signing keys are used.
 */

import { test, after } from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const scriptPath = path.join(path.dirname(fileURLToPath(import.meta.url)), "generate-updater-manifest.mjs");
const scratchRoot = mkdtempSync(path.join(os.tmpdir(), "caduxo-manifest-test-"));

after(() => {
  rmSync(scratchRoot, { recursive: true, force: true });
});

let caseCounter = 0;
function makeCase() {
  const dir = path.join(scratchRoot, `case-${++caseCounter}`);
  mkdirSync(dir, { recursive: true });
  return dir;
}

function runGenerator(args) {
  return spawnSync(process.execPath, [scriptPath, ...args], { encoding: "utf8" });
}

function writeFile(dir, name, content = "") {
  const filePath = path.join(dir, name);
  writeFileSync(filePath, content, "utf8");
  return filePath;
}

function syntheticSignature(label) {
  return Buffer.from(`synthetic-minisign-signature:${label}`, "utf8").toString("base64");
}

function runGit(dir, args) {
  const result = spawnSync("git", args, { cwd: dir, encoding: "utf8" });
  if (result.error || result.status !== 0) {
    throw new Error(`git ${args.join(" ")} failed: ${result.error?.message ?? result.stderr}`);
  }
  return result.stdout;
}

function makeGitRepo(dir) {
  mkdirSync(dir, { recursive: true });
  runGit(dir, ["init", "-q", "."]);
  runGit(dir, ["config", "user.email", "caduxo-test@example.invalid"]);
  runGit(dir, ["config", "user.name", "Caduxo Test"]);
  runGit(dir, ["commit", "-q", "--allow-empty", "-m", "init\n\ncommit body"]);
  return dir;
}

function writeRepo(dir, versions) {
  mkdirSync(path.join(dir, "src-tauri"), { recursive: true });
  writeFileSync(
    path.join(dir, "package.json"),
    `${JSON.stringify({ name: "caduxo", version: versions.package }, null, 2)}\n`,
  );
  writeFileSync(
    path.join(dir, "src-tauri", "tauri.conf.json"),
    `${JSON.stringify({ productName: "Caduxo", version: versions.tauri }, null, 2)}\n`,
  );
  writeFileSync(
    path.join(dir, "src-tauri", "Cargo.toml"),
    `[package]\nname = "caduxo"\nversion = "${versions.cargo}"\n\n[dependencies]\nserde = "1"\n`,
  );
}

function writeArtifactAndSig(dir, assetName, sigContent, artifactContent = "synthetic artifact bytes") {
  const artifact = writeFile(dir, assetName, artifactContent);
  const signature = writeFile(dir, `${assetName}.sig`, sigContent);
  return { artifact, signature };
}

function expectFailure(result, expectedError, outputFile) {
  assert.equal(result.status, 1, `expected exit 1, stderr=${JSON.stringify(result.stderr)}`);
  assert.equal(result.stdout, "");
  assert.equal(result.stderr, `error: ${expectedError}\n`);
  if (outputFile) {
    assert.equal(existsSync(outputFile), false, "output file must not be written on failure");
  }
}

test("builds a deterministic Windows NSIS manifest and trims signature whitespace", () => {
  const dir = makeCase();
  const repo = path.join(dir, "repo");
  writeRepo(repo, { package: "0.2.2", tauri: "0.2.2", cargo: "0.2.2" });
  const signature = syntheticSignature("nsis");
  const { artifact, signature: sigPath } = writeArtifactAndSig(
    dir,
    "Caduxo_0.2.2_x64-setup.exe",
    `\n  ${signature}\r\n\n`,
  );
  const out1 = path.join(dir, "latest-1.json");
  const out2 = path.join(dir, "latest-2.json");

  const args = [
    "--tag", "v0.2.2",
    "--notes", "Fixes barcode imports and adds updater support.",
    "--pub-date", "2026-12-22T20:00:00Z",
    "--verify-repo", repo,
    "--platform", `windows-x86_64-nsis=${artifact}=${sigPath}`,
    "--platform", `windows-x86_64=${artifact}=${sigPath}`,
  ];

  const first = runGenerator([...args, "--output", out1]);
  assert.equal(first.status, 0, first.stderr);
  assert.equal(first.stdout, "");
  assert.equal(first.stderr, "");

  const second = runGenerator([...args, "--output", out2]);
  assert.equal(second.status, 0, second.stderr);
  assert.equal(second.stdout, "");
  assert.equal(second.stderr, "");

  const expected = `${JSON.stringify(
    {
      version: "0.2.2",
      notes: "Fixes barcode imports and adds updater support.",
      pub_date: "2026-12-22T20:00:00Z",
      platforms: {
        "windows-x86_64": {
          signature,
          url: "https://github.com/Xeworg/Caduxo/releases/download/v0.2.2/Caduxo_0.2.2_x64-setup.exe",
        },
        "windows-x86_64-nsis": {
          signature,
          url: "https://github.com/Xeworg/Caduxo/releases/download/v0.2.2/Caduxo_0.2.2_x64-setup.exe",
        },
      },
    },
    null,
    2,
  )}\n`;

  assert.equal(readFileSync(out1, "utf8"), expected);
  assert.equal(readFileSync(out2, "utf8"), expected);
});

test("builds Windows NSIS/MSI plus optional Linux AppImage platforms with notes file", () => {
  const dir = makeCase();
  const repo = path.join(dir, "repo");
  writeRepo(repo, { package: "0.2.2", tauri: "0.2.2", cargo: "0.2.2" });
  const nsisSig = syntheticSignature("nsis-2");
  const msiSig = syntheticSignature("msi-2");
  const appImageSig = syntheticSignature("appimage-2");
  const nsis = writeArtifactAndSig(dir, "Caduxo_0.2.2_x64-setup.exe", `${nsisSig}\n`);
  const msi = writeArtifactAndSig(dir, "Caduxo_0.2.2_x64_en-US.msi", msiSig);
  const appImage = writeArtifactAndSig(dir, "Caduxo_0.2.2_amd64.AppImage.tar.gz", `${appImageSig}\n`);
  const notesPath = writeFile(dir, "notes.txt", "Line one\r\nLine two\r\n\r\n");

  const result = runGenerator([
    "--tag", "v0.2.2",
    "--notes-file", notesPath,
    "--pub-date", "2026-12-22T21:30:05Z",
    "--verify-repo", repo,
    "--platform", `windows-x86_64-nsis=${nsis.artifact}=${nsis.signature}`,
    "--platform", `windows-x86_64-msi=${msi.artifact}=${msi.signature}`,
    "--platform", `windows-x86_64=${nsis.artifact}=${nsis.signature}`,
    "--platform", `linux-x86_64-appimage=${appImage.artifact}=${appImage.signature}`,
    "--require-platform", "windows-x86_64",
    "--require-platform", "windows-x86_64-nsis",
    "--require-platform", "windows-x86_64-msi",
    "--require-platform", "linux-x86_64-appimage",
  ]);

  assert.equal(result.status, 0, result.stderr);
  assert.equal(result.stderr, "");
  const manifest = JSON.parse(result.stdout);
  assert.deepEqual(Object.keys(manifest), ["version", "notes", "pub_date", "platforms"]);
  assert.equal(manifest.version, "0.2.2");
  assert.equal(manifest.notes, "Line one\nLine two");
  assert.equal(manifest.pub_date, "2026-12-22T21:30:05Z");
  assert.deepEqual(Object.keys(manifest.platforms), [
    "linux-x86_64-appimage",
    "windows-x86_64",
    "windows-x86_64-msi",
    "windows-x86_64-nsis",
  ]);
  assert.deepEqual(manifest.platforms["windows-x86_64-msi"], {
    signature: msiSig,
    url: "https://github.com/Xeworg/Caduxo/releases/download/v0.2.2/Caduxo_0.2.2_x64_en-US.msi",
  });
  assert.deepEqual(manifest.platforms["linux-x86_64-appimage"], {
    signature: appImageSig,
    url: "https://github.com/Xeworg/Caduxo/releases/download/v0.2.2/Caduxo_0.2.2_amd64.AppImage.tar.gz",
  });
});

test("accepts a raw AppImage updater artifact for linux-x86_64-appimage", () => {
  const dir = makeCase();
  const repo = path.join(dir, "repo");
  writeRepo(repo, { package: "0.2.2", tauri: "0.2.2", cargo: "0.2.2" });
  const sig = syntheticSignature("raw-appimage");
  const appImage = writeArtifactAndSig(dir, "Caduxo_0.2.2_amd64.AppImage", `${sig}\n`);

  const result = runGenerator([
    "--tag", "v0.2.2",
    "--notes", "AppImage release",
    "--pub-date", "2026-12-22T21:45:00Z",
    "--verify-repo", repo,
    "--platform", `linux-x86_64-appimage=${appImage.artifact}=${appImage.signature}`,
  ]);

  assert.equal(result.status, 0, result.stderr);
  assert.equal(result.stderr, "");
  const manifest = JSON.parse(result.stdout);
  assert.deepEqual(manifest.platforms["linux-x86_64-appimage"], {
    signature: sig,
    url: "https://github.com/Xeworg/Caduxo/releases/download/v0.2.2/Caduxo_0.2.2_amd64.AppImage",
  });
});

test("accepts semver prerelease/build versions and percent-encodes the tag in asset URLs", () => {
  const dir = makeCase();
  const repo = path.join(dir, "repo");
  writeRepo(repo, { package: "1.2.3-rc.1+build.5", tauri: "1.2.3-rc.1+build.5", cargo: "1.2.3-rc.1+build.5" });
  const sig = syntheticSignature("prerelease");
  const nsis = writeArtifactAndSig(dir, "Caduxo_1.2.3_x64-setup.exe", sig);

  const result = runGenerator([
    "--tag", "v1.2.3-rc.1+build.5",
    "--notes", "Release candidate",
    "--pub-date", "2026-12-22T22:00:00.250Z",
    "--repo", "ExampleOrg/Caduxo",
    "--verify-repo", repo,
    "--platform", `windows-x86_64-nsis=${nsis.artifact}=${nsis.signature}`,
  ]);

  assert.equal(result.status, 0, result.stderr);
  const manifest = JSON.parse(result.stdout);
  assert.equal(manifest.version, "1.2.3-rc.1+build.5");
  assert.equal(manifest.pub_date, "2026-12-22T22:00:00.250Z");
  assert.equal(
    manifest.platforms["windows-x86_64-nsis"].url,
    "https://github.com/ExampleOrg/Caduxo/releases/download/v1.2.3-rc.1%2Bbuild.5/Caduxo_1.2.3_x64-setup.exe",
  );
});

test("--tag-notes uses the documented fallback for a lightweight tag, not the commit message", () => {
  const dir = makeCase();
  const repo = makeGitRepo(path.join(dir, "repo"));
  runGit(repo, ["tag", "v0.2.2"]);
  const out = path.join(dir, "notes.txt");

  const result = runGenerator([
    "--tag-notes",
    "--tag", "v0.2.2",
    "--repo-root", repo,
    "--output", out,
  ]);

  assert.equal(result.status, 0, result.stderr);
  assert.equal(result.stdout, "");
  assert.equal(result.stderr, "");
  assert.equal(readFileSync(out, "utf8"), "Caduxo v0.2.2\n");
});

test("--tag-notes uses annotated tag message verbatim without shell evaluation", () => {
  const dir = makeCase();
  const repo = makeGitRepo(path.join(dir, "repo"));
  const marker = path.join(dir, "injected-marker");
  const message = `Caduxo 0.2.2\n\nFixes B1 $(touch ${marker}); \`echo not-run\``;
  runGit(repo, ["tag", "-a", "v0.2.2", "-m", message]);

  const result = runGenerator([
    "--tag-notes",
    "--tag", "v0.2.2",
    "--repo-root", repo,
  ]);

  assert.equal(result.status, 0, result.stderr);
  assert.equal(result.stderr, "");
  assert.equal(result.stdout, `${message}\n`);
  assert.equal(existsSync(marker), false);
});

test("--tag-notes falls back when an annotated tag has an empty message", () => {
  const dir = makeCase();
  const repo = makeGitRepo(path.join(dir, "repo"));
  runGit(repo, ["tag", "-a", "v0.2.2", "-m", ""]);

  const result = runGenerator([
    "--tag-notes",
    "--tag", "v0.2.2",
    "--repo-root", repo,
  ]);

  assert.equal(result.status, 0, result.stderr);
  assert.equal(result.stderr, "");
  assert.equal(result.stdout, "Caduxo v0.2.2\n");
});

test("--tag-notes fails closed for missing tags and invalid/injected tag names", () => {
  const dir = makeCase();
  const repo = makeGitRepo(path.join(dir, "repo"));
  const marker = path.join(dir, "injected-marker");

  const missing = runGenerator(["--tag-notes", "--tag", "v0.2.2", "--repo-root", repo]);
  assert.equal(missing.status, 1);
  assert.equal(missing.stdout, "");
  assert.equal(missing.stderr, "error: cannot resolve tag v0.2.2 in repository\n");

  for (const badTag of [`v0.2.2;touch ${marker}`, "0.2.2", "v0.2", "v0.2.2 --help"]) {
    const result = runGenerator(["--tag-notes", "--tag", badTag, "--repo-root", repo]);
    assert.equal(result.status, 1);
    assert.equal(result.stdout, "");
    assert.equal(result.stderr, "error: invalid tag: expected v<semver>\n");
  }
  assert.equal(existsSync(marker), false);
});

test("--check-tag-only validates tag against package.json, tauri.conf.json and Cargo.toml", () => {
  const dir = makeCase();
  const goodRepo = path.join(dir, "good");
  writeRepo(goodRepo, { package: "0.2.2", tauri: "0.2.2", cargo: "0.2.2" });

  const ok = runGenerator(["--check-tag-only", "--tag", "v0.2.2", "--verify-repo", goodRepo]);
  assert.equal(ok.status, 0, ok.stderr);
  assert.equal(
    ok.stdout,
    "ok: tag v0.2.2 matches package.json, src-tauri/tauri.conf.json and src-tauri/Cargo.toml\n",
  );
  assert.equal(ok.stderr, "");

  for (const field of ["package", "tauri", "cargo"]) {
    const mismatchRepo = path.join(dir, `mismatch-${field}`);
    const versions = { package: "0.2.2", tauri: "0.2.2", cargo: "0.2.2" };
    versions[field] = "0.2.1";
    writeRepo(mismatchRepo, versions);

    const result = runGenerator(["--check-tag-only", "--tag", "v0.2.2", "--verify-repo", mismatchRepo]);
    assert.equal(result.status, 1);
    assert.equal(result.stdout, "");
    assert.equal(
      result.stderr,
      "error: tag v0.2.2 does not match repository versions (package.json=" +
        `${versions.package}, src-tauri/tauri.conf.json=${versions.tauri}, ` +
        `src-tauri/Cargo.toml=${versions.cargo})\n`,
    );
  }
});

test("fails closed on missing or empty release inputs and writes no output", () => {
  const dir = makeCase();
  const repo = path.join(dir, "repo");
  writeRepo(repo, { package: "0.2.2", tauri: "0.2.2", cargo: "0.2.2" });
  const sig = syntheticSignature("failures");
  const good = writeArtifactAndSig(dir, "Caduxo_0.2.2_x64-setup.exe", sig);
  const out = path.join(dir, "latest.json");
  const baseArgs = [
    "--tag", "v0.2.2",
    "--notes", "Notes",
    "--pub-date", "2026-12-22T20:00:00Z",
    "--verify-repo", repo,
    "--output", out,
  ];

  const missingSig = runGenerator([
    ...baseArgs,
    "--platform", `windows-x86_64-nsis=${good.artifact}=${path.join(dir, "missing.exe.sig")}`,
  ]);
  expectFailure(missingSig, `missing signature file: ${path.join(dir, "missing.exe.sig")}`, out);

  const emptySigPath = writeFile(dir, "empty.sig", " \n\t\n");
  const emptySig = runGenerator([
    ...baseArgs,
    "--platform", `windows-x86_64-nsis=${good.artifact}=${emptySigPath}`,
  ]);
  expectFailure(emptySig, `signature file is empty: ${emptySigPath}`, out);

  const missingArtifactPath = path.join(dir, "missing.exe");
  const missingArtifact = runGenerator([
    ...baseArgs,
    "--platform", `windows-x86_64-nsis=${missingArtifactPath}=${good.signature}`,
  ]);
  expectFailure(missingArtifact, `missing artifact file: ${missingArtifactPath}`, out);

  const emptyArtifactPath = writeFile(dir, "empty.exe", "");
  const emptyArtifact = runGenerator([
    ...baseArgs,
    "--platform", `windows-x86_64-nsis=${emptyArtifactPath}=${good.signature}`,
  ]);
  expectFailure(emptyArtifact, `artifact file is empty: ${emptyArtifactPath}`, out);

  const emptyNotes = runGenerator([
    "--tag", "v0.2.2",
    "--notes", "   \n",
    "--pub-date", "2026-12-22T20:00:00Z",
    "--verify-repo", repo,
    "--platform", `windows-x86_64-nsis=${good.artifact}=${good.signature}`,
    "--output", out,
  ]);
  expectFailure(emptyNotes, "release notes must not be empty", out);
});

test("fails closed on invalid tag, version, pub_date, repo and asset URL characters", () => {
  const dir = makeCase();
  const repo = path.join(dir, "repo");
  writeRepo(repo, { package: "0.2.2", tauri: "0.2.2", cargo: "0.2.2" });
  const sig = syntheticSignature("validation");
  const good = writeArtifactAndSig(dir, "Caduxo_0.2.2_x64-setup.exe", sig);
  const out = path.join(dir, "latest.json");

  for (const badTag of ["0.2.2", "v0.2", "v01.2.2", "v0.2.2?x=1", "v0.2.2/../../x", "v0.2.2 "]) {
    const result = runGenerator([
      "--tag", badTag,
      "--notes", "Notes",
      "--pub-date", "2026-12-22T20:00:00Z",
      "--verify-repo", repo,
      "--platform", `windows-x86_64=${good.artifact}=${good.signature}`,
      "--output", out,
    ]);
    expectFailure(result, "invalid tag: expected v<semver>", out);
  }

  for (const badDate of ["2026-12-22 20:00:00", "2026-12-22T20:00:00+00:00", "2026-02-30T00:00:00Z", "2026-13-01T00:00:00Z"]) {
    const result = runGenerator([
      "--tag", "v0.2.2",
      "--notes", "Notes",
      "--pub-date", badDate,
      "--verify-repo", repo,
      "--platform", `windows-x86_64=${good.artifact}=${good.signature}`,
      "--output", out,
    ]);
    expectFailure(result, "invalid pub_date: expected ISO8601 UTC", out);
  }

  for (const badRepo of [
    "https://evil.example/Xeworg/Caduxo",
    "Xeworg/Caduxo?x=1",
    "evil.example/caduxo",
    "Xeworg/",
    "Xeworg/Caduxo/extra",
  ]) {
    const result = runGenerator([
      "--tag", "v0.2.2",
      "--notes", "Notes",
      "--pub-date", "2026-12-22T20:00:00Z",
      "--repo", badRepo,
      "--verify-repo", repo,
      "--platform", `windows-x86_64=${good.artifact}=${good.signature}`,
      "--output", out,
    ]);
    expectFailure(result, "invalid repo: expected GitHub owner/repo", out);
  }

  const badAssetName = "Caduxo bad?setup.exe";
  const badAssetSig = writeFile(dir, `${badAssetName}.sig`, sig);
  const badAssetPath = writeFile(dir, badAssetName, "synthetic");
  const badAsset = runGenerator([
    "--tag", "v0.2.2",
    "--notes", "Notes",
    "--pub-date", "2026-12-22T20:00:00Z",
    "--verify-repo", repo,
    "--platform", `windows-x86_64=${badAssetPath}=${badAssetSig}`,
    "--output", out,
  ]);
  expectFailure(badAsset, 'invalid asset name: expected ASCII letters, digits, ".", "_" and "-"', out);
});

test("fails closed on platform validation errors", () => {
  const dir = makeCase();
  const repo = path.join(dir, "repo");
  writeRepo(repo, { package: "0.2.2", tauri: "0.2.2", cargo: "0.2.2" });
  const sig = syntheticSignature("platforms");
  const nsis = writeArtifactAndSig(dir, "Caduxo_0.2.2_x64-setup.exe", sig);
  const out = path.join(dir, "latest.json");
  const baseArgs = [
    "--tag", "v0.2.2",
    "--notes", "Notes",
    "--pub-date", "2026-12-22T20:00:00Z",
    "--verify-repo", repo,
    "--output", out,
  ];

  expectFailure(
    runGenerator(baseArgs),
    "at least one --platform is required",
    out,
  );

  expectFailure(
    runGenerator([
      ...baseArgs,
      "--platform", `windows-x86_64-nsis=${nsis.artifact}=${nsis.signature}`,
      "--platform", `windows-x86_64-nsis=${nsis.artifact}=${nsis.signature}`,
    ]),
    "duplicate platform: windows-x86_64-nsis",
    out,
  );

  expectFailure(
    runGenerator([
      ...baseArgs,
      "--platform", `windows-x86_64-nsis=${nsis.artifact}=${nsis.signature}`,
      "--require-platform", "linux-x86_64-appimage",
    ]),
    "missing required platform: linux-x86_64-appimage",
    out,
  );

  expectFailure(
    runGenerator([
      ...baseArgs,
      "--platform", `macos-x86_64=${nsis.artifact}=${nsis.signature}`,
    ]),
    "invalid platform key: macos-x86_64",
    out,
  );

  expectFailure(
    runGenerator([
      ...baseArgs,
      "--platform", `linux-x86_64-appimage=${nsis.artifact}=${nsis.signature}`,
    ]),
    "asset name is not valid for platform linux-x86_64-appimage",
    out,
  );

  expectFailure(
    runGenerator([
      ...baseArgs,
      "--platform", `windows-x86_64-nsis=${nsis.artifact}`,
    ]),
    "invalid --platform value: expected <key>=<artifact>=<signature>",
    out,
  );
});

test("fails closed when tag does not match repository versions during manifest generation", () => {
  const dir = makeCase();
  const repo = path.join(dir, "repo");
  writeRepo(repo, { package: "0.2.1", tauri: "0.2.2", cargo: "0.2.2" });
  const sig = syntheticSignature("repo-mismatch");
  const nsis = writeArtifactAndSig(dir, "Caduxo_0.2.2_x64-setup.exe", sig);
  const out = path.join(dir, "latest.json");

  const result = runGenerator([
    "--tag", "v0.2.2",
    "--notes", "Notes",
    "--pub-date", "2026-12-22T20:00:00Z",
    "--verify-repo", repo,
    "--platform", `windows-x86_64=${nsis.artifact}=${nsis.signature}`,
    "--output", out,
  ]);
  expectFailure(
    result,
    "tag v0.2.2 does not match repository versions (package.json=0.2.1, src-tauri/tauri.conf.json=0.2.2, src-tauri/Cargo.toml=0.2.2)",
    out,
  );
});

test("fails closed on missing repository version files", () => {
  const dir = makeCase();
  const missingRepo = path.join(dir, "missing-repo");
  mkdirSync(missingRepo, { recursive: true });
  expectFailure(
    runGenerator(["--check-tag-only", "--tag", "v0.2.2", "--verify-repo", missingRepo]),
    "cannot read package.json under verify-repo",
  );

  const repo = path.join(dir, "no-cargo-version");
  writeRepo(repo, { package: "0.2.2", tauri: "0.2.2", cargo: "0.2.2" });
  writeFileSync(path.join(repo, "src-tauri", "Cargo.toml"), "[package]\nname = \"caduxo\"\n\n[dependencies]\n");
  expectFailure(
    runGenerator(["--check-tag-only", "--tag", "v0.2.2", "--verify-repo", repo]),
    "missing package version in src-tauri/Cargo.toml under verify-repo",
  );
});
