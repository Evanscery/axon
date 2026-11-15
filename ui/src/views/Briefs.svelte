<script lang="ts">
  import { onMount } from "svelte";
  import { app, attempt, plugin } from "../lib/app.svelte";
  import { call, onEvent } from "../lib/host";
  import { t, time } from "../lib/i18n.svelte";
  import Attention from "./Attention.svelte";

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

  let briefs = $state<Brief[]>([]);
  let loaded = $state(false);
  /** Originals opened under a brief, by `brief id + ref id`. */
  let opened = $state<Record<string, Mail | null>>({});
  /** Offers the user took, by `brief id + index`. */
  let acted = $state<Record<string, "busy" | "done">>({});

  const accounts = $derived((plugin("mail")?.config?.accounts ?? []).length);

  // Empty lists are left out on the wire.
  const whole = (b: Brief): Brief => ({ ...b, refs: b.refs ?? [], actions: b.actions ?? [], signal: b.signal ?? null });

  async function load() {
    briefs = ((await attempt(() => call<Brief[]>("notify.list", { limit: 100 }))) ?? []).map(whole);
    loaded = true;
  }

  onMount(() => {
    void load();
    return onEvent((e) => {
      if (e.topic === "notify.sent") briefs = [whole(e.payload), ...briefs.filter((b) => b.id !== e.payload.id)];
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

  async function take(brief: Brief, index: number) {
    const key = brief.id + index;
    const offer = brief.actions[index];
    acted[key] = "busy";
    const ok = await attempt(async () => {
      await call(offer.capability, offer.arguments ?? {});
      await call("notify.feedback", { id: brief.id, signal: "acted" });
      return true;
    });
    if (ok) acted[key] = "done";
    else delete acted[key];
  }

  async function feedback(brief: Brief, signal: "up" | "down" | "muted") {
    const next = brief.signal === signal ? "opened" : signal;
    if (await attempt(async () => (await call("notify.feedback", { id: brief.id, signal: next }), true))) brief.signal = next;
  }
</script>

<div class="view">
  <header class="spread">
    <h1>{t("briefs-title")}</h1>
  </header>
  <Attention />

  {#if loaded && briefs.length === 0}
    <div class="empty stack">
      <p>{t("briefs-empty")}</p>
      {#if accounts === 0}
        <div><button class="btn primary" onclick={() => (app.tab = "settings")}>{t("briefs-add-mail")}</button></div>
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
          <p class="body">{brief.body}</p>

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

          <div class="row foot">
            {#each brief.actions as offer, i}
              {@const state = acted[brief.id + i]}
              <button class="btn" disabled={!!state} onclick={() => take(brief, i)}>
                {state === "done" ? t("briefs-done") : offer.label}
              </button>
            {/each}
            <span class="rate">
              <button class="btn quiet" aria-pressed={brief.signal === "up"} onclick={() => feedback(brief, "up")}>{t("briefs-useful")}</button>
              <button class="btn quiet" aria-pressed={brief.signal === "down"} onclick={() => feedback(brief, "down")}>{t("briefs-not-useful")}</button>
              <button class="btn quiet" aria-pressed={brief.signal === "muted"} onclick={() => feedback(brief, "muted")}>{t("briefs-mute")}</button>
            </span>
          </div>
        </li>
      {/each}
    </ol>
  {/if}
</div>

<style>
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
  .foot { margin-top: 0.3rem; }
  .rate { margin-inline-start: auto; display: flex; }
  .rate .btn { font-size: var(--text-s); }
  .rate .btn[aria-pressed="true"] { color: var(--stain); font-weight: 600; }
</style>
