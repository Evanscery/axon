<script lang="ts">
  import Confirm from "./Confirm.svelte";
  import { onMount } from "svelte";
  import ProblemNote from "./ProblemNote.svelte";
  import { reported } from "../lib/problem";
  import { app, apply, attempt, plugin } from "../lib/app.svelte";
  import { call, onEvent, openLink } from "../lib/host";
  import { t } from "../lib/i18n.svelte";

  interface Server { id: string; url?: string; command?: string; args?: string[]; token_env?: string; enabled?: boolean }
  interface Status { server: string; state: "off" | "connecting" | "ready" | "failed" | "sign-in"; tools: string[]; error?: string | null }

  const servers = $derived<Server[]>(plugin("mcp")?.config?.servers ?? []);
  let status = $state<Record<string, Status>>({});
  /** Whether a program on this device can be a server (desktops). */
  let programs = $state(false);
  let adding = $state(false);
  let kind = $state<"url" | "program">("url");
  let form = $state({ id: "", url: "", token: "", command: "", args: "", env: "" });

  /** A name from the address: `https://mcp.notion.com/mcp` → `notion`; none from a bare IP address or `localhost`. */
  const suggested = $derived.by(() => {
    const source = kind === "url" ? (form.url.split("://")[1] ?? "").split(/[/:?#]/)[0] : form.command.split(/[\\/]/).pop() ?? "";
    if (/^[\d.]+$|^\[|^localhost$/i.test(source)) return "";
    const parts = source.toLowerCase().split(".").filter((p) => !["mcp", "api", "www", "com", "net", "org", "io", "app", "dev", "exe"].includes(p));
    return clean(parts[0] ?? "");
  });
  const clean = (s: string) => s.toLowerCase().replace(/[^a-z0-9_-]+/g, "-").replace(/^-+|-+$/g, "").slice(0, 20);
  const words = (s: string) => s.match(/"[^"]*"|\S+/g)?.map((w) => w.replace(/^"|"$/g, "")) ?? [];

  /** Counts events, and when each server last had one: a listing asked for before an
   *  event must not undo it. */
  let heard = 0;
  const lastHeard: Record<string, number> = {};

  async function load() {
    const asked = heard;
    const got = await attempt(() => call<{ programs: boolean; servers: Status[] }>("mcpc.servers"));
    programs = got?.programs ?? false;
    const listed = Object.fromEntries((got?.servers ?? []).map((s) => [s.server, s]));
    for (const [id, s] of Object.entries(status)) if ((lastHeard[id] ?? -1) >= asked && id in listed) listed[id] = s;
    status = listed;
  }

  onMount(() => {
    void load();
    return onEvent((e) => {
      if (e.topic === "mcpc.server") {
        lastHeard[e.payload.server] = heard++;
        status[e.payload.server] = e.payload;
      }
    });
  });

  async function add(e: SubmitEvent) {
    e.preventDefault();
    const base = clean(form.id) || suggested || "tools";
    let id = base;
    for (let n = 2; servers.some((s) => s.id === id); n++) id = `${base.slice(0, 18)}${n}`;
    const server: Server = kind === "url"
      ? { id, url: form.url.trim() }
      : { id, command: form.command.trim(), args: words(form.args), token_env: form.env.trim() };
    const ok = await attempt(async () => {
      await apply(
        [{ id: "mcp", path: ["servers"], value: [...servers, server] }],
        form.token ? [{ id: "mcp", field: `servers.${id}.token`, value: form.token }] : [],
      );
      return true;
    });
    if (!ok) return;
    form = { id: "", url: "", token: "", command: "", args: "", env: "" };
    adding = false;
    await load();
  }

  async function toggle(id: string, on: boolean) {
    await attempt(() => apply([{ id: "mcp", path: ["servers"], value: servers.map((s) => (s.id === id ? { ...s, enabled: on } : s)) }]));
    await load();
  }

  /** The one the user asked to remove, until they confirm. */
  let removing = $state<string | null>(null);
  async function remove(id: string) {
    await attempt(() => apply(
      [{ id: "mcp", path: ["servers"], value: servers.filter((s) => s.id !== id) }],
      [{ id: "mcp", field: `servers.${id}.token`, value: "" }, { id: "mcp", field: `servers.${id}.oauth`, value: "" }],
    ));
    await load();
  }

  /** Opens the service's sign-in page; the server connects once the user agreed there. */
  async function signIn(id: string) {
    const page = await attempt(() => call<{ url: string }>("mcpc.sign_in", { server: id }));
    if (page?.url) await openLink(page.url);
  }

  function line(s: Status | undefined) {
    if (!s) return "";
    if (s.state === "ready") return t("tools-state-ready", { count: s.tools.length });
    return t(`tools-state-${s.state}`);
  }
</script>

<div class="sheet">
  {#if servers.length === 0 && !adding}
    <p class="muted">{t("tools-none")}</p>
  {/if}
  {#each servers as s (s.id)}
    {@const st = status[s.id]}
    <div class="server">
      <label class="on" title={t("tools-on")}>
        <input type="checkbox" checked={s.enabled !== false} onchange={(e) => toggle(s.id, e.currentTarget.checked)} />
      </label>
      <div class="what">
        <p>{s.id}</p>
        <p class="small where">{s.url || [s.command, ...(s.args ?? [])].join(" ")}</p>
        <p class="small" class:bad={st?.state === "failed"}>{line(st)}</p>
        {#if st?.error}<ProblemNote problem={reported(st.error, "tools-failed")} />{/if}
        {#if st?.state === "sign-in"}
          <div class="signin">
            <button class="btn primary" onclick={() => signIn(s.id)}>{t("tools-sign-in")}</button>
            <small class="muted">{t("tools-sign-in-note")}</small>
          </div>
        {/if}
        {#if app.advanced && st?.state === "ready" && st.tools.length}
          <p class="small muted names">{st.tools.join(", ")}</p>
        {/if}
      </div>
      <button class="btn quiet danger" onclick={() => (removing = s.id)}>{t("remove")}</button>
    </div>
    {#if removing === s.id}
      <Confirm text={t("tools-remove-ask")} yes={t("remove")} onyes={() => { removing = null; void remove(s.id); }} onno={() => (removing = null)} />
    {/if}
  {/each}

  {#if adding}
    <form class="stack" onsubmit={add}>
      {#if programs && app.advanced}
        <div class="kinds" role="radiogroup">
          <label><input type="radio" bind:group={kind} value="url" /> {t("tools-kind-url")}</label>
          <label><input type="radio" bind:group={kind} value="program" /> {t("tools-kind-program")}</label>
        </div>
      {/if}
      {#if kind === "url"}
        <label class="field">
          <span>{t("tools-url")}</span>
          <input type="url" bind:value={form.url} required placeholder="https://" spellcheck="false" autocomplete="off" />
        </label>
      {:else}
        <label class="field">
          <span>{t("tools-command")}</span>
          <input type="text" bind:value={form.command} required placeholder="npx" spellcheck="false" />
        </label>
        <label class="field">
          <span>{t("tools-args")}</span>
          <input type="text" bind:value={form.args} spellcheck="false" />
        </label>
      {/if}
      <label class="field">
        <span>{t("tools-token")}</span>
        <input type="password" bind:value={form.token} autocomplete="off" />
        <small>{t(kind === "url" ? "tools-token-note" : "tools-token-program-note")}</small>
      </label>
      {#if kind === "program"}
        <label class="field">
          <span>{t("tools-token-env")}</span>
          <input type="text" bind:value={form.env} placeholder="API_TOKEN" spellcheck="false" />
        </label>
      {/if}
      <label class="field">
        <span>{t("tools-name")}</span>
        <input type="text" bind:value={form.id} placeholder={suggested || "tools"} maxlength="20" spellcheck="false" />
        <small>{t("tools-name-note")}</small>
      </label>
      <div class="row">
        <button class="btn primary">{t("tools-connect")}</button>
        <button type="button" class="btn quiet" onclick={() => (adding = false)}>{t("cancel")}</button>
      </div>
    </form>
  {:else}
    <div><button class="btn" onclick={() => (adding = true)}>{t("tools-add")}</button></div>
  {/if}
</div>

<style>
  .server { display: grid; grid-template-columns: auto 1fr auto; gap: 0.8rem; align-items: start; }
  .server .on { padding-top: 0.15rem; }
  .what { min-width: 0; }
  .what p { overflow-wrap: anywhere; }
  .where { font-size: 0.8em; }
  .small { color: var(--muted); }
  .bad { color: var(--spike); }
  .names { font-size: 0.8em; }
  .signin { display: grid; gap: 0.3rem; justify-items: start; margin-top: 0.4rem; }
  .kinds { display: flex; gap: 1.2rem; flex-wrap: wrap; }
</style>
