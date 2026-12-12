<script lang="ts">
  import { onMount } from "svelte";
  import ProblemNote from "./ProblemNote.svelte";
  import { reported } from "../lib/problem";
  import { apply, attempt, plugin } from "../lib/app.svelte";
  import { call, onEvent } from "../lib/host";
  import { t, time } from "../lib/i18n.svelte";

  interface Proposal {
    id: number; ts: number; by: string; summary: string; reason: string; evidence: string[];
    state: "pending" | "applied" | "rejected" | "undone" | "failed"; error?: string;
  }
  interface Cycle { ts: number; proposals: number; skipped?: string }
  interface Status { last?: Cycle; pending: number; review: boolean }

  let log = $state<Proposal[] | null>(null);
  let status = $state<Status | null>(null);
  let reflecting = $state(false);
  const review = $derived(plugin("reflect")?.config?.review === true);

  async function load() {
    log = (await attempt(() => call<Proposal[]>("reflect.log", { limit: 40 }))) ?? log;
    status = (await attempt(() => call<Status>("reflect.status"))) ?? status;
  }

  onMount(() => {
    void load();
    return onEvent((e) => {
      if (e.topic === "reflect.changed") void load();
    });
  });

  const decide = (p: Proposal, approve: boolean) => attempt(() => call("reflect.decide", { id: p.id, approve }));
  const undo = (p: Proposal) => attempt(() => call("reflect.undo", { id: p.id }));

  async function reflect() {
    reflecting = true;
    await attempt(() => call("reflect.run", { force: true }));
    reflecting = false;
    await load();
  }
</script>

<div class="sheet">
  <label class="ask">
    <input type="checkbox" checked={review}
      onchange={(e) => attempt(() => apply([{ id: "reflect", path: ["review"], value: e.currentTarget.checked }]))} />
    <span><strong>{t("evolution-review")}</strong><small>{t("evolution-review-note")}</small></span>
  </label>

  {#if log}
    {#if log.length === 0}<p class="small muted">{t("evolution-empty")}</p>{/if}
    {#each log as p (p.id)}
      <article class="change" class:past={p.state !== "applied" && p.state !== "pending"}>
        <div class="spread">
          <p class="what">{p.summary}</p>
          <span class="small state" class:waits={p.state === "pending"} class:bad={p.state === "failed"}>{t(`evolution-state-${p.state}`)}</span>
        </div>
        <p>{p.reason}</p>
        {#if p.error}<ProblemNote problem={reported(p.error, "evolution-failed")} />{/if}
        {#if p.evidence.length}
          <details>
            <summary class="small">{t("evolution-evidence")}</summary>
            <ul class="small">
              {#each p.evidence as line}<li>{line}</li>{/each}
            </ul>
          </details>
        {/if}
        <div class="row">
          <span class="small muted">{t(p.by === "statistics" ? "evolution-by-statistics" : "evolution-by-reflection", { when: time(p.ts) })}</span>
          {#if p.state === "pending"}
            <button class="btn" onclick={() => decide(p, true)}>{t("evolution-approve")}</button>
            <button class="btn quiet" onclick={() => decide(p, false)}>{t("evolution-reject")}</button>
          {:else if p.state === "applied"}
            <button class="btn quiet" onclick={() => undo(p)}>{t("evolution-undo")}</button>
          {/if}
        </div>
      </article>
    {/each}
  {/if}

  <div class="now">
    <button class="btn" disabled={reflecting} onclick={reflect}>{t(reflecting ? "evolution-running" : "evolution-run")}</button>
    <small class="muted">
      {t("evolution-run-note")}{#if status?.last} {t("evolution-last", { when: time(status.last.ts) })}{/if}
    </small>
  </div>
</div>

<style>
  .ask { display: grid; grid-template-columns: auto 1fr; gap: 0.7rem; align-items: start; cursor: pointer; }
  .ask input { margin-top: 0.35rem; accent-color: var(--stain); }
  .ask span { display: grid; }
  .ask small { color: var(--muted); font-size: var(--text-s); }
  .change { display: grid; gap: 0.25rem; border-top: 1px solid var(--line); padding-top: 0.9rem; }
  .change p, .change li { overflow-wrap: anywhere; }
  .what { font-weight: 600; }
  .past .what, .past > p { color: var(--muted); }
  .state { flex: none; color: var(--muted); }
  .state.waits { color: var(--stain); font-weight: 600; }
  .bad { color: var(--spike); }
  details summary { cursor: pointer; color: var(--muted); }
  details ul { margin: 0.3rem 0 0; padding-inline-start: 1.1rem; display: grid; gap: 0.15rem; }
  .row { align-items: center; }
  .row .btn.quiet { font-size: var(--text-s); padding-block: 0.1rem; }
  .now { display: grid; gap: 0.35rem; justify-items: start; border-top: 1px solid var(--line); padding-top: 0.9rem; }
  .now small { font-size: var(--text-s); }
</style>
