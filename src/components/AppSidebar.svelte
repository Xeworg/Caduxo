<script module lang="ts">
  export type ShellTab =
    | "dashboard"
    | "stores"
    | "products"
    | "calendar"
    | "reports"
    | "scanner"
    | "import"
    | "backup"
    | "settings";
</script>

<script lang="ts">
  import { onMount, tick } from "svelte";
  import caduxoMark from "../assets/caduxo-mark.png";
  import { LL } from "../i18n/i18n-svelte.js";
  import { humanizeError } from "../lib/errors.js";
  import {
    getSettings,
    listStores,
    updateSettings,
    type StoreResponse,
  } from "../lib/stores.js";

  interface Props {
    activeTab: ShellTab;
    onNavigate: (tab: ShellTab) => void;
    onStoreChange?: (storeId: string) => void;
  }

  let { activeTab, onNavigate, onStoreChange }: Props = $props();

  type IconName =
    | "panel"
    | "calendar"
    | "scan"
    | "box"
    | "pin"
    | "import"
    | "report"
    | "backup"
    | "settings"
    | "store"
    | "chevron-down"
    | "check";

  type NavItem = {
    id: ShellTab;
    label: () => string;
    icon: IconName;
  };

  const operationItems: NavItem[] = [
    { id: "dashboard", label: () => $LL.nav.dashboard(), icon: "panel" },
    { id: "calendar", label: () => $LL.nav.calendar(), icon: "calendar" },
    { id: "scanner", label: () => $LL.nav.scanner(), icon: "scan" },
    { id: "products", label: () => $LL.nav.products(), icon: "box" },
  ];

  const dataItems: NavItem[] = [
    { id: "stores", label: () => $LL.shell.nav.locations(), icon: "pin" },
    { id: "import", label: () => $LL.nav.import(), icon: "import" },
    { id: "reports", label: () => $LL.nav.reports(), icon: "report" },
    { id: "backup", label: () => $LL.nav.backup(), icon: "backup" },
    { id: "settings", label: () => $LL.nav.settings(), icon: "settings" },
  ];

  let loadingStores = $state(true);
  let stores = $state<StoreResponse[]>([]);
  let selectedStoreId = $state<string | null>(null);
  let loadError = $state("");
  let saveError = $state("");
  let saving = $state(false);
  let menuOpen = $state(false);

  let storeWrap: HTMLDivElement | undefined = $state();
  let storeButton: HTMLButtonElement | undefined = $state();
  let storeMenu: HTMLDivElement | undefined = $state();

  const activeStore = $derived(
    stores.find((store) => store.id === selectedStoreId) ?? null,
  );

  const activeStoreName = $derived(
    activeStore?.name ??
      (loadingStores ? $LL.shell.store.loading() : $LL.shell.store.none()),
  );

  onMount(() => {
    let cancelled = false;

    async function loadStoreState() {
      loadingStores = true;
      loadError = "";
      try {
        const [settings, storeList] = await Promise.all([
          getSettings(),
          listStores(),
        ]);
        if (cancelled) return;
        stores = storeList;
        const saved = settings.last_selected_store_id;
        const validSaved =
          saved && storeList.some((store) => store.id === saved) ? saved : null;
        if (validSaved) {
          selectedStoreId = validSaved;
          return;
        }
        const fallback =
          storeList.find((store) => store.is_active) ?? storeList[0] ?? null;
        selectedStoreId = fallback?.id ?? null;
        if (fallback) {
          try {
            await updateSettings({ last_selected_store_id: fallback.id });
            onStoreChange?.(fallback.id);
          } catch {
            // Non-critical: the switcher still shows the fallback store.
          }
        }
      } catch {
        if (cancelled) return;
        stores = [];
        selectedStoreId = null;
        loadError = $LL.shell.store.loadError();
      } finally {
        if (!cancelled) loadingStores = false;
      }
    }

    void loadStoreState();
    return () => {
      cancelled = true;
    };
  });

  $effect(() => {
    if (!menuOpen) return;
    function handlePointerDown(event: PointerEvent) {
      if (!(event.target instanceof Node)) return;
      if (storeWrap?.contains(event.target)) return;
      menuOpen = false;
    }
    document.addEventListener("pointerdown", handlePointerDown, true);
    return () => {
      document.removeEventListener("pointerdown", handlePointerDown, true);
    };
  });

  function toggleMenu() {
    if (menuOpen) {
      closeMenu(false);
    } else {
      void openMenu();
    }
  }

  async function openMenu() {
    if (menuOpen) return;
    menuOpen = true;
    saveError = "";
    await tick();
    const target =
      storeMenu?.querySelector<HTMLButtonElement>('[aria-checked="true"]') ??
      storeMenu?.querySelector<HTMLButtonElement>('[role="menuitemradio"]');
    target?.focus();
  }

  function closeMenu(restoreFocus: boolean) {
    if (!menuOpen) return;
    menuOpen = false;
    if (restoreFocus) {
      queueMicrotask(() => storeButton?.focus());
    }
  }

  function handleStoreButtonKeydown(event: KeyboardEvent) {
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      if (!menuOpen) {
        void openMenu();
      } else {
        const target =
          storeMenu?.querySelector<HTMLButtonElement>('[aria-checked="true"]') ??
          storeMenu?.querySelector<HTMLButtonElement>('[role="menuitemradio"]');
        target?.focus();
      }
      return;
    }
    if (event.key === "Escape" && menuOpen) {
      event.preventDefault();
      closeMenu(true);
    }
  }

  function handleMenuKeydown(event: KeyboardEvent) {
    const items = storeMenu
      ? Array.from(
          storeMenu.querySelectorAll<HTMLButtonElement>(
            '[role="menuitemradio"]',
          ),
        )
      : [];
    if (event.key === "Escape") {
      event.preventDefault();
      closeMenu(true);
      return;
    }
    if (event.key === "Tab") {
      closeMenu(false);
      return;
    }
    if (items.length === 0) return;
    const currentIndex = items.findIndex(
      (item) => item === document.activeElement,
    );
    const focusAt = (index: number) => {
      const wrapped = ((index % items.length) + items.length) % items.length;
      items[wrapped]?.focus();
    };
    if (event.key === "ArrowDown") {
      event.preventDefault();
      focusAt(currentIndex < 0 ? 0 : currentIndex + 1);
    } else if (event.key === "ArrowUp") {
      event.preventDefault();
      focusAt(currentIndex < 0 ? items.length - 1 : currentIndex - 1);
    } else if (event.key === "Home") {
      event.preventDefault();
      focusAt(0);
    } else if (event.key === "End") {
      event.preventDefault();
      focusAt(items.length - 1);
    }
  }

  async function chooseStore(id: string) {
    if (saving) return;
    if (id === selectedStoreId) {
      closeMenu(true);
      return;
    }
    saving = true;
    saveError = "";
    try {
      const updated = await updateSettings({ last_selected_store_id: id });
      const nextId = updated.last_selected_store_id ?? id;
      selectedStoreId = nextId;
      closeMenu(true);
      onStoreChange?.(nextId);
    } catch (e) {
      saveError = $LL.shell.store.saveError({
        msg: humanizeError(e) || $LL.errors.generic(),
      });
    } finally {
      saving = false;
    }
  }
</script>

{#snippet railIcon(name: IconName)}
  <svg
    class="rail-icon"
    viewBox="0 0 24 24"
    fill="none"
    stroke="currentColor"
    stroke-width="1.75"
    stroke-linecap="round"
    stroke-linejoin="round"
    aria-hidden="true"
    focusable="false"
  >
    {#if name === "panel"}
      <rect x="3" y="3" width="7" height="7" rx="1.5"></rect>
      <rect x="14" y="3" width="7" height="7" rx="1.5"></rect>
      <rect x="3" y="14" width="7" height="7" rx="1.5"></rect>
      <rect x="14" y="14" width="7" height="7" rx="1.5"></rect>
    {:else if name === "calendar"}
      <rect x="3" y="5" width="18" height="16" rx="2"></rect>
      <path d="M8 3v4M16 3v4M3 10h18"></path>
    {:else if name === "scan"}
      <path d="M3 7V5a2 2 0 0 1 2-2h2M17 3h2a2 2 0 0 1 2 2v2M21 17v2a2 2 0 0 1-2 2h-2M7 21H5a2 2 0 0 1-2-2v-2"></path>
      <path d="M7 8v8M10 8v8M13 8v8M17 8v8"></path>
    {:else if name === "box"}
      <path d="M21 8 12 3 3 8l9 5 9-5Z"></path>
      <path d="M3 8v8l9 5 9-5V8"></path>
      <path d="M12 13v8"></path>
    {:else if name === "pin"}
      <path d="M12 21s7-5.4 7-11a7 7 0 1 0-14 0c0 5.6 7 11 7 11Z"></path>
      <circle cx="12" cy="10" r="2.5"></circle>
    {:else if name === "import"}
      <path d="M12 3v12m0 0 4-4m-4 4-4-4"></path>
      <path d="M4 17v2a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-2"></path>
    {:else if name === "report"}
      <path d="M7 3h7l5 5v13a1 1 0 0 1-1 1H7a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1Z"></path>
      <path d="M14 3v5h5M9 13h6M9 17h6"></path>
    {:else if name === "backup"}
      <ellipse cx="12" cy="5" rx="8" ry="3"></ellipse>
      <path d="M4 5v6c0 1.7 3.6 3 8 3s8-1.3 8-3V5"></path>
      <path d="M4 11v6c0 1.7 3.6 3 8 3s8-1.3 8-3v-6"></path>
    {:else if name === "settings"}
      <path d="M4 7h10M18 7h2M4 17h2M10 17h10"></path>
      <circle cx="16" cy="7" r="2.5"></circle>
      <circle cx="8" cy="17" r="2.5"></circle>
    {:else if name === "store"}
      <path d="M4 9h16l-1-5H5L4 9Z"></path>
      <path d="M5 9v11h14V9"></path>
      <path d="M9 20v-6h6v6"></path>
    {:else if name === "chevron-down"}
      <path d="m6 9 6 6 6-6"></path>
    {:else if name === "check"}
      <path d="m5 12.5 4.5 4.5L19 7"></path>
    {/if}
  </svg>
{/snippet}

<aside class="app-rail" aria-label={$LL.common.mainNav()}>
  <div class="brand">
    <button
      type="button"
      class="brand-button"
      onclick={() => onNavigate("dashboard")}
      aria-label={$LL.shell.brandAria()}
    >
      <span class="brand-mark" aria-hidden="true">
        <img src={caduxoMark} alt="" width="30" height="30" />
      </span>
      <span class="brand-name rail-label">Caduxo</span>
    </button>
  </div>

  <div class="store-wrap" bind:this={storeWrap}>
    <button
      bind:this={storeButton}
      type="button"
      class="store-btn"
      aria-haspopup="menu"
      aria-expanded={menuOpen}
      aria-controls="app-store-menu"
      aria-label={$LL.shell.store.changeAria({ name: activeStoreName })}
      aria-busy={loadingStores || saving}
      onclick={toggleMenu}
      onkeydown={handleStoreButtonKeydown}
    >
      {@render railIcon("store")}
      <span class="store-text rail-label">
        <span class="store-caption">{$LL.shell.store.caption()}</span>
        <span class="store-name">{activeStoreName}</span>
      </span>
      <span class="store-chevron" class:store-chevron-open={menuOpen}>
        {@render railIcon("chevron-down")}
      </span>
    </button>

    {#if menuOpen}
      <div
        bind:this={storeMenu}
        id="app-store-menu"
        class="store-menu"
        role="menu"
        tabindex="-1"
        aria-label={$LL.shell.store.menuAria()}
        onkeydown={handleMenuKeydown}
      >
        {#if loadingStores}
          <p class="store-menu-note">{$LL.shell.store.loading()}</p>
        {:else if loadError}
          <p class="store-menu-note store-menu-error" role="alert">{loadError}</p>
        {:else if stores.length === 0}
          <p class="store-menu-note">
            {$LL.shell.store.none()} — {$LL.shell.store.noStoresHint()}
          </p>
        {:else}
          {#each stores as store (store.id)}
            <button
              type="button"
              role="menuitemradio"
              aria-checked={store.id === selectedStoreId}
              class="store-option"
              tabindex="-1"
              disabled={saving}
              onclick={() => void chooseStore(store.id)}
            >
              <span class="store-option-name">{store.name}</span>
              {#if !store.is_active}
                <span class="store-option-meta">{$LL.shell.store.inactive()}</span>
              {/if}
              {#if store.id === selectedStoreId}
                <span class="store-option-check">{@render railIcon("check")}</span>
              {/if}
            </button>
          {/each}
        {/if}
        {#if saveError}
          <p class="store-menu-note store-menu-error" role="alert">{saveError}</p>
        {/if}
      </div>
    {/if}
  </div>

  <nav class="nav" aria-label={$LL.shell.nav.sections()}>
    <span class="nav-label-group rail-label">{$LL.shell.navGroups.operation()}</span>
    {#each operationItems as item (item.id)}
      <button
        type="button"
        class="nav-btn"
        class:nav-btn-active={activeTab === item.id}
        aria-current={activeTab === item.id ? "page" : undefined}
        aria-label={item.label()}
        title={item.label()}
        onclick={() => onNavigate(item.id)}
      >
        {@render railIcon(item.icon)}
        <span class="nav-label rail-label">{item.label()}</span>
      </button>
    {/each}

    <span class="nav-label-group rail-label">{$LL.shell.navGroups.data()}</span>
    {#each dataItems as item (item.id)}
      <button
        type="button"
        class="nav-btn"
        class:nav-btn-active={activeTab === item.id}
        aria-current={activeTab === item.id ? "page" : undefined}
        aria-label={item.label()}
        title={item.label()}
        onclick={() => onNavigate(item.id)}
      >
        {@render railIcon(item.icon)}
        <span class="nav-label rail-label">{item.label()}</span>
      </button>
    {/each}
  </nav>
</aside>

<style>
  .app-rail {
    position: sticky;
    top: 0;
    align-self: start;
    height: 100vh;
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    gap: 14px;
    padding: 16px 12px;
    background: var(--app-rail-bg);
    color: var(--app-rail-fg);
    z-index: 60;
  }

  .brand {
    display: flex;
    align-items: center;
  }

  .brand-button {
    display: inline-flex;
    align-items: center;
    gap: 10px;
    width: 100%;
    padding: 2px 6px 6px;
    border: 0;
    border-radius: var(--radius-field);
    background: transparent;
    color: inherit;
    font: inherit;
    text-align: left;
    cursor: pointer;
  }

  .brand-mark {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 30px;
    height: 30px;
    flex: none;
    overflow: hidden;
    border-radius: var(--radius-field);
    background: var(--color-base-100);
  }

  .brand-mark img {
    display: block;
    width: 100%;
    height: 100%;
    object-fit: contain;
  }

  .brand-name {
    font-size: 1rem;
    font-weight: 700;
    letter-spacing: 0.02em;
  }

  .rail-icon {
    width: 18px;
    height: 18px;
    flex: none;
  }

  .store-wrap {
    position: relative;
    min-width: 0;
  }

  .store-btn {
    display: flex;
    align-items: center;
    gap: 8px;
    width: 100%;
    padding: 8px 10px;
    border: 1px solid var(--app-rail-line);
    border-radius: var(--radius-field);
    background: var(--app-rail-hover);
    color: var(--app-rail-fg);
    font: inherit;
    text-align: left;
    cursor: pointer;
    transition:
      background-color var(--duration-fast) var(--ease-out-soft),
      border-color var(--duration-fast) var(--ease-out-soft);
  }

  .store-btn:hover {
    background: color-mix(in oklch, var(--color-neutral-content) 18%, transparent);
  }

  .store-btn .rail-icon {
    width: 16px;
    height: 16px;
    color: var(--app-rail-muted);
  }

  .store-text {
    display: flex;
    flex-direction: column;
    min-width: 0;
    flex: 1;
  }

  .store-caption {
    font-size: 0.6875rem;
    color: var(--app-rail-muted);
  }

  .store-name {
    font-size: 0.8125rem;
    font-weight: 600;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .store-chevron {
    display: inline-flex;
    color: var(--app-rail-muted);
    transition: transform var(--duration-fast) var(--ease-out-soft);
  }

  .store-chevron-open {
    transform: rotate(180deg);
  }

  .store-menu {
    position: absolute;
    left: 0;
    right: 0;
    top: calc(100% + 4px);
    z-index: 70;
    padding: 4px;
    border: 1px solid var(--app-line);
    border-radius: var(--radius-field);
    background: var(--color-base-100);
    color: var(--color-base-content);
    box-shadow: var(--app-shadow-pop);
  }

  .store-option {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    width: 100%;
    padding: 7px 8px;
    border: 0;
    border-radius: 6px;
    background: transparent;
    color: inherit;
    font: inherit;
    font-size: 0.8125rem;
    text-align: left;
    cursor: pointer;
  }

  .store-option:hover:not(:disabled) {
    background: var(--color-base-200);
  }

  .store-option:focus-visible {
    outline-color: var(--color-primary);
  }

  .store-option[aria-checked="true"] {
    background: var(--app-soft-primary);
    color: var(--color-primary);
    font-weight: 600;
  }

  .store-option:disabled {
    cursor: default;
    opacity: 0.7;
  }

  .store-option-name {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .store-option-meta {
    margin-left: auto;
    font-size: 0.6875rem;
    color: var(--app-muted);
  }

  .store-option-check {
    display: inline-flex;
    color: var(--color-primary);
    flex: none;
  }

  .store-option-check .rail-icon {
    width: 14px;
    height: 14px;
  }

  .store-menu-note {
    margin: 0;
    padding: 7px 8px;
    color: var(--app-muted);
    font-size: 0.75rem;
    line-height: 1.4;
  }

  .store-menu-error {
    color: var(--app-error-text);
  }

  .nav {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .nav-label-group {
    padding: 6px 8px 2px;
    font-size: 0.6875rem;
    font-weight: 700;
    letter-spacing: 0.06em;
    text-transform: uppercase;
    color: var(--app-rail-muted);
  }

  .nav-btn {
    display: flex;
    align-items: center;
    gap: 10px;
    width: 100%;
    padding: 8px 10px;
    border: 0;
    border-radius: var(--radius-field);
    background: transparent;
    color: var(--app-rail-muted);
    font: inherit;
    font-size: 0.8125rem;
    font-weight: 500;
    text-align: left;
    cursor: pointer;
    transition:
      background-color var(--duration-fast) var(--ease-out-soft),
      color var(--duration-fast) var(--ease-out-soft);
  }

  .nav-btn:hover {
    background: var(--app-rail-hover);
    color: var(--app-rail-fg);
  }

  .nav-btn-active {
    background: var(--color-base-100);
    color: var(--color-primary);
    font-weight: 600;
  }

  .nav-btn-active:hover {
    background: var(--color-base-100);
    color: var(--color-primary);
  }

  .nav-label {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  @media (max-width: 1024px) {
    .app-rail {
      align-items: stretch;
      padding: 14px 10px;
      overflow: visible;
    }

    .rail-label {
      position: absolute;
      width: 1px;
      height: 1px;
      padding: 0;
      margin: -1px;
      overflow: hidden;
      clip: rect(0, 0, 0, 0);
      white-space: nowrap;
      border: 0;
    }

    .brand-button {
      justify-content: center;
      padding: 2px 0 6px;
    }

    .store-btn {
      justify-content: center;
      padding: 8px 4px;
    }

    .store-btn .rail-icon {
      width: 18px;
      height: 18px;
      color: var(--color-neutral-content);
    }

    .store-chevron {
      display: none;
    }

    .store-menu {
      left: calc(100% + 14px);
      right: auto;
      top: 0;
      width: 220px;
    }

    .nav-btn {
      justify-content: center;
      padding: 9px 6px;
    }
  }
</style>
