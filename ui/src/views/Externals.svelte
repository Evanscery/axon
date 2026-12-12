<script lang="ts">
  import Confirm from "./Confirm.svelte";
  // Outside agents (plugin external-agent): coding agents on this computer the assistant
  // hands tasks to. Advanced mode, desktops only.
  import { onMount } from "svelte";
  import ProblemNote from "./ProblemNote.svelte";
  import { reported } from "../lib/problem";
  import { apply, attempt, plugin } from "../lib/app.svelte";
  import { call } from "../lib/host";
  import { t } from "../lib/i18n.svelte";

  type Allow = "read" | "edit" | "all";
  interface Config { enabled?: boolean; description?: string; command?: string; args?: string[]; folder?: string; allow?: Allow }
  interface Status { agent: string; state: "off" | "idle" | "ready" | "busy" | "failed"; error?: string | null; program?: string | null }

  // Programs that speak ACP, as their makers publish them.
  const PRESETS: Record<string, { name: string; command: string; args: string }> = {
    claude: { name: "Claude Code", command: "npx", args: "-y @agentclientprotocol/claude-agent-acp" },
    codex: { name: "Codex", command: "npx", args: "-y @agentclientprotocol/codex-acp" },
    gemini: { name: "Gemini CLI", command: "gemini", args: "--acp" },
  };

  const agents = $derived<Record<string, Config>>(plugin("external")?.config?.agents ?? {});
  let status = $state<Record<string, Status>>({});
  let programs = $state(true);
  let editing = $state<string | null>(null);
  let form = $state({ id: "", preset: "claude", command: "", args: "", folder: "", allow: "read" as Allow, description: "" });

  async function load() {
    const got = await attempt(() => call<{ programs: boolean; agents: Status[] }>("externals.list"));
    programs = got?.programs ?? true;
    status = Object.fromEntries((got?.agents ?? []).map((s) => [s.agent, s]));
  }
  onMount(load);

  const clean = (s: string) => s.toLowerCase().replace(/[^a-z0-9_-]+/g, "_").replace(/^_+|_+$/g, "").slice(0, 32);

  function open(id: string | null) {
    const c = id ? agents[id] : undefined;
    const preset = c ? (Object.entries(PRESETS).find(([, p]) => p.command === c.command && p.args === (c.args ?? []).join(" "))?.[0] ?? "custom") : "claude";
    form = {
      id: id ?? "", preset,
      command: c?.command ?? PRESETS.claude.command, args: (c?.args ?? PRESETS.claude.args.split(" ")).join(" "),
      folder: c?.folder ?? "", allow: c?.allow ?? "read", description: c?.description ?? "",
    };
    editing = id ?? "";
  }

  function pick(preset: string) {
    form.preset = preset;
    const p = PRESETS[preset];
    if (p) {
      form.command = p.command;
      form.args = p.args;
      if (editing === "" && !form.id) form.id = preset;
    }
  }

  async function save(e: SubmitEvent) {
    e.preventDefault();
    const id = editing || clean(form.id) || "agent";
    const next = { ...agents };
    next[id] = {
      ...(agents[id] ?? {}),
      command: form.command.trim(), args: form.args.split(/\s+/).filter(Boolean),
      folder: form.folder.trim(), allow: form.allow, description: form.description.trim(),
    };
    if (await attempt(async () => (await apply([{ id: "external", path: ["agents"], value: next }]), true))) {
      editing = null;
      await load();
    }
  }

  async function toggle(id: string, on: boolean) {
    await attempt(() => apply([{ id: "external", path: ["agents"], value: { ...agents, [id]: { ...agents[id], enabled: on } } }]));
    await load();
  }

  /** The one the user asked to remove, until they confirm. */
  let removing = $state<string | null>(null);
  async function remove(id: string) {
    const { [id]: _, ...rest } = agents;
    await attempt(() => apply([{ id: "external", path: ["agents"], value: rest }]));
    await load();
  }

  function line(id: string, c: Config) {
    const s = status[id];
    const state = s ? t(`externals-state-${s.state}`) : "";
    const may = t(`externals-allow-${c.allow ?? "read"}`);
    return [s?.program, state, may].filter(Boolean).join(" · ");
  }
</script>

<div class="sheet">
  {#if !programs}
    <p class="muted">{t("externals-desktop")}</p>
  {:else if editing !== null}
    <form class="stack" onsubmit={save}>
      <div class="choice">
        {#each Object.entries(PRESETS) as [key, p] (key)}
          <label><input type="radio" name="preset" checked={form.preset === key} onchange={() => pick(key)} /> {p.name}</label>
        {/each}
        <label><input type="radio" name="preset" checked={form.preset === "custom"} onchange={() => pick("custom")} /> {t("externals-custom")}</label>
      </div>
      {#if editing === ""}
        <label class="field">
          <span>{t("externals-name")}</span>
          <input type="text" bind:value={form.id} required spellcheck="false" autocomplete="off" />
          <small>{t("externals-name-note")}</small>
        </label>
      {:else}
        <p>{editing}</p>
      {/if}
      {#if form.preset === "custom"}
        <label class="field">
          <span>{t("externals-command")}</span>
          <input type="text" bind:value={form.command} required spellcheck="false" autocomplete="off" />
        </label>
        <label class="field">
          <span>{t("externals-args")}</span>
          <input type="text" bind:value={form.args} spellcheck="false" autocomplete="off" />
          <small>{t("externals-command-note")}</small>
        </label>
      {:else}
        <p class="small muted">{t("externals-preset-note", { command: `${form.command} ${form.args}` })}</p>
      {/if}
      <label class="field">
        <span>{t("externals-folder")}</span>
        <input type="text" bind:value={form.folder} required spellcheck="false" placeholder="C:\Users\…\code\app" />
        <small>{t("externals-folder-note")}</small>
      </label>
      <fieldset class="field">
        <span>{t("externals-allow")}</span>
        {#each ["read", "edit", "all"] as a (a)}
          <label class="allow"><input type="radio" bind:group={form.allow} value={a} /> {t(`externals-allow-${a}`)}</label>
        {/each}
      </fieldset>
      <label class="field">
        <span>{t("externals-description")}</span>
        <input type="text" bind:value={form.description} autocomplete="off" />
        <small>{t("externals-description-note")}</small>
      </label>
      <div class="row">
        <button class="btn primary">{t("save")}</button>
        <button type="button" class="btn quiet" onclick={() => (editing = null)}>{t("cancel")}</button>
      </div>
    </form>
  {:else}
    {#if Object.keys(agents).length === 0}<p class="muted">{t("externals-none")}</p>{/if}
    {#each Object.entries(agents) as [id, c] (id)}
      {@const st = status[id]}
      <div class="agent">
        <label title={t("tools-on")}>
          <input type="checkbox" checked={c.enabled !== false} onchange={(e) => toggle(id, e.currentTarget.checked)} />
        </label>
        <div class="what">
          <p>{id}</p>
          <p class="small" class:bad={st?.state === "failed"}>{line(id, c)}</p>
          <p class="small muted where">{c.folder}</p>
          {#if st?.error}<ProblemNote problem={reported(st.error, "externals-failed")} />{/if}
        </div>
        <div class="row">
          <button class="btn quiet" onclick={() => open(id)}>{t("settings-change")}</button>
          <button class="btn quiet danger" onclick={() => (removing = id)}>{t("remove")}</button>
        </div>
      </div>
      {#if removing === id}
        <Confirm text={t("externals-remove-ask")} yes={t("remove")} onyes={() => { removing = null; void remove(id); }} onno={() => (removing = null)} />
      {/if}
    {/each}
    <div class="row">
      <button class="btn" onclick={() => open(null)}>{t("externals-add")}</button>
    </div>
  {/if}
</div>

<style>
  .choice { display: flex; gap: 1.2rem; flex-wrap: wrap; }
  .choice input, .allow input, .agent input { accent-color: var(--stain); }
  fieldset { border: 0; padding: 0; margin: 0; }
  .allow { display: block; padding: 0.15rem 0; }
  .agent { display: grid; grid-template-columns: auto 1fr auto; gap: 0.7rem; align-items: start; padding: 0.4rem 0; }
  .agent input { margin-top: 0.35rem; }
  .what { min-width: 0; }
  .where { overflow-wrap: anywhere; }
  .bad { color: var(--spike); }
  .row { flex-wrap: wrap; }
</style>
