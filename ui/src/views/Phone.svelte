<script lang="ts">
  import Confirm from "./Confirm.svelte";
  // The phone line and the voice that speaks on it: what most people set, on one sheet.
  // Everything else of both plugins is under Advanced settings.
  import { onMount } from "svelte";
  import ProblemNote from "./ProblemNote.svelte";
  import { reported } from "../lib/problem";
  import { apply, attempt, plugin, type Change, type SecretChange } from "../lib/app.svelte";
  import { call, onEvent, openLink } from "../lib/host";
  import { languages, t } from "../lib/i18n.svelte";

  interface Line { state: string; address: string; error?: string; voice: boolean; voice_error?: string }

  const sip = $derived(plugin("sip"));
  const voice = $derived(plugin("voice"));
  const on = $derived(!!sip?.config?.server && !!sip?.config?.user);

  let line = $state<Line | null>(null);
  let editing = $state(false);
  let form = $state(blank());

  function blank() {
    return {
      server: "", user: "", password: "", language: "", answer: true, confirm: true,
      listen_key: "", speak_key: "", voice: "", on_behalf_of: "", announce: true, instructions: "",
    };
  }

  function edit() {
    const s = sip?.config ?? {}, v = voice?.config ?? {};
    form = {
      ...blank(),
      server: s.server ?? "", user: s.user ?? "", language: s.language ?? "", answer: s.answer ?? true, confirm: s.confirm ?? true,
      voice: v.voice ?? "", on_behalf_of: v.on_behalf_of ?? "", announce: v.announce ?? true, instructions: v.instructions ?? "",
    };
    editing = true;
  }

  const look = async () => { line = (await call<Line[]>("call.lines").catch(() => []))[0] ?? null; };
  onMount(() => {
    void look();
    return onEvent((e) => { if (e.topic === "call.line") line = e.payload; });
  });

  const stored = (p: typeof sip, field: string) => !!p?.secrets.includes(field);
  const hint = (p: typeof sip, field: string) => t(stored(p, field) ? "settings-secret-set" : "settings-secret-unset");

  async function save(e: SubmitEvent) {
    e.preventDefault();
    const changes: Change[] = (["server", "user", "language", "answer", "confirm"] as const).map((k) => ({
      id: "sip", path: [k], value: typeof form[k] === "string" ? (form[k] as string).trim() : form[k],
    }));
    const secrets: SecretChange[] = [];
    if (form.password) secrets.push({ id: "sip", field: "password", value: form.password });
    if (voice) {
      for (const k of ["voice", "on_behalf_of", "announce", "instructions"] as const) {
        changes.push({ id: "voice", path: [k], value: typeof form[k] === "string" ? (form[k] as string).trim() : form[k] });
      }
      if (form.listen_key) secrets.push({ id: "voice", field: "listen_key", value: form.listen_key });
      if (form.speak_key) secrets.push({ id: "voice", field: "speak_key", value: form.speak_key });
    }
    const ok = await attempt(async () => (await apply(changes, secrets), true));
    if (!ok) return;
    editing = false;
    await look();
  }

  let removing = $state(false);
  async function remove() {
    await attempt(() => apply(
      [{ id: "sip", path: ["server"], value: "" }, { id: "sip", path: ["user"], value: "" }],
      [{ id: "sip", field: "password", value: "" }],
    ));
    editing = false;
    await look();
  }

  const services: [string, string][] = [["Soniox", "https://soniox.com"], ["Fish Audio", "https://fish.audio"]];
</script>

{#snippet keyLink(i: number)}
  <a href={services[i][1]} onclick={(e) => (e.preventDefault(), openLink(services[i][1]))}>{t("setup-key-get", { service: services[i][0] })}</a>
{/snippet}

<div class="sheet">
  {#if !editing}
    {#if on}
      <div class="spread">
        <div>
          <p>{line?.address || `${sip?.config?.user}@${sip?.config?.server}`}</p>
          {#if line}
            <p class="small" class:bad={line.state !== "online" && line.state !== "connecting"}>
              {t(`calls-line-${line.state}`)}
            </p>
            {#if line.error}<ProblemNote problem={reported(line.error, `calls-line-${line.state}`)} />{/if}
            {#if line.voice}
              <p class="small muted">{t("phone-voice-ready")}</p>
            {:else}
              <ProblemNote problem={reported(line.voice_error, "calls-voice-none")} />
            {/if}
          {/if}
        </div>
        <button class="btn" onclick={edit}>{t("settings-change")}</button>
      </div>
    {:else}
      <p class="muted">{t("phone-lead")}</p>
      <div><button class="btn" onclick={edit}>{t("phone-add")}</button></div>
    {/if}
  {:else}
    <form class="stack" onsubmit={save}>
      <h3>{t("phone-line")}</h3>
      <div class="pair">
        <label class="field">
          <span>{t("phone-server")}</span>
          <input type="text" bind:value={form.server} required placeholder="sip.example.net" autocomplete="off" spellcheck="false" />
        </label>
        <label class="field">
          <span>{t("phone-user")}</span>
          <input type="text" bind:value={form.user} required autocomplete="off" spellcheck="false" />
        </label>
      </div>
      <label class="field">
        <span>{t("phone-password")}</span>
        <input type="password" bind:value={form.password} required={!stored(sip, "password")} placeholder={hint(sip, "password")} autocomplete="off" />
        <small>{t("setup-key-note")}</small>
      </label>
      <label class="field">
        <span>{t("phone-language")}</span>
        <select bind:value={form.language}>
          <option value="">{t("phone-language-app")}</option>
          {#each languages as [code, name]}<option value={code}>{name}</option>{/each}
        </select>
      </label>
      <label class="check">
        <input type="checkbox" bind:checked={form.confirm} />
        <span><strong>{t("phone-confirm")}</strong><small>{t("phone-confirm-note")}</small></span>
      </label>
      <label class="check">
        <input type="checkbox" bind:checked={form.answer} />
        <span><strong>{t("phone-answer")}</strong><small>{t("phone-answer-note")}</small></span>
      </label>

      {#if voice}
        <h3>{t("phone-voice")}</h3>
        <p class="small muted">{t("phone-voice-note")}</p>
        <div class="pair">
          <label class="field">
            <span>{t("phone-listen-key")}</span>
            <input type="password" bind:value={form.listen_key} required={!stored(voice, "listen_key")} placeholder={hint(voice, "listen_key")} autocomplete="off" />
            <small>{@render keyLink(0)}</small>
          </label>
          <label class="field">
            <span>{t("phone-speak-key")}</span>
            <input type="password" bind:value={form.speak_key} required={!stored(voice, "speak_key")} placeholder={hint(voice, "speak_key")} autocomplete="off" />
            <small>{@render keyLink(1)}</small>
          </label>
        </div>
        <div class="pair">
          <label class="field">
            <span>{t("phone-name")}</span>
            <input type="text" bind:value={form.on_behalf_of} />
            <small>{t("phone-name-note")}</small>
          </label>
          <label class="field">
            <span>{t("phone-voice-id")}</span>
            <input type="text" bind:value={form.voice} autocomplete="off" spellcheck="false" />
            <small>{t("phone-voice-id-note")}</small>
          </label>
        </div>
        <label class="check">
          <input type="checkbox" bind:checked={form.announce} />
          <span><strong>{t("phone-announce")}</strong><small>{t("phone-announce-note")}</small></span>
        </label>
        <label class="field">
          <span>{t("phone-instructions")}</span>
          <textarea bind:value={form.instructions}></textarea>
        </label>
      {/if}

      <div class="row">
        <button class="btn primary">{t("save")}</button>
        <button type="button" class="btn quiet" onclick={() => (editing = false)}>{t("cancel")}</button>
        {#if on}<button type="button" class="btn quiet danger end" onclick={() => (removing = true)}>{t("phone-remove")}</button>{/if}
      </div>
      {#if removing}
        <Confirm text={t("phone-remove-ask")} yes={t("phone-remove")} onyes={() => { removing = false; void remove(); }} onno={() => (removing = false)} />
      {/if}
    </form>
  {/if}
</div>

<style>
  .spread { align-items: center; }
  .spread p { overflow-wrap: anywhere; }
  .bad { color: var(--spike); }
  .pair { display: grid; grid-template-columns: 1fr 1fr; gap: 0.8rem; align-items: start; }
  .check { display: grid; grid-template-columns: auto 1fr; gap: 0.7rem; align-items: start; cursor: pointer; }
  .check input { margin-top: 0.35rem; accent-color: var(--stain); }
  .check span { display: grid; }
  .check small { color: var(--muted); font-size: var(--text-s); }
  h3:not(:first-child) { margin-top: 0.6rem; padding-top: 1rem; border-top: 1px solid var(--line); }
  .end { margin-inline-start: auto; }
  @media (max-width: 30rem) { .pair { grid-template-columns: 1fr; } }
</style>
