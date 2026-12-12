<script lang="ts">
  import { onMount } from "svelte";
  import { app, open, attempt } from "../lib/app.svelte";
  import { call, onEvent } from "../lib/host";
  import { t, time } from "../lib/i18n.svelte";
  import { failing, troubleText, type Failing } from "../lib/trouble";
  import { later } from "../lib/undo.svelte";

  type When = { at: string } | { cron: string } | { every: number } | { in: number };
  interface Task {
    id: string; title: string; when: When; prompt: string; paused: boolean; by: string; next?: number; last?: number; call?: unknown;
    failed?: { ts: number; reason: string };
  }

  let tasks = $state<Task[]>([]);
  /** A model service failing explains most failed tasks. */
  let models = $state<Failing[]>([]);
  let loaded = $state(false);
  let adding = $state(false);
  /** The task being changed in the form, kept whole so what the form does not show stays. */
  let editing = $state<Task | null>(null);
  /** Common repeats, so nobody has to write a cron expression for them. */
  const PATTERNS = [["weekdays", "0 8 * * 1-5"], ["daily", "0 21 * * *"], ["monday", "0 9 * * 1"], ["monthly", "0 9 1 * *"]] as const;
  let form = $state({ title: "", kind: "at", at: "", every: 60, cron: "0 8 * * 1-5", prompt: "" });

  async function load() {
    tasks = (await attempt(() => call<Task[]>("schedule.list"))) ?? [];
    loaded = true;
    models = tasks.some((x) => x.failed) ? await failing() : [];
  }

  onMount(() => {
    void load();
    return onEvent((e) => {
      if (e.topic === "schedule.fired" || e.topic === "schedule.changed") void load();
    });
  });

  function rhythm(when: When): string {
    if ("at" in when) return t("tasks-once");
    if ("every" in when) return t("tasks-every", { n: when.every });
    if ("cron" in when) {
      const known = PATTERNS.find(([, cron]) => cron === when.cron);
      return known ? t(`tasks-pattern-${known[0]}`) : t("tasks-cron", { cron: when.cron });
    }
    return "";
  }

  async function add(e: SubmitEvent) {
    e.preventDefault();
    const when: When = form.kind === "at" ? { at: form.at } : form.kind === "every" ? { every: Number(form.every) } : { cron: form.cron };
    const task = editing
      ? { ...editing, title: form.title, when, prompt: form.prompt, next: undefined, failed: undefined }
      : { title: form.title, when, prompt: form.prompt };
    const ok = await attempt(() => call("schedule.add", task));
    if (!ok) return;
    close();
    await load();
  }

  function edit(task: Task) {
    editing = task;
    const w = task.when;
    form = {
      ...form,
      title: task.title,
      prompt: task.prompt,
      kind: "at" in w ? "at" : "every" in w ? "every" : "cron",
      at: "at" in w ? w.at : "",
      every: "every" in w ? w.every : 60,
      cron: "cron" in w ? w.cron : form.cron,
    };
    adding = true;
    window.scrollTo({ top: 0, behavior: "smooth" });
  }

  function close() {
    form.title = form.prompt = "";
    adding = false;
    editing = null;
  }

  async function pause(task: Task) {
    // A one-shot task keeps its time; the others are rescheduled from now.
    await attempt(() => call("schedule.add", { ...task, next: undefined, paused: !task.paused }));
    await load();
  }

  /** Runs a task again a minute from now. */
  async function again(task: Task) {
    await attempt(() => call("schedule.add", { ...task, when: { in: 1 }, next: undefined, failed: undefined, paused: false }));
    await load();
  }

  function remove(task: Task) {
    tasks = tasks.filter((x) => x.id !== task.id);
    later(t("tasks-removed", { title: task.title }), () => call("schedule.remove", { id: task.id }), load);
  }
</script>

<div class="view">
  <header class="spread">
    <h1>{t("tasks-title")}</h1>
    {#if !adding}<button class="btn primary" onclick={() => (adding = true)}>{t("tasks-add")}</button>{/if}
  </header>

  {#if adding}
    <form class="sheet" onsubmit={add}>
      <label class="field">
        <span>{t("tasks-name")}</span>
        <input type="text" bind:value={form.title} required />
      </label>
      <label class="field">
        <span>{t("tasks-what")}</span>
        <textarea bind:value={form.prompt} required placeholder={t("tasks-what-example")}></textarea>
        <small>{t("tasks-what-note")}</small>
      </label>
      <div class="when">
        <label class="field">
          <span>{t("tasks-when")}</span>
          <select bind:value={form.kind}>
            <option value="at">{t("tasks-kind-at")}</option>
            <option value="every">{t("tasks-kind-every")}</option>
            <option value="cron">{t("tasks-kind-cron")}</option>
          </select>
        </label>
        {#if form.kind === "at"}
          <label class="field"><span>{t("tasks-at")}</span><input type="datetime-local" bind:value={form.at} required /></label>
        {:else if form.kind === "every"}
          <label class="field"><span>{t("tasks-minutes")}</span><input type="number" min="15" bind:value={form.every} required /><small>{t("tasks-minutes-note")}</small></label>
        {:else}
          <label class="field"><span>{t("tasks-pattern")}</span><input type="text" bind:value={form.cron} required spellcheck="false" /></label>
        {/if}
      </div>
      {#if form.kind === "cron"}
        <div class="row patterns" role="group" aria-label={t("tasks-pattern-common")}>
          {#each PATTERNS as [key, cron]}
            <button type="button" class="btn quiet" aria-pressed={form.cron === cron} onclick={() => (form.cron = cron)}>{t(`tasks-pattern-${key}`)}</button>
          {/each}
        </div>
        <p class="small muted">{t("tasks-pattern-note")}</p>
      {/if}
      <div class="row">
        <button class="btn primary">{t(editing ? "tasks-update" : "tasks-save")}</button>
        <button type="button" class="btn quiet" onclick={close}>{t("cancel")}</button>
      </div>
    </form>
  {/if}

  {#if loaded && tasks.length === 0 && !adding}
    <p class="muted empty">{t("tasks-empty")}</p>
  {/if}
  <ul>
    {#each tasks as task (task.id)}
      <li class:paused={task.paused}>
        <div class="spread">
          <h2>{task.title}</h2>
          <span class="small muted next">
            {#if task.paused}{t("tasks-paused")}{:else if task.next}{t("tasks-next", { time: time(task.next) })}{/if}
          </span>
        </div>
        <p class="small muted">{rhythm(task.when)}{task.by !== "user" ? t("tasks-by-assistant") : ""}{#if task.last && !task.failed}{t("tasks-last", { time: time(task.last) })}{/if}</p>
        {#if task.prompt}<p class="prompt">{task.prompt}</p>{/if}
        {#if task.failed}
          <div class="failed small">
            <p>{t("tasks-failed", { time: time(task.failed.ts) })}{#if models.length}{" "}{troubleText(models[0].trouble)}{/if}</p>
            {#if models.length}<button class="btn quiet" onclick={() => open("settings", "service")}>{t("health-fix")}</button>{/if}
            <details><summary>{t("details")}</summary><p>{task.failed.reason}</p></details>
          </div>
        {/if}
        <div class="row">
          {#if task.failed && "at" in task.when}
            <button class="btn quiet" onclick={() => again(task)}>{t("tasks-again")}</button>
          {:else}
            <button class="btn quiet" onclick={() => pause(task)}>{task.paused ? t("tasks-resume") : t("tasks-pause")}</button>
          {/if}
          {#if !task.call}<button class="btn quiet" onclick={() => edit(task)}>{t("tasks-edit")}</button>{/if}
          <button class="btn quiet danger" onclick={() => remove(task)}>{t("remove")}</button>
        </div>
      </li>
    {/each}
  </ul>
</div>

<style>
  .view { width: min(100% - 2.5rem, var(--column)); margin: 0 auto; padding: 2rem 0 4rem; display: grid; gap: 1.5rem; align-content: start; }
  .empty { max-width: 32rem; }
  .when { display: grid; grid-template-columns: 1fr 1fr; gap: 0.8rem; }
  ul { list-style: none; margin: 0; padding: 0; display: grid; }
  li { display: grid; gap: 0.25rem; padding: 1rem 0; border-top: 1px solid var(--line); }
  li:last-child { border-bottom: 1px solid var(--line); }
  li.paused h2, li.paused .prompt { color: var(--muted); }
  .next { white-space: nowrap; }
  .failed { color: var(--spike); display: grid; gap: 0.2rem; justify-items: start; }
  .failed p { margin: 0; overflow-wrap: anywhere; }
  .failed details p { color: var(--muted); }
  .failed summary { cursor: pointer; color: var(--muted); }
  .prompt { white-space: pre-wrap; overflow-wrap: anywhere; font-size: var(--text-m); }
  li .row { margin-inline: -0.5rem; gap: 0; }
  @media (max-width: 30rem) { .when { grid-template-columns: 1fr; } }
  .patterns { flex-wrap: wrap; gap: 0.3rem; }
  .patterns button[aria-pressed="true"] { color: var(--ink); background: var(--stain-soft); }
</style>
