<script lang="ts">
  // Whether the chat model answers: its last failure, and a button to ask it now.
  import { onMount } from "svelte";
  import { attempt } from "../lib/app.svelte";
  import { onEvent } from "../lib/host";
  import { t, time } from "../lib/i18n.svelte";
  import { check, failing, troubleText, type Checked, type Failing } from "../lib/trouble";

  let { provider }: { provider?: string } = $props();

  let bad = $state<Failing | undefined>();
  let result = $state<Checked | null>(null);
  let busy = $state(false);

  const look = async () => { bad = (await failing()).find((f) => f.provider === provider); };
  onMount(() => {
    void look();
    return onEvent((e) => { if (e.topic === "models.health_changed") void look(); });
  });

  async function test() {
    busy = true;
    result = (await attempt(() => check())) ?? null;
    busy = false;
    await look();
  }
</script>

<div class="check">
  {#if result?.ok}
    <p class="small ok">{t("check-ok")}</p>
  {:else if result || bad}
    {@const why = result ?? bad}
    <div class="small bad">
      <p>{troubleText(why?.trouble)}{#if !result && bad}<span class="muted"> · {time(bad.ts)}</span>{/if}</p>
      {#if why?.detail}<details><summary>{t("details")}</summary><pre>{why.detail}</pre></details>{/if}
    </div>
  {/if}
  <div><button class="btn quiet" disabled={busy} onclick={test}>{busy ? t("check-busy") : t("check-test")}</button></div>
</div>

<style>
  .check { display: grid; gap: 0.3rem; }
  .ok { color: var(--stain); }
  .bad { color: var(--spike); }
  .bad p { margin: 0; }
  pre { white-space: pre-wrap; overflow-wrap: anywhere; margin: 0.2rem 0 0; font: inherit; color: var(--muted); }
  summary { cursor: pointer; color: var(--muted); }
</style>
