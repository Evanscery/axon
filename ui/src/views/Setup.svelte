<script lang="ts">
  import { onMount } from "svelte";
  import { app, apply, attempt, setup } from "../lib/app.svelte";
  import { openLink, rpc } from "../lib/host";
  import { languages, locale, t, maybe } from "../lib/i18n.svelte";
  import OnDevice from "./OnDevice.svelte";
  import ProblemNote from "./ProblemNote.svelte";
  import { check, troubleText, type Checked } from "../lib/trouble";

  interface Preset {
    id: string;
    label: string;
    keys: string;
    main: string;
  }

  let { embedded = false, done = () => {} }: { embedded?: boolean; done?: () => void } = $props();

  let presets = $state<Preset[]>([]);
  let provider = $state("deepseek");
  let key = $state("");
  let address = $state("");
  let model = $state("");
  let busy = $state(false);
  /** The service did not answer the test: why, until the user changes something or goes on. */
  let failed = $state<Checked | null>(null);

  const chosen = $derived(presets.find((p) => p.id === provider));
  const own = $derived(provider === "own");
  const device = $derived(provider === "device");
  /** The model inside the app, for `device`. */
  let local = $state("");
  const complete = $derived(
    device ? local !== "" : own ? address.trim() !== "" && model.trim() !== "" : key.trim() !== "",
  );

  onMount(async () => {
    presets = (await attempt(() => rpc<Preset[]>("presets"))) ?? [];
  });

  async function language(code: string) {
    await attempt(() => apply([{ id: "kernel", path: ["locale"], value: code }]));
  }

  function finish() {
    app.welcoming = false;
    app.error = null;
    done();
  }

  async function start(e: SubmitEvent) {
    e.preventDefault();
    busy = true;
    const params = device
      ? { provider, main: local }
      : own
        ? { provider, base_url: address.trim(), main: model.trim(), api_key: key }
        : { provider, api_key: key };
    failed = null;
    app.error = null;
    if (!embedded) app.welcoming = true;
    await attempt(async () => {
      await setup(params);
      key = "";
      // The model on this device may still be downloading: nothing to test yet, and its
      // progress shows in the settings.
      if (device) return finish();
      // One word from the model: a wrong key or address shows here, not in the first chat.
      const answer = await check().catch((e) => ({ ok: false, provider, model: "", detail: e?.message ?? String(e) }) as Checked);
      if (answer.ok) finish();
      else failed = answer;
    });
    if (!failed) app.welcoming = false;
    busy = false;
  }
</script>

<div class:page={!embedded}>
  <form class="stack" onsubmit={start}>
    {#if !embedded}
      <header class="stack">
        <div class="row langs">
          {#each languages as [code, name]}
            <button type="button" class="btn quiet" class:on={locale() === code} onclick={() => language(code)}>{name}</button>
          {/each}
        </div>
        <h1>{t("setup-title")}</h1>
        <p class="muted">{t("setup-lead")}</p>
      </header>
      {#if app.error}<div class="problem" role="alert"><ProblemNote problem={app.error} /></div>{/if}
    {/if}

    <fieldset>
      <legend>{t("setup-service")}</legend>
      <div class="choices">
        {#each presets as p}
          <label class:on={provider === p.id}>
            <input type="radio" name="provider" value={p.id} bind:group={provider} />
            <span>{p.label || t(p.id === "device" ? "setup-device" : "setup-own")}</span>
            <small title={p.main}>{p.id === "own" ? t("setup-own-note") : p.id === "device" ? t("setup-device-note") : (maybe(`setup-preset-${p.id}`) ?? p.main)}</small>
          </label>
        {/each}
      </div>
    </fieldset>

    {#if device}
      <div class="field">
        <span>{t("setup-device-model")}</span>
        <OnDevice pick bind:chosen={local} />
        <small>{t("setup-device-hint")}</small>
      </div>
    {/if}
    {#if own}
      <label class="field">
        <span>{t("setup-address")}</span>
        <input type="url" bind:value={address} autocomplete="off" spellcheck="false" placeholder="http://127.0.0.1:11434/v1" />
        <small>{t("setup-address-note")}</small>
      </label>
      <label class="field">
        <span>{t("setup-model")}</span>
        <input type="text" bind:value={model} placeholder="qwen3.5:4b" autocomplete="off" spellcheck="false" />
      </label>
    {/if}
    {#if !device}
    <label class="field">
      <span>{own ? t("setup-key-optional") : t("setup-key")}</span>
      <input type="password" bind:value={key} autocomplete="off" />
      <small>
        {t("setup-key-note")}
        {#if chosen?.keys}<a href={chosen.keys} onclick={(e) => (e.preventDefault(), openLink(chosen.keys))}>{t("setup-key-get", { service: chosen.label })}</a>{/if}
      </small>
    </label>
    {/if}

    {#if failed}
      <div class="problem" role="alert">
        <p>{t("check-failed")} {troubleText(failed.trouble)}</p>
        {#if failed.detail}<details><summary>{t("details")}</summary><p class="small">{failed.detail}</p></details>{/if}
        <p class="small">{t("check-fix")}</p>
        <button type="button" class="btn quiet" onclick={() => { failed = null; finish(); }}>{t("check-anyway")}</button>
      </div>
    {/if}
    <div><button class="btn primary" disabled={!complete || busy}>{busy ? t("check-busy") : embedded ? t("save") : t("setup-start")}</button></div>
  </form>
</div>

<style>
  .page { height: 100%; overflow-y: auto; padding: clamp(1.5rem, 8vh, 5rem) 1.25rem 3rem; }
  .page form { width: min(100%, 30rem); margin-inline: auto; gap: 1.4rem; }
  .langs { gap: 0; margin-inline: -0.5rem; }
  .langs .on { color: var(--ink); font-weight: 600; }
  .problem p { margin: 0 0 0.3rem; }
  .problem summary { cursor: pointer; font-size: var(--text-s); }
  .problem { background: var(--spike-soft); border-left: 3px solid var(--spike); border-radius: 6px; padding: 0.6rem 0.9rem; overflow-wrap: anywhere; }
  fieldset { border: 0; margin: 0; padding: 0; min-width: 0; }
  legend { padding: 0; font-size: var(--text-s); font-weight: 600; margin-bottom: 0.4rem; }
  .choices { display: grid; grid-template-columns: repeat(auto-fill, minmax(9.5rem, 1fr)); gap: 0.5rem; }
  .choices label {
    display: grid; gap: 0.1rem; border: 1px solid var(--line); border-radius: 8px; background: var(--paper);
    padding: 0.55rem 0.7rem; cursor: pointer; position: relative;
  }
  .choices label.on { border-color: var(--stain); box-shadow: inset 0 0 0 1px var(--stain); }
  .choices input { position: absolute; opacity: 0; inset: 0; cursor: pointer; }
  .choices label:has(:focus-visible) { outline: 2px solid var(--stain); outline-offset: 2px; }
  .choices span { font-weight: 600; }
  .choices small { color: var(--muted); font-size: var(--text-s); overflow-wrap: anywhere; }
</style>
