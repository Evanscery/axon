<script lang="ts">
  import { serviceName } from "../lib/names";
  import { onMount } from "svelte";
  import { app, open, attempt } from "../lib/app.svelte";
  import { call, onEvent } from "../lib/host";
  import { t, time } from "../lib/i18n.svelte";
  import { failing, troubleText, type Failing } from "../lib/trouble";

  interface LevelState { level: string; pending: number; spent_today: number; thresholds: { daily_tokens: number; batch_minutes: number } }
  const levels = ["quiet", "standard", "focused", "heightened"];

  let now = $state<LevelState | null>(null);
  const index = $derived(now ? levels.indexOf(now.level) : -1);

  /** Model services that fail now, and tasks that did not get done: the user must know. */
  let broken = $state<Failing[]>([]);
  let undone = $state(0);
  async function trouble() {
    broken = await failing();
    const tasks = await call<{ failed?: unknown }[]>("schedule.list").catch(() => []);
    undone = tasks.filter((x) => x.failed).length;
  }

  onMount(() => {
    void (async () => { now = (await attempt(() => call<LevelState>("wake.level"))) ?? null; })();
    void trouble();
    return onEvent((e) => {
      if (e.topic === "models.health_changed" || e.topic === "schedule.changed") void trouble();
    });
  });

  async function set(level: string) {
    now = (await attempt(() => call<LevelState>("wake.set_level", { level }))) ?? now;
  }
</script>

{#each broken as b (b.provider)}
  <div class="alarm" role="alert">
    <p><strong>{t("health-title", { service: serviceName(b.provider) })}</strong> {troubleText(b.trouble)} <span class="small muted">{time(b.ts)}</span></p>
    <button class="btn" onclick={() => open("settings", "service")}>{t("health-fix")}</button>
  </div>
{/each}
{#if now && now.spent_today >= now.thresholds.daily_tokens}
  <div class="alarm">
    <p>{t("attention-over")}</p>
    <button class="btn" onclick={() => open("settings", "spend")}>{t("attention-see-spend")}</button>
  </div>
{/if}
{#if undone > 0}
  <div class="alarm">
    <p>{t("attention-undone", { n: undone })}</p>
    <button class="btn" onclick={() => (app.tab = "tasks")}>{t("attention-undone-see")}</button>
  </div>
{/if}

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
  .alarm {
    display: flex; flex-wrap: wrap; align-items: center; gap: 0.5rem 0.9rem; justify-content: space-between;
    background: var(--spike-soft); border-left: 3px solid var(--spike); border-radius: 6px; padding: 0.6rem 0.9rem;
  }
  .alarm p { margin: 0; flex: 1 1 14rem; overflow-wrap: anywhere; }
  .attention { display: grid; gap: 0.5rem; }
  .scale { display: grid; grid-template-columns: repeat(4, 1fr); position: relative; }
  .scale::before, .scale::after {
    content: ""; position: absolute; top: 0.4375rem; left: 12.5%; height: 2px; border-radius: 1px;
  }
  .scale::before { width: 75%; background: var(--line); }
  .scale::after { width: calc(25% * var(--at)); background: var(--stain); transition: width 0.2s; }
  .scale button { border: 0; background: none; padding: 0 0 0.2rem; display: grid; justify-items: center; gap: 0.35rem; color: var(--muted); font-size: var(--text-s); }
  i { position: relative; z-index: 1; width: 1rem; height: 1rem; border-radius: 50%; background: var(--fog); border: 2px solid var(--line); }
  .passed i { border-color: var(--stain); }
  .scale button[aria-checked="true"] { color: var(--ink); font-weight: 600; }
  .scale button[aria-checked="true"] i { background: var(--stain); }
</style>
