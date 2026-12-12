<script lang="ts">
  import { serviceName } from "../lib/names";
  import ProblemNote from "./ProblemNote.svelte";
  import { reported } from "../lib/problem";
  import { onMount, tick } from "svelte";
  import { app, apply, attempt, plugin, setAdvanced } from "../lib/app.svelte";
  import { call, onDevice, shell } from "../lib/host";
  import { languages, locale, maybe, t } from "../lib/i18n.svelte";
  import Setup from "./Setup.svelte";
  import MailAccounts from "./MailAccounts.svelte";
  import McpServers from "./McpServers.svelte";
  import Scripts from "./Scripts.svelte";
  import Externals from "./Externals.svelte";
  import Sync from "./Sync.svelte";
  import Memory from "./Memory.svelte";
  import Skills from "./Skills.svelte";
  import Evolution from "./Evolution.svelte";
  import Phone from "./Phone.svelte";
  import Push from "./Push.svelte";
  import SchemaForm from "./SchemaForm.svelte";
  import OnDevice from "./OnDevice.svelte";
  import ModelCheck from "./ModelCheck.svelte";
  import Spend from "./Spend.svelte";

  const modes = ["cloud", "self-hosted", "on-device"] as const;

  let changing = $state(false);
  const models = $derived(plugin("models"));
  const service = $derived(models?.config?.models?.chat);
  const context = $derived(plugin("context"));
  const wake = $derived(plugin("wake"));
  /** Plugins the privacy mode keeps from running. */
  const held = $derived((app.host?.plugins ?? []).filter((p) => p.state === "refused" && p.why === "privacy"));

  const set = (id: string, path: string[], value: unknown) => attempt(() => apply([{ id, path, value }]));

  // Privacy: what a mode lets run is decided by how far each part sends data.
  const reach = ["none", "service", "user-endpoint", "third-party"];
  const limit: Record<string, number> = { cloud: 3, "self-hosted": 2, "on-device": 1 };
  const part = (p: { id: string; name: string }) => maybe(`part-${p.name}`) ?? p.id;
  const and = (names: string[]) => new Intl.ListFormat(locale(), { type: "conjunction" }).format(names);
  /** Whether this build can run a model on the device. */
  let engine = $state<boolean | null>(null);
  onMount(async () => {
    if (plugin("local")?.state !== "started") return void (engine = false);
    const list = await call<{ runnable: boolean }[]>("local.models").catch(() => []);
    engine = list.length > 0 && list[0].runnable;
  });
  /** A stricter mode waiting for the user's word, with what it would stop. */
  let asking = $state<{ mode: string; stops: string[]; mute: boolean } | null>(null);
  function choose(mode: string) {
    const stops = (app.host?.plugins ?? []).filter(
      (p) => p.state === "started" && p.egress && reach.indexOf(p.egress) > limit[mode],
    );
    // Without a model it may use, the assistant cannot answer at all.
    const mute = stops.some((p) => p.id === "models") || (mode === "on-device" && service?.provider === "device" && !engine);
    if (stops.length || mute) asking = { mode, stops: stops.filter((p) => p.id !== "models").map(part), mute };
    else void set("kernel", ["privacy"], mode);
  }
  async function switchMode() {
    if (!asking) return;
    const mode = asking.mode;
    asking = null;
    await set("kernel", ["privacy"], mode);
  }

  /**
   * What depends on the device. `autostart`: the desktop app starts with the system.
   * `background`: Android lets the app work while the phone sleeps. `alarms`: scheduled
   * tasks wake the phone on the minute.
   */
  let device = $state<{ autostart?: boolean; background?: boolean; alarms?: boolean }>({});
  const look = async () => { device = (await shell("shell_state")) ?? {}; };
  onMount(() => {
    look();
    // The answer to the system's battery question arrives while the app is hidden.
    const back = () => { if (!document.hidden) look(); };
    document.addEventListener("visibilitychange", back);
    return () => document.removeEventListener("visibilitychange", back);
  });
  async function startWithSystem(on: boolean) {
    await attempt(() => shell("set_autostart", { on }));
    await look();
  }

  /** The sections on screen, for the index at the top; which ones depends on the
   *  plugins, the device and the language, so it is read back from the page. */
  let page = $state<HTMLElement>();
  let sections = $state<{ id: string; name: string }[]>([]);
  $effect(() => {
    void [app.host, app.advanced, locale(), device];
    tick().then(() => {
      sections = [...(page?.querySelectorAll<HTMLElement>("section.group[id]") ?? [])].map((s) => ({
        id: s.id,
        name: s.querySelector("h2")?.textContent ?? "",
      }));
    });
  });
  const go = (id: string) => document.getElementById(id)?.scrollIntoView({ behavior: "smooth", block: "start" });
  // Another page asked for a section: bring it into view once it is drawn.
  $effect(() => {
    const want = app.section;
    if (!want || !sections.length) return;
    app.section = null;
    tick().then(() => go(`settings-${want}`));
  });

  /** The end of the app's log, for telling what went wrong on a device. */
  let log = $state<string | null>(null);
  const readLog = async () => { log = (await shell<string>("log_tail")) ?? ""; };
</script>

<div class="view" bind:this={page}>
  <h1>{t("settings-title")}</h1>

  {#if sections.length > 1}
    <nav class="jump" aria-label={t("settings-sections")}>
      {#each sections as s (s.id)}
        <button class="btn quiet" onclick={() => go(s.id)}>{s.name}</button>
      {/each}
    </nav>
  {/if}

  <section class="group" id="settings-language">
    <h2>{t("settings-language")}</h2>
    <div class="row">
      {#each languages as [code, name]}
        <button class="btn" class:chosen={locale() === code} aria-pressed={locale() === code} onclick={() => set("kernel", ["locale"], code)}>{name}</button>
      {/each}
    </div>
  </section>

  <section class="group" id="settings-assistant">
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

  {#if plugin("models")?.state === "started"}
    <section class="group" id="settings-spend">
      <h2>{t("settings-spend")}</h2>
      <Spend />
    </section>
  {/if}

  <section class="group" id="settings-mail">
    <h2>{t("settings-mail")}</h2>
    <MailAccounts />
  </section>

  {#if plugin("sync")}
    <section class="group" id="settings-sync">
      <h2>{t("settings-sync")}</h2>
      <p class="small muted">{t("settings-sync-note")}</p>
      <Sync />
    </section>
  {/if}

  {#if plugin("ntfy") || plugin("telegram")}
    <section class="group" id="settings-push">
      <h2>{t("settings-push")}</h2>
      <p class="small muted">{t("settings-push-note")}</p>
      <Push />
    </section>
  {/if}

  {#if plugin("mcp")}
    <section class="group" id="settings-tools">
      <h2>{t("settings-tools")}</h2>
      <p class="small muted">{t("settings-tools-note")}</p>
      <McpServers />
    </section>
  {/if}

  {#if app.advanced && plugin("scripts")}
    <section class="group" id="settings-scripts">
      <h2>{t("settings-scripts")}</h2>
      <p class="small muted">{t("settings-scripts-note")}</p>
      <Scripts />
    </section>
  {/if}

  {#if app.advanced && plugin("external")}
    <section class="group" id="settings-externals">
      <h2>{t("settings-externals")}</h2>
      <p class="small muted">{t("settings-externals-note")}</p>
      <Externals />
    </section>
  {/if}

  <section class="group" id="settings-memory">
    <h2>{t("settings-memory")}</h2>
    <Memory />
  </section>

  {#if plugin("sip")?.state === "started" && app.host?.plugins.some((p) => p.name.startsWith("call-"))}
    <section class="group" id="settings-phone">
      <h2>{t("settings-phone")}</h2>
      <Phone />
    </section>
  {/if}

  {#if plugin("skills")?.state === "started"}
    <section class="group" id="settings-skills">
      <h2>{t("settings-skills")}</h2>
      <Skills />
    </section>
  {/if}

  {#if plugin("reflect")?.state === "started"}
    <section class="group" id="settings-evolution">
      <h2>{t("settings-evolution")}</h2>
      <Evolution />
    </section>
  {/if}

  <section class="group" id="settings-service">
    <h2>{t("settings-service")}</h2>
    <div class="sheet">
      {#if changing}
        <Setup embedded done={() => (changing = false)} />
        <div><button class="btn quiet" onclick={() => (changing = false)}>{t("cancel")}</button></div>
      {:else}
        <div class="spread">
          <p>{serviceName(service?.provider)}{" "}<span class="muted">{service?.model}</span></p>
          <button class="btn" onclick={() => (changing = true)}>{t("settings-change")}</button>
        </div>
        <ModelCheck provider={service?.provider} />
      {/if}
    </div>
  </section>

  {#if plugin("local")?.state === "started"}
    <section class="group" id="settings-device">
      <h2>{t("settings-device")}</h2>
      <p class="small muted">{t("settings-device-note")}</p>
      <OnDevice />
    </section>
  {/if}

  <section class="group" id="settings-privacy">
    <h2>{t("settings-privacy")}</h2>
    <div class="sheet modes">
      {#each modes as mode}
        {@const blocked = mode === "on-device" && engine === false && app.host?.privacy !== mode}
        <label class:off={blocked}>
          <input
            type="radio" name="privacy" disabled={blocked}
            checked={(asking?.mode ?? app.host?.privacy) === mode}
            onchange={() => choose(mode)}
          />
          <span>
            <strong>{t(`privacy-${mode}`)}</strong><small>{t(`privacy-${mode}-note`)}</small>
            {#if blocked}<small class="held">{t("privacy-no-engine")}</small>{/if}
          </span>
        </label>
      {/each}
      {#if asking}
        <div class="ask" role="alertdialog" aria-label={t(`privacy-${asking.mode}`)}>
          {#if asking.mute}<p><strong>{t("privacy-ask-mute")}</strong></p>{/if}
          {#if asking.stops.length}<p>{t("privacy-ask-stops", { names: and(asking.stops) })}</p>{/if}
          <div class="row">
            <button class="btn primary" onclick={switchMode}>{t("privacy-ask-switch", { mode: t(`privacy-${asking.mode}`) })}</button>
            <button class="btn quiet" onclick={() => (asking = null)}>{t("cancel")}</button>
          </div>
        </div>
      {/if}
      {#if held.length}
        <p class="small held">{t("privacy-held", { names: and(held.map(part)) })}</p>
      {/if}
    </div>
  </section>

  {#if device.autostart !== undefined}
    <section class="group">
      <label class="advanced">
        <input type="checkbox" checked={device.autostart} onchange={(e) => startWithSystem(e.currentTarget.checked)} />
        <span><strong>{t("settings-autostart")}</strong><small>{t("settings-autostart-note")}</small></span>
      </label>
    </section>
  {/if}

  {#if device.background !== undefined}
    <section class="group" id="settings-background">
      <h2>{t("settings-background")}</h2>
      {#if device.background}
        <p class="small muted">{t("settings-background-on")}</p>
      {:else}
        <p class="small held">{t("settings-background-off")}</p>
        <div class="row"><button class="btn" onclick={() => shell("ask_background")}>{t("settings-background-allow")}</button></div>
      {/if}
      {#if device.alarms === false}
        <p class="small held">{t("settings-alarms-off")}</p>
        <div class="row"><button class="btn" onclick={() => shell("ask_alarms")}>{t("settings-alarms-allow")}</button></div>
      {/if}
    </section>
  {/if}

  <section class="group">
    <label class="advanced">
      <input type="checkbox" checked={app.advanced} onchange={(e) => setAdvanced(e.currentTarget.checked)} />
      <span><strong>{t("settings-advanced")}</strong><small>{t("settings-advanced-note")}</small></span>
    </label>
    {#if app.advanced}
      {#each app.host?.plugins ?? [] as p (p.id)}
        <details data-part={p.id}>
          <summary>
            <span>{part(p)}</span>
            <span class="small" class:bad={p.state !== "started"}>{t(`plugin-${p.state}`)}</span>
          </summary>
          <div class="inner stack">
            {#if p.state === "failed" || p.state === "refused"}<div class="held"><ProblemNote problem={reported(p.error ?? p.detail, `plugin-${p.state}`)} /></div>{/if}
            <label class="advanced">
              <input type="checkbox" checked={p.state !== "disabled"}
                onchange={(e) => attempt(() => apply([{ id: p.id, disabled: e.currentTarget.checked ? null : true }]))} />
              <span><strong>{t("settings-enabled")}</strong></span>
            </label>
            <SchemaForm plugin={p} />
          </div>
        </details>
      {/each}
      {#if onDevice}
        <details ontoggle={(e) => { if (e.currentTarget.open) readLog(); }}>
          <summary><span>{t("settings-log")}</span></summary>
          <div class="inner stack">
            <p class="small muted">{t("settings-log-note")}</p>
            <pre class="log">{log || t("settings-log-empty")}</pre>
            <div class="row">
              <button class="btn" onclick={readLog}>{t("settings-log-refresh")}</button>
              <button class="btn" onclick={() => navigator.clipboard?.writeText(log ?? "")}>{t("settings-log-copy")}</button>
            </div>
          </div>
        </details>
      {/if}
    {/if}
  </section>
</div>

<style>
  .jump { display: flex; flex-wrap: wrap; gap: 0.1rem 0.2rem; margin: -0.4rem 0 0.4rem; }
  .jump .btn { padding: 0.15rem 0.5rem; font-size: 0.85rem; }
  section.group[id] { scroll-margin-top: 1rem; }
  .view { width: min(100% - 2.5rem, var(--column)); margin: 0 auto; padding: 2rem 0 5rem; display: grid; gap: 2rem; align-content: start; }
  .chosen { border-color: var(--stain); color: var(--stain); font-weight: 600; }
  .modes label, .advanced { display: grid; grid-template-columns: auto 1fr; gap: 0.7rem; align-items: start; cursor: pointer; }
  .modes input, .advanced input { margin-top: 0.35rem; accent-color: var(--stain); }
  .modes span, .advanced span { display: grid; }
  .modes small, .advanced small { color: var(--muted); font-size: var(--text-s); }
  .held, .modes small.held { color: var(--spike); overflow-wrap: anywhere; }
  .modes label.off { cursor: default; }
  .modes label.off strong { color: var(--muted); }
  .ask { display: grid; gap: 0.5rem; background: var(--spike-soft); border-left: 3px solid var(--spike); border-radius: 6px; padding: 0.7rem 0.9rem; }
  .ask p { margin: 0; }
  .log { margin: 0; max-height: 22rem; overflow: auto; padding: 0.7rem; border: 1px solid var(--line); border-radius: 6px; font-size: 0.72rem; line-height: 1.45; white-space: pre-wrap; overflow-wrap: anywhere; }
  details { border-top: 1px solid var(--line); }
  details:last-child { border-bottom: 1px solid var(--line); }
  summary { display: flex; justify-content: space-between; gap: 1rem; padding: 0.7rem 0; cursor: pointer; font-weight: 600; }
  summary .small { font-weight: 400; color: var(--muted); }
  summary .bad { color: var(--spike); }
  .inner { padding: 0.3rem 0 1.4rem; }
</style>
