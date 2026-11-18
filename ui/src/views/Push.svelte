<script lang="ts">
  // The assistant's notifications on the user's phone, for a desktop they are away from:
  // through ntfy or a Telegram bot. Everything else of both is under Advanced settings.
  import { apply, attempt, plugin } from "../lib/app.svelte";
  import { call, openLink } from "../lib/host";
  import { t } from "../lib/i18n.svelte";

  interface Chat { id: string; name: string }
  type Least = "urgent" | "normal" | "digest";

  const ntfy = $derived(plugin("ntfy"));
  const telegram = $derived(plugin("telegram"));
  const topic = $derived<string>(ntfy?.config?.topic ?? "");
  const chat = $derived<string>(telegram?.config?.chat ?? "");

  let editing = $state<"ntfy" | "telegram" | null>(null);
  let form = $state({ topic: "", bot: "", chat: "", least: "normal" as Least });
  let chats = $state<Chat[] | null>(null);
  let tested = $state<string | null>(null);

  /** On ntfy.sh anyone who knows a topic reads it: a long random one. */
  function randomTopic() {
    const bytes = crypto.getRandomValues(new Uint8Array(15));
    return "axon-" + Array.from(bytes, (b) => "abcdefghijkmnpqrstuvwxyz23456789"[b % 32]).join("");
  }

  function open(which: "ntfy" | "telegram") {
    const least = ((which === "ntfy" ? ntfy : telegram)?.config?.least ?? "normal") as Least;
    form = { topic: topic || randomTopic(), bot: "", chat, least };
    chats = null;
    tested = null;
    editing = which;
  }

  async function save(e: SubmitEvent) {
    e.preventDefault();
    const ok = await attempt(async () => {
      if (editing === "ntfy") {
        await apply([{ id: "ntfy", path: ["topic"], value: form.topic.trim() }, { id: "ntfy", path: ["least"], value: form.least }]);
      } else {
        await apply(
          [{ id: "telegram", path: ["chat"], value: form.chat.trim() }, { id: "telegram", path: ["least"], value: form.least }],
          form.bot ? [{ id: "telegram", field: "token", value: form.bot.trim() }] : [],
        );
      }
      return true;
    });
    if (ok) editing = null;
  }

  /** The chats that wrote to the bot: the user's own is usually the only one. */
  async function findChats() {
    if (form.bot) await attempt(() => apply([], [{ id: "telegram", field: "token", value: form.bot.trim() }]));
    form.bot = "";
    chats = (await attempt(() => call<Chat[]>("telegram.chats"))) ?? null;
    if (chats?.length === 1) form.chat = chats[0].id;
  }

  async function test(which: "ntfy" | "telegram") {
    tested = null;
    const ok = await attempt(async () => (await call(`${which}.test`), true));
    if (ok) tested = which;
  }

  async function off(which: "ntfy" | "telegram") {
    await attempt(() => which === "ntfy"
      ? apply([{ id: "ntfy", path: ["topic"], value: "" }])
      : apply([{ id: "telegram", path: ["chat"], value: "" }], [{ id: "telegram", field: "token", value: "" }]));
  }

  const link = (url: string) => (e: MouseEvent) => (e.preventDefault(), openLink(url));
</script>

{#snippet least()}
  <label class="field">
    <span>{t("push-least")}</span>
    <select bind:value={form.least}>
      <option value="urgent">{t("push-least-urgent")}</option>
      <option value="normal">{t("push-least-normal")}</option>
      <option value="digest">{t("push-least-digest")}</option>
    </select>
  </label>
{/snippet}

<div class="sheet">
  {#if editing === "ntfy"}
    <form class="stack" onsubmit={save}>
      <p class="small">{t("push-ntfy-how")} <a href="https://ntfy.sh" onclick={link("https://ntfy.sh")}>ntfy.sh</a></p>
      <label class="field">
        <span>{t("push-topic")}</span>
        <input type="text" bind:value={form.topic} required spellcheck="false" autocomplete="off" />
        <small>{t("push-topic-note")}</small>
      </label>
      {@render least()}
      <div class="row">
        <button class="btn primary">{t("save")}</button>
        <button type="button" class="btn quiet" onclick={() => (editing = null)}>{t("cancel")}</button>
      </div>
    </form>
  {:else if editing === "telegram"}
    <form class="stack" onsubmit={save}>
      <p class="small">{t("push-telegram-how")}</p>
      <label class="field">
        <span>{t("push-bot")}</span>
        <input type="password" bind:value={form.bot} autocomplete="off"
          placeholder={telegram?.secrets.includes("token") ? t("settings-secret-set") : ""} />
      </label>
      <div class="row">
        <button type="button" class="btn" onclick={findChats}>{t("push-find-chat")}</button>
      </div>
      {#if chats && chats.length === 0}
        <p class="small muted">{t("push-no-chats")}</p>
      {:else if chats}
        <div class="chats">
          {#each chats as c (c.id)}
            <label><input type="radio" name="chat" value={c.id} bind:group={form.chat} /> {c.name}</label>
          {/each}
        </div>
      {/if}
      {@render least()}
      <div class="row">
        <button class="btn primary" disabled={!form.chat}>{t("save")}</button>
        <button type="button" class="btn quiet" onclick={() => (editing = null)}>{t("cancel")}</button>
      </div>
    </form>
  {:else}
    {#if !topic && !chat}<p class="small muted">{t("push-none")}</p>{/if}
    {#if topic}
      <div class="spread">
        <p>ntfy <span class="muted small">{topic}</span></p>
        <div class="row">
          <button class="btn quiet" onclick={() => test("ntfy")}>{tested === "ntfy" ? t("push-tested") : t("push-test")}</button>
          <button class="btn quiet" onclick={() => open("ntfy")}>{t("settings-change")}</button>
          <button class="btn quiet danger" onclick={() => off("ntfy")}>{t("remove")}</button>
        </div>
      </div>
    {/if}
    {#if chat}
      <div class="spread">
        <p>Telegram</p>
        <div class="row">
          <button class="btn quiet" onclick={() => test("telegram")}>{tested === "telegram" ? t("push-tested") : t("push-test")}</button>
          <button class="btn quiet" onclick={() => open("telegram")}>{t("settings-change")}</button>
          <button class="btn quiet danger" onclick={() => off("telegram")}>{t("remove")}</button>
        </div>
      </div>
    {/if}
    <div class="row">
      {#if ntfy && !topic}<button class="btn" onclick={() => open("ntfy")}>{t("push-add-ntfy")}</button>{/if}
      {#if telegram && !chat}<button class="btn" onclick={() => open("telegram")}>{t("push-add-telegram")}</button>{/if}
    </div>
  {/if}
</div>

<style>
  .chats { display: flex; flex-direction: column; gap: 0.3rem; }
  .row { flex-wrap: wrap; }
</style>
