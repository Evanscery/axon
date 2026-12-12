<script lang="ts" module>
  export interface Draft { id: string; account: string; ts: number; to: string[]; cc: string[]; subject: string; body: string; reply_to?: string }
</script>

<script lang="ts">
  import { accountName } from "../lib/names";
  // A mail Axon wrote, shown in full before anything is sent: the user reads it, may change
  // it, and sends or drops it. Nothing leaves without this.
  import { attempt } from "../lib/app.svelte";
  import { call } from "../lib/host";
  import { t, time } from "../lib/i18n.svelte";

  let { draft, done }: { draft: Draft; done?: (outcome: "sent" | "discarded" | "changed", next?: Draft) => void } = $props();

  let editing = $state(false);
  let busy = $state(false);
  let form = $state({ to: "", cc: "", subject: "", body: "" });

  const list = (s: string) => s.split(/[,;，；]\s*/).map((x) => x.trim()).filter(Boolean);

  function edit() {
    form = { to: draft.to.join(", "), cc: draft.cc.join(", "), subject: draft.subject, body: draft.body };
    editing = true;
  }

  async function save(e: SubmitEvent) {
    e.preventDefault();
    busy = true;
    const next = await attempt(() =>
      call<Draft>("mail.draft", { draft: draft.id, to: list(form.to), cc: list(form.cc), subject: form.subject, body: form.body }),
    );
    busy = false;
    if (next) {
      editing = false;
      done?.("changed", next);
    }
  }

  async function send() {
    busy = true;
    const ok = await attempt(async () => (await call("mail.send", { draft: draft.id }), true));
    busy = false;
    if (ok) done?.("sent");
  }

  async function drop() {
    busy = true;
    const ok = await attempt(async () => (await call("mail.discard", { draft: draft.id }), true));
    busy = false;
    if (ok) done?.("discarded");
  }
</script>

<div class="draft">
  {#if editing}
    <form class="stack" onsubmit={save}>
      <label class="field"><span>{t("draft-to")}</span><input type="text" bind:value={form.to} required autocomplete="off" /></label>
      <label class="field"><span>{t("draft-cc")}</span><input type="text" bind:value={form.cc} autocomplete="off" /></label>
      <label class="field"><span>{t("draft-subject")}</span><input type="text" bind:value={form.subject} autocomplete="off" /></label>
      <label class="field"><span>{t("draft-body")}</span><textarea rows="8" bind:value={form.body} required></textarea></label>
      <div class="row">
        <button class="btn primary" disabled={busy}>{t("save")}</button>
        <button type="button" class="btn quiet" onclick={() => (editing = false)}>{t("cancel")}</button>
      </div>
    </form>
  {:else}
    <dl>
      <dt>{t("draft-to")}</dt><dd>{draft.to.join(", ")}</dd>
      {#if draft.cc.length}<dt>{t("draft-cc")}</dt><dd>{draft.cc.join(", ")}</dd>{/if}
      <dt>{t("draft-subject")}</dt><dd>{draft.subject || t("draft-no-subject")}</dd>
      <dt>{t("draft-from")}</dt><dd>{accountName(draft.account)} · {time(draft.ts)}</dd>
    </dl>
    <p class="body">{draft.body}</p>
    <div class="row">
      <button class="btn primary" disabled={busy} onclick={send}>{t("draft-send")}</button>
      <button class="btn" disabled={busy} onclick={edit}>{t("draft-edit")}</button>
      <button class="btn quiet danger" disabled={busy} onclick={drop}>{t("draft-discard")}</button>
    </div>
  {/if}
</div>

<style>
  .draft { display: grid; gap: 0.6rem; padding: 0.8rem 0.9rem; border: 1px solid var(--line); border-radius: 8px; background: var(--paper); }
  dl { display: grid; grid-template-columns: auto 1fr; gap: 0.15rem 0.8rem; margin: 0; font-size: var(--text-s); }
  dt { color: var(--muted); }
  dd { margin: 0; overflow-wrap: anywhere; }
  .body { white-space: pre-wrap; overflow-wrap: anywhere; margin: 0; max-height: 22rem; overflow-y: auto; }
  .row { flex-wrap: wrap; }
</style>
