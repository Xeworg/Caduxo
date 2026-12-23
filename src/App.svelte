<!--
  App.svelte — top-level shell.

  Production implementation of the chosen artboard shell
  (design/caduxo-next/04-caduxo-unificado.html): a persistent dark rail
  with brand mark, store switcher and grouped navigation, plus a light
  workspace with a sticky topbar scan form. All pages keep their existing
  components and activeTab routing; switching the active store remounts
  the mounted page through a keyed epoch so pages that read
  `last_selected_store_id` refresh against the new store.

  Also installs the desktop-app layout guard: an `onMount`-scoped
  zoom guard blocks Ctrl/Cmd + wheel, Linux/WebKitGTK pinch gesture
  events, and Ctrl/Cmd + `+` / `-` / `=` / `0` (including their
  numpad variants) so the webview cannot be accidentally zoomed —
  see the `Zoom guard` section below. The native Tauri window keeps `minWidth: 960` /
  `minHeight: 640` so the OS still clamps the viewport; the CSS
  intentionally does NOT pin `.app-shell` / `html` / `body` to a
  minimum width because that combination forced body-level
  horizontal scrolling at constrained widths.

  Zoom guard
  ----------
  The guard registers listeners on both `window` and `document`
  in the capture phase (`{ passive: false, capture: true }` for
  `wheel` / WebKit `gesture*`, `{ capture: true }` for `keydown`)
  so it fires before any inner bubbling handler can call
  `stopPropagation`. Linux/KDE touchpad pinch can reach WebKitGTK
  as `gesturestart` / `gesturechange` / `gestureend` instead of a
  Ctrl+wheel event, so those gestures are cancelled explicitly. The
  keydown handler matches `event.code` (physical-key identifiers
  — `Equal`, `Minus`, `Digit0`, `NumpadAdd`, `NumpadSubtract`,
  `Numpad0`) so locale-dependent layouts (AZERTY, Dvorak, numpad)
  all map to the same blocked keys. The modifier check is
  `ctrlKey || metaKey`, so every other shortcut (Ctrl+S, Ctrl+R,
  Ctrl+P, Cmd+Q, Cmd+W) and every plain keypress (typing, scanner
  Enter, form shortcuts) passes through untouched. On mount we
  also force `document.documentElement.style.zoom = "1"` as a
  one-shot reset (typed as `string` on `CSSStyleDeclaration`,
  supported on Chromium / WebKit / WebView2 / WebKitGTK — the
  four backends Tauri ships) so any inherited OS-level zoom is
  cleared before the listeners take over. The cleanup returned by `onMount`
  cleanup tears down every listener when the component unmounts,
  so the guard never leaks into HMR or future routing. This is a
  desktop-app layout guard, not an accessibility policy: Caduxo
  is a fixed-layout desktop application, not a responsive
  website.
-->
<script lang="ts">
  import { onMount } from "svelte";
  import StoresPage from "./components/StoresPage.svelte";
  import ProductCatalogPage from "./components/ProductCatalogPage.svelte";
  import DashboardPage from "./components/DashboardPage.svelte";
  import CsvImportPage from "./components/CsvImportPage.svelte";
  import ReportsPage from "./components/ReportsPage.svelte";
  import BackupRestorePage from "./components/BackupRestorePage.svelte";
  import CalendarPage from "./components/CalendarPage.svelte";
  import ConfigurationPage from "./components/ConfigurationPage.svelte";
  import ScannerPage from "./components/ScannerPage.svelte";
  import ExpiryNotificationNotice from "./components/ExpiryNotificationNotice.svelte";
  import UpdatePrompt from "./components/UpdatePrompt.svelte";
  import AppSidebar, { type ShellTab } from "./components/AppSidebar.svelte";
  import AppTopbar from "./components/AppTopbar.svelte";
  import { scannerNavigation, SCANNER_EXIT_SIGNAL } from "./lib/navigation.js";

  let activeTab: ShellTab = $state("stores");

  // Incremented on an explicit store switch so the mounted page remounts and
  // re-reads the persisted `last_selected_store_id` (and any store-filtered
  // data) instead of keeping stale state from the previous store.
  let pageEpoch = $state(0);

  // Notification polling and its cleanup live inside
  // ExpiryNotificationNotice's onMount lifecycle, not at component setup.

  // Desktop-app layout guard: prevent the user from accidentally
  // zooming the webview via Ctrl/Cmd + wheel, Linux/WebKitGTK
  // touchpad pinch gestures, Ctrl/Cmd + the browser zoom hotkeys
  // (+ / - / = / 0, including their numpad variants), or opening
  // browser-native context menu actions such as Inspect / Print.
  // Caduxo is a fixed-layout desktop application
  // (not a responsive website), so users have no reason to zoom
  // the document and the resulting layout deformation is a real
  // bug, not an accessibility feature.
  //
  // The guard is installed in `onMount` (returned cleanup tears it
  // down on unmount) so registration is tied to the component
  // lifecycle and does not depend on Svelte reactive tracking
  // path. Listeners are attached in the capture phase on BOTH
  // `window` and `document`, so the gesture is caught before any
  // inner bubbling handler can call `stopPropagation` and the
  // wheel and gesture handlers are non-passive so `preventDefault`
  // actually suppresses browser zoom on Chromium / WebKit / WebView2 /
  // WebKitGTK (the Tauri WebKitGTK backend can receive KDE touchpad
  // pinch as WebKit `gesture*` events instead of Ctrl+wheel).
  //
  // The keydown handler checks `event.code` (the physical-key
  // identifier) instead of `event.key` (the produced character)
  // so locale-dependent layouts (AZERTY, Dvorak, numpad) all map
  // to the same blocked keys:
  //   Equal / Minus / Digit0      — main row (= with Shift is +, - is -, 0)
  //   NumpadAdd / NumpadSubtract / Numpad0 — numpad equivalents
  // The modifier check is `ctrlKey || metaKey`. Browser-native
  // print (`KeyP`) is also suppressed because Caduxo does not expose
  // printing through the webview chrome; every other shortcut
  // (Ctrl+S, Ctrl+R, Cmd+Q, Cmd+W, …) and every plain keypress
  // (normal typing, scanner Enter, form shortcuts) passes through
  // untouched.
  //
  // On mount we also force `document.documentElement.style.zoom =
  // "1"` as a one-shot reset. The `style.zoom` CSS property is
  // non-standard (CSS Zoom draft) but is supported on Chromium /
  // WebKit / WebView2 / WebKitGTK — the four backends Tauri ships
  // — and is typed as `string` on `CSSStyleDeclaration`, so the
  // assignment type-checks. The reset clears any zoom level the
  // webview may have inherited from the OS before the listeners
  // take over.
  const ZOOM_KEY_CODES = new Set([
    "Equal", // = / + (with Shift)
    "Minus", // -
    "Digit0", // 0 (main row)
    "NumpadAdd", // numpad +
    "NumpadSubtract", // numpad -
    "Numpad0", // numpad 0
  ]);

  onMount(() => {
    if (document.documentElement.style.zoom !== "1") {
      document.documentElement.style.zoom = "1";
    }

    const resetDocumentZoom = () => {
      if (document.documentElement.style.zoom !== "1") {
        document.documentElement.style.zoom = "1";
      }
    };
    const blockWheelZoom = (event: WheelEvent) => {
      if (event.ctrlKey || event.metaKey) {
        event.preventDefault();
        resetDocumentZoom();
      }
    };
    const blockGestureZoom = (event: Event) => {
      event.preventDefault();
      resetDocumentZoom();
    };
    const blockKeyZoom = (event: KeyboardEvent) => {
      if (!(event.ctrlKey || event.metaKey)) return;
      if (ZOOM_KEY_CODES.has(event.code) || event.code === "KeyP") {
        event.preventDefault();
      }
    };
    const usesNativeEditingMenu = (target: EventTarget | null): boolean => {
      if (!(target instanceof Element)) return false;
      const control = target.closest(
        'textarea, input:not([type="button"]):not([type="checkbox"]):not([type="color"]):not([type="file"]):not([type="hidden"]):not([type="image"]):not([type="radio"]):not([type="range"]):not([type="reset"]):not([type="submit"]), [contenteditable]:not([contenteditable="false"])',
      );
      return control !== null && !control.hasAttribute("disabled");
    };
    const blockNonEditingContextMenu = (event: MouseEvent) => {
      if (!usesNativeEditingMenu(event.target)) event.preventDefault();
    };
    const blockNonEditingContextMenuShortcut = (event: KeyboardEvent) => {
      if (event.key !== "ContextMenu" && !(event.key === "F10" && event.shiftKey)) return;
      if (usesNativeEditingMenu(document.activeElement)) return;
      event.preventDefault();
      event.stopPropagation();
    };

    window.addEventListener("wheel", blockWheelZoom, {
      passive: false,
      capture: true,
    });
    document.addEventListener("wheel", blockWheelZoom, {
      passive: false,
      capture: true,
    });
    window.addEventListener("keydown", blockKeyZoom, { capture: true });
    document.addEventListener("keydown", blockKeyZoom, { capture: true });
    document.addEventListener("contextmenu", blockNonEditingContextMenu, {
      capture: true,
    });
    window.addEventListener("keydown", blockNonEditingContextMenuShortcut, {
      capture: true,
    });
    window.addEventListener("gesturestart", blockGestureZoom, {
      passive: false,
      capture: true,
    });
    document.addEventListener("gesturestart", blockGestureZoom, {
      passive: false,
      capture: true,
    });
    window.addEventListener("gesturechange", blockGestureZoom, {
      passive: false,
      capture: true,
    });
    document.addEventListener("gesturechange", blockGestureZoom, {
      passive: false,
      capture: true,
    });
    window.addEventListener("gestureend", blockGestureZoom, {
      passive: false,
      capture: true,
    });
    document.addEventListener("gestureend", blockGestureZoom, {
      passive: false,
      capture: true,
    });

    return () => {
      window.removeEventListener("wheel", blockWheelZoom, {
        capture: true,
      });
      document.removeEventListener("wheel", blockWheelZoom, {
        capture: true,
      });
      window.removeEventListener("keydown", blockKeyZoom, { capture: true });
      document.removeEventListener("keydown", blockKeyZoom, {
        capture: true,
      });
      document.removeEventListener("contextmenu", blockNonEditingContextMenu, {
        capture: true,
      });
      window.removeEventListener("keydown", blockNonEditingContextMenuShortcut, {
        capture: true,
      });
      window.removeEventListener("gesturestart", blockGestureZoom, {
        capture: true,
      });
      document.removeEventListener("gesturestart", blockGestureZoom, {
        capture: true,
      });
      window.removeEventListener("gesturechange", blockGestureZoom, {
        capture: true,
      });
      document.removeEventListener("gesturechange", blockGestureZoom, {
        capture: true,
      });
      window.removeEventListener("gestureend", blockGestureZoom, {
        capture: true,
      });
      document.removeEventListener("gestureend", blockGestureZoom, {
        capture: true,
      });
    };
  });

  function setTab(next: ShellTab) {
    activeTab = next;
  }

  function handleStoreChange() {
    pageEpoch += 1;
  }

  // React to in-memory Dashboard → Scanner navigation requests.
  // When Dashboard (or the topbar scan field) writes a request into
  // `scannerNavigation`, the shell switches to the Scanner tab so
  // ScannerPage can consume it. SCANNER_EXIT_SIGNAL is explicitly excluded:
  // it is written by this component when the user leaves the Scanner tab and
  // must not re-activate the Scanner tab (ODD task 11 defect 1).
  $effect(() => {
    const unsub = scannerNavigation.subscribe((req) => {
      if (req !== null && req !== SCANNER_EXIT_SIGNAL) {
        activeTab = "scanner";
      }
    });
    return unsub;
  });

  // Track the previous tab so ScannerPage can clear its pinned lot context
  // when the user leaves the Scanner tab (ODD task 11).
  let previousTab: ShellTab | null = null;

  $effect(() => {
    const currentTab = activeTab;
    // When leaving Scanner, signal to clear the pinned context.
    // The sentinel is consumed by ScannerPage's effect below.
    if (previousTab === "scanner" && currentTab !== "scanner") {
      scannerNavigation.set(SCANNER_EXIT_SIGNAL);
    }
    previousTab = currentTab;
  });
</script>

<div class="app-shell">
  <AppSidebar
    {activeTab}
    onNavigate={setTab}
    onStoreChange={handleStoreChange}
  />

  <div class="app-main">
    <AppTopbar />

    <!-- Expiry alerts mirrored in-app when OS toasts are denied/failed/unconfirmed. -->
    <ExpiryNotificationNotice />

    <main class="app-content" id="main-content">
      {#key pageEpoch}
        {#if activeTab === "dashboard"}
          <DashboardPage />
        {:else if activeTab === "stores"}
          <StoresPage />
        {:else if activeTab === "products"}
          <ProductCatalogPage />
        {:else if activeTab === "calendar"}
          <CalendarPage />
        {:else if activeTab === "reports"}
          <ReportsPage />
        {:else if activeTab === "scanner"}
          <ScannerPage />
        {:else if activeTab === "import"}
          <CsvImportPage />
        {:else if activeTab === "backup"}
          <BackupRestorePage />
        {:else if activeTab === "settings"}
          <ConfigurationPage />
        {/if}
      {/key}
    </main>
  </div>
</div>

<!-- One-shot startup update offer and explicit consent/install flow (T7). -->
<UpdatePrompt />

<style>
  .app-shell {
    display: grid;
    grid-template-columns: 228px minmax(0, 1fr);
    min-height: 100vh;
    background: var(--color-base-100);
    color: var(--color-base-content);
  }

  .app-main {
    min-width: 0;
    display: flex;
    flex-direction: column;
  }

  .app-content {
    min-width: 0;
    flex: 1;
  }

  @media (max-width: 1024px) {
    .app-shell {
      grid-template-columns: 64px minmax(0, 1fr);
    }
  }
</style>
