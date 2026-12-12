<script lang="ts">
  // A field that takes a folder: typed, or on a desktop picked with the system's picker.
  import { onMount } from "svelte";
  import { shell } from "../lib/host";
  import { t } from "../lib/i18n.svelte";

  let { value = $bindable(""), label, note, placeholder = "" }: { value: string; label: string; note?: string; placeholder?: string } = $props();
  let picking = $state(false);
  const id = `folder-${Math.random().toString(36).slice(2, 8)}`;

  onMount(async () => {
    picking = !!(await shell<{ folders?: boolean }>("shell_state").catch(() => undefined))?.folders;
  });

  async function pick() {
    const chosen = await shell<string | null>("pick_folder").catch(() => null);
    if (chosen) value = chosen;
  }
</script>

<div class="field">
  <label for={id}>{label}</label>
  <div class="pick">
    <input {id} type="text" bind:value required spellcheck="false" {placeholder} />
    {#if picking}<button type="button" class="btn" onclick={pick}>{t("folder-choose")}</button>{/if}
  </div>
  {#if note}<small>{note}</small>{/if}
</div>

<style>
  .field > label { font-size: var(--text-s); font-weight: 600; }
  .pick { display: grid; grid-template-columns: minmax(0, 1fr) auto; gap: 0.4rem; align-items: center; }
</style>
