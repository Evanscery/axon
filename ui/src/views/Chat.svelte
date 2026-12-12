<script lang="ts">
  import { serviceName } from "../lib/names";
  import { onMount, tick } from "svelte";
  import { attempt } from "../lib/app.svelte";
  import { call, onEvent } from "../lib/host";
  import { maybe, t, time } from "../lib/i18n.svelte";
  import { explain, type Problem } from "../lib/problem";
  import { failing, troubleText } from "../lib/trouble";
  import { later } from "../lib/undo.svelte";
  import Markdown from "./Markdown.svelte";
  import ProblemNote from "./ProblemNote.svelte";

  interface Line { role: "user" | "assistant"; text: string; steps?: string[]; failed?: Problem; stopped?: boolean }

  interface Session { session: string; title: string; updated: number }

  let session = $state<string | null>(localStorage.getItem("axon.chat") || null);
  /** Earlier conversations, newest first, for going back to one. */
  let sessions = $state<Session[]>([]);
  let listing = $state(false);
  let lines = $state<Line[]>([]);
  let draft = $state("");
  let busy = $state(false);
  /** The run being streamed, once the assistant has announced it. */
  let run: string | null = null;
  let scroller: HTMLElement;

  async function bottom() {
    await tick();
    scroller?.scrollTo({ top: scroller.scrollHeight });
  }

  /** What a tool call did, in words: "remembered something about you", not memory.remember. */
  const step = (capability: string) =>
    maybe(`step-${capability.replace(/\./g, "-")}`) ?? maybe(`step-${capability.split(".")[0]}`) ?? t("step-other");

  async function history() {
    listing = !listing;
    if (listing) sessions = (await attempt(() => call<Session[]>("agent.sessions", { kind: "chat", limit: 30 }))) ?? [];
  }

  async function pick(id: string) {
    listing = false;
    if (busy) return;
    session = id;
    localStorage.setItem("axon.chat", id);
    lines = [];
    await load();
  }

  async function stop() {
    if (run) await attempt(() => call("agent.stop", { run }));
  }

  async function load() {
    if (!session) {
      const latest = await attempt(() => call<{ session: string }[]>("agent.sessions", { kind: "chat", limit: 1 }));
      session = latest?.[0]?.session ?? null;
    }
    if (!session) return;
    const messages = (await attempt(() => call<{ role: string; content: string }[]>("agent.transcript", { session }))) ?? [];
    lines = messages
      .filter((m) => (m.role === "user" || m.role === "assistant") && m.content.trim())
      .map((m) => ({ role: m.role as Line["role"], text: m.content }));
    void bottom();
  }

  onMount(() => {
    void load();
    return onEvent((e) => {
      if (!busy) return;
      const last = lines.at(-1);
      if (e.topic === "agent.run.started" && e.payload.kind === "chat" && !run) run = e.payload.run;
      else if (e.corr !== run || !last) return;
      else if (e.topic === "agent.run.delta") (last.text += e.payload.text), void bottom();
      else if (e.topic === "agent.run.step") (last.steps = [...(last.steps ?? []), e.payload.name]);
    });
  });

  async function send(e?: SubmitEvent) {
    e?.preventDefault();
    const input = draft.trim();
    if (!input || busy) return;
    draft = "";
    busy = true;
    run = null;
    lines.push({ role: "user", text: input }, { role: "assistant", text: "" });
    void bottom();
    const result = await attempt(() => call<{ session: string; text: string; error?: string; end?: string }>(
      "agent.run", { kind: "chat", session: session ?? undefined, input, stream: true }));
    const last = lines.at(-1)!;
    if (result) {
      session = result.session;
      localStorage.setItem("axon.chat", result.session);
      last.text = result.text || last.text;
      if (result.error) last.failed = await why(result.error);
      last.stopped = result.end === "stopped";
    } else if (!last.text) {
      lines.pop();
    }
    busy = false;
    void bottom();
  }

  /** A run that ended in an error: the model service's trouble when that is what failed. */
  async function why(error: string): Promise<Problem> {
    const problem = explain({ kind: "plugin", message: error });
    const broken = (await failing()).filter((f) => error.includes(f.provider));
    if (broken.length) problem.text = `${t("health-title", { service: serviceName(broken[0].provider) })} ${troubleText(broken[0].trouble)}`;
    return problem;
  }

  let copied = $state<unknown>(null);
  async function copy(line: { text: string }) {
    await navigator.clipboard.writeText(line.text).catch(() => {});
    copied = line;
    setTimeout(() => { if (copied === line) copied = null; }, 1500);
  }

  /** Deletes a past conversation, with a moment to undo. */
  function forget(s: Session) {
    const kept = sessions;
    sessions = sessions.filter((x) => x.session !== s.session);
    if (s.session === session) fresh();
    later(t("chat-deleted", { title: s.title || t("chat-untitled") }), () => call("agent.forget", { session: s.session }), () => (sessions = kept));
  }

  function fresh() {
    session = null;
    lines = [];
    localStorage.removeItem("axon.chat");
  }

  function keys(e: KeyboardEvent) {
    if (e.key === "Enter" && !e.shiftKey && !e.isComposing) void send();
  }
</script>

<div class="chat">
  <div class="scroll" bind:this={scroller}>
    <div class="lines">
      {#if lines.length === 0}
        <div class="hello stack">
          <h1>{t("chat-hello")}</h1>
          <p class="muted">{t("chat-hint")}</p>
        </div>
      {/if}
      {#each lines as line}
        <div class={line.role}>
          {#if line.steps?.length}<p class="steps small muted">{[...new Set(line.steps.map(step))].join(" · ")}</p>{/if}
          {#if line.text && line.role === "assistant"}
            <Markdown text={line.text} />
            {#if !(busy && line === lines.at(-1))}
              <button type="button" class="btn quiet copy" onclick={() => copy(line)}>{copied === line ? t("copied") : t("copy")}</button>
            {/if}
          {:else if line.text}<p>{line.text}</p>{:else if line.role === "assistant" && !line.failed && !line.stopped}<p class="pulse" aria-label={t("chat-thinking")}><i></i></p>{/if}
          {#if line.stopped}<p class="small muted">{t("chat-stopped")}</p>{/if}
          {#if line.failed}<div class="failed" role="alert"><ProblemNote problem={line.failed} /></div>{/if}
        </div>
      {/each}
    </div>
  </div>
  <form onsubmit={send}>
    <textarea rows="1" bind:value={draft} onkeydown={keys} placeholder={t("chat-placeholder")} aria-label={t("chat-placeholder")}></textarea>
    {#if busy}
      <button type="button" class="btn" onclick={stop}>{t("chat-stop")}</button>
    {:else}
      <button class="btn primary" disabled={!draft.trim()}>{t("chat-send")}</button>
    {/if}
    <div class="more">
      {#if lines.length}<button type="button" class="btn quiet" disabled={busy} onclick={fresh}>{t("chat-new")}</button>{/if}
      <button type="button" class="btn quiet" aria-expanded={listing} onclick={history}>{t("chat-history")}</button>
    </div>
  </form>
  {#if listing}
    <div class="sessions" role="dialog" aria-label={t("chat-history")}>
      {#if sessions.length === 0}<p class="small muted">{t("chat-history-none")}</p>{/if}
      {#each sessions as s (s.session)}
        <div class="entry">
          <button class="session" aria-current={s.session === session} disabled={busy} onclick={() => pick(s.session)}>
            <span>{s.title || t("chat-untitled")}</span><span class="small muted">{time(s.updated)}</span>
          </button>
          <button class="btn quiet drop" disabled={busy && s.session === session} aria-label={t("chat-delete", { title: s.title || t("chat-untitled") })} onclick={() => forget(s)}>×</button>
        </div>
      {/each}
    </div>
  {/if}
</div>

<style>
  .chat { flex: 1; min-height: 0; display: grid; grid-template-rows: minmax(0, 1fr) auto; }
  .scroll { overflow-y: auto; }
  .lines { width: min(100% - 2.5rem, var(--column)); margin: 0 auto; padding: 2rem 0 1rem; display: grid; gap: 1.1rem; }
  .hello { padding-top: 12vh; max-width: 30rem; }
  .lines p { white-space: pre-wrap; overflow-wrap: anywhere; }
  .user { justify-self: end; max-width: 85%; background: var(--stain-soft); border-radius: 14px 14px 4px 14px; padding: 0.5rem 0.85rem; }
  .assistant { max-width: 100%; display: grid; gap: 0.2rem; }
  .failed { background: var(--spike-soft); border-left: 3px solid var(--spike); border-radius: 6px; padding: 0.5rem 0.8rem; }
  .copy { justify-self: start; font-size: var(--text-s); padding-block: 0.1rem; margin-inline: -0.5rem; opacity: 0.7; }
  .copy:hover, .copy:focus-visible { opacity: 1; }
  .pulse i { display: inline-block; width: 0.6rem; height: 0.6rem; border-radius: 50%; background: var(--stain); animation: pulse 1.1s ease-in-out infinite; }
  @keyframes pulse { 50% { opacity: 0.25; transform: scale(0.7); } }
  form {
    width: min(100% - 2.5rem, var(--column)); margin: 0 auto; padding: 0.6rem 0 1rem;
    display: grid; grid-template-columns: minmax(0, 1fr) auto auto; gap: 0.5rem; align-items: end;
  }
  .more { display: flex; gap: 0.2rem; }
  .sessions {
    width: min(100% - 2.5rem, var(--column)); margin: 0 auto 1rem; max-height: 40vh; overflow-y: auto;
    display: grid; gap: 0.1rem; border: 1px solid var(--line); border-radius: 8px; background: var(--paper); padding: 0.3rem;
  }
  .session {
    display: flex; justify-content: space-between; gap: 1rem; text-align: start; border: 0; background: none;
    padding: 0.45rem 0.6rem; border-radius: 6px; color: var(--ink); font: inherit; cursor: pointer;
  }
  .session span:first-child { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; min-width: 0; }
  .session span:last-child { flex: none; }
  .session:hover, .session[aria-current="true"] { background: var(--stain-soft); }
  .entry { display: grid; grid-template-columns: minmax(0, 1fr) auto; align-items: center; }
  .drop { padding: 0.2rem 0.55rem; color: var(--muted); }
  .drop:hover, .drop:focus-visible { color: var(--spike); }
  textarea { min-height: 2.6rem; max-height: 10rem; field-sizing: content; resize: none; }
</style>
