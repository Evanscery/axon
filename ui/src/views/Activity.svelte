<script lang="ts">
  // Why Axon told the user something or did not (wake.log), what it keeps an eye on
  // (wake.watches), and the senders the user muted: so that a silence can be checked.
  import { onMount } from "svelte";
  import { attempt, plugin } from "../lib/app.svelte";
  import { call, onEvent } from "../lib/host";
  import { t, time } from "../lib/i18n.svelte";
  import { muted, unmute } from "../lib/senders";

  interface Answer { choice: string; probabilities: Record<string, number> }
  interface Decision {
    item: { kind: string; id: string; from?: string; title: string; ts: number };
    ts: number; level: string; action: "immediate" | "batch" | "store"; reason: string;
    answers: Record<string, Answer>; outcome?: string;
  }
  interface Watch { id: string; condition: string; note: string; expires: number; by: string; hits: number }

  let open = $state(false);
  let all = $state(false);
  let log = $state<Decision[]>([]);
  let watches = $state<Watch[]>([]);
  let every = $state<number | null>(null);
  let pending = $state(0);
  let busy = $state(false);

  const shown = $derived(all ? log : log.filter((d) => d.action !== "immediate" && d.outcome !== "notified"));
  const senders = $derived(muted());

  async function load() {
    const since = Date.now() - 3 * 24 * 3600 * 1000;
    [log, watches] = await Promise.all([
      call<Decision[]>("wake.log", { since, limit: 100 }).catch(() => [] as Decision[]),
      call<Watch[]>("wake.watches").catch(() => [] as Watch[]),
    ]);
    const level = await call<{ pending: number; thresholds: { batch_minutes: number } }>("wake.level").catch(() => null);
    every = level?.thresholds.batch_minutes ?? null;
    pending = level?.pending ?? 0;
  }

  onMount(() =>
    onEvent((e) => {
      if (open && e.topic === "wake.decided") log = [e.payload, ...log.filter((d) => !(d.item.id === e.payload.item.id && d.item.kind === e.payload.item.kind))];
    }),
  );

  async function toggle() {
    open = !open;
    if (open) await load();
  }

  /** How sure the judge was that this needed the user now, when it was asked. */
  const now = (d: Decision) => {
    const p = d.answers?.wake?.probabilities?.now;
    return p === undefined ? null : Math.round(p * 100);
  };

  /** Where the item went: told at once, in a summary, or kept unread. */
  const where = (d: Decision) =>
    d.outcome === "notified" ? "told" : d.outcome === "quiet" ? "looked" : d.outcome === "failed" ? "failed" : d.action === "immediate" ? "now" : d.action === "batch" ? "later" : "kept";

  const why = (d: Decision) => t(`activity-why-${d.reason.replace(":", "-")}`);

  async function stop(w: Watch) {
    if (await attempt(() => call("wake.unwatch", { id: w.id }))) watches = watches.filter((x) => x.id !== w.id);
  }

  async function flush() {
    busy = true;
    await attempt(() => call("wake.flush"));
    busy = false;
    await load();
  }

  const hours = (m: number) => (m % 60 === 0 ? t("activity-hours", { n: m / 60 }) : t("activity-minutes", { n: m }));
</script>

{#if plugin("wake")?.state === "started"}
  <section class="activity">
    <button class="btn quiet head" aria-expanded={open} onclick={toggle}>{t("activity-title")}</button>
    {#if open}
      <div class="stack">
        {#if every}
          <div class="spread">
            <p class="small muted">{t("activity-every", { every: hours(every), n: pending })}</p>
            {#if pending > 0}<button class="btn quiet" disabled={busy} onclick={flush}>{t("activity-flush")}</button>{/if}
          </div>
        {/if}

        <div class="row tabs" role="group">
          <button class="btn quiet" aria-pressed={!all} onclick={() => (all = false)}>{t("activity-skipped")}</button>
          <button class="btn quiet" aria-pressed={all} onclick={() => (all = true)}>{t("activity-all")}</button>
        </div>
        {#if shown.length === 0}
          <p class="small muted">{t("activity-none")}</p>
        {:else}
          <ul class="log">
            {#each shown as d (d.item.kind + d.item.id)}
              <li>
                <p><span class="tag {where(d)}">{t(`activity-${where(d)}`)}</span> {d.item.title || t("activity-untitled")}</p>
                <p class="small muted">
                  {#if d.item.from}{d.item.from} · {/if}{time(d.item.ts)}
                </p>
                <p class="small">{why(d)}{#if now(d) !== null} {t("activity-sure", { p: now(d)! })}{/if}</p>
              </li>
            {/each}
          </ul>
        {/if}

        <h3>{t("activity-watching")}</h3>
        {#if watches.length === 0}
          <p class="small muted">{t("activity-watching-none")}</p>
        {:else}
          <ul class="plain">
            {#each watches as w (w.id)}
              <li class="spread">
                <div>
                  <p>{w.note || w.condition}</p>
                  <p class="small muted">{t("activity-watch-until", { until: time(w.expires), hits: w.hits })}</p>
                </div>
                <button class="btn quiet" onclick={() => stop(w)}>{t("activity-unwatch")}</button>
              </li>
            {/each}
          </ul>
        {/if}

        <h3>{t("activity-muted")}</h3>
        {#if senders.length === 0}
          <p class="small muted">{t("activity-muted-none")}</p>
        {:else}
          <ul class="plain">
            {#each senders as s (s)}
              <li class="spread">
                <p class="addr">{s}</p>
                <button class="btn quiet" onclick={() => attempt(() => unmute(s))}>{t("activity-unmute")}</button>
              </li>
            {/each}
          </ul>
        {/if}
      </div>
    {/if}
  </section>
{/if}

<style>
  .activity { display: grid; gap: 0.8rem; border-top: 1px solid var(--line); padding-top: 1rem; }
  .head { justify-self: start; padding-inline: 0; }
  .head::after { content: " ▾"; }
  .head[aria-expanded="true"]::after { content: " ▴"; }
  h3 { font-size: var(--text-m); margin: 0.6rem 0 0; }
  .tabs { gap: 0.3rem; }
  .tabs button[aria-pressed="true"] { color: var(--ink); background: var(--stain-soft); }
  ul { list-style: none; margin: 0; padding: 0; display: grid; gap: 0.7rem; }
  li p { margin: 0; overflow-wrap: anywhere; }
  .log li { display: grid; gap: 0.1rem; }
  .tag { font-size: var(--text-s); border-radius: 4px; padding: 0 0.35rem; margin-inline-end: 0.3rem; background: var(--fog); color: var(--muted); white-space: nowrap; }
  .tag.told, .tag.now { background: var(--stain-soft); color: var(--ink); }
  .tag.failed { background: var(--spike-soft); color: var(--ink); }
  .plain li { gap: 0.6rem; }
  .addr { overflow-wrap: anywhere; }
</style>
