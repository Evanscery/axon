<script lang="ts">
  import { serviceName } from "../lib/names";
  // What the model calls used and cost: today and this month, model by model, against the
  // day's budget of the attention level in force (models.spend, wake.level).
  import { onMount } from "svelte";
  import { call, onEvent } from "../lib/host";
  import { locale, t } from "../lib/i18n.svelte";

  interface Usage { input: number; output: number; cached: number }
  interface Line { provider: string; model: string; calls: number; usage: Usage; usd: number; priced: boolean }
  interface Report { calls: number; usage: Usage; usd: number; by: Line[] }
  interface Level { level: string; spent_today: number; thresholds: { daily_tokens: number } }

  let today = $state<Report | null>(null);
  let month = $state<Report | null>(null);
  let level = $state<Level | null>(null);

  const tokens = (u: Usage) => u.input + u.output;
  const count = (n: number) => new Intl.NumberFormat(locale(), { notation: "compact", maximumFractionDigits: 1 }).format(n);
  const usd = (n: number) =>
    new Intl.NumberFormat(locale(), { style: "currency", currency: "USD", maximumFractionDigits: n < 1 ? 3 : 2 }).format(n);
  /** Money only where every model had a price; otherwise it would say too little. */
  const cost = (r: Report) => (r.by.every((l) => l.priced) ? usd(r.usd) : r.usd > 0 ? `≥ ${usd(r.usd)}` : null);
  const over = $derived(level ? level.spent_today >= level.thresholds.daily_tokens : false);

  async function load() {
    const now = new Date();
    const day = new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime();
    const first = new Date(now.getFullYear(), now.getMonth(), 1).getTime();
    [today, month, level] = await Promise.all([
      call<Report>("models.spend", { since: day }).catch(() => null),
      call<Report>("models.spend", { since: first }).catch(() => null),
      call<Level>("wake.level").catch(() => null),
    ]);
  }

  onMount(() => {
    void load();
    let timer: ReturnType<typeof setTimeout> | undefined;
    const off = onEvent((e) => {
      if (e.topic !== "models.spent") return;
      clearTimeout(timer);
      timer = setTimeout(load, 2000);
    });
    return () => (off(), clearTimeout(timer));
  });
</script>

{#if today && month}
  <div class="sheet stack">
    <div class="totals">
      <div>
        <p class="small muted">{t("spend-today")}</p>
        <p class="big">{t("spend-tokens", { n: count(tokens(today.usage)) })}</p>
        {#if cost(today)}<p class="small">{cost(today)}</p>{/if}
      </div>
      <div>
        <p class="small muted">{t("spend-month")}</p>
        <p class="big">{t("spend-tokens", { n: count(tokens(month.usage)) })}</p>
        {#if cost(month)}<p class="small">{cost(month)}</p>{/if}
      </div>
    </div>
    {#if level}
      <div class="budget" class:over>
        <meter min="0" max={level.thresholds.daily_tokens} value={Math.min(level.spent_today, level.thresholds.daily_tokens)}></meter>
        <p class="small">
          {t("spend-budget", { used: count(level.spent_today), budget: count(level.thresholds.daily_tokens), level: t(`level-${level.level}`) })}
          {#if over}<strong>{t("spend-over")}</strong>{/if}
        </p>
      </div>
    {/if}
    {#if month.by.length}
      <table>
        <thead><tr><th>{t("spend-model")}</th><th>{t("spend-today")}</th><th>{t("spend-month")}</th></tr></thead>
        <tbody>
          {#each month.by as line (line.provider + "/" + line.model)}
            {@const d = today.by.find((x) => x.provider === line.provider && x.model === line.model)}
            <tr>
              <td><span class="model">{line.model}</span> <span class="small muted">{serviceName(line.provider)}</span></td>
              <td>{d ? count(tokens(d.usage)) : "0"}</td>
              <td>{count(tokens(line.usage))}{#if line.priced} · {usd(line.usd)}{/if}</td>
            </tr>
          {/each}
        </tbody>
      </table>
      {#if month.by.some((l) => !l.priced)}<p class="small muted">{t("spend-no-price")}</p>{/if}
    {:else}
      <p class="small muted">{t("spend-none")}</p>
    {/if}
  </div>
{/if}

<style>
  .totals { display: grid; grid-template-columns: repeat(auto-fit, minmax(9rem, 1fr)); gap: 0.8rem; }
  .totals p { margin: 0; }
  .big { font-size: 1.35rem; font-weight: 600; font-variant-numeric: tabular-nums; }
  .budget { display: grid; gap: 0.3rem; }
  .budget p { margin: 0; }
  meter { width: 100%; height: 0.5rem; }
  .over strong { color: var(--spike); font-weight: 600; margin-inline-start: 0.3rem; }
  table { width: 100%; border-collapse: collapse; font-size: var(--text-s); font-variant-numeric: tabular-nums; }
  th { text-align: start; color: var(--muted); font-weight: 500; }
  th, td { padding: 0.3rem 0.4rem 0.3rem 0; border-bottom: 1px solid var(--line); vertical-align: top; }
  td:not(:first-child), th:not(:first-child) { text-align: end; white-space: nowrap; }
  .model { overflow-wrap: anywhere; }
</style>
