<script lang="ts">
  import { onMount, tick } from "svelte";
  import { LL } from "../i18n/i18n-svelte.js";
  import { locale } from "../i18n/locale.svelte.js";
  import CalendarMonth from "./CalendarMonth.svelte";
  import CalendarYearGrid from "./CalendarYearGrid.svelte";
  import {
    listDashboardLots,
    type DashboardFilters,
    type DashboardLotRow,
  } from "../lib/dashboard.js";
  import { scannerNavigation } from "../lib/navigation.js";
  import type { UnitKind } from "../lib/products.js";




  import { humanizeError } from "../lib/errors.js";
  import Badge from "./ui/Badge.svelte";
  import Button from "./ui/Button.svelte";


  import Tooltip from "./ui/Tooltip.svelte";
  import Icon from "./ui/Icon.svelte";

  // ── Helpers ─────────────────────────────────────────────────────────────────

  function todayIso(): string {
    const d = new Date();
    return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
  }

  /** Format an ISO date as a locale-aware human-readable string. */
  function formatDate(iso: string): string {
    if (!iso) return "";
    const [y, m, day] = iso.split("-").map(Number);
    return new Date(y, m - 1, day).toLocaleDateString(undefined, {
      month: "long",
      day: "numeric",
      year: "numeric",
    });
  }

  /** Days remaining until expiry_date (negative = expired). */
  /** Status label for a lot row. */
  function urgencyLabel(row: DashboardLotRow): string {
    switch (row.urgency) {
      case "expired":   return $LL.calendar.urgencyLabels.expired();
      case "today":     return $LL.calendar.urgencyLabels.today();
      case "alert_window": return $LL.calendar.urgencyLabels.alertWindow();
      case "next_30_days": return $LL.calendar.urgencyLabels.next30Days();
      case "future":    return $LL.calendar.urgencyLabels.future();
      default:          return row.status;
    }
  }

  /**
   * Maps the backend urgency bucket (`alert_window | next_30_days | future`)
   * to the closed `BadgeUrgency` union consumed by the shared `Badge.svelte`
   * primitive. The mapping is local to this page so the dashboard / ledger
   * surfaces can keep their bespoke buckets; only the CalendarPage's
   * day-detail panel needs the Badge primitive today.
   */
  function urgencyToBadge(row: DashboardLotRow): "expired" | "today" | "alert" | "soon" | "normal" {
    switch (row.urgency) {
      case "expired":   return "expired";
      case "today":     return "today";
      case "alert_window": return "alert";
      case "next_30_days": return "soon";
      case "future":    return "normal";
      default:          return "normal";
    }
  }

      // ── State ───────────────────────────────────────────────────────────────────

      let loading = true;
      let errorMsg = "";
      let lots: DashboardLotRow[] = [];
      /**
       * Monotonic counter incremented on every loadLots invocation and on unmount.
       * Each load captures its generation at start and bails out if the captured
       * value no longer matches `loadGeneration` by the time the await resolves,
       * which prevents stale promises from mutating `lots` / `errorMsg` /
       * `loading` after a refresh click, fast remount, or component teardown.
       */
      let loadGeneration = 0;

      // ── Load diagnostics (in-UI surface for `Loading lots…` hang) ──────────
      // Browser `console.*` output runs inside the Tauri webview and is NOT
      // forwarded to the terminal that hosts `npm run tauri dev`. Without an
      // in-UI surface the user cannot tell whether the mount hook, the
      // `loadLots` call, or the underlying `listDashboardLots` invoke is the
      // failing stage. These variables render a muted line under
      // `Loading lots…` (and under the error branch when the 10 s timeout
      // fires) so the exact stage is reportable from the screenshot alone.
          let loadStage = "idle";
          let loadAttempts = 0;
          let lastLoadStartedAt: number | null = null;
          let lastLoadFinishedAt: number | null = null;

          // Live "now" used by the running-elapsed diagnostic. Updated by
          // `nowTickHandle` only while we are mid-load so the suffix
          // `({N.N}s running)` ticks up under `Loading lots…`. Independent
          // of the watchdog timeout below — its only job is cosmetic.
          //
          // NOTE: lifecycle is imperative (see `startElapsedTicker` /
          // `stopElapsedTicker`). The previous `$:` block watching
          // `loading && lots.length === 0` is removed because, under a
          // stalled Svelte reactive scheduler (HMR re-mount, WebView tick
          // starvation), the block can fail to re-run and the suffix stays
          // frozen at `0s running` even though the JS event loop is alive.
          // Driving the interval directly from `loadLots()` / the watchdog
          // / unmount guarantees it runs whenever a load is in flight,
          // regardless of Svelte's reactive flush state.
          let nowMs = Date.now();
          let nowTickHandle: number | null = null;

          function startElapsedTicker() {
            if (nowTickHandle !== null) return;
            nowMs = Date.now();
            nowTickHandle = window.setInterval(() => {
              // Top-level reassignment — Svelte should invalidate the
              // binding used by the diagnostic `<p>` tag on the next flush.
              nowMs = Date.now();
              // Defensive flush: if the microtask queue is starved we still
              // surface the suffix promptly. Cheap and idempotent.
              void tick();
            }, 250);
          }

          function stopElapsedTicker() {
            if (nowTickHandle !== null) {
              window.clearInterval(nowTickHandle);
              nowTickHandle = null;
            }
          }

      const todayDate: string = todayIso();
  let selectedDate: string = todayIso();
  let viewYear: number;
  {
    const now = new Date();
    viewYear = now.getFullYear();
  }
  let viewMode: "month" | "year" = "year";
  let viewMonth: number;
  {
    const now = new Date();
    viewMonth = now.getMonth() + 1;
  }
  let rootEl: HTMLDivElement;

  // Day-detail panel


  // ── Derived ─────────────────────────────────────────────────────────────────

  /** dayBadges: YYYY-MM-DD → count of active lots expiring that day. */
  $: dayBadges = lots.reduce<Record<string, number>>((acc, lot) => {
    const k = lot.expiry_date;
    acc[k] = (acc[k] ?? 0) + 1;
    return acc;
  }, {});

  /** Rows for the selected day. */
  $: dayRows = lots.filter((l) => l.expiry_date === selectedDate);

  // ── Calendar view data (real dashboard rows only) ────────────────────────

  function pad2(n: number): string {
    return n < 10 ? "0" + n : String(n);
  }

  function dateParts(iso: string): [number, number, number] | null {
    const match = /^(\d{4})-(\d{2})-(\d{2})$/.exec(iso);
    if (!match) return null;
    return [Number(match[1]), Number(match[2]), Number(match[3])];
  }

  function daysInMonth(year: number, month: number): number {
    return new Date(year, month, 0).getDate();
  }

  function dateInMonth(year: number, month: number, day: number): string {
    const safeDay = Math.min(Math.max(1, day), daysInMonth(year, month));
    return `${year}-${pad2(month)}-${pad2(safeDay)}`;
  }

  function firstDateForMonth(year: number, month: number): string {
    const prefix = `${year}-${pad2(month)}`;
    const hit = lots
      .filter((row) => row.expiry_date.startsWith(prefix))
      .sort(
        (a, b) =>
          a.expiry_date.localeCompare(b.expiry_date) ||
          a.days_remaining - b.days_remaining,
      )[0];
    return hit?.expiry_date ?? `${prefix}-01`;
  }

  function formatLotCount(count: number, es: boolean): string {
    return es
      ? `${count} ${count === 1 ? "lote" : "lotes"}`
      : `${count} ${count === 1 ? "lot" : "lots"}`;
  }

  function weekdayName(iso: string): string {
    const parts = dateParts(iso);
    if (!parts) return "";
    return new Date(parts[0], parts[1] - 1, parts[2]).toLocaleDateString(
      undefined,
      { weekday: "long" },
    );
  }

  const URGENCY_RANK: Record<string, number> = {
    expired: 0,
    today: 1,
    alert_window: 2,
    next_30_days: 3,
    future: 4,
  };

  $: MONTH_NAMES = $LL.calendar.monthNames
    ? Array.from({ length: 12 }, (_, i) =>
        ($LL.calendar.monthNames as Record<string, () => string>)[String(i)](),
      )
    : [];
  $: isEs = locale.current === "es";
  $: monthPrefix = `${viewYear}-${pad2(viewMonth)}`;
  $: monthLots = lots
    .filter((row) => row.expiry_date.startsWith(monthPrefix))
    .slice()
    .sort(
      (a, b) =>
        a.expiry_date.localeCompare(b.expiry_date) ||
        a.days_remaining - b.days_remaining,
    );
  $: yearCount = lots.filter((row) =>
    row.expiry_date.startsWith(`${viewYear}-`),
  ).length;
  $: monthSummary = `${formatLotCount(monthLots.length, isEs)} ${isEs ? "en el mes" : "this month"}`;
  $: yearSummary = `${formatLotCount(yearCount, isEs)} ${isEs ? "en el año" : "this year"}`;
  $: monthDayPreviews = monthLots.reduce<
    Record<string, { count: number; items: { label: string; urgency: string }[] }>
  >((acc, row) => {
    const entry = acc[row.expiry_date] ?? (acc[row.expiry_date] = { count: 0, items: [] });
    entry.count += 1;
    entry.items.push({
      label: row.description || row.sku || row.product_id,
      urgency: row.urgency,
    });
    return acc;
  }, {});
  $: dayUrgencies = lots.reduce<Record<string, string>>((acc, row) => {
    const current = acc[row.expiry_date];
    if (!current || (URGENCY_RANK[row.urgency] ?? 99) < (URGENCY_RANK[current] ?? 99)) {
      acc[row.expiry_date] = row.urgency;
    }
    return acc;
  }, {});
  $: legendItems = [
    { key: "expired", label: $LL.calendar.urgencyLabels.expired() },
    { key: "today", label: $LL.calendar.urgencyLabels.today() },
    { key: "alert_window", label: $LL.calendar.urgencyLabels.alertWindow() },
    { key: "next_30_days", label: $LL.calendar.urgencyLabels.next30Days() },
    { key: "future", label: $LL.calendar.urgencyLabels.future() },
  ];
  $: monthCountLabelFn = (count: number) => formatLotCount(count, isEs);
  $: openMonthAriaFn = (monthName: string, year: number) =>
    isEs
      ? `Abrir ${monthName} ${year} en vista mensual`
      : `Open ${monthName} ${year} in monthly view`;
  $: agendaWeekday = weekdayName(selectedDate);
  $: agendaDayNumber = dateParts(selectedDate)?.[2] ?? "";
  $: agendaCountText = `${formatLotCount(dayRows.length, isEs)} ${isEs ? "este día" : "this day"}`;
  $: viewAnnouncement = viewMode === "year"
    ? (isEs ? `Vista anual de ${viewYear}.` : `Annual view of ${viewYear}.`)
    : (isEs
        ? `Vista mensual de ${MONTH_NAMES[viewMonth - 1] ?? ""} ${viewYear}.`
        : `Monthly view of ${MONTH_NAMES[viewMonth - 1] ?? ""} ${viewYear}.`);

      // ── Load ────────────────────────────────────────────────────────────────────

      /**
       * Per-attempt timeout in milliseconds. The watchdog below is the SOLE
       * timeout for the Calendar load. It is a parallel `window.setTimeout`
       * that mutates component state directly — not a `Promise.race` wrapper
       * around the invoke. This way, even if the underlying Tauri invoke
       * never settles AND any Promise.race plumbing happens to be broken, the
       * UI still transitions out of `loading` within this window.
       */
      const LOAD_TIMEOUT_MS = 10_000;

      async function loadLots() {
        // Capture the current generation; any later increment invalidates us.
        const myGen = ++loadGeneration;
        // Diagnostic counters — render a muted line so the persistent
        // `Loading lots…` screen distinguishes "mounted, awaiting invoke"
        // from "invoke timed out" in real time.
loadAttempts += 1;
        lastLoadStartedAt = Date.now();
        lastLoadFinishedAt = null;
        loadStage = "loading";
        // Imperatively start the elapsed-suffix ticker. Idempotent: if a
        // ticker is already running (refresh clicked mid-load) we keep it.
        startElapsedTicker();
        const filters: DashboardFilters = {
          store_id: null,
          location_id: null,
          preset: null,
          urgency: null,
        };
        // `console.log` (not `console.debug`) so DevTools shows the line by
        // default at the standard "Info" level. Browser console output is not
        // forwarded to the terminal — see the diagnostic state block above.
        console.log("[CalendarPage] loadLots start", filters);

        // Independent UI watchdog — runs in parallel with the Tauri invoke
        // and mutates component state DIRECTLY if it fires. This is a safety
        // net independent of any Promise.race / `withTimeout` wrapper: even
        // if the underlying `listDashboardLots` invoke never settles, this
        // timer will surface the failure within `LOAD_TIMEOUT_MS`. The stale
        // check (`myGen !== loadGeneration`) bails if a newer `loadLots()`
        // call has already taken over; the subsequent `loadGeneration++`
        // invalidates the in-flight invoke so its late resolve cannot
        // overwrite the timeout state we surface here.
const watchdog = window.setTimeout(() => {
          if (myGen !== loadGeneration) return;
          loadGeneration++;
          loadStage = "failed: timeout waiting for list_dashboard_lots";
          errorMsg =
            "Calendar load timed out after 10 seconds while waiting for list_dashboard_lots.";
          lastLoadFinishedAt = Date.now();
          loading = false;
          // Stop the elapsed ticker — the load is over from the UI's POV.
          stopElapsedTicker();
          // Belt-and-suspenders flush so the error/diagnostic line appears
          // promptly even if Svelte's microtask scheduling is delayed.
          void tick();
          console.error(
            "[CalendarPage] loadLots watchdog fired (10 s); invoke did not settle",
          );
        }, LOAD_TIMEOUT_MS);

        // We are the active generation; it is safe to flip the UI into loading.
        loading = true;
        if (myGen !== loadGeneration) {
          window.clearTimeout(watchdog);
          return;
        }
        errorMsg = "";

        try {
          const data = await listDashboardLots(filters);
          // A refresh click or unmount while we awaited makes us stale.
          window.clearTimeout(watchdog);
          if (myGen !== loadGeneration) return;
          lots = data.lots;
          loadStage = `loaded ${data.lots.length} lots`;
          console.log("[CalendarPage] loadLots success", { lots: data.lots.length });
        } catch (e) {
          window.clearTimeout(watchdog);
          if (myGen !== loadGeneration) return;
          console.error("[CalendarPage] loadLots failed", e);
          const message = humanizeError(e);
          loadStage = `failed: ${message}`;
          errorMsg = message;
} finally {
          lastLoadFinishedAt = Date.now();
          // Only the live generation may release the loading flag; otherwise a
          // newer load is still in flight and must keep the spinner visible.
          if (myGen === loadGeneration) {
            loading = false;
            // We are the active load and we are done — stop the ticker so a
            // stale callback cannot keep `nowMs` mutating after the UI has
            // moved past the loading branch.
            stopElapsedTicker();
          }
        }
      }

  onMount(() => {
    // Mark the mounted stage before the first `loadLots` call so the
    // diagnostic line flips from `idle` to `mounted` even if the invoke
    // never resolves — that distinguishes "code never ran" from "code is
    // stuck awaiting the backend".
    loadStage = "mounted";
    console.log("[CalendarPage] mounted, dispatching loadLots");
    void loadLots();
    // Close the year-picker overlay on any pointerdown outside the
    // year-nav toolbar. Mirrors CalendarMonth.svelte's
    // `onDocumentPointerDown` pattern (capture phase, scoped to the
    // toolbar via `[data-cal-year-nav]`).
    function onDocumentPointerDown(event: PointerEvent) {
      if (!showYearPicker) return;
      const target = event.target as Node | null;
      if (target instanceof Element && target.closest("[data-cal-year-nav]")) return;
      closeYearPicker();
    }
    function onDocumentKeydown(event: KeyboardEvent) {
      if (event.key !== "Escape" || !showYearPicker) return;
      event.preventDefault();
      closeYearPicker();
    }
    document.addEventListener("pointerdown", onDocumentPointerDown, true);
    document.addEventListener("keydown", onDocumentKeydown, true);
    // Cleanup invalidates any outstanding load and stops the elapsed-seconds
    // ticker so a stale resolve cannot poke state on a torn-down component
    // (HMR, fast tab switch, unmount).
    return () => {
      loadGeneration++;
      stopElapsedTicker();
      clearTransitionTimer();
      transitionSeq += 1;
      document.removeEventListener("pointerdown", onDocumentPointerDown, true);
      document.removeEventListener("keydown", onDocumentKeydown, true);
    };
  });

  // ── Navigation ──────────────────────────────────────────────────────────────

  // ── View mode, transitions, and navigation ─────────────────────────────────

  type TransitionKind = "mode" | "month" | "day" | "year" | "today";
  let transition: { kind: TransitionKind; dir: "next" | "prev"; seq: number } | null = null;
  let transitionSeq = 0;
  let transitionTimer: number | null = null;

  function clearTransitionTimer() {
    if (transitionTimer !== null) {
      window.clearTimeout(transitionTimer);
      transitionTimer = null;
    }
  }

  function setTransition(kind: TransitionKind, dir: "next" | "prev") {
    clearTransitionTimer();
    const seq = ++transitionSeq;
    transition = null;
    void tick().then(() => {
      if (seq !== transitionSeq) return;
      transition = { kind, dir, seq };
      transitionTimer = window.setTimeout(() => {
        if (transition?.seq === seq) transition = null;
        transitionTimer = null;
      }, 420);
    });
  }

  $: viewEnterClass =
    transition && (transition.kind === "mode" || transition.kind === "today")
      ? `is-entering-${transition.kind === "today" ? "next" : transition.dir}`
      : "";
  $: yearGridAnimation =
    transition?.kind === "year"
      ? `is-year-${transition.dir}`
      : transition && (transition.kind === "mode" || transition.kind === "today")
        ? `is-entering-${transition.kind === "today" ? "next" : transition.dir}`
        : "";

  function focusViewSwitch(mode: "month" | "year") {
    void tick().then(() => {
      document
        .getElementById(mode === "month" ? "cal-mode-month" : "cal-mode-year")
        ?.focus();
    });
  }

  function setViewMode(mode: "month" | "year") {
    if (viewMode === mode) {
      focusViewSwitch(mode);
      return;
    }
    if (showYearPicker) closeYearPicker();
    if (mode === "month") {
      const parts = dateParts(selectedDate);
      if (parts && parts[0] === viewYear) {
        viewMonth = parts[1];
      } else if (parts) {
        viewMonth = parts[1] || viewMonth;
        selectedDate = dateInMonth(viewYear, viewMonth, parts[2]);
      } else {
        selectedDate = firstDateForMonth(viewYear, viewMonth);
      }
    }
    viewMode = mode;
    setTransition("mode", mode === "year" ? "next" : "prev");
    focusViewSwitch(mode);
  }

  function onViewSwitchKeydown(e: KeyboardEvent) {
    if (!["ArrowLeft", "ArrowRight", "Home", "End"].includes(e.key)) return;
    e.preventDefault();
    const next =
      e.key === "Home"
        ? "month"
        : e.key === "End"
          ? "year"
          : viewMode === "month"
            ? "year"
            : "month";
    setViewMode(next);
  }

  function prevYear() {
    if (showYearPicker) closeYearPicker();
    const next = Math.max(1900, viewYear - 1);
    if (next === viewYear) return;
    viewYear = next;
    setTransition("year", "prev");
  }

  function nextYear() {
    if (showYearPicker) closeYearPicker();
    const next = Math.min(2100, viewYear + 1);
    if (next === viewYear) return;
    viewYear = next;
    setTransition("year", "next");
  }

  function goToday() {
    if (showYearPicker) closeYearPicker();
    const now = new Date();
    viewYear = now.getFullYear();
    viewMonth = now.getMonth() + 1;
    selectedDate = todayDate;
    setTransition("today", "next");
  }

  function focusSelectedDay() {
    void tick().then(() => {
      rootEl
        ?.querySelector<HTMLElement>(".cal-month.is-page .cal-day.day-selected")
        ?.focus();
    });
  }

  function onSelectDate(e: CustomEvent<string>) {
    const iso = e.detail;
    if (!iso) return;
    const parts = dateParts(iso);
    selectedDate = iso;
    if (parts) {
      viewYear = parts[0];
      viewMonth = parts[1];
    }
    viewMode = "month";
    setTransition("mode", "prev");
    focusSelectedDay();
  }

  function onSelectMonth(e: CustomEvent<number>) {
    const month = e.detail;
    if (!month || month < 1 || month > 12) return;
    if (showYearPicker) closeYearPicker();
    viewMonth = month;
    selectedDate = firstDateForMonth(viewYear, month);
    viewMode = "month";
    setTransition("mode", "prev");
    focusSelectedDay();
  }

  function onDaySelect(e: CustomEvent<string>) {
    if (!e.detail) return;
    selectedDate = e.detail;
    setTransition("day", "next");
  }

  function onMonthChange(e: CustomEvent<{ year: number; month: number }>) {
    const { year, month } = e.detail;
    if (!year || !month) return;
    const nextTotal = year * 12 + (month - 1);
    const prevTotal = viewYear * 12 + (viewMonth - 1);
    const dir = nextTotal < prevTotal ? "prev" : "next";
    viewYear = year;
    viewMonth = month;
    const prefix = `${year}-${pad2(month)}`;
    if (!selectedDate.startsWith(prefix)) {
      selectedDate = firstDateForMonth(year, month);
    }
    setTransition("month", dir);
  }

  function onViewYearChange(e: CustomEvent<number>) {
    const year = e.detail;
    if (!Number.isFinite(year)) return;
    const dir = year < viewYear ? "prev" : "next";
    const parts = dateParts(selectedDate);
    const day = parts && parts[1] === viewMonth ? parts[2] : 1;
    viewYear = year;
    selectedDate = dateInMonth(year, viewMonth, day);
    setTransition("year", dir);
  }

  function onMonthlyEscape() {
    const target =
      rootEl?.querySelector<HTMLElement>("[data-cal-nav-today] button") ??
      rootEl?.querySelector<HTMLElement>("[data-cal-nav-today]");
    target?.focus();
  }

  // ── Year picker overlay (annual view) ──────────────────────────────────────
  // Modeled on CalendarMonth.svelte's year picker: clicking the year
  // label opens a decade picker; prev/next-decade chevrons jump by 10
  // years, clamped to 1900..2100. Selecting a year updates `viewYear`
  // and closes the picker without touching `selectedDate` (Today is the
  // only action that re-anchors the selection).

  let showYearPicker = false;
  let pickerYear: number = viewYear;

  $: decadeStart = Math.floor(pickerYear / 10) * 10;
  $: decadeYears = Array.from({ length: 10 }, (_, i) => decadeStart + i);

  function openYearPicker() {
    pickerYear = viewYear;
    showYearPicker = true;
  }

  function closeYearPicker() {
    showYearPicker = false;
  }

  function selectYear(year: number) {
    if (year === viewYear) {
      showYearPicker = false;
      return;
    }
    const dir = year < viewYear ? "prev" : "next";
    viewYear = year;
    showYearPicker = false;
    setTransition("year", dir);
  }

  function prevDecade() {
    pickerYear = Math.max(1900, pickerYear - 10);
  }

  function nextDecade() {
    pickerYear = Math.min(2100, pickerYear + 10);
  }

  function onYearPickerKeydown(e: KeyboardEvent) {
    if (e.key === "Escape") {
      e.preventDefault();
      closeYearPicker();
    }
  }

  // ── Lot detail ───────────────────────────────────────────────────────────────



</script>

<div class="page-shell cal-page" bind:this={rootEl}>
  <div class="cal-page-header page-shell-header">
    <div class="cal-page-heading">
      <p class="page-shell-eyebrow">{$LL.calendar.pageTitle()}</p>
      <h2 class="page-title page-shell-title">
        {viewMode === "year"
          ? (isEs ? "Calendario anual" : "Annual calendar")
          : (isEs ? "Vencimientos del mes" : "Monthly expirations")}
      </h2>
      <p class="page-shell-subtitle cal-page-subtitle">
        {viewMode === "year"
          ? (isEs
              ? "Vista general del año por meses y días. Elige un mes o un día para abrir la agenda."
              : "Year overview by month and day. Choose a month or day to open the agenda.")
          : (isEs
              ? "Elige un día para ver su agenda y abrir el detalle del lote."
              : "Choose a day to view its agenda and open the lot detail.")}
      </p>
    </div>
    <div class="page-shell-actions cal-page-actions">
      <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
      <div
        class="segmented cal-view-switch"
        id="cal-view-switch"
        role="group"
        aria-label={isEs ? "Vista del calendario" : "Calendar view"}
        onkeydown={onViewSwitchKeydown}
      >
        <button
          type="button"
          id="cal-mode-month"
          class="seg-btn cal-view-btn"
          aria-pressed={viewMode === "month"}
          aria-controls="cal-panel"
          onclick={() => setViewMode("month")}
        >
          {isEs ? "Mensual" : "Monthly"}
        </button>
        <button
          type="button"
          id="cal-mode-year"
          class="seg-btn cal-view-btn"
          aria-pressed={viewMode === "year"}
          aria-controls="cal-panel"
          onclick={() => setViewMode("year")}
        >
          {isEs ? "Anual" : "Annual"}
        </button>
      </div>
      <span data-cal-nav-today class="cal-today-wrap">
        <Button
          variant="outline"
          size="sm"
          aria-label={$LL.calendar.today()}
          onclick={goToday}
        >
          {#snippet iconStart()}
            <Icon name="calendar" size="sm" />
          {/snippet}
          {$LL.calendar.today()}
        </Button>
      </span>
      <Tooltip text={$LL.calendar.refreshAria()} position="bottom">
        <Button
          variant="ghost"
          size="sm"
          aria-label={$LL.calendar.refreshAria()}
          disabled={loading}
          onclick={loadLots}
        >
          {#snippet iconStart()}
            <Icon name="arrow-path" size="sm" />
          {/snippet}
          {$LL.calendar.refresh()}
        </Button>
      </Tooltip>
    </div>
  </div>
  <p class="sr-only" role="status" aria-live="polite">{viewAnnouncement}</p>

  {#if loading && lots.length === 0}
    <div class="cal-state-card surface-card">
      <p class="loading-msg">{$LL.calendar.loadingLots()}</p>
      <p class="loading-diag" role="status" aria-live="polite" data-testid="cal-load-diag">
        Calendar load status: {loadStage}, attempt #{loadAttempts}{#if lastLoadStartedAt !== null && lastLoadFinishedAt === null}
          ({Math.max(0, Math.round((nowMs - lastLoadStartedAt) / 100) / 10)}s running){:else if lastLoadStartedAt !== null && lastLoadFinishedAt !== null}
          (took {Math.max(0, Math.round((lastLoadFinishedAt - lastLoadStartedAt) / 100) / 10)}s){/if}
      </p>
    </div>
  {:else if errorMsg && lots.length === 0}
    <div class="cal-state-card surface-card">
      <p class="error-msg">{$LL.calendar.loadFailed({ msg: errorMsg })}</p>
      <p class="loading-diag" role="status" aria-live="polite" data-testid="cal-load-diag">
        Calendar load status: {loadStage}, attempt #{loadAttempts}{#if lastLoadStartedAt !== null && lastLoadFinishedAt !== null}
          (failed after {Math.max(0, Math.round((lastLoadFinishedAt - lastLoadStartedAt) / 100) / 10)}s){/if}
      </p>
    </div>
  {:else if viewMode === "year"}
    <div class="cal-year-layout cal-view {viewEnterClass}" id="cal-panel" data-cal-view="year">
      <section class="cal-year-card surface-card" aria-label={isEs ? "Calendario anual" : "Annual calendar"}>
        <div class="cal-year-head">
          <div class="cal-year-title-wrap">
            <h3 class="cal-year-title">{isEs ? "Meses del año" : "Months of the year"}</h3>
            <span class="cal-year-count">{yearSummary}</span>
          </div>
          <div
            class="cal-year-nav"
            data-cal-year-nav
            role="toolbar"
            aria-label={$LL.calendar.annualHeaderLabel({ year: viewYear })}
          >
            <span class="cal-nav-slot">
              <Tooltip text={$LL.calendar.ariaPreviousYear()} position="bottom">
                <Button
                  variant="ghost"
                  size="sm"
                  aria-label={$LL.calendar.ariaPreviousYear()}
                  onclick={prevYear}
                >
                  ‹
                </Button>
              </Tooltip>
            </span>
            <span class="cal-year-slot">
              <Tooltip text={$LL.calendar.ariaOpenYearPicker()} position="bottom">
                <Button
                  variant="ghost"
                  size="sm"
                  aria-label={$LL.calendar.ariaOpenYearPicker()}
                  onclick={openYearPicker}
                >
                  {viewYear}{#if !showYearPicker} ▼{/if}
                </Button>
              </Tooltip>
            </span>
            <span class="cal-nav-slot">
              <Tooltip text={$LL.calendar.ariaNextYear()} position="bottom">
                <Button
                  variant="ghost"
                  size="sm"
                  aria-label={$LL.calendar.ariaNextYear()}
                  onclick={nextYear}
                >
                  ›
                </Button>
              </Tooltip>
            </span>
            {#if showYearPicker}
              <div
                class="year-picker"
                role="dialog"
                aria-label={$LL.calendar.ariaOpenYearPicker()}
                tabindex="-1"
                onkeydown={onYearPickerKeydown}
              >
                <div class="year-picker-header">
                  <Tooltip text={$LL.calendar.ariaPreviousDecade()} position="bottom">
                    <Button
                      variant="ghost"
                      size="sm"
                      aria-label={$LL.calendar.ariaPreviousDecade()}
                      onclick={prevDecade}
                    >
                      ‹
                    </Button>
                  </Tooltip>
                  <span class="decade-label">{decadeStart}–{decadeStart + 9}</span>
                  <Tooltip text={$LL.calendar.ariaNextDecade()} position="bottom">
                    <Button
                      variant="ghost"
                      size="sm"
                      aria-label={$LL.calendar.ariaNextDecade()}
                      onclick={nextDecade}
                    >
                      ›
                    </Button>
                  </Tooltip>
                </div>
                <div class="year-grid">
                  {#each decadeYears as yr}
                    {@const disabled = yr < 1900 || yr > 2100}
                    <button
                      type="button"
                      class="year-chip"
                      class:year-selected={yr === viewYear}
                      class:year-disabled={disabled}
                      aria-label={$LL.calendar.ariaYear({ year: yr })}
                      aria-pressed={yr === viewYear}
                      {disabled}
                      onclick={() => !disabled && selectYear(yr)}
                    >
                      {yr}
                    </button>
                  {/each}
                </div>
              </div>
            {/if}
          </div>
        </div>
        <div
          class="cal-legend"
          role="list"
          aria-label={isEs ? "Leyenda de urgencia" : "Urgency legend"}
        >
          {#each legendItems as item (item.key)}
            <span class="legend-item" role="listitem">
              <span class="legend-dot" data-u={item.key} aria-hidden="true"></span>
              {item.label}
            </span>
          {/each}
        </div>
        <p class="cal-year-hint">
          {isEs
            ? "Elige un mes o un día con lotes para abrir la vista mensual en esa fecha."
            : "Choose a month or a day with lots to open the monthly view on that date."}
        </p>
        <CalendarYearGrid
          {viewYear}
          {todayDate}
          {selectedDate}
          {dayBadges}
          {dayUrgencies}
          ariaLabel={$LL.calendar.annualHeaderLabel({ year: viewYear })}
          monthCountLabel={monthCountLabelFn}
          openMonthAriaLabel={openMonthAriaFn}
          animationClass={yearGridAnimation}
          on:selectDate={onSelectDate}
          on:monthSelect={onSelectMonth}
        />
      </section>
    </div>
  {:else}
    <div class="cal-layout cal-view {viewEnterClass}" id="cal-panel" data-cal-view="month">
      <section class="cal-card surface-card" aria-label={isEs ? "Calendario mensual" : "Monthly calendar"}>
        <CalendarMonth
          variant="page"
          viewYear={viewYear}
          viewMonth={viewMonth}
          {selectedDate}
          {todayDate}
          {dayBadges}
          ariaLabel={isEs ? "Calendario mensual" : "Monthly calendar"}
          dayPreviews={monthDayPreviews}
          summary={monthSummary}
          previewMoreLabel={isEs ? "más" : "more"}
          gridTransition={transition?.kind === "month" ? transition.dir : null}
          on:daySelect={onDaySelect}
          on:monthChange={onMonthChange}
          on:viewYearChange={onViewYearChange}
          on:escape={onMonthlyEscape}
        >
          <svelte:fragment slot="legend">
            <div
              class="cal-legend"
              role="list"
              aria-label={isEs ? "Leyenda de urgencia" : "Urgency legend"}
            >
              {#each legendItems as item (item.key)}
                <span class="legend-item" role="listitem">
                  <span class="legend-dot" data-u={item.key} aria-hidden="true"></span>
                  {item.label}
                </span>
              {/each}
            </div>
          </svelte:fragment>
        </CalendarMonth>
      </section>
      <aside
        class="agenda-card"
        class:is-day-change={transition?.kind === "day"}
        aria-labelledby="cal-agenda-title"
      >
        <div class="agenda-head">
          <div class="agenda-date">
            <span class="agenda-num" aria-hidden="true">{agendaDayNumber}</span>
            <div class="agenda-date-text">
              <p class="agenda-weekday">{agendaWeekday}</p>
              <h3 class="agenda-title" id="cal-agenda-title" tabindex="-1">
                {$LL.calendar.dayPanelTitle({ date: formatDate(selectedDate) })}
              </h3>
              <p class="agenda-sub">{agendaCountText}</p>
            </div>
          </div>
          {#if dayRows.length > 0}
            <Badge semantic="info" size="sm">{dayRows.length}</Badge>
          {/if}
        </div>
        {#if dayRows.length === 0}
          <p class="day-empty">{$LL.calendar.noLotsOnDate()}</p>
        {:else}
          <div class="agenda-lots" aria-label={isEs ? "Lotes del día" : "Day lots"}>
            {#each dayRows as row (row.lot_id)}
              <article class="agenda-lot">
                <div class="agenda-lot-main">
                  <button
                    type="button"
                    class="lot-link agenda-lot-name"
                    onclick={() => scannerNavigation.set({ lotId: row.lot_id, productId: row.product_id, unitType: (row.unit_type ?? null) as UnitKind | null })}
                  >
                    {row.description || row.sku || row.product_id}
                  </button>
                  <div class="agenda-lot-meta">
                    <span>{row.store_name}</span>
                    <span aria-hidden="true">·</span>
                    <span>{row.location_name ?? "—"}</span>
                  </div>
                  <div class="agenda-lot-meta">
                    <span>{row.quantity} {row.unit}</span>
                    <span aria-hidden="true">·</span>
                    <span class="agenda-lot-days" class:days-neg={row.days_remaining < 0}>
                      {$LL.calendar.table.days()}: {row.days_remaining}
                    </span>
                  </div>
                </div>
                <Badge urgency={urgencyToBadge(row)} size="sm">
                  {urgencyLabel(row)}
                </Badge>
              </article>
            {/each}
          </div>
        {/if}
      </aside>
    </div>
  {/if}
</div>

    <style>
  .cal-page {
    padding-bottom: 28px;
    overflow-x: clip;
  }

  .cal-page-header {
    padding-right: 28px;
  }

  .cal-page-heading {
    min-width: 0;
  }

  .cal-page-subtitle {
    max-width: 640px;
  }

  .cal-page-actions {
    align-items: center;
  }

  .segmented.cal-view-switch {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
    padding: 3px;
    border: 1px solid var(--color-base-300);
    border-radius: var(--radius-field);
    background: var(--color-base-200);
    align-self: center;
  }

  .cal-view-btn {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 30px;
    padding: 0 10px;
    border: 0;
    border-radius: 6px;
    background: transparent;
    color: var(--app-muted);
    font-family: inherit;
    font-size: 0.75rem;
    font-weight: 600;
    cursor: pointer;
    white-space: nowrap;
    transition: background-color var(--duration-fast) var(--ease-out-soft),
      color var(--duration-fast) var(--ease-out-soft);
  }

  .cal-view-btn:hover {
    color: var(--color-base-content);
    background: var(--color-base-100);
  }

  .cal-view-btn[aria-pressed="true"] {
    background: var(--color-base-100);
    color: var(--color-primary);
    box-shadow: var(--app-shadow-card);
  }

  .cal-view-btn:focus-visible {
    outline: 2px solid var(--color-primary);
    outline-offset: 2px;
  }

  .cal-legend {
    display: flex;
    flex-wrap: wrap;
    gap: 12px;
    padding: 9px 14px;
    border-bottom: 1px solid var(--color-base-300);
    background: var(--color-base-200);
    font-size: 0.6875rem;
    color: var(--app-muted);
  }

  .legend-item {
    display: inline-flex;
    align-items: center;
    gap: 6px;
  }

  .legend-dot {
    width: 7px;
    height: 7px;
    border-radius: 9999px;
    flex: none;
    background: var(--color-base-300);
  }

  .legend-dot[data-u="expired"],
  .legend-dot[data-u="today"] {
    background: var(--color-error);
  }

  .legend-dot[data-u="alert_window"],
  .legend-dot[data-u="next_30_days"] {
    background: var(--color-warning);
  }

  .legend-dot[data-u="future"] {
    background: var(--color-base-300);
    border: 1px solid var(--app-field-line);
  }

  .cal-state-card {
    padding: 8px 0 24px;
  }

  .loading-msg,
  .error-msg {
    text-align: center;
    padding: 28px 20px 8px;
    color: var(--app-muted);
    font-size: 0.95rem;
    margin: 0;
  }

  .error-msg {
    color: var(--app-error-text);
  }

  .loading-diag {
    max-width: 600px;
    margin: 0 auto 20px;
    padding: 0 20px;
    text-align: center;
    color: var(--app-muted);
    font-size: 0.8rem;
    font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
  }

  /* ── Annual overview ─────────────────────────────────────────────────── */

  .cal-year-layout {
    display: flex;
    flex-direction: column;
    gap: 12px;
  }

  .cal-year-card {
    border: 1px solid var(--color-base-300);
    border-radius: var(--radius-box);
    background: var(--color-base-100);
    box-shadow: var(--app-shadow-card);
    overflow: visible;
  }

  .cal-year-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 12px 28px 12px 14px;
    border-bottom: 1px solid var(--color-base-300);
    flex-wrap: wrap;
  }

  .cal-year-title-wrap {
    display: flex;
    align-items: baseline;
    gap: 10px;
    flex-wrap: wrap;
  }

  .cal-year-title {
    margin: 0;
    font-size: 1rem;
    font-weight: 700;
    color: var(--color-base-content);
  }

  .cal-year-count {
    font-size: 0.75rem;
    color: var(--app-muted);
  }

  .cal-year-nav {
    display: flex;
    align-items: center;
    gap: 6px;
    position: relative;
  }

  .cal-nav-slot :global(.btn) {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 32px;
    height: 32px;
    min-height: 0;
    padding: 0;
    border: 1px solid var(--color-base-300);
    border-radius: var(--radius-field);
    background: var(--color-base-100);
    color: var(--color-base-content);
    font-size: 1rem;
    line-height: 1;
    transition: border-color var(--duration-fast) var(--ease-out-soft),
      color var(--duration-fast) var(--ease-out-soft),
      background-color var(--duration-fast) var(--ease-out-soft);
  }

  .cal-nav-slot :global(.btn:hover) {
    border-color: var(--color-primary);
    color: var(--color-primary);
    background: var(--color-base-100);
  }

  .cal-nav-slot :global(.btn:focus-visible),
  .cal-year-slot :global(.btn:focus-visible) {
    outline: 2px solid var(--color-primary);
    outline-offset: 2px;
  }

  .cal-year-slot :global(.btn) {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 4px;
    min-width: 66px;
    height: 32px;
    min-height: 0;
    padding: 0 10px;
    border: 0;
    border-radius: var(--radius-field);
    background: transparent;
    color: var(--color-base-content);
    font-size: 0.875rem;
    font-weight: 700;
    font-variant-numeric: tabular-nums;
    transition: background-color var(--duration-fast) var(--ease-out-soft);
  }

  .cal-year-slot :global(.btn:hover) {
    background: var(--color-base-200);
  }

  .cal-year-hint {
    margin: 0;
    padding: 9px 14px;
    border-bottom: 1px solid var(--color-base-300);
    background: var(--color-base-100);
    font-size: 0.6875rem;
    color: var(--app-muted);
  }

  /* ── Year picker overlay (anchored in the head, never clipped) ───────── */

  .year-picker {
    position: absolute;
    top: calc(100% + 4px);
    right: 0;
    z-index: 30;
    width: 220px;
    padding: 8px;
    background: var(--color-base-100);
    border: 1px solid var(--color-base-300);
    border-radius: var(--radius-box);
    box-shadow: var(--app-shadow-pop);
  }

  .year-picker-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    margin-bottom: 6px;
  }

  .year-picker-header :global(.btn) {
    width: 28px;
    height: 28px;
    min-height: 0;
    padding: 0;
    border: 0;
    background: transparent;
    color: var(--color-base-content);
  }

  .year-picker-header :global(.btn:hover) {
    background: var(--color-base-200);
  }

  .decade-label {
    font-size: 0.8rem;
    color: var(--app-muted);
    font-weight: 600;
  }

  .year-grid {
    display: grid;
    grid-template-columns: repeat(4, 1fr);
    gap: 2px;
  }

  .year-chip {
    background: none;
    border: 1px solid transparent;
    cursor: pointer;
    font-size: 0.8rem;
    padding: 4px 2px;
    border-radius: 4px;
    color: var(--color-base-content);
    text-align: center;
    font-family: inherit;
    transition: background-color var(--duration-fast) var(--ease-out-soft);
  }

  .year-chip:hover:not(.year-disabled) {
    background: color-mix(in oklch, var(--color-base-300) 50%, transparent);
  }

  .year-chip.year-selected {
    background: var(--color-primary);
    color: var(--color-primary-content);
    border-color: var(--color-primary);
  }

  .year-chip.year-disabled {
    color: var(--app-muted);
    cursor: not-allowed;
    opacity: 0.5;
  }

  .year-chip:focus-visible {
    outline: 2px solid var(--color-primary);
    outline-offset: 1px;
  }

  /* ── Monthly layout + agenda ─────────────────────────────────────────── */

  .cal-layout {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 312px;
    gap: 16px;
    align-items: start;
  }

  .cal-card,
  .agenda-card {
    border: 1px solid var(--color-base-300);
    border-radius: var(--radius-box);
    background: var(--color-base-100);
    box-shadow: var(--app-shadow-card);
    min-width: 0;
  }

  .cal-card {
    overflow: visible;
  }

  .agenda-card {
    position: sticky;
    top: 64px;
    padding: 14px;
    display: flex;
    flex-direction: column;
    gap: 12px;
  }

  .agenda-head {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 10px;
  }

  .agenda-date {
    display: flex;
    align-items: center;
    gap: 10px;
    min-width: 0;
  }

  .agenda-date-text {
    min-width: 0;
  }

  .agenda-num {
    font-size: 2rem;
    line-height: 1;
    font-weight: 700;
    color: var(--color-primary);
    font-variant-numeric: tabular-nums;
  }

  .agenda-weekday {
    margin: 0;
    font-size: 0.6875rem;
    font-weight: 700;
    letter-spacing: 0.08em;
    text-transform: uppercase;
    color: var(--app-muted);
  }

  .agenda-title {
    margin: 0;
    font-size: 0.9375rem;
    font-weight: 700;
    line-height: 1.3;
  }

  .agenda-title:focus-visible {
    outline: 2px solid var(--color-primary);
    outline-offset: 3px;
  }

  .agenda-sub {
    margin: 2px 0 0;
    font-size: 0.75rem;
    color: var(--app-muted);
  }

  .agenda-lots {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .agenda-lot {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 8px;
    padding: 8px 10px;
    border: 1px solid var(--color-base-300);
    border-radius: var(--radius-field);
    background: var(--color-base-100);
    min-width: 0;
    transition: border-color var(--duration-fast) var(--ease-out-soft),
      background-color var(--duration-fast) var(--ease-out-soft);
  }

  .agenda-lot:hover {
    border-color: var(--app-field-line);
    background: var(--color-base-200);
  }

  .agenda-lot-main {
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 1px;
  }

  .agenda-lot-meta {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
    font-size: 0.6875rem;
    color: var(--app-muted);
  }

  .agenda-lot-days {
    font-variant-numeric: tabular-nums;
  }

  .agenda-card :global(.badge) {
    flex: none;
  }

  .day-empty {
    margin: 0;
    padding: 14px 12px;
    border: 1px dashed var(--app-field-line);
    border-radius: var(--radius-field);
    text-align: center;
    color: var(--app-muted);
    font-size: 0.75rem;
  }

  .lot-link {
    background: none;
    border: 0;
    padding: 0;
    color: var(--color-primary);
    cursor: pointer;
    font-size: inherit;
    font-family: inherit;
    text-align: left;
  }

  .lot-link:hover {
    color: color-mix(in oklch, var(--color-primary) 80%, var(--color-base-content));
    text-decoration: underline;
  }

  .lot-link:focus-visible {
    outline: 2px solid var(--color-primary);
    outline-offset: 2px;
  }

  .agenda-lot-name {
    font-size: 0.8125rem;
    font-weight: 600;
    line-height: 1.3;
  }

  .days-neg {
    color: var(--color-error);
  }

  /* ── Motion (project tokens only; reduced-motion opts out explicitly) ── */

  .cal-view {
    will-change: transform, opacity;
  }

  @media (prefers-reduced-motion: no-preference) {
    .cal-view.is-entering-next {
      animation: cal-view-next var(--duration-slow) var(--ease-out-soft);
    }

    .cal-view.is-entering-prev {
      animation: cal-view-prev var(--duration-slow) var(--ease-out-soft);
    }

    .agenda-card.is-day-change {
      animation: cal-day-in var(--duration-base) var(--ease-out-soft);
    }
  }

  @keyframes cal-view-next {
    from {
      opacity: 0;
      transform: translateY(8px) scale(0.988);
    }
    to {
      opacity: 1;
      transform: translateY(0) scale(1);
    }
  }

  @keyframes cal-view-prev {
    from {
      opacity: 0;
      transform: translateY(-8px) scale(0.988);
    }
    to {
      opacity: 1;
      transform: translateY(0) scale(1);
    }
  }

  @keyframes cal-day-in {
    from {
      opacity: 0;
      transform: translateY(4px);
    }
    to {
      opacity: 1;
      transform: translateY(0);
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .cal-view,
    .agenda-card,
    .cal-view-btn,
    .cal-nav-slot :global(.btn),
    .cal-year-slot :global(.btn),
    .year-chip,
    .agenda-lot {
      animation: none !important;
      transition: none !important;
      animation-duration: 0.001ms !important;
      transition-duration: 0.001ms !important;
    }
  }

  @media (max-width: 1024px) {
    .cal-layout {
      grid-template-columns: 1fr;
    }

    .agenda-card {
      position: static;
    }

    .cal-page {
      padding-bottom: 24px;
    }
  }
</style>
