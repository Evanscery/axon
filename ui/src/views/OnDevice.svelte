<script lang="ts">
  // The models that run inside the app: which are here, getting them, removing them, and
  // (in the wizard) picking one.
  import { onMount } from "svelte";
  import ProblemNote from "./ProblemNote.svelte";
  import { reported } from "../lib/problem";
  import { attempt } from "../lib/app.svelte";
  import { call, onEvent } from "../lib/host";
  import { t } from "../lib/i18n.svelte";

  interface Model {
    id: string;
    name: string;
    state: "absent" | "fetching" | "ready" | "failed";
    size: number;
    have: number;
    memory_mb: number;
    window: number;
    tools: boolean;
    runnable: boolean;
    error?: string | null;
  }

  let { chosen = $bindable(""), pick = false }: { chosen?: string; pick?: boolean } = $props();

  let models = $state<Model[]>([]);
  let loaded = $state(false);
  /** The model whose file is about to be deleted, waiting for a second press. */
  let deleting = $state("");

  /** Memory the browser engine reports, in GB (Chrome and Android cap it at 8). */
  const memory: number | undefined = (navigator as any).deviceMemory;
  const tight = (m: Model) => memory !== undefined && memory < 8 && m.memory_mb > memory * 1024 * 0.6;

  const gb = (bytes: number) => (bytes / 1e9).toFixed(bytes < 1e9 ? 2 : 1);
  const runnable = $derived(models.length === 0 || models[0].runnable);

  onMount(() => {
    void (async () => {
      models = (await attempt(() => call<Model[]>("local.models"))) ?? [];
      loaded = true;
      // Nothing picked yet: the largest model that fits, or the smallest.
      if (pick && !models.some((m) => m.id === chosen)) {
        const fits = models.filter((m) => !tight(m) && m.state !== "failed");
        chosen = (models.find((m) => m.id === chosen && !tight(m)) ?? fits.find((m) => m.state === "ready") ?? fits[1] ?? fits[0] ?? models[0])?.id ?? "";
      }
    })();
    return onEvent((e) => {
      if (e.topic !== "local.model") return;
      const i = models.findIndex((m) => m.id === e.payload.id);
      if (i >= 0) models[i] = e.payload;
      else models.push(e.payload);
    });
  });

  const get = (id: string) => attempt(() => call("local.fetch", { model: id }));
  const pause = (id: string) => attempt(() => call("local.cancel", { model: id }));
  async function remove(id: string) {
    if (deleting !== id) {
      deleting = id;
      return;
    }
    deleting = "";
    await attempt(() => call("local.remove", { model: id }));
  }
</script>

{#if loaded && !runnable}
  <ProblemNote problem={reported(models[0]?.error, "device-no-engine")} />
{:else}
  <ul class="models" role={pick ? "radiogroup" : undefined}>
    {#each models as m (m.id)}
      {@const share = m.size ? Math.min(1, m.have / m.size) : 0}
      <li class:on={pick && chosen === m.id}>
        <label class="what">
          {#if pick}<input type="radio" name="device-model" value={m.id} bind:group={chosen} />{/if}
          <span class="name">{m.name}</span>
          <span class="small muted">
            {m.memory_mb ? t("device-size", { size: gb(m.size), memory: (m.memory_mb / 1024).toFixed(1) }) : t("device-own-file", { size: gb(m.size) })}
          </span>
          {#if m.state === "ready"}<span class="small here">{t("device-here")}</span>{/if}
          {#if tight(m) && m.state !== "ready"}<span class="small bad">{t("device-tight")}</span>{/if}
        </label>

        <div class="act">
          {#if m.state === "ready"}
            <button class="btn quiet danger" onclick={() => remove(m.id)}>{deleting === m.id ? t("device-delete-sure") : t("device-delete")}</button>
          {:else if m.state === "fetching"}
            <button class="btn quiet" onclick={() => pause(m.id)}>{t("device-pause")}</button>
          {:else}
            <button class="btn" onclick={() => get(m.id)}>{m.have > 0 ? t("device-resume") : t("device-download")}</button>
          {/if}
        </div>

        {#if m.state === "fetching" || (m.have > 0 && m.state !== "ready")}
          <div class="progress">
            <div class="bar" class:moving={m.state === "fetching"}><span style:width="{share * 100}%"></span></div>
            <span class="small muted">{t("device-progress", { done: gb(m.have), size: gb(m.size), share: Math.floor(share * 100) })}</span>
          </div>
        {/if}
        {#if m.state === "failed" && m.error}
          <div class="full"><ProblemNote problem={reported(m.error, "device-failed")} /></div>
        {/if}
      </li>
    {/each}
  </ul>
{/if}

<style>
  .models { list-style: none; margin: 0; padding: 0; display: grid; gap: 0.5rem; }
  li {
    display: grid; grid-template-columns: 1fr auto; gap: 0.35rem 1rem; align-items: center;
    border: 1px solid var(--line); border-radius: 8px; background: var(--paper); padding: 0.6rem 0.75rem;
  }
  li.on { border-color: var(--stain); box-shadow: inset 0 0 0 1px var(--stain); }
  .what { display: grid; gap: 0.1rem; position: relative; min-width: 0; }
  .what input { position: absolute; opacity: 0; inset: -0.6rem -0.75rem; cursor: pointer; }
  li:has(.what input:focus-visible) { outline: 2px solid var(--stain); outline-offset: 2px; }
  .name { font-weight: 600; }
  .act { display: flex; align-items: center; gap: 0.6rem; position: relative; }
  .here { color: var(--stain); }
  .bad { color: var(--spike); overflow-wrap: anywhere; }
  .full, .progress { grid-column: 1 / -1; }
  .progress { display: grid; gap: 0.25rem; }
  .bar { height: 4px; border-radius: 2px; background: var(--stain-soft); overflow: hidden; }
  .bar span { display: block; height: 100%; background: var(--stain); transition: width 0.6s ease; }
  .bar:not(.moving) span { background: var(--muted); }
  @media (prefers-reduced-motion: reduce) { .bar span { transition: none; } }
</style>
