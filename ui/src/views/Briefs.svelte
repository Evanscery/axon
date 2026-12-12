<script lang="ts">
  import { onMount } from "svelte";
  import { app, open as goTo, attempt, plugin } from "../lib/app.svelte";
  import { call, onEvent } from "../lib/host";
  import { t, time } from "../lib/i18n.svelte";
  import Attention from "./Attention.svelte";
  import DraftCard, { type Draft } from "./DraftCard.svelte";
  import Activity from "./Activity.svelte";
  import Markdown from "./Markdown.svelte";
  import { mute, unmute } from "../lib/senders";

  interface Ref { kind: string; source: string; id: string; label: string }
  interface Offer { label: string; capability: string; arguments: unknown }
  interface Brief {
    id: string;
    ts: number;
    urgency: "urgent" | "normal" | "digest";
    title: string;
    body: string;
    refs: Ref[];
    actions: Offer[];
    signal: string | null;
  }
  interface Mail { from: string; subject: string; text: string; ts: number }
  interface Call { id: string; peer: string; peer_name?: string; state: string; goal: string }

  /** Offers the app shows: the user reviews the draft or the call before anything happens. */
  const KINDS: Record<string, string> = { "mail.send": "draft", "call.dial": "call" };
  const target = (o: Offer): string | undefined => {
    const key = KINDS[o.capability];
    const args = (o.arguments ?? {}) as Record<string, unknown>;
    return key && Object.keys(args).length === 1 && typeof args[key] === "string" ? (args[key] as string) : undefined;
  };

  let briefs = $state<Brief[]>([]);
  let loaded = $state(false);
  /** Originals opened under a brief, by `brief id + ref id`. */
  let opened = $state<Record<string, Mail | null>>({});
  /** Offers the user opened (`brief id + index`), and what came of them. */
  let shown = $state<Record<string, true>>({});
  let acted = $state<Record<string, "sent" | "discarded" | "placed" | "dropped">>({});
  /** Drafts waiting for the user, and calls waiting for a go-ahead. */
  let drafts = $state<Draft[]>([]);
  let calls = $state<Call[]>([]);
  /** Which of those lists came back: what is no longer in one was dealt with. */
  let known = $state({ draft: false, call: false });
  /** An offer's state, from what is still waiting, so it holds across visits. */
  const settled = (brief: Brief, i: number, offer: Offer): string | undefined => {
    const done = acted[brief.id + i];
    if (done) return done;
    const id = target(offer);
    if (offer.capability === "mail.send") return known.draft && !drafts.some((d) => d.id === id) ? "handled" : undefined;
    return known.call && !calls.some((c) => c.id === id) ? "handled" : undefined;
  };

  const accounts = $derived((plugin("mail")?.config?.accounts ?? []).length);
  /** Drafts not under any brief: shown on their own at the top. */
  const loose = $derived(drafts.filter((d) => !briefs.some((b) => b.actions.some((o) => o.capability === "mail.send" && target(o) === d.id))));

  // Empty lists are left out on the wire.
  const whole = (b: Brief): Brief => ({ ...b, refs: b.refs ?? [], actions: b.actions ?? [], signal: b.signal ?? null });

  async function load() {
    briefs = ((await attempt(() => call<Brief[]>("notify.list", { limit: 100 }))) ?? []).map(whole);
    loaded = true;
    await waiting();
  }

  /** What is waiting for the user. Quiet when mail or calls are not set up. */
  async function waiting() {
    if (plugin("mail")) {
      const got = await call<Draft[]>("mail.drafts").catch(() => null);
      if (got) [drafts, known.draft] = [got, true];
    }
    if (plugin("sip") || plugin("phone")) {
      const got = await call<Call[]>("call.list", { state: "waiting" }).catch(() => null);
      if (got) [calls, known.call] = [got, true];
    }
  }

  onMount(() => {
    void load();
    return onEvent((e) => {
      if (e.topic === "notify.sent") {
        briefs = [whole(e.payload), ...briefs.filter((b) => b.id !== e.payload.id)];
        void waiting();
      }
    });
  });

  async function original(brief: Brief, ref: Ref) {
    const key = brief.id + ref.id;
    if (key in opened) {
      delete opened[key];
      return;
    }
    if (ref.kind !== "mail") return;
    opened[key] = null;
    const mail = await attempt(() => call<Mail>("mail.read", { account: ref.source, id: ref.id }));
    if (mail) opened[key] = mail;
    else delete opened[key];
  }

  async function open(brief: Brief, index: number) {
    const key = brief.id + index;
    if (shown[key]) delete shown[key];
    else {
      shown[key] = true;
      await waiting();
    }
  }

  /** What the user did with an offer; `acted` tells the tuning it was worth sending. */
  async function settle(brief: Brief, index: number, outcome: "sent" | "discarded" | "placed" | "dropped") {
    acted[brief.id + index] = outcome;
    delete shown[brief.id + index];
    if (outcome === "sent" || outcome === "placed") await call("notify.feedback", { id: brief.id, signal: "acted" }).catch(() => {});
    await waiting();
  }

  function drafted(outcome: "sent" | "discarded" | "changed", next?: Draft) {
    if (outcome === "changed" && next) drafts = drafts.map((d) => (d.id === next.id ? next : d));
    else void waiting();
  }

  async function dial(c: Call, brief: Brief, index: number) {
    if (await attempt(async () => (await call("call.dial", { call: c.id }), true))) {
      await settle(brief, index, "placed");
      app.tab = "calls";
    }
  }

  async function drop(c: Call, brief: Brief, index: number) {
    if (await attempt(async () => (await call("call.hangup", { call: c.id }), true))) await settle(brief, index, "dropped");
  }

  async function feedback(brief: Brief, signal: "up" | "down" | "muted") {
    const next = brief.signal === signal ? "opened" : signal;
    if (!(await attempt(async () => (await call("notify.feedback", { id: brief.id, signal: next }), true)))) return;
    brief.signal = next;
    if (next === "muted") await silence(brief);
    else if (signal === "muted") await undo(brief);
  }

  /** What muting a brief did: the sender it blocked, or only fewer of its kind. */
  let silenced = $state<Record<string, string | null>>({});

  /** Mail from the sender behind the brief is kept unread from the next one on. */
  async function silence(brief: Brief) {
    const ref = brief.refs.find((r) => r.kind === "mail");
    const mail = ref ? await call<Mail>("mail.read", { account: ref.source, id: ref.id }).catch(() => null) : null;
    silenced[brief.id] = mail?.from ? ((await attempt(() => mute(mail.from))) ?? null) : null;
  }

  async function undo(brief: Brief) {
    const sender = silenced[brief.id];
    delete silenced[brief.id];
    if (sender) await attempt(() => unmute(sender));
  }
</script>

<div class="view">
  <header class="spread">
    <h1>{t("briefs-title")}</h1>
  </header>
  <Attention />

  {#if loose.length}
    <section class="stack">
      <h2 class="small">{t("drafts-waiting", { count: loose.length })}</h2>
      {#each loose as d (d.id)}
        <DraftCard draft={d} done={drafted} />
      {/each}
    </section>
  {/if}

  {#if loaded && briefs.length === 0}
    <div class="empty stack">
      <p>{t("briefs-empty")}</p>
      <p class="small muted">{t("briefs-empty-note")}</p>
      {#if accounts === 0}
        <div><button class="btn primary" onclick={() => goTo("settings", "mail")}>{t("briefs-add-mail")}</button></div>
      {/if}
    </div>
  {:else}
    <!-- The line is the assistant's own timeline: a node wherever it decided to speak. -->
    <ol class="axon">
      {#each briefs as brief (brief.id)}
        <li class={brief.urgency}>
          <p class="when small muted">
            {time(brief.ts)}{#if brief.urgency === "urgent"}<span class="flag">{t("briefs-urgent")}</span>{:else if brief.urgency === "digest"}<span>{t("briefs-digest")}</span>{/if}
          </p>
          <h2>{brief.title}</h2>
          <div class="body"><Markdown text={brief.body} /></div>

          {#if brief.refs.length}
            <div class="refs">
              {#each brief.refs as ref}
                {@const key = brief.id + ref.id}
                <button class="ref" aria-expanded={key in opened} onclick={() => original(brief, ref)}>{ref.label || t("briefs-original")}</button>
                {#if opened[key]}
                  {@const mail = opened[key]}
                  <blockquote>
                    <p class="small muted">{mail.from}, {time(mail.ts)}</p>
                    <p class="orig">{mail.text}</p>
                  </blockquote>
                {/if}
              {/each}
            </div>
          {/if}

          {#each brief.actions as offer, i}
            {@const key = brief.id + i}
            {@const id = target(offer)}
            {#if id && shown[key]}
              {#if offer.capability === "mail.send"}
                {@const d = drafts.find((x) => x.id === id)}
                {#if d}
                  <DraftCard draft={d} done={(o, next) => (o === "changed" ? drafted(o, next) : settle(brief, i, o === "sent" ? "sent" : "discarded"))} />
                {:else}
                  <p class="small muted">{t("briefs-draft-gone")}</p>
                {/if}
              {:else}
                {@const c = calls.find((x) => x.id === id)}
                {#if c}
                  <div class="call">
                    <dl>
                      <dt>{t("briefs-call-to")}</dt><dd>{c.peer_name ? `${c.peer_name} (${c.peer})` : c.peer}</dd>
                      <dt>{t("briefs-call-goal")}</dt><dd>{c.goal}</dd>
                    </dl>
                    <div class="row">
                      <button class="btn primary" onclick={() => dial(c, brief, i)}>{t("calls-place")}</button>
                      <button class="btn quiet danger" onclick={() => drop(c, brief, i)}>{t("briefs-call-drop")}</button>
                    </div>
                  </div>
                {:else}
                  <p class="small muted">{t("briefs-call-gone")}</p>
                {/if}
              {/if}
            {/if}
          {/each}

          <div class="row foot">
            {#each brief.actions as offer, i}
              {@const state = settled(brief, i, offer)}
              {#if target(offer)}
                {#if state}
                  <span class="small muted done">{t(`briefs-${state}`)}</span>
                {:else}
                  <button class="btn" aria-expanded={!!shown[brief.id + i]} onclick={() => open(brief, i)}>
                    {t(offer.capability === "mail.send" ? "briefs-review-draft" : "briefs-review-call")}
                  </button>
                {/if}
              {/if}
            {/each}
            <span class="rate">
              <button class="btn quiet" aria-pressed={brief.signal === "up"} onclick={() => feedback(brief, "up")}>{t("briefs-useful")}</button>
              <button class="btn quiet" aria-pressed={brief.signal === "down"} onclick={() => feedback(brief, "down")}>{t("briefs-not-useful")}</button>
              <button class="btn quiet" aria-pressed={brief.signal === "muted"} onclick={() => feedback(brief, "muted")}>{t(brief.refs.some((r) => r.kind === "mail") ? "briefs-mute-sender" : "briefs-mute")}</button>
            </span>
          </div>
          {#if brief.id in silenced}
            <p class="small muted silenced" role="status">
              {silenced[brief.id] ? t("briefs-muted-sender", { sender: silenced[brief.id]! }) : t("briefs-muted-fewer")}
              <button class="btn quiet" onclick={() => feedback(brief, "muted")}>{t("briefs-undo")}</button>
            </p>
          {/if}
        </li>
      {/each}
    </ol>
  {/if}
  <Activity />
</div>

<style>
  .silenced { margin: 0; }
  .silenced button { padding-block: 0; }
  .view { width: min(100% - 2.5rem, var(--column)); margin: 0 auto; padding: 2rem 0 4rem; display: grid; gap: 1.5rem; }
  .empty { color: var(--muted); max-width: 32rem; padding-top: 1rem; }

  .axon { list-style: none; margin: 0; padding: 0 0 0 1.75rem; position: relative; display: grid; gap: 2rem; }
  .axon::before { content: ""; position: absolute; left: 0.4375rem; top: 0.4rem; bottom: 0; width: 2px; background: var(--line); border-radius: 1px; }
  li { position: relative; display: grid; gap: 0.35rem; }
  /* The node. Ring: said in passing. Filled: it fired. Dot: collected for later. */
  li::before {
    content: ""; position: absolute; left: -1.75rem; top: 0.3rem; width: 1rem; height: 1rem; border-radius: 50%;
    background: var(--fog); border: 2px solid var(--stain);
  }
  li.urgent::before { background: var(--spike); border-color: var(--spike); box-shadow: 0 0 0 4px var(--spike-soft); }
  li.digest::before { width: 0.5rem; height: 0.5rem; left: -1.5rem; top: 0.55rem; border: 0; background: var(--muted); }
  .when { display: flex; gap: 0.6rem; }
  .flag { color: var(--spike); font-weight: 600; }
  .body, .orig { white-space: pre-wrap; overflow-wrap: anywhere; }
  .refs { display: grid; gap: 0.4rem; justify-items: start; margin-top: 0.2rem; }
  .ref {
    border: 0; background: var(--stain-soft); color: var(--stain); border-radius: 6px; padding: 0.2rem 0.55rem;
    font-size: var(--text-s); max-width: 100%; overflow: hidden; text-overflow: ellipsis; white-space: nowrap;
  }
  blockquote { margin: 0; padding: 0.2rem 0 0.2rem 0.9rem; border-left: 2px solid var(--line); display: grid; gap: 0.3rem; font-size: var(--text-m); max-height: 22rem; overflow-y: auto; }
  .foot { margin-top: 0.3rem; align-items: center; }
  .done { padding: 0 0.3rem; }
  .call { display: grid; gap: 0.6rem; padding: 0.8rem 0.9rem; border: 1px solid var(--line); border-radius: 8px; background: var(--paper); }
  .call dl { display: grid; grid-template-columns: auto 1fr; gap: 0.15rem 0.8rem; margin: 0; font-size: var(--text-s); }
  .call dt { color: var(--muted); }
  .call dd { margin: 0; overflow-wrap: anywhere; }
  .rate { margin-inline-start: auto; display: flex; }
  .rate .btn { font-size: var(--text-s); }
  .rate .btn[aria-pressed="true"] { color: var(--stain); font-weight: 600; }
</style>
