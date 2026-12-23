# Releasing Caduxo with Signed Updater Artifacts

This is the maintainer procedure for signed GitHub Releases and the in-app
updater feed (T8 / S6). See `docs/updating.md` for how the app checks, verifies,
backs up, and installs updates, and `docs/packaging.md` for general build and
distribution information.

> **Status of this repository preparation**: the tag workflow and helper
> scripts are prepared and tested with synthetic fixtures only. No signing key,
> repository variable, or secret is configured in this workspace, no real signed
> Tauri build has been executed, and no GitHub Release has been tagged,
> drafted, or published. The first authorized tag run still needs maintainer
> authorization and verification (see “First-run verification and limits”).

## Release variables, secrets, and keys

The workflow reads exactly these values:

| Name | Kind | Value |
| --- | --- | --- |
| `CADUXO_UPDATER_PUBKEY` | GitHub Actions **repository variable** (`vars.CADUXO_UPDATER_PUBKEY`) | Tauri updater minisign public key: a single base64 string from the generated `.pub` file. Public, not secret, but not committed to the repository. |
| `TAURI_SIGNING_PRIVATE_KEY` | GitHub Actions **secret** | Tauri updater private key material from the generated private key file. Never print, paste into issues/logs, commit, or store in an artifact. |
| `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` | GitHub Actions **secret** | Password protecting the private key. Must be non-empty for this workflow. |

No private key, password, or generated public key value belongs in source,
`tauri.conf.json`, git history, build logs, or artifacts. The release-only
overlay config generated at build time contains only the public key and
`createUpdaterArtifacts: true`; the source `src-tauri/tauri.conf.json` keeps its
empty placeholder for normal builds.

### One-time maintainer setup

1. On an offline machine, generate the updater key pair with the official Tauri
   signer from the pinned CLI version:
   ```sh
   npm run tauri -- signer generate -w <private-key-path>
   ```
   Enter a strong password interactively; do not pass it on a shell command
   line or leave it in shell history. Keep an encrypted offline backup of the
   private key and password. Do not commit either file.
2. Store the private key content as the GitHub repository secret
   `TAURI_SIGNING_PRIVATE_KEY`, and its password as
   `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`.
3. Store the generated public key base64 string (trimmed to one line, from the
   matching `.pub` file) as the repository variable
   `CADUXO_UPDATER_PUBKEY`. It is intentionally a variable rather than a secret
   so it can be injected into the compile-time `CADUXO_UPDATER_PUBKEY` env and
   the temporary release config overlay; it is still never committed.
4. Confirm the repository is the trusted feed repository
   (`Xeworg/Caduxo`) with Actions enabled and appropriate environment/tag
   protection rules. The app pins
   `https://github.com/Xeworg/Caduxo/releases/latest/download/latest.json`; a
   fork's release assets are not served by that pinned URL.
5. Do not rotate this key casually: installed builds pin the public key at
   compile time. A rotation requires shipping an old-key-signed release that
   contains the new public key before publishing releases signed with the new
   key.

### Why the public key is an overlay

The Tauri CLI 2.11.4 signing step validates that the private key in
`TAURI_SIGNING_PRIVATE_KEY` matches `plugins.updater.pubkey` in the merged
config, and `createUpdaterArtifacts` must be enabled only for signed releases.
For tag builds the workflow runs:

```sh
node scripts/generate-tauri-release-config.mjs --output <runner-temp>/tauri.release.conf.json
npm run tauri -- build --config <runner-temp>/tauri.release.conf.json
```

The generated overlay is:

```json
{
  "bundle": { "createUpdaterArtifacts": true },
  "plugins": { "updater": { "pubkey": "<CADUXO_UPDATER_PUBKEY>" } }
}
```

`CADUXO_UPDATER_PUBKEY` is also set in the build environment for the
compile-time binding. Normal `main` branch builds skip the overlay, skip
signing, skip updater artifact upload, and work without any signing variables or
secrets.

## Tag and version release procedure

1. **Bump all three validated versions together**:
   `package.json`, `src-tauri/tauri.conf.json`, and the `[package] version` in
   `src-tauri/Cargo.toml` (update lockfiles as appropriate). Merge the change to
   `main` through normal human review. A `main` push validates that the normal
   unsigned build still works without signing secrets.
2. **Run local checks** before tagging:
   ```sh
   node --check scripts/generate-updater-manifest.mjs
   node --check scripts/generate-tauri-release-config.mjs
   node scripts/generate-updater-manifest.test.mjs
   node scripts/generate-tauri-release-config.test.mjs
   node scripts/generate-updater-manifest.mjs --check-tag-only --tag v<version> --verify-repo .
   ```
   Also run the repository frontend/Rust checks required by the change.
3. **Create an annotated tag** on the exact matching commit:
   ```sh
   git tag -a v<version> -m "Caduxo <version>"
   ```
   Use the annotated tag message as release notes for `latest.json`. The
   workflow checks the tag object type (`git cat-file -t`), so lightweight tags
   (and annotated tags with empty messages) fall back to `Caduxo v<version>`
   and never publish the pointed commit message. The tag must be exactly
   `v<version>` matching all three version files.
4. **Push the tag only with human/repository authorization**:
   ```sh
   git push origin v<version>
   ```
   Pushing the tag is the publication action: the workflow builds on
   `ubuntu-22.04` and `windows-latest`, then the release job publishes a normal
   GitHub Release with `contents: write` and `softprops/action-gh-release@v2`.
   This workflow does not create a draft release. If a draft/approval gate is
   required by repository policy, configure tag/environment protection or a
   separate reviewed workflow before pushing; do not push a tag or publish a
   release without authorization.

### What the tag workflow validates and does

Both matrix jobs first fail fast on tags if any of the following is missing:
`CADUXO_UPDATER_PUBKEY`, `TAURI_SIGNING_PRIVATE_KEY`, or
`TAURI_SIGNING_PRIVATE_KEY_PASSWORD`; they also run the tag/version check
against the three version files. The release job repeats the tag/version check
and fails if any required signed artifact, signature, or `latest.json` output is
missing.

Expected signed artifacts and release assets (in addition to the existing
`caduxo_ubuntu.tar.gz` and `caduxo_windows.zip`):

| Platform/asset | Expected build path | Release asset name |
| --- | --- | --- |
| Windows NSIS installer | `src-tauri/target/release/bundle/nsis/Caduxo_<version>_x64-setup.exe` | `Caduxo_<version>_x64-setup.exe` |
| Windows NSIS signature | `<installer>.sig` (fallback: extension-replaced `.sig`) | `Caduxo_<version>_x64-setup.exe.sig` |
| Windows MSI installer | `src-tauri/target/release/bundle/msi/Caduxo_<version>_x64*.msi` (Tauri may add a locale suffix such as `_x64_en-US.msi`) | actual MSI basename |
| Windows MSI signature | `<msi>.sig` (fallback: extension-replaced `.sig`) | `<actual MSI basename>.sig` |
| Linux AppImage updater artifact | `bundle/appimage/Caduxo_<version>_amd64.AppImage` **or** `Caduxo_<version>_amd64.AppImage.tar.gz` (whichever Tauri emits signed) | same basename |
| Linux AppImage signature | `<artifact>.sig` (fallback: extension-replaced `.sig`) | `<artifact>.sig` |
| Updater manifest | generated by `scripts/generate-updater-manifest.mjs` | `latest.json` |

The raw NSIS setup `.exe` (and MSI) plus their exact `.sig` files and
`latest.json` are published as release assets directly, not only inside the
`.zip`/`.tar.gz` bundles. Based on the locked Tauri 2.11.4 CLI/bundler
conventions, `createUpdaterArtifacts: true` is expected to sign the raw bundles;
the exact primary signature name is `<artifact>.sig`, with an extension-replaced
`<name>.sig` accepted as a compatibility fallback. If the first real build emits
a different updater archive shape, the workflow fails closed with the expected
paths in its error, and the collection steps/`docs/updating.md` must be updated
from that observed output before publishing.

`latest.json` has this shape (values are illustrative placeholders only; no
real signature or key is stored in this repository):

```json
{
  "version": "<version without v>",
  "notes": "<annotated tag message or Caduxo v<version>>",
  "pub_date": "<ISO8601 UTC timestamp>",
  "platforms": {
    "linux-x86_64-appimage": {
      "signature": "<trimmed contents of the AppImage .sig file>",
      "url": "https://github.com/Xeworg/Caduxo/releases/download/v<version>/<appimage asset>"
    },
    "windows-x86_64": {
      "signature": "<trimmed contents of the NSIS .sig file>",
      "url": "https://github.com/Xeworg/Caduxo/releases/download/v<version>/Caduxo_<version>_x64-setup.exe"
    },
    "windows-x86_64-msi": {
      "signature": "<trimmed contents of the MSI .sig file>",
      "url": "https://github.com/Xeworg/Caduxo/releases/download/v<version>/Caduxo_<version>_x64_en-US.msi"
    },
    "windows-x86_64-nsis": {
      "signature": "<trimmed contents of the NSIS .sig file>",
      "url": "https://github.com/Xeworg/Caduxo/releases/download/v<version>/Caduxo_<version>_x64-setup.exe"
    }
  }
}
```

Platform keys follow the locked `tauri-plugin-updater 2.12.0` lookup order
(`{os}-{arch}-{installer}` first, then `{os}-{arch}`; installer names are
`nsis`, `msi`, `appimage`). The workflow publishes `windows-x86_64-nsis`,
`windows-x86_64-msi`, a `windows-x86_64` NSIS fallback, and
`linux-x86_64-appimage`. There is intentionally no generic `linux-x86_64` key:
deb/rpm installed builds are not offered updater downloads and fail closed with
no offer instead of receiving an AppImage. Signatures are trimmed only at their
edges; the plugin decodes `.sig` with strict standard base64, which rejects
trailing newlines/whitespace. Release asset URLs are always constructed from
validated GitHub `owner/repo`, `v<semver>` tag, and safe asset basenames;
the helper rejects other characters, duplicate/missing platforms, non-UTC
`pub_date`, invalid tags, empty signatures, and non-GitHub repo inputs.

## Rollback, unpublish, and publication cautions

- **Prefer a new patch release over editing/deleting a published release.**
  GitHub's `/releases/latest/download/latest.json` resolves to the repository's
  latest release. If a bad release is published, publish a new, fixed
  `v<next>` tag from a reviewed commit (with human/repository authorization)
  after verifying its signed artifacts. Do not reuse a tag, replace assets under
  an existing tag, or upload different bytes under the same version; clients may
  have already cached or verified the old artifact.
- **Unpublishing/drafting consequences.** Deleting a release/tag or converting
  it to draft/prerelease can make `/releases/latest` fall back to an older
  release or return 404 for clients that still have the version pinned/offered.
  Draft and prerelease releases are not served by the `/releases/latest` feed
  anyway. If an emergency unpublish is authorized, coordinate it with users and
  re-check the new latest release's `latest.json` and signatures; do not claim
  automatic rollback—the app does not auto-downgrade or auto-restore databases.
  (`allowDowngrades` remains false; pre-update SQLite snapshots are retained
  only as manual recovery copies.)
- **Key rotation/compromise.** Installed builds trust only their compile-time
  public key. Rotating the repository variable alone will make new artifacts
  fail verification on existing installs. Keep the key offline/backed up,
  restrict secret access, and handle compromise with a reviewed incident plan
  rather than silently swapping keys.
- **Signed-version binding is not yet enabled.** Installed
  `@tauri-apps/cli` 2.11.4 signs without a `version:<semver>` trusted comment,
  and `tauri-plugin-updater 2.12.0` rejects missing signed versions when
  `requireSignedVersion` is true. Upgrade the CLI to a signer that records
  signed versions, verify the decoded `.sig` trusted comment, re-sign/re-publish
  reachable releases, and enable `requireSignedVersion` in a separate reviewed
  change (see `docs/updating.md`).

## First-run verification and limits

Before treating signed release delivery as verified, perform an authorized
release and check:

1. The tag workflow succeeds on both runners and fails fast with a clear
   `::error::` when any variable/secret is missing (test this on a disposable
   fork/private copy, never by pushing an invalid production tag).
2. The release contains `latest.json`, both Windows raw installers and exact
   `.sig` files, the signed Linux AppImage updater artifact and `.sig`, and the
   original tarball/zip. Inspect `latest.json` URLs, version, notes,
   `pub_date`, signature trimming, and platform keys.
3. `https://github.com/Xeworg/Caduxo/releases/latest/download/latest.json`
   returns the published manifest and every asset URL downloads.
4. Install the Windows NSIS/MSI build on a native Windows test account, launch
   it, confirm a previous-version update prompt appears, accept it, confirm the
   downloaded artifact verifies, the pre-update backup is retained, and the
   installed app relaunches at the new version. Also verify the AppImage path on
   Linux if published.

Local preparation limits: no production variable/secrets were configured, no
real signing key was generated or used, no signed Tauri build or release was
executed, and no native Windows installation/relaunch was tested. The manifest
and release-config scripts have synthetic Node tests and the workflow YAML was
syntax-checked; the Windows PowerShell collection steps and real signed
`createUpdaterArtifacts` output paths have not been executed in this
environment and must be confirmed on the first authorized build.
