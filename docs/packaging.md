# Packaging Guide — Caduxo

This document covers runtime requirements, build prerequisites, and distribution options for Caduxo on Linux and Windows. It is the authoritative packaging reference for contributors and downstream packagers.

> **macOS**: Not a primary target for v1. The `tauri.conf.json` bundle target is `"all"`, which includes `.app` on macOS. The same WebKit/WebView assumptions below apply: macOS provides WebKit natively and requires no additional runtime.

---

## Runtime Dependencies

### Windows — WebView2

Caduxo uses Tauri v2, which embeds the operating system's native web-view for the UI layer.

| Component | Version | Notes |
| --------- | ------- | ----- |
| WebView2 Runtime | Evergreen (auto-updated) | Pre-installed on Windows 10 1803+ and all Windows 11 |
| Fallback | WebView2 Evergreen Bootstrapper | Installer-time fallback when configured and network access is available |

**No administrator rights are required** to run Caduxo when WebView2 is already present. On current Windows 10/11 installations this is normally true. If WebView2 is absent, the bundled/bootstrapper path may require network access and can be blocked by enterprise policy.

**Verification**: Check for the Evergreen Runtime in Windows Settings, confirm `msedgewebview2.exe` exists under `%ProgramFiles(x86)%\Microsoft\EdgeWebView\Application\`, or verify the WebView2 runtime registry entry. If absent, install the Evergreen Runtime before launching Caduxo, or use the installer path produced by Tauri on Windows.

### Linux — WebKitGTK

Tauri v2 on Linux uses WebKitGTK for the UI layer. This is a shared library dependency that must be present on the target system.

| Package (Debian/Ubuntu) | Package (Fedora/RHEL) | Package (Arch) |
| ------------------------ | ---------------------- | -------------- |
| `libwebkit2gtk-4.1-dev` | `webkit2gtk4.1-devel` | `webkit2gtk4.1` |
| `libgtk-3-dev` | `gtk3-devel` | `gtk3` |
| `libssl-dev` | `openssl-devel` | `openssl` |
| `libsoup-3.0-dev` | `libsoup3-devel` | `libsoup3` |
| `gdk-pixbuf-2.0-dev` | `gdk-pixbuf2-devel` | `gdk-pixbuf2` |
| `libcairo2-dev` | `cairo-devel` | `cairo` |
| `libpango1.0-dev` | `pango-devel` | `pango` |
| `libatk1.0-dev` | `atk-devel` | `atk` |
| `libglib2.0-dev` | `glib2-devel` | `glib2` |

**Minimum WebKitGTK version**: 4.1 (for Tauri v2 compatibility).

**No administrator rights are required** to run Caduxo on Linux with a system-provided WebKitGTK. For portable/sandboxed use, see the AppImage section below.

---

## Building from Source

### Prerequisites

| Tool | Version | Purpose |
| ---- | ------- | ------- |
| Rust | ≥ 1.77.2 | Backend compilation |
| Node.js | ≥ 18 | Frontend build |
| npm | any recent | Package management |
| Tauri CLI | v2 | `npm install -D @tauri-apps/cli` |

#### Linux build dependencies

```bash
# Debian/Ubuntu
sudo apt install libwebkit2gtk-4.1-dev libgtk-3-dev libssl-dev \
  libsoup-3.0-dev gdk-pixbuf-2.0-dev libcairo2-dev \
  libpango1.0-dev libatk1.0-dev libglib2.0-dev patchelf

# Fedora
sudo dnf install webkit2gtk4.1-devel gtk3-devel openssl-devel \
  libsoup3 gdk-pixbuf2-devel cairo-devel pango-devel \
  atk-devel glib2-devel patchelf
```

`patchelf` is required for AppImage bundling but not for `.deb`/`.rpm`.

#### Windows build dependencies

Install [Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/) with the "Desktop development with C++" workload. The Windows SDK and MSVC toolchain are required for the `x86_64-pc-windows-msvc` Rust target.

### Build Commands

```bash
# 1. Install frontend dependencies
npm install

# 2. Development build (fast, unoptimised)
npm run tauri dev

# 3. Production build (optimised binary + installers)
npm run tauri build
```

**Output artifacts** (Linux, from `src-tauri/target/release/bundle/`):

| Artifact | Path | Notes |
| -------- | ----- | ----- |
| Raw binary | `target/release/caduxo` | Standalone executable, requires WebKitGTK |
| Debian package | `bundle/deb/Caduxo_0.1.0_amd64.deb` | Installs binary + creates desktop entry |
| RPM package | `bundle/rpm/Caduxo-0.1.0-1.x86_64.rpm` | Installs binary + creates desktop entry |
| AppImage | `bundle/appimage/Caduxo_0.1.0_amd64.AppImage` | Portable; includes WebKitGTK runtime. **Requires `linuxdeploy`** at build time (see below) |

**Output artifacts** (Windows, from `src-tauri/target/release/bundle/`):

| Artifact | Path | Notes |
| -------- | ----- | ----- |
| Raw binary | `target/release/Caduxo.exe` | Standalone; requires WebView2 to be present or installable |
| MSI installer | `bundle/msi/Caduxo_0.1.0_x64.msi` | Standard Windows installer |
| NSIS installer | `bundle/nsis/Caduxo_0.1.0_x64-setup.exe` | Click-through installer |

### Signed Release and Updater Artifacts (CI)

Normal local and `main` branch builds above are unsigned and do not create
updater artifacts; the committed `src-tauri/tauri.conf.json` keeps the
non-secret empty updater placeholder and `createUpdaterArtifacts` remains off.
The tag workflow (`.github/workflows/build.yml`, `v*` tags) validates the tag
against `package.json`, `src-tauri/tauri.conf.json`, and `src-tauri/Cargo.toml`,
requires the repository variable `CADUXO_UPDATER_PUBKEY` plus the secrets
`TAURI_SIGNING_PRIVATE_KEY` and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`, builds
with a release-only updater overlay, and publishes the raw signed artifacts and
`latest.json` as GitHub Release assets alongside the existing tarball/zip:

- Windows: `Caduxo_<version>_x64-setup.exe` + `.sig` (NSIS, required) and
  `Caduxo_<version>_x64*.msi` + `.sig` (MSI; Tauri may add a locale suffix such
  as `_x64_en-US.msi`; collected by wildcard and referenced by actual basename),
  mapped to `windows-x86_64-nsis`, `windows-x86_64-msi`, and the
  `windows-x86_64` NSIS fallback.
- Linux: signed AppImage updater artifact (`Caduxo_<version>_amd64.AppImage` +
  `.sig`, or `.AppImage.tar.gz` + `.sig` when emitted by the Tauri CLI), mapped
  to `linux-x86_64-appimage`. Installed deb/rpm packages are not in the updater
  feed and fail closed without an update offer.
- `latest.json` attached to the same release for the pinned endpoint
  `https://github.com/Xeworg/Caduxo/releases/latest/download/latest.json`.

See `docs/updating.md` for runtime update behavior and feed details, and
`docs/releasing.md` for maintainer key setup, version/tag procedure, asset
verification, and rollback cautions. No production signing secrets, signed
build, or published release is verified by local tests; no native Windows
install/relaunch has been exercised yet.

---

## Distribution Options

### User-Level Install (No Admin Rights)

#### Linux — .deb / .rpm

Both packages are standard system packages. Installing them through the system package manager usually requires administrator privileges:

```bash
# Debian / Ubuntu
sudo dpkg -i Caduxo_0.1.0_amd64.deb

# Fedora / RHEL
sudo rpm -i Caduxo-0.1.0-1.x86_64.rpm
```

This does not affect normal execution: after installation, running Caduxo is a user-level operation. For no-admin distribution, prefer the raw binary or AppImage options below.

#### Windows — MSI / NSIS

The raw `.exe` is the safest no-admin distribution path. Installer behaviour depends on the bundle format and Windows policy:

```powershell
# MSI with an explicit user-writable location
msiexec /i Caduxo_0.1.0_x64.msi INSTALLDIR="%LOCALAPPDATA%\Caduxo"

# NSIS silent install to a user-writable location
.\Caduxo_0.1.0_x64-setup.exe /S /D="%LOCALAPPDATA%\Caduxo"
```

If WebView2 is absent, install or bootstrap the Evergreen Runtime before launch; this may require network access and can be restricted by enterprise policy.

---

### Portable / No-Install Run

#### Linux — AppImage

AppImage bundles Caduxo with its WebKitGTK runtime in a single portable file. No installation, no root, no package manager.

**Build requirement**: `linuxdeploy` must be present at build time:

```bash
# Download linuxdeploy (one-time)
wget -q "https://github.com/linuxdeploy/linuxdeploy/releases/download/continuous/linuxdeploy-x86_64.AppImage"
chmod +x linuxdeploy-x86_64.AppImage
export PATH="$PWD:$PATH"

# Build
npm run tauri build
# AppImage will be produced at bundle/appimage/
```

**Runtime**: Download the `.AppImage` file, make it executable, and run it:

```bash
chmod +x Caduxo_0.1.0_amd64.AppImage
./Caduxo_0.1.0_amd64.AppImage
```

The AppImage runtime mounts or extracts its payload to a runtime-managed temporary/cache location. The exact path is implementation-dependent (for example `/tmp/.mount_*` for native AppImage execution or an `appimage-run` cache path when using that wrapper). Do not rely on it for persistent app data.

> **AppImage bundler status (as of this writing)**: The AppImage bundler depends on external `linuxdeploy` tooling. Optional GTK/media plugins may be needed only when the bundle configuration enables additional framework bundling. If AppImage bundling fails, fall back to the raw binary + WebKitGTK system dependency.

#### Linux — Raw Binary

The raw binary at `target/release/caduxo` is fully functional on any Linux system with WebKitGTK 4.1 installed:

```bash
./target/release/caduxo
```

No installation needed. Data is stored at `~/.local/share/caduxo/` by default.

#### Windows — Portable .exe

The raw `Caduxo.exe` from the `target/release/` directory is portable:

1. Copy `Caduxo.exe` to any folder.
2. Run it. If WebView2 is absent, install the Evergreen Runtime or use the installer path produced by Tauri on Windows.
3. Data is stored at `%APPDATA%\com.caduxo.app\` by default.

No installer required. No registry modifications.

---

## Automatic Startup (Optional — Windows and Linux User Sessions)

Caduxo provides an optional **Automatic startup** card in Configuration with the toggle **Start with the operating system** (Spanish: «Inicio automático» / «Iniciar con el sistema operativo»), visible only on Windows and Linux. It is off when the operating system has no existing registration and never enables itself silently. The feature uses the official Tauri v2 `tauri-plugin-autostart` plugin (2.5.0) to read and update the current user's interactive login startup entry:

- **Windows**: per-user `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` value `Caduxo`, pointing at the current `Caduxo.exe`.
- **Linux**: per-user XDG autostart file `~/.config/autostart/Caduxo.desktop` with `[Desktop Entry]`, `Type=Application`, `Name=Caduxo`, `Terminal=false`, and `Exec=` pointing at the current executable (an AppImage uses the `APPIMAGE` path when present; raw/dev runs use the current executable path).

- It launches Caduxo at interactive user sign-in; it is **not** a Windows service and **not** a systemd unit or other background service.
- It runs per user and requires no administrator rights or UAC elevation.
- It does not create scheduled tasks, startup delays, credentials, custom registry code, or custom XDG shell code.
- The plugin's actual OS status is the single source of truth; the status is read back after every mutation, failures show the existing localized error alert, and the toggle is never optimistically flipped.
- No duplicate database setting is stored; the OS registration is the only state.
- On macOS and web builds the toggle is not exposed and no startup registration or update is performed.

For an installed Windows build, the startup entry targets the installed `Caduxo.exe`; for the portable `.exe`, it targets that executable's current path, so moving the portable file requires toggling the option off and on again from the new location. On Linux, moving the raw binary or AppImage path likewise requires toggling the option off and on again so the desktop entry is regenerated with the new path.

### Linux Isolated Verification (User-Session Autostart)

The real Linux plugin path is exercised by `src-tauri/tests/linux_autostart.rs` using Tauri's mock runtime (`tauri` dev feature `test`) and `tauri_plugin_autostart::ManagerExt`. The test points `HOME` at a fresh temporary directory before plugin setup and verifies:

1. Initial `is_enabled()` readback is false and no desktop entry exists.
2. Enabling creates `~/.config/autostart/Caduxo.desktop` with `[Desktop Entry]`, `Type=Application`, `Name=Caduxo`, `Terminal=false`, and `Exec=` matching the current executable path.
3. Plugin readback (`is_enabled()`, the same read path used by the typed command) reports true after enable.
4. Disabling removes the desktop entry and readback reports false.
5. The created path stays under the temporary `HOME`; the real user's `~/.config/autostart` is not modified.

Run it with:

```bash
cargo test --manifest-path src-tauri/Cargo.toml --test linux_autostart -- --test-threads=1
```

**Current Linux verification caveat**: this isolated test proves the real plugin writes, reads, and removes the XDG autostart entry, but it does not log out/in to a real desktop session in the headless test environment. Actual desktop login/logout behavior remains to be confirmed manually on a Linux desktop session; the test never modifies the real user's autostart directory.

### Manual Installed-Windows Smoke Test

Automated checks run on Linux against a fake adapter and the isolated Linux plugin test; they do not exercise the Windows registry path. Complete this smoke test on a native installed Windows VM or dedicated test account before treating Windows login startup as verified:

1. Install the MSI/NSIS build on a clean Windows test account and launch Caduxo.
2. Open Configuration and confirm the "Automatic startup" card with the "Start with the operating system" toggle is visible and off, with no `Caduxo` value under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`.
3. Enable the toggle; confirm it stays on, the registry entry points to the installed `Caduxo.exe`, and Caduxo starts after signing out and back in (interactive user sign-in, not a service).
4. Disable the toggle; confirm the registry entry is removed and Caduxo does not start on the next sign-in.
5. Confirm a forced failure shows the localized error alert, leaves the switch unchanged, and keeps the toggle unavailable while status is unresolved.

**Current verification gap**: native installed-Windows login enable/disable has not been executed for this change. Treat the Windows registry behavior as unverified until the manual smoke test passes on a native Windows machine.

---

## Local Expiry Notifications (Windows and Other Desktop Targets)

Caduxo checks due expiry lots when the app starts and then sequentially while it is running (every 15 minutes; no background service or concurrent worker). Native OS notifications are attempted first when permission is granted. A due alert is also shown in the app whenever the OS toast cannot be shown or cannot be confirmed:

- OS notification permission is denied or the permission API fails.
- The OS notification send call fails.
- The platform is Windows. The Tauri notification API resolves without confirming that Windows actually displayed the toast, so Windows native delivery is treated as unconfirmed and due alerts are mirrored in the app.

Failures are surfaced as localized, actionable messages with a Retry action; raw backend errors and sensitive inventory fields are not placed in failure messages. A due lot is recorded in `notification_log` only after a successful native dispatch or an in-app display, and repeated checks/retries do not send duplicate notices for the same lot and calendar date.

### Installed Windows vs Portable EXE / OS Notification Settings

- **Installed MSI/NSIS build**: expected to have the registered application identity/Start Menu shortcut needed for Windows toast notifications. The user must still allow Caduxo notifications in Windows Settings and ensure Focus Assist / Do Not Disturb is not suppressing them.
- **Portable `Caduxo.exe`**: no installer or Start Menu registration is created, so Windows can silently suppress toasts even when the notification API succeeds. Caduxo still attempts the native toast but mirrors due alerts in the app so they remain visible.
- **OS settings**: disabling per-app notifications or enabling Focus Assist/Do Not Disturb can suppress toasts on an installed build too. On macOS/Linux, OS notification settings can similarly hide notifications even when permission is granted.
- In-app fallback notices do not modify registry settings, grant OS permissions, install shortcuts, or require administrator rights; they keep due lots visible until the user acknowledges them.

### Manual Installed-Windows Notification Smoke Test (Deferred Native Validation)

Automated tests run on Linux against fake OS/clock adapters and temporary databases; they do not exercise Windows toast or AppUserModelID behavior. Complete this smoke test on a native installed Windows VM or dedicated test account before treating Windows notification display as verified:

1. Install the MSI/NSIS build, launch Caduxo, and confirm Windows Settings > System > Notifications allows Caduxo and Focus Assist is not suppressing notifications.
2. Create an active lot due today or inside its alert window and wait for the startup/poll check.
3. Confirm the due alert appears in-app and that the native Windows toast appears in Action Center. Dismiss the in-app notice and confirm a later poll on the same calendar day does not show a duplicate.
4. Disable Caduxo notifications in Windows Settings (or enable Focus Assist) and trigger another due lot. Confirm the in-app alert is still visible with the actionable fallback/failure message while the OS toast is absent.
5. Run the portable `Caduxo.exe` from a folder without installing. Confirm due alerts remain visible in the app even if Windows silently suppresses the toast.

**Current verification gap**: native installed-Windows notification display and portable-EXE toast suppression have not been executed for this change. Treat Windows toast behavior as unverified until this manual smoke test passes on a native Windows machine.

---

## Cross-Compilation

### Building Windows Binaries

Preferred strategy: build Windows artifacts on a Windows runner with Visual Studio Build Tools installed.

```powershell
npm install
npm run tauri build
```

This is the only supported path for validating the full Windows bundle set (`.exe`, `.msi`, and NSIS installer) because those installers depend on Windows-specific tooling.

Linux cross-compilation is possible only for lower-level Rust checks and requires a dedicated Windows GNU target/toolchain. Treat it as a smoke check, not as release validation:

```bash
rustup target add x86_64-pc-windows-gnu
sudo apt install mingw-w64
cd src-tauri
cargo check --target x86_64-pc-windows-gnu
```

Do not mark Windows packaging validated until `npm run tauri build` has passed on a Windows machine or CI runner.

---

## Build Validation Results (Linux, Fedora 44)

The following commands were run and passed on a standard Linux desktop environment:

| Command | Result | Output |
| -------- | ------ | ------ |
| `npx tsc --noEmit` | ✅ Pass | No TypeScript errors |
| `npm run build` | ✅ Pass | Frontend built in ~926ms |
| `cargo check` | ✅ Pass | 19 pre-existing warnings (dead code); 0 errors |
| `cargo check --release --lib` | ✅ Pass | Binary compiled in ~58s |
| `cargo clippy --lib --tests` | ✅ Pass | 0 clippy errors |
| `cargo test --lib` | ✅ Pass | 236 tests passed |
| `npm run tauri build` | ✅ Pass | Binary + `.deb` + `.rpm` + `.AppImage` built successfully after refreshing Tauri's cached `linuxdeploy` binary. |

**Binary size**: 21 MB (stripped release binary).

**AppImage size**: 107 MB.

---

## Data Storage Locations

| OS | Default path | Notes |
| -- | ------------ | ----- |
| Linux | `~/.local/share/caduxo/` | Follows XDG Base Directory spec |
| Windows | `%APPDATA%\com.caduxo.app\` | Per-user roaming app data, no admin needed |
| AppImage | Runtime-managed mount/cache path | Extracted payload location varies by AppImage runtime; app data still goes to `~/.local/share/caduxo/` |

The database file is `caduxo.db` (with optional `.db-wal` and `.db-shm` sidecars in WAL mode). Logs are written to `logs/` under the same base directory.

---

## Dependency Summary

| Dependency | Source | Required by |
| ---------- | ------ | ----------- |
| WebView2 Runtime | Windows pre-installed / bootstrapper | Windows UI |
| WebKitGTK 4.1 | System package (Linux) | Linux UI |
| GTK 3 | System package (Linux) | Linux UI |
| SQLite | Bundled (via `rusqlite` / `sqlx`) | All platforms |
| OpenSSL | System package | HTTPS-capable Tauri plugins |
| `tauri-plugin-autostart` 2.5.0 | Bundled via Cargo | Optional user-session login startup toggle (Windows and Linux) |
| `tauri-plugin-updater` 2.12.0 | Bundled via Cargo | Signed GitHub Release update check/download/install; feed artifacts produced by the tag workflow (`docs/releasing.md`) |
