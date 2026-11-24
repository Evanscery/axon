<script lang="ts">
  import { onMount } from "svelte";
  import { attempt } from "../lib/app.svelte";
  import { call, onEvent } from "../lib/host";
  import { t } from "../lib/i18n.svelte";
  import { later } from "../lib/undo.svelte";

  interface Entry { id: number; text: string }
  interface State { profile: Entry[]; notes: Entry[] }

  let memory = $state<State | null>(null);
  let draft = $state("");

  async function load() {
    memory = (await attempt(() => call<State>("memory.state"))) ?? memory;
  }

  onMount(() => {
    void load();
    return onEvent((e) => {
      if (e.topic === "memory.changed") void load();
    });
  });

  async function add(e: SubmitEvent) {
    e.preventDefault();
    const next = await attempt(() => call<State>("memory.remember", { target: "profile", text: draft }));
    if (next) (memory = next), (draft = "");
  }

  /** Gone from the list at once; forgotten for good once the undo has passed. */
  function forget(target: "profile" | "notes", entry: Entry) {
    if (!memory) return;
    const before = memory[target];
    memory[target] = before.filter((e) => e.id !== entry.id);
    later(
      t("memory-forgotten"),
      async () => (memory = await call<State>("memory.remember", { target, action: "remove", old: entry.text })),
      () => memory && (memory[target] = before),
    );
  }
</script>

<div class="sheet">
  {#if memory}
    {#each [["profile", memory.profile], ["notes", memory.notes]] as const as [target, list]}
      <div class="list">
        <h3>{t(`memory-${target}`)}</h3>
        {#if list.length === 0}<p class="small muted">{t(`memory-${target}-empty`)}</p>{/if}
        {#each list as entry (entry.id)}
          <div class="entry">
            <p>{entry.text}</p>
            <button class="btn quiet danger" onclick={() => forget(target, entry)}>{t("memory-forget")}</button>
          </div>
        {/each}
      </div>
    {/each}
    <form class="add" onsubmit={add}>
      <input type="text" bind:value={draft} placeholder={t("memory-add-placeholder")} aria-label={t("memory-add-placeholder")} required />
      <button class="btn">{t("memory-add")}</button>
    </form>
  {/if}
</div>

<style>
  .list { display: grid; gap: 0.3rem; }
  .entry { display: flex; justify-content: space-between; gap: 1rem; align-items: start; }
  .entry p { overflow-wrap: anywhere; font-size: var(--text-m); }
  .entry .btn { font-size: var(--text-s); padding-block: 0.1rem; flex: none; }
  .add { display: grid; grid-template-columns: minmax(0, 1fr) auto; gap: 0.5rem; }
</style>
