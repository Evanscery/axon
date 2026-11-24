<script lang="ts">
  import { onMount } from "svelte";
  import { app, attempt, plugin, refresh, type Tab } from "./lib/app.svelte";
  import { onEvent } from "./lib/host";
  import { t } from "./lib/i18n.svelte";
  import Setup from "./views/Setup.svelte";
  import ProblemNote from "./views/ProblemNote.svelte";
  import Undo from "./views/Undo.svelte";
  import Briefs from "./views/Briefs.svelte";
  import Chat from "./views/Chat.svelte";
  import Calls from "./views/Calls.svelte";
  import Tasks from "./views/Tasks.svelte";
  import Settings from "./views/Settings.svelte";

  // Calls get a page once there is a phone line.
  const phone = $derived(!!plugin("sip")?.config?.server);
  const tabs = $derived<Tab[]>(phone ? ["briefs", "chat", "calls", "tasks", "settings"] : ["briefs", "chat", "tasks", "settings"]);
  // A brief arrived while the user was looking elsewhere.
  let unseen = $state(false);
  // A call waits for the user's word, or the phone rings.
  let calling = $state(false);

  onMount(() => {
    void attempt(refresh);
    return onEvent((e) => {
      if (e.topic === "notify.sent" && app.tab !== "briefs") unseen = true;
      if (e.topic === "call.state" && app.tab !== "calls") {
        const c = e.payload;
        if (c.state === "waiting" || (c.state === "ringing" && c.direction === "in")) calling = true;
      }
    });
  });

  function go(tab: Tab) {
    app.tab = tab;
    if (tab === "briefs") unseen = false;
    if (tab === "calls") calling = false;
  }
</script>

{#snippet icon(tab: Tab)}
  <svg viewBox="0 0 24 24" width="22" height="22" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
    {#if tab === "briefs"}
      <path d="M12 3v5M12 16v5" /><circle cx="12" cy="12" r="4" /><path d="M16 12h5" />
    {:else if tab === "chat"}
      <path d="M4 6.5A2.5 2.5 0 0 1 6.5 4h11A2.5 2.5 0 0 1 20 6.5v7a2.5 2.5 0 0 1-2.5 2.5H10l-4.5 4v-4A2.5 2.5 0 0 1 4 13.5z" />
    {:else if tab === "calls"}
      <path d="M6.6 3.5h2.2l1.3 3.6-1.7 1.3a11.5 11.5 0 0 0 5.2 5.2l1.3-1.7 3.6 1.3v2.2a2 2 0 0 1-2.2 2A15.3 15.3 0 0 1 4.6 5.7a2 2 0 0 1 2-2.2z" />
    {:else if tab === "tasks"}
      <circle cx="12" cy="12" r="8.5" /><path d="M12 7.5V12l3 2" />
    {:else}
      <path d="M4 7h9M17 7h3M4 17h3M11 17h9" /><circle cx="15" cy="7" r="2" /><circle cx="9" cy="17" r="2" />
    {/if}
  </svg>
{/snippet}

{#if !app.host}
  <main class="boot">
    {#if app.error}
      <ProblemNote problem={app.error} />
      <button class="btn" onclick={() => attempt(refresh)}>{t("retry")}</button>
    {/if}
  </main>
{:else if !app.host.ready || app.welcoming}
  <Setup />
{:else}
  <div class="shell">
    <nav aria-label={t("nav")}>
      <span class="mark" aria-hidden="true">Axon</span>
      {#each tabs as tab}
        <button class:on={app.tab === tab} aria-current={app.tab === tab ? "page" : undefined} onclick={() => go(tab)}>
          <span class="glyph">
            {@render icon(tab)}
            {#if (tab === "briefs" && unseen) || (tab === "calls" && calling)}<i class="dot"></i>{/if}
          </span>
          <span>{t(`tab-${tab}`)}</span>
        </button>
      {/each}
    </nav>
    <Undo />
    <main>
      {#if app.error}
        <div class="error" role="alert">
          <ProblemNote problem={app.error} />
          <button class="btn quiet dismiss" onclick={() => (app.error = null)}>{t("dismiss")}</button>
        </div>
      {/if}
      {#if app.tab === "briefs"}<Briefs />
      {:else if app.tab === "chat"}<Chat />
      {:else if app.tab === "calls" && phone}<Calls />
      {:else if app.tab === "tasks"}<Tasks />
      {:else}<Settings />{/if}
    </main>
  </div>
{/if}

<style>
  .boot { height: 100%; display: grid; place-content: center; gap: 1rem; padding: 2rem; text-align: center; }
  .shell { height: 100%; display: grid; grid-template-columns: 13rem minmax(0, 1fr); }
  nav { display: flex; flex-direction: column; gap: 0.15rem; padding: 1.4rem 0.8rem; border-right: 1px solid var(--line); }
  .mark { font-size: var(--text-xl); font-weight: 700; letter-spacing: -0.03em; padding: 0 0.7rem 1.2rem; }
  nav button {
    display: flex; align-items: center; gap: 0.7rem; border: 0; background: none; border-radius: 8px;
    padding: 0.55rem 0.7rem; color: var(--muted); font-size: var(--text-m); text-align: start;
  }
  nav button:hover { color: var(--ink); }
  nav button.on { background: var(--stain-soft); color: var(--stain); font-weight: 600; }
  .glyph { position: relative; display: grid; }
  .dot { position: absolute; top: -2px; right: -3px; width: 8px; height: 8px; border-radius: 50%; background: var(--spike); }
  main { min-height: 0; overflow-y: auto; display: flex; flex-direction: column; }
  .error {
    margin: 1rem auto 0; width: min(100% - 2rem, var(--column)); display: flex; gap: 1rem; align-items: start;
    justify-content: space-between; background: var(--spike-soft); border-left: 3px solid var(--spike);
    border-radius: 6px; padding: 0.6rem 0.6rem 0.6rem 0.9rem; font-size: var(--text-m); overflow-wrap: anywhere;
  }
  .error > :global(.problem-note) { flex: 1; }
  .dismiss { white-space: nowrap; flex: none; }

  @media (max-width: 46rem) {
    .shell { grid-template-columns: 1fr; grid-template-rows: minmax(0, 1fr) auto; }
    nav {
      order: 2; flex-direction: row; justify-content: space-around; border-right: 0; border-top: 1px solid var(--line);
      padding: 0.3rem 0.3rem calc(0.3rem + env(safe-area-inset-bottom)); background: var(--paper);
    }
    .mark { display: none; }
    nav button { flex-direction: column; gap: 0.1rem; font-size: 0.6875rem; padding: 0.35rem 0.5rem; }
    nav button.on { background: none; }
  }
</style>
