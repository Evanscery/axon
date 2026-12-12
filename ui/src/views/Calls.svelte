<script lang="ts">
  import { onMount } from "svelte";
  import ProblemNote from "./ProblemNote.svelte";
  import { reported } from "../lib/problem";
  import { app, open, attempt } from "../lib/app.svelte";
  import { call, onEvent } from "../lib/host";
  import { languages, t, time } from "../lib/i18n.svelte";

  type State = "waiting" | "dialing" | "ringing" | "talking" | "ended";
  interface Call {
    id: string; direction: "in" | "out"; peer: string; peer_name?: string; state: State; goal: string; language: string;
    created: number; started?: number; ended?: number; outcome?: string; error?: string; listening?: boolean; taken?: boolean;
  }
  /** This device's speaker and microphone; null where the app has none to offer. */
  interface Audio { available: boolean; error?: string }
  interface Said { who: "assistant" | "peer"; text: string; ts: number }
  interface Line { state: string; address: string; error?: string; voice: boolean; voice_error?: string }

  let calls = $state<Call[]>([]);
  let line = $state<Line | null>(null);
  let loaded = $state(false);
  let adding = $state(false);
  let form = $state({ number: "", goal: "", language: "" });
  /** What was said in the calls that were opened, and in the one under way. */
  let said = $state<Record<string, Said[]>>({});
  let audio = $state<Audio | null>(null);
  /** The user asked to hear this call: when the call stops being heard, ask why. */
  let wanted = "";

  const waiting = $derived(calls.filter((c) => c.state === "waiting"));
  const live = $derived(calls.find((c) => c.state === "dialing" || c.state === "ringing" || c.state === "talking"));
  const earlier = $derived(calls.filter((c) => c.state === "ended"));

  async function load() {
    const [list, lines] = await Promise.all([
      attempt(() => call<Call[]>("call.list", { limit: 50 })),
      attempt(() => call<Line[]>("call.lines")),
    ]);
    calls = list ?? [];
    line = lines?.[0] ?? null;
    audio = await call<Audio>("audio.state").catch(() => null);
    loaded = true;
  }

  async function read(id: string) {
    const record = await call<{ lines: Said[] }>("call.read", { call: id }).catch(() => null);
    if (record) said[id] = record.lines;
  }

  onMount(() => {
    void load();
    return onEvent((e) => {
      if (e.topic === "call.line") line = e.payload;
      if (e.topic !== "call.state") return;
      const changed: Call = e.payload;
      calls = [changed, ...calls.filter((c) => c.id !== changed.id)].sort((a, b) => b.created - a.created);
      if (changed.state === "ended" && changed.id in said) void read(changed.id);
      if (changed.id === wanted && !changed.listening) {
        wanted = "";
        void call<Audio>("audio.state").then((a) => (audio = a)).catch(() => {});
      }
    });
  });

  // The words of the call under way, as they are written down.
  $effect(() => {
    const id = live?.state === "talking" ? live.id : null;
    if (!id) return;
    void read(id);
    const timer = setInterval(() => read(id), 1500);
    return () => clearInterval(timer);
  });

  async function place(e: SubmitEvent) {
    e.preventDefault();
    const ok = await attempt(() => call("call.place", { number: form.number, goal: form.goal, language: form.language || undefined }));
    if (!ok) return;
    form = { number: "", goal: "", language: "" };
    adding = false;
  }

  const act = (capability: string, c: Call) => attempt(() => call(capability, { call: c.id }));

  function listen(c: Call, on: boolean) {
    wanted = on ? c.id : "";
    return attempt(() => call("call.listen", { call: c.id, on }));
  }

  function take(c: Call) {
    wanted = c.id;
    return act("call.take", c);
  }
  const who = (c: Call) => (c.peer_name ? `${c.peer_name} (${c.peer})` : c.peer);
  const heading = (c: Call) => t(c.direction === "out" ? "calls-to" : "calls-from", { peer: who(c) });

  function length(c: Call): string {
    if (!c.started || !c.ended) return "";
    const s = Math.max(0, Math.round((c.ended - c.started) / 1000));
    return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
  }

  /** What keeps a call from being made right now, if anything. */
  const blocked = $derived(
    !line || line.state === "off" ? reported(null, "calls-line-off")
      : line.state !== "online" ? reported(line.error, `calls-line-${line.state}`)
      : !line.voice ? reported(line.voice_error, "calls-voice-none")
      : null,
  );
</script>

{#snippet words(id: string)}
  {@const lines = said[id]}
  {#if lines?.length}
    <ol class="words">
      {#each lines as l}
        <li class={l.who}><span class="small muted">{t(`calls-who-${l.who}`)}</span><p>{l.text}</p></li>
      {/each}
    </ol>
  {:else if lines}
    <p class="small muted">{t("calls-nothing-said")}</p>
  {/if}
{/snippet}

<div class="view">
  <header class="spread">
    <h1>{t("calls-title")}</h1>
    {#if !adding}<button class="btn primary" onclick={() => (adding = true)}>{t("calls-new")}</button>{/if}
  </header>

  {#if loaded && blocked}
    <div class="held" role="status">
      <ProblemNote problem={blocked} />
      <button class="btn quiet" onclick={() => open("settings", "phone")}>{t("calls-settings")}</button>
    </div>
  {/if}

  {#if adding}
    <form class="sheet" onsubmit={place}>
      <div class="pair">
        <label class="field">
          <span>{t("calls-number")}</span>
          <input type="text" inputmode="tel" bind:value={form.number} required autocomplete="off" spellcheck="false" />
        </label>
        <label class="field">
          <span>{t("calls-language")}</span>
          <select bind:value={form.language}>
            <option value="">{t("calls-language-line")}</option>
            {#each languages as [code, name]}<option value={code}>{name}</option>{/each}
          </select>
        </label>
      </div>
      <label class="field">
        <span>{t("calls-goal")}</span>
        <textarea bind:value={form.goal} required placeholder={t("calls-goal-example")}></textarea>
        <small>{t("calls-goal-note")}</small>
      </label>
      <div class="row">
        <button class="btn primary" disabled={!!blocked || !!live}>{t("calls-place")}</button>
        <button type="button" class="btn quiet" onclick={() => (adding = false)}>{t("cancel")}</button>
      </div>
    </form>
  {/if}

  {#if live}
    <section class="live" aria-live="polite">
      <p class="small state"><i class="pulse" aria-hidden="true"></i>{t(live.taken ? "calls-state-taken" : `calls-state-${live.state}`)}</p>
      <h2>{heading(live)}</h2>
      {#if live.goal}<p class="goal">{live.goal}</p>{/if}
      {#if live.state === "talking"}
        {@render words(live.id)}
      {/if}
      <div class="row">
        {#if live.direction === "in" && live.state === "ringing"}
          <button class="btn primary" onclick={() => act("call.answer", live)}>{t("calls-answer")}</button>
          <button class="btn danger" onclick={() => act("call.hangup", live)}>{t("calls-decline")}</button>
        {:else}
          {#if live.state === "talking" && audio?.available && !live.taken}
            <button class="btn quiet" aria-pressed={!!live.listening} onclick={() => listen(live, !live.listening)}>
              {t(live.listening ? "calls-listen-stop" : "calls-listen")}
            </button>
            <button class="btn primary" onclick={() => take(live)}>{t("calls-take")}</button>
          {/if}
          <button class="btn danger" onclick={() => act("call.hangup", live)}>{t("calls-hangup")}</button>
        {/if}
      </div>
      {#if live.state === "talking" && live.listening && !live.taken}<p class="small muted">{t("calls-take-note")}</p>{/if}
      {#if live.state === "talking" && audio?.available && audio.error}<ProblemNote problem={reported(audio.error, "calls-audio-failed")} />{/if}
    </section>
  {/if}

  {#if waiting.length}
    <section class="group">
      <h2>{t("calls-waiting")}</h2>
      <ul>
        {#each waiting as c (c.id)}
          <li>
            <div class="spread"><h3>{heading(c)}</h3><span class="small muted when">{time(c.created)}</span></div>
            <p class="goal">{c.goal}</p>
            <div class="row">
              <button class="btn primary" disabled={!!blocked || !!live} onclick={() => act("call.dial", c)}>{t("calls-place")}</button>
              <button class="btn quiet" onclick={() => act("call.hangup", c)}>{t("calls-drop")}</button>
            </div>
          </li>
        {/each}
      </ul>
    </section>
  {/if}

  {#if earlier.length}
    <section class="group">
      {#if live || waiting.length}<h2>{t("calls-earlier")}</h2>{/if}
      <ul>
        {#each earlier as c (c.id)}
          <li>
            <details ontoggle={(e) => { if (e.currentTarget.open) void read(c.id); }}>
              <summary>
                <span class="name">{heading(c)}</span>
                <span class="small" class:bad={c.outcome !== "completed"}>{t(`calls-outcome-${c.outcome ?? "failed"}`)}{length(c) ? ` ${length(c)}` : ""}</span>
                <span class="small muted when">{time(c.ended ?? c.created)}</span>
              </summary>
              <div class="inner">
                {#if c.goal}<p class="goal">{c.goal}</p>{/if}
                {#if c.error}<ProblemNote problem={reported(c.error, "calls-failed")} />{/if}
                {@render words(c.id)}
              </div>
            </details>
          </li>
        {/each}
      </ul>
    </section>
  {:else if loaded && !live && !waiting.length && !adding}
    <p class="muted empty">{t("calls-empty")}</p>
  {/if}
</div>

<style>
  .view { width: min(100% - 2.5rem, var(--column)); margin: 0 auto; padding: 2rem 0 4rem; display: grid; gap: 1.5rem; align-content: start; }
  .empty { max-width: 32rem; }
  .held {
    display: flex; gap: 1rem; align-items: center; justify-content: space-between; background: var(--spike-soft);
    border-left: 3px solid var(--spike); border-radius: 6px; padding: 0.5rem 0.5rem 0.5rem 0.9rem; font-size: var(--text-m); overflow-wrap: anywhere;
  }
  .held .btn { flex: none; white-space: nowrap; }
  .pair { display: grid; grid-template-columns: 1.4fr 1fr; gap: 0.8rem; }

  .live { display: grid; gap: 0.6rem; background: var(--paper); border: 1px solid var(--line); border-left: 3px solid var(--spike); border-radius: var(--radius); padding: 1rem 1.1rem; }
  .state { display: flex; align-items: center; gap: 0.5rem; color: var(--spike); font-weight: 600; }
  /* The one thing on this page that moves: a call is on the line. */
  .pulse { width: 0.6rem; height: 0.6rem; border-radius: 50%; background: var(--spike); animation: fire 1.6s ease-out infinite; }
  @keyframes fire { from { box-shadow: 0 0 0 0 color-mix(in srgb, var(--spike) 55%, transparent); } to { box-shadow: 0 0 0 0.6rem transparent; } }

  .goal { white-space: pre-wrap; overflow-wrap: anywhere; font-size: var(--text-m); }
  .words { list-style: none; margin: 0; padding: 0; display: grid; gap: 0.55rem; max-height: 24rem; overflow-y: auto; }
  .words li { display: grid; padding-left: 0.8rem; border-left: 2px solid var(--line); font-size: var(--text-m); }
  .words li.assistant { border-left-color: var(--stain); }
  .words p { overflow-wrap: anywhere; }

  ul { list-style: none; margin: 0; padding: 0; display: grid; }
  ul > li { display: grid; gap: 0.35rem; padding: 0.9rem 0; border-top: 1px solid var(--line); }
  ul > li:last-child { border-bottom: 1px solid var(--line); }
  .when { white-space: nowrap; }
  summary { display: grid; grid-template-columns: minmax(0, 1fr) auto auto; gap: 0.9rem; align-items: baseline; cursor: pointer; }
  .name { font-weight: 600; overflow-wrap: anywhere; }
  .bad { color: var(--spike); }
  .inner { display: grid; gap: 0.7rem; padding: 0.7rem 0 0.3rem; }
  @media (max-width: 30rem) {
    .pair { grid-template-columns: 1fr; }
    summary { grid-template-columns: minmax(0, 1fr) auto; }
    summary .when { grid-column: 1 / -1; }
  }
</style>
