<script lang="ts">
  import TopbarScan from "./TopbarScan.svelte";
  import ExpiryNotificationNotice from "./ExpiryNotificationNotice.svelte";
</script>

<header class="app-topbar">
  <TopbarScan />
  <div class="topbar-actions">
    <ExpiryNotificationNotice />
  </div>
</header>

<style>
  .app-topbar {
    position: sticky;
    top: 0;
    z-index: 50;
    display: flex;
    align-items: center;
    gap: 14px;
    padding: 12px 20px;
    background: color-mix(in oklch, var(--color-base-100) 94%, transparent);
    border-bottom: 1px solid var(--color-base-300);
  }

  .topbar-actions {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-left: auto;
  }

  @media (max-width: 1024px) {
    .app-topbar {
      flex-wrap: wrap;
      padding: 10px 14px;
    }
  }
</style>
