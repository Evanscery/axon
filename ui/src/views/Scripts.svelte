<script lang="ts">
  import Confirm from "./Confirm.svelte";
  // Scripts the user writes (plugin script-host): JavaScript that gives the assistant
  // tools and acts on events. Shown in advanced mode only.
  import { onMount } from "svelte";
  import ProblemNote from "./ProblemNote.svelte";
  import { reported } from "../lib/problem";
  import { apply, attempt, plugin } from "../lib/app.svelte";
  import { call } from "../lib/host";
  import { t } from "../lib/i18n.svelte";

  interface Config { enabled?: boolean; source?: string; allow?: string[]; config?: unknown }
  interface Status { script: string; state: "off" | "ready" | "failed"; error?: string | null; tools: string[]; events: string[] }

  const EXAMPLE = `// A tool for the assistant: script.<name>.<tool>
axon.tool("days_until", {
  description: "Days from today until a date (YYYY-MM-DD)",
  input: { type: "object", properties: { date: { type: "string" } }, required: ["date"] },
}, async ({ date }) => Math.ceil((new Date(date) - new Date()) / 86400000));

// Something to do on an event; axon.call reaches what "May call" lists.
// axon.on("mail.received", async (event) => { ... });
`;

  const scripts = $derived<Record<string, Config>>(plugin("scripts")?.config?.scripts ?? {});
  let status = $state<Record<string, Status>>({});
  let editing = $state<string | null>(null);
  let form = $state({ id: "", source: "", allow: "" });

  async function load() {
    const got = await attempt(() => call<Status[]>("scripts.list"));
    status = Object.fromEntries((got ?? []).map((s) => [s.script, s]));
  }
  onMount(load);

  const clean = (s: string) => s.toLowerCase().replace(/[^a-z0-9_-]+/g, "_").replace(/^_+|_+$/g, "").slice(0, 32);

  function open(id: string | null) {
    const c = id ? scripts[id] : undefined;
    form = { id: id ?? "", source: c?.source ?? EXAMPLE, allow: (c?.allow ?? []).join(" ") };
    editing = id ?? "";
  }

  async function save(e: SubmitEvent) {
    e.preventDefault();
    const id = editing || clean(form.id) || "script";
    const next = { ...scripts };
    next[id] = { ...(scripts[id] ?? {}), source: form.source, allow: form.allow.split(/[\s,]+/).filter(Boolean) };
    if (await attempt(async () => (await apply([{ id: "scripts", path: ["scripts"], value: next }]), true))) {
      editing = null;
      await load();
    }
  }

  async function toggle(id: string, on: boolean) {
    await attempt(() => apply([{ id: "scripts", path: ["scripts"], value: { ...scripts, [id]: { ...scripts[id], enabled: on } } }]));
    await load();
  }

  /** The one the user asked to remove, until they confirm. */
  let removing = $state<string | null>(null);
  async function remove(id: string) {
    const { [id]: _, ...rest } = scripts;
    await attempt(() => apply([{ id: "scripts", path: ["scripts"], value: rest }]));
    await load();
  }

  function line(s: Status | undefined) {
    if (!s) return "";
    if (s.state === "ready") return t("scripts-state-ready", { tools: s.tools.length, events: s.events.length });
    return t(`scripts-state-${s.state}`);
  }
</script>

<div class="sheet">
  {#if editing !== null}
    <form class="stack" onsubmit={save}>
      {#if editing === ""}
        <label class="field">
          <span>{t("scripts-name")}</span>
          <input type="text" bind:value={form.id} required spellcheck="false" autocomplete="off" />
        </label>
      {:else}
        <p>{editing}</p>
      {/if}
      <label class="field">
        <span>{t("scripts-source")}</span>
        <textarea class="code" bind:value={form.source} rows="14" spellcheck="false"></textarea>
      </label>
      <label class="field">
        <span>{t("scripts-allow")}</span>
        <input type="text" bind:value={form.allow} spellcheck="false" autocomplete="off" placeholder="notify.send memory.*" />
        <small>{t("scripts-allow-note")}</small>
      </label>
      <div class="row">
        <button class="btn primary">{t("save")}</button>
        <button type="button" class="btn quiet" onclick={() => (editing = null)}>{t("cancel")}</button>
      </div>
    </form>
  {:else}
    {#if Object.keys(scripts).length === 0}<p class="muted">{t("scripts-none")}</p>{/if}
    {#each Object.entries(scripts) as [id, c] (id)}
      {@const st = status[id]}
      <div class="script">
        <label title={t("tools-on")}>
          <input type="checkbox" checked={c.enabled !== false} onchange={(e) => toggle(id, e.currentTarget.checked)} />
        </label>
        <div class="what">
          <p>{id}</p>
          <p class="small" class:bad={st?.state === "failed"}>{line(st)}</p>
          {#if st?.error}<ProblemNote problem={reported(st.error, "scripts-failed")} />{/if}
          {#if st?.tools.length}<p class="small muted names">{st.tools.join(", ")}</p>{/if}
        </div>
        <div class="row">
          <button class="btn quiet" onclick={() => open(id)}>{t("settings-change")}</button>
          <button class="btn quiet danger" onclick={() => (removing = id)}>{t("remove")}</button>
        </div>
      </div>
      {#if removing === id}
        <Confirm text={t("scripts-remove-ask")} yes={t("remove")} onyes={() => { removing = null; void remove(id); }} onno={() => (removing = null)} />
      {/if}
    {/each}
    <div class="row">
      <button class="btn" onclick={() => open(null)}>{t("scripts-add")}</button>
    </div>
  {/if}
</div>

<style>
  .script { display: grid; grid-template-columns: auto 1fr auto; gap: 0.7rem; align-items: start; padding: 0.4rem 0; }
  .script input { margin-top: 0.35rem; accent-color: var(--stain); }
  .what { min-width: 0; }
  .names { overflow-wrap: anywhere; }
  .bad { color: var(--spike); }
  .code { font-family: ui-monospace, "Cascadia Mono", Consolas, monospace; font-size: 0.85rem; width: 100%; tab-size: 2; }
  .row { flex-wrap: wrap; }
</style>
