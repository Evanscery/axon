<script lang="ts">
  import { onMount } from "svelte";
  import { attempt } from "../lib/app.svelte";
  import { call, onEvent } from "../lib/host";
  import { t } from "../lib/i18n.svelte";

  interface Summary { name: string; description: string; enabled: boolean; by: string; uses: number }
  interface Written { name: string; change: string; version?: number }

  let skills = $state<Summary[] | null>(null);
  /** The skill whose procedure is shown, and its text. */
  let open = $state<{ name: string; body: string } | null>(null);
  /** The last removal, while it can still be taken back. */
  let removed = $state<Written | null>(null);
  let adding = $state(false);
  let file = $state("");

  async function load() {
    skills = (await attempt(() => call<Summary[]>("skills.list"))) ?? skills;
  }

  onMount(() => {
    void load();
    return onEvent((e) => {
      if (e.topic === "skills.changed") void load();
    });
  });

  async function show(s: Summary) {
    if (open?.name === s.name) return void (open = null);
    const skill = await attempt(() => call<{ body: string }>("skills.read", { name: s.name }));
    if (skill) open = { name: s.name, body: skill.body };
  }

  async function use(s: Summary, enabled: boolean) {
    await attempt(() => call("skills.enable", { name: s.name, enabled }));
    await load();
  }

  async function copy(s: Summary) {
    const out = await attempt(() => call<{ text: string }>("skills.export", { name: s.name }));
    if (out) await navigator.clipboard?.writeText(out.text);
  }

  async function remove(s: Summary) {
    removed = (await attempt(() => call<Written>("skills.write", { name: s.name, action: "remove" }))) ?? null;
    if (open?.name === s.name) open = null;
  }

  async function undo() {
    if (removed?.version == null) return;
    await attempt(() => call("skills.revert", { version: removed!.version }));
    removed = null;
  }

  async function choose(e: Event) {
    const picked = (e.currentTarget as HTMLInputElement).files?.[0];
    if (picked) file = await picked.text();
  }

  async function add(e: SubmitEvent) {
    e.preventDefault();
    const done = await attempt(() => call<Written>("skills.import", { text: file }));
    if (done) (file = ""), (adding = false);
  }
</script>

<div class="sheet">
  {#if skills}
    {#if skills.length === 0}<p class="small muted">{t("skills-empty")}</p>{/if}
    {#each skills as s (s.name)}
      <div class="skill" class:off={!s.enabled}>
        <div class="spread">
          <p class="name">{s.name}</p>
          <label class="use small">
            <input type="checkbox" checked={s.enabled} onchange={(e) => use(s, e.currentTarget.checked)} />
            {t("skills-in-use")}
          </label>
        </div>
        <p>{s.description}</p>
        <p class="small muted">
          {t(s.by === "ui" ? "skills-by-you" : "skills-by-axon")}{#if s.uses > 0}{t("skills-used", { count: s.uses })}{/if}
        </p>
        {#if open?.name === s.name}<pre class="body">{open.body}</pre>{/if}
        <div class="row">
          <button class="btn quiet" aria-expanded={open?.name === s.name} onclick={() => show(s)}>
            {t(open?.name === s.name ? "skills-hide" : "skills-show")}
          </button>
          <button class="btn quiet" onclick={() => copy(s)}>{t("skills-copy")}</button>
          <button class="btn quiet danger" onclick={() => remove(s)}>{t("skills-remove")}</button>
        </div>
      </div>
    {/each}
    {#if removed}
      <p class="small" role="status">
        {t("skills-removed", { name: removed.name })}
        <button class="btn quiet" onclick={undo}>{t("skills-undo")}</button>
      </p>
    {/if}
    {#if adding}
      <form class="add" onsubmit={add}>
        <label class="field">
          <span>{t("skills-add")}</span>
          <small>{t("skills-add-note")}</small>
          <textarea bind:value={file} rows="8" spellcheck="false" required></textarea>
        </label>
        <div class="row">
          <input type="file" accept=".md,.markdown,.txt,text/markdown,text/plain" aria-label={t("skills-add-choose")} onchange={choose} />
        </div>
        <div class="row">
          <button class="btn primary">{t("skills-add-save")}</button>
          <button type="button" class="btn quiet" onclick={() => (adding = false)}>{t("cancel")}</button>
        </div>
      </form>
    {:else}
      <div><button class="btn" onclick={() => (adding = true)}>{t("skills-add")}</button></div>
    {/if}
  {/if}
</div>

<style>
  .skill { display: grid; gap: 0.25rem; }
  .skill + .skill { border-top: 1px solid var(--line); padding-top: 0.9rem; }
  .skill p { overflow-wrap: anywhere; }
  .name { font-weight: 600; }
  .off .name, .off > p { color: var(--muted); }
  .use { display: flex; gap: 0.35rem; align-items: center; flex: none; }
  .body {
    margin: 0.3rem 0; padding: 0.7rem 0.8rem; border: 1px solid var(--line); border-radius: var(--radius);
    font: inherit; font-size: var(--text-s); line-height: 1.55; white-space: pre-wrap; overflow-wrap: anywhere;
    max-height: 22rem; overflow: auto;
  }
  .row .btn.quiet { font-size: var(--text-s); padding-block: 0.1rem; }
  .row .btn.quiet:first-child { padding-inline-start: 0; }
  .add { display: grid; gap: 0.6rem; }
  .add textarea { font-size: var(--text-s); }
</style>
