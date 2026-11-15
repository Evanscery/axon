<script lang="ts">
  import { onMount } from "svelte";
  import { attempt } from "../lib/app.svelte";
  import { call } from "../lib/host";
  import { t } from "../lib/i18n.svelte";

  interface LevelState { level: string; pending: number; spent_today: number }
  const levels = ["quiet", "standard", "focused", "heightened"];

  let now = $state<LevelState | null>(null);
  const index = $derived(now ? levels.indexOf(now.level) : -1);

  onMount(async () => {
    now = (await attempt(() => call<LevelState>("wake.level"))) ?? null;
  });

  async function set(level: string) {
    now = (await attempt(() => call<LevelState>("wake.set_level", { level }))) ?? now;
  }
</script>

<!-- How easily the assistant fires: the further right, the lower its threshold. -->
{#if now}
  <section class="attention" aria-label={t("attention")}>
    <div class="scale" role="radiogroup" aria-label={t("attention")} style:--at={index}>
      {#each levels as level, i}
        <button role="radio" aria-checked={i === index} class:passed={i <= index} onclick={() => set(level)}>
          <i></i><span>{t(`level-${level}`)}</span>
        </button>
      {/each}
    </div>
    <p class="small muted">
      {t(`level-${now.level}-note`)}
      {#if now.pending > 0}{t("attention-pending", { n: now.pending })}{/if}
    </p>
  </section>
{/if}

<style>
  .attention { display: grid; gap: 0.5rem; }
  .scale { display: grid; grid-template-columns: repeat(4, 1fr); position: relative; }
  .scale::before, .scale::after {
    content: ""; position: absolute; top: 0.4375rem; left: 12.5%; height: 2px; border-radius: 1px;
  }
  .scale::before { width: 75%; background: var(--line); }
  .scale::after { width: calc(25% * var(--at)); background: var(--stain); transition: width 0.2s; }
  button { border: 0; background: none; padding: 0 0 0.2rem; display: grid; justify-items: center; gap: 0.35rem; color: var(--muted); font-size: var(--text-s); }
  i { position: relative; z-index: 1; width: 1rem; height: 1rem; border-radius: 50%; background: var(--fog); border: 2px solid var(--line); }
  .passed i { border-color: var(--stain); }
  button[aria-checked="true"] { color: var(--ink); font-weight: 600; }
  button[aria-checked="true"] i { background: var(--stain); }
</style>
