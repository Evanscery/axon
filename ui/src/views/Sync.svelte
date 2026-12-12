<script lang="ts">
  // Memory and skills on the user's other devices (plugin sync): where the vault is, its
  // password, and how the last round went.
  import { onMount } from "svelte";
  import { apply, attempt, plugin } from "../lib/app.svelte";
  import { call, onEvent } from "../lib/host";
  import { t } from "../lib/i18n.svelte";
  import ProblemNote from "./ProblemNote.svelte";
  import Confirm from "./Confirm.svelte";

  interface Status {
    configured: boolean; connected: boolean; last?: number; error?: string; problem?: string;
    collections: string[]; devices: { name: string; seen: number }[];
  }
  type Storage = "none" | "folder" | "webdav";

  const config = $derived(plugin("sync")?.config ?? {});
  let status = $state<Status | null>(null);
  let editing = $state(false);
  let where = $state({ storage: "webdav" as Storage, folder: "", url: "", user: "", password: "" });
  let join = $state({ password: "", recovery: "", forgot: false });
  let recovery = $state<string | null>(null);
  let busy = $state(false);
  /** Which of leaving and turning off waits for the user's yes. */
  let asking = $state<"leave" | "off" | null>(null);

  /** The last trouble, in words, with the plugin's own under the details. */
  const trouble = $derived(
    status?.error ? { text: t(`sync-problem-${status.problem ?? "other"}`), detail: status.error } : null,
  );
  const gone = $derived(status?.problem === "vault_gone");

  async function load() {
    status = (await attempt(() => call<Status>("sync.status"))) ?? null;
  }

  onMount(() => {
    void load();
    return onEvent((e) => {
      if (e.topic === "sync.round") status = e.payload;
    });
  });

  function change() {
    where = {
      storage: config.storage && config.storage !== "none" ? config.storage : "webdav",
      folder: config.folder ?? "", url: config.webdav_url ?? "", user: config.webdav_user ?? "", password: "",
    };
    editing = true;
  }

  async function saveWhere(e: SubmitEvent) {
    e.preventDefault();
    const ok = await attempt(async () => {
      await apply(
        [
          { id: "sync", path: ["storage"], value: where.storage },
          { id: "sync", path: ["folder"], value: where.folder.trim() },
          { id: "sync", path: ["webdav_url"], value: where.url.trim() },
          { id: "sync", path: ["webdav_user"], value: where.user.trim() },
        ],
        where.password ? [{ id: "sync", field: "webdav_password", value: where.password }] : [],
      );
      return true;
    });
    if (ok) {
      editing = false;
      await load();
    }
  }

  async function connect(e: SubmitEvent) {
    e.preventDefault();
    busy = true;
    const args = { password: join.password, recovery: join.forgot ? join.recovery : undefined };
    const done = await attempt(() => call<{ created: boolean; recovery?: string }>("sync.connect", args));
    busy = false;
    if (!done) return;
    join = { password: "", recovery: "", forgot: false };
    recovery = done.recovery ?? null;
    await load();
  }

  async function now() {
    busy = true;
    await attempt(() => call("sync.now"));
    busy = false;
    await load();
  }

  async function leave() {
    await attempt(() => call("sync.disconnect"));
    await load();
  }

  async function off() {
    await attempt(() => call("sync.disconnect"));
    await attempt(() => apply([{ id: "sync", path: ["storage"], value: "none" }], [{ id: "sync", field: "webdav_password", value: "" }]));
    await load();
  }

  let copied = $state(false);
  async function copyRecovery() {
    if (!recovery) return;
    await navigator.clipboard.writeText(recovery).catch(() => {});
    copied = true;
    setTimeout(() => (copied = false), 1500);
  }

  function ago(ms: number) {
    const minutes = Math.max(0, Math.round((Date.now() - ms) / 60000));
    return t("sync-ago", { minutes });
  }

  const place = $derived(config.storage === "folder" ? config.folder : config.webdav_url);
</script>

<div class="sheet">
  {#if recovery}
    <div class="stack">
      <p>{t("sync-recovery")}</p>
      <p class="code">{recovery}</p>
      <p class="small muted">{t("sync-recovery-note")}</p>
      <div class="row">
        <button class="btn" onclick={copyRecovery}>{copied ? t("copied") : t("copy")}</button>
        <button class="btn primary" onclick={() => (recovery = null)}>{t("sync-recovery-kept")}</button>
      </div>
    </div>
  {:else if editing || !status?.configured}
    {#if !editing}
      <p class="small muted">{t("sync-none")}</p>
      <div class="row"><button class="btn" onclick={change}>{t("sync-set-up")}</button></div>
    {:else}
      <form class="stack" onsubmit={saveWhere}>
        <div class="choice">
          <label><input type="radio" bind:group={where.storage} value="webdav" /> {t("sync-webdav")}</label>
          <label><input type="radio" bind:group={where.storage} value="folder" /> {t("sync-folder")}</label>
        </div>
        {#if where.storage === "folder"}
          <label class="field">
            <span>{t("sync-folder-path")}</span>
            <input type="text" bind:value={where.folder} required spellcheck="false" placeholder="C:\Users\…\OneDrive\Axon" />
            <small>{t("sync-folder-note")}</small>
          </label>
        {:else}
          <label class="field">
            <span>{t("sync-url")}</span>
            <input type="url" bind:value={where.url} required spellcheck="false" placeholder="https://dav.example.com/dav/Axon" />
            <small>{t("sync-url-note")}</small>
          </label>
          <label class="field">
            <span>{t("sync-user")}</span>
            <input type="text" bind:value={where.user} spellcheck="false" autocomplete="off" />
          </label>
          <label class="field">
            <span>{t("sync-server-password")}</span>
            <input type="password" bind:value={where.password} autocomplete="off"
              placeholder={plugin("sync")?.secrets.includes("webdav_password") ? t("settings-secret-set") : ""} />
          </label>
        {/if}
        <div class="row">
          <button class="btn primary">{t("save")}</button>
          <button type="button" class="btn quiet" onclick={() => (editing = false)}>{t("cancel")}</button>
        </div>
      </form>
    {/if}
  {:else if !status.connected}
    <p class="small muted where">{place}</p>
    <form class="stack" onsubmit={connect}>
      {#if trouble}<div class="small bad"><ProblemNote problem={trouble} /></div>{/if}
      <p class="small">{gone ? t("sync-rebuild-note") : t("sync-join-note")}</p>
      <label class="field">
        <span>{join.forgot ? t("sync-new-password") : t("sync-password")}</span>
        <input type="password" bind:value={join.password} required minlength="8" autocomplete="new-password" />
      </label>
      {#if join.forgot}
        <label class="field">
          <span>{t("sync-recovery-code")}</span>
          <input type="text" bind:value={join.recovery} required spellcheck="false" autocomplete="off" />
        </label>
      {/if}
      <div class="row">
        <button class="btn primary" disabled={busy}>{busy ? t("sync-working") : gone ? t("sync-rebuild") : t("sync-join")}</button>
        {#if !gone}
          <button type="button" class="btn quiet" onclick={() => (join.forgot = !join.forgot)}>
            {join.forgot ? t("sync-remembered") : t("sync-forgot")}
          </button>
        {/if}
        <button type="button" class={gone ? "btn" : "btn quiet"} onclick={change}>{gone ? t("sync-elsewhere") : t("settings-change")}</button>
      </div>
    </form>
  {:else}
    <div class="spread">
      <div>
        <p>{status.error ? t("sync-failed") : status.last ? ago(status.last) : t("sync-waiting")}</p>
        <p class="small muted where">{place}</p>
      </div>
      <button class="btn" onclick={now} disabled={busy}>{busy ? t("sync-working") : t("sync-now")}</button>
    </div>
    {#if trouble}<div class="small bad"><ProblemNote problem={trouble} /></div>{/if}
    {#if status.devices.length}
      <p class="small muted">{t("sync-devices", { names: status.devices.map((d) => d.name).join(", ") })}</p>
    {:else}
      <p class="small muted">{t("sync-alone")}</p>
    {/if}
    <div class="row">
      <button class="btn quiet" onclick={change}>{t("settings-change")}</button>
      <button class="btn quiet" onclick={() => (asking = "leave")}>{t("sync-leave")}</button>
      <button class="btn quiet danger" onclick={() => (asking = "off")}>{t("sync-off")}</button>
    </div>
    {#if asking}
      <Confirm text={t(`sync-${asking}-ask`)} yes={t(`sync-${asking}`)}
        onyes={() => { const what = asking; asking = null; void (what === "leave" ? leave() : off()); }} onno={() => (asking = null)} />
    {/if}
  {/if}
</div>

<style>
  .choice { display: flex; gap: 1.2rem; flex-wrap: wrap; }
  .choice input { accent-color: var(--stain); }
  .code { font-family: ui-monospace, "Cascadia Mono", Consolas, monospace; font-size: 1.05rem; letter-spacing: 0.04em; overflow-wrap: anywhere; user-select: all; }
  .where { overflow-wrap: anywhere; }
  .bad { color: var(--spike); }
  .row { flex-wrap: wrap; }
</style>
