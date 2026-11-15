<script lang="ts">
  import { app, apply, attempt, plugin, setAdvanced } from "../lib/app.svelte";
  import { languages, locale, t } from "../lib/i18n.svelte";
  import Setup from "./Setup.svelte";
  import MailAccounts from "./MailAccounts.svelte";
  import Memory from "./Memory.svelte";
  import SchemaForm from "./SchemaForm.svelte";

  const modes = ["cloud", "self-hosted", "on-device"] as const;

  let changing = $state(false);
  const models = $derived(plugin("models"));
  const service = $derived(models?.config?.models?.chat);
  const context = $derived(plugin("context"));
  const wake = $derived(plugin("wake"));
  /** Plugins the privacy mode keeps from running. */
  const held = $derived((app.host?.plugins ?? []).filter((p) => p.state === "refused" && p.why === "privacy"));

  const set = (id: string, path: string[], value: unknown) => attempt(() => apply([{ id, path, value }]));
</script>

<div class="view">
  <h1>{t("settings-title")}</h1>

  <section class="group">
    <h2>{t("settings-language")}</h2>
    <div class="row">
      {#each languages as [code, name]}
        <button class="btn" class:chosen={locale() === code} aria-pressed={locale() === code} onclick={() => set("kernel", ["locale"], code)}>{name}</button>
      {/each}
    </div>
  </section>

  <section class="group">
    <h2>{t("settings-assistant")}</h2>
    <div class="sheet">
      <label class="field">
        <span>{t("settings-name")}</span>
        <input type="text" value={context?.config?.name ?? "Axon"} onchange={(e) => set("context", ["name"], e.currentTarget.value)} />
      </label>
      <label class="field">
        <span>{t("settings-instructions")}</span>
        <textarea value={context?.config?.instructions ?? ""} onchange={(e) => set("context", ["instructions"], e.currentTarget.value)}></textarea>
        <small>{t("settings-instructions-note")}</small>
      </label>
      <label class="field">
        <span>{t("settings-focus")}</span>
        <textarea value={wake?.config?.focus ?? ""} onchange={(e) => set("wake", ["focus"], e.currentTarget.value)}></textarea>
        <small>{t("settings-focus-note")}</small>
      </label>
    </div>
  </section>

  <section class="group">
    <h2>{t("settings-mail")}</h2>
    <MailAccounts />
  </section>

  <section class="group">
    <h2>{t("settings-memory")}</h2>
    <Memory />
  </section>

  <section class="group">
    <h2>{t("settings-service")}</h2>
    <div class="sheet">
      {#if changing}
        <Setup embedded done={() => (changing = false)} />
        <div><button class="btn quiet" onclick={() => (changing = false)}>{t("cancel")}</button></div>
      {:else}
        <div class="spread">
          <p>{service?.provider}<span class="muted"> {service?.model}</span></p>
          <button class="btn" onclick={() => (changing = true)}>{t("settings-change")}</button>
        </div>
      {/if}
    </div>
  </section>

  <section class="group">
    <h2>{t("settings-privacy")}</h2>
    <div class="sheet modes">
      {#each modes as mode}
        <label>
          <input type="radio" name="privacy" checked={app.host?.privacy === mode} onchange={() => set("kernel", ["privacy"], mode)} />
          <span><strong>{t(`privacy-${mode}`)}</strong><small>{t(`privacy-${mode}-note`)}</small></span>
        </label>
      {/each}
      {#if held.length}
        <p class="small held">{t("privacy-held", { names: held.map((p) => p.id).join(", ") })}</p>
      {/if}
    </div>
  </section>

  <section class="group">
    <label class="advanced">
      <input type="checkbox" checked={app.advanced} onchange={(e) => setAdvanced(e.currentTarget.checked)} />
      <span><strong>{t("settings-advanced")}</strong><small>{t("settings-advanced-note")}</small></span>
    </label>
    {#if app.advanced}
      {#each app.host?.plugins ?? [] as p (p.id)}
        <details>
          <summary>
            <span>{p.id}</span>
            <span class="small" class:bad={p.state !== "started"}>{t(`plugin-${p.state}`)}</span>
          </summary>
          <div class="inner stack">
            {#if p.state === "failed" || p.state === "refused"}<p class="small held">{p.error ?? p.detail}</p>{/if}
            <label class="advanced">
              <input type="checkbox" checked={p.state !== "disabled"}
                onchange={(e) => attempt(() => apply([{ id: p.id, disabled: e.currentTarget.checked ? null : true }]))} />
              <span><strong>{t("settings-enabled")}</strong></span>
            </label>
            <SchemaForm plugin={p} />
          </div>
        </details>
      {/each}
    {/if}
  </section>
</div>

<style>
  .view { width: min(100% - 2.5rem, var(--column)); margin: 0 auto; padding: 2rem 0 5rem; display: grid; gap: 2rem; align-content: start; }
  .chosen { border-color: var(--stain); color: var(--stain); font-weight: 600; }
  .modes label, .advanced { display: grid; grid-template-columns: auto 1fr; gap: 0.7rem; align-items: start; cursor: pointer; }
  .modes input, .advanced input { margin-top: 0.35rem; accent-color: var(--stain); }
  .modes span, .advanced span { display: grid; }
  .modes small, .advanced small { color: var(--muted); font-size: var(--text-s); }
  .held { color: var(--spike); overflow-wrap: anywhere; }
  details { border-top: 1px solid var(--line); }
  details:last-child { border-bottom: 1px solid var(--line); }
  summary { display: flex; justify-content: space-between; gap: 1rem; padding: 0.7rem 0; cursor: pointer; font-weight: 600; }
  summary .small { font-weight: 400; color: var(--muted); }
  summary .bad { color: var(--spike); }
  .inner { padding: 0.3rem 0 1.4rem; }
</style>
