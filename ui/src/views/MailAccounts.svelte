<script lang="ts">
  import { onMount } from "svelte";
  import ProblemNote from "./ProblemNote.svelte";
  import { reported } from "../lib/problem";
  import { apply, attempt, plugin } from "../lib/app.svelte";
  import { call, onEvent, openLink } from "../lib/host";
  import { t } from "../lib/i18n.svelte";
  import Confirm from "./Confirm.svelte";

  type SignIn = "password" | "microsoft" | "google" | "other";
  interface Account {
    id: string; address: string; name?: string; imap_host: string; smtp_host: string;
    sign_in?: SignIn; smtp_port?: number; smtp_security?: string; oauth_client_id?: string;
  }
  interface Status { account: string; state: string; error?: string | null }

  // Servers of the common providers, so most people type an address and a password.
  const known: Record<string, [string, string]> = {
    "gmail.com": ["imap.gmail.com", "smtp.gmail.com"],
    "googlemail.com": ["imap.gmail.com", "smtp.gmail.com"],
    "outlook.com": ["outlook.office365.com", "smtp-mail.outlook.com"],
    "hotmail.com": ["outlook.office365.com", "smtp-mail.outlook.com"],
    "live.com": ["outlook.office365.com", "smtp-mail.outlook.com"],
    "msn.com": ["outlook.office365.com", "smtp-mail.outlook.com"],
    "icloud.com": ["imap.mail.me.com", "smtp.mail.me.com"],
    "me.com": ["imap.mail.me.com", "smtp.mail.me.com"],
    "yahoo.com": ["imap.mail.yahoo.com", "smtp.mail.yahoo.com"],
    "yahoo.co.jp": ["imap.mail.yahoo.co.jp", "smtp.mail.yahoo.co.jp"],
    "qq.com": ["imap.qq.com", "smtp.qq.com"],
    "163.com": ["imap.163.com", "smtp.163.com"],
    "126.com": ["imap.126.com", "smtp.126.com"],
    "fastmail.com": ["imap.fastmail.com", "smtp.fastmail.com"],
  };

  // Who signs the user in in the browser. Outlook.com takes no passwords over IMAP any more.
  const providerOf = (imap: string): SignIn | null =>
    imap === "outlook.office365.com" ? "microsoft" : imap === "imap.gmail.com" ? "google" : null;

  const accounts = $derived<Account[]>(plugin("mail")?.config?.accounts ?? []);
  let status = $state<Record<string, Status>>({});
  let adding = $state(false);
  /** The account waiting for the user's yes before it is removed. */
  let removing = $state<string | null>(null);
  let form = $state({ address: "", name: "", password: "", imap: "", smtp: "", client: "", secret: "" });
  /** Providers this build signs in to by itself; for the others the user brings a client id. */
  let builtIn = $state({ microsoft: true, google: true });
  /** The user switched between password and browser for this provider. */
  let switched = $state(false);

  const domain = $derived(form.address.split("@")[1]?.trim().toLowerCase() ?? "");
  const guess = $derived(known[domain] ?? (domain ? [`imap.${domain}`, `smtp.${domain}`] : ["", ""]));
  const provider = $derived(providerOf(form.imap.trim() || guess[0]));
  /** Signs in in the browser: Microsoft's by default, Google's when asked. */
  const browser = $derived(provider !== null && (provider === "microsoft") !== switched);
  /** Signing in in the browser needs the user's own client: this build has none for it. */
  const ownClient = $derived(browser && (provider === "microsoft" || provider === "google") && !builtIn[provider]);

  async function load() {
    const list = (await attempt(() => call<Status[]>("mail.accounts"))) ?? [];
    status = Object.fromEntries(list.map((s) => [s.account, s]));
  }

  onMount(() => {
    void load();
    void call<typeof builtIn>("mail.sign_ins").then((b) => (builtIn = b)).catch(() => {});
    return onEvent((e) => {
      if (e.topic === "mail.state") status[e.payload.account] = e.payload;
    });
  });

  /** An address already added: a second account for it would only fight the first. */
  const taken = $derived(accounts.some((a) => a.address.trim().toLowerCase() === form.address.trim().toLowerCase()));

  async function add(e: SubmitEvent) {
    e.preventDefault();
    if (taken) return;
    const base = domain.split(".")[0] || "mail";
    let id = base;
    for (let n = 2; accounts.some((a) => a.id === id); n++) id = `${base}${n}`;
    const account: Account = {
      id,
      address: form.address.trim(),
      name: form.name.trim(),
      imap_host: form.imap.trim() || guess[0],
      smtp_host: form.smtp.trim() || guess[1],
    };
    if (browser && provider) account.sign_in = provider;
    if (ownClient) account.oauth_client_id = form.client.trim();
    // Outlook's SMTP is on 587 with STARTTLS only.
    if (account.smtp_host === "smtp-mail.outlook.com") Object.assign(account, { smtp_port: 587, smtp_security: "starttls" });
    const ok = await attempt(async () => {
      await apply(
        [{ id: "mail", path: ["accounts"], value: [...accounts, account] }],
        browser
          ? ownClient && form.secret ? [{ id: "mail", field: `accounts.${id}.oauth_client_secret`, value: form.secret }] : []
          : [{ id: "mail", field: `accounts.${id}.password`, value: form.password }],
      );
      return true;
    });
    if (!ok) return;
    form = { address: "", name: "", password: "", imap: "", smtp: "", client: "", secret: "" };
    switched = false;
    adding = false;
    await load();
    if (browser) await signIn(id);
  }

  /** Opens the provider's sign-in page; the account connects once the user agreed there. */
  async function signIn(id: string) {
    const page = await attempt(() => call<{ url: string }>("mail.sign_in", { account: id }));
    if (page?.url) await openLink(page.url);
  }

  async function remove(id: string) {
    await attempt(() => apply(
      [{ id: "mail", path: ["accounts"], value: accounts.filter((a) => a.id !== id) }],
      [{ id: "mail", field: `accounts.${id}.password`, value: "" }, { id: "mail", field: `accounts.${id}.oauth`, value: "" }],
    ));
    await load();
  }
</script>

<div class="sheet">
  {#if accounts.length === 0 && !adding}
    <p class="muted">{t("mail-none")}</p>
  {/if}
  {#each accounts as a (a.id)}
    {@const s = status[a.id]}
    <div class="account">
      <div>
        <p>{a.address}</p>
        <p class="small" class:bad={!!s?.error}>{s ? t(`mail-state-${s.state}`) : ""}</p>
        {#if s?.state === "sign_in"}
          {#if s.error}<ProblemNote problem={reported(s.error, `mail-state-${s.state}`)} />{/if}
          <div class="signin">
            <button class="btn primary" onclick={() => signIn(a.id)}>{t("mail-sign-in")}</button>
            <small class="muted">{t("tools-sign-in-note")}</small>
          </div>
        {/if}
      </div>
      {#if removing !== a.id}<button class="btn quiet danger" onclick={() => (removing = a.id)}>{t("remove")}</button>{/if}
    </div>
    {#if removing === a.id}
      <Confirm text={t("mail-remove-ask", { address: a.address })} yes={t("remove")}
        onyes={() => ((removing = null), remove(a.id))} onno={() => (removing = null)} />
    {/if}
  {/each}

  {#if adding}
    <form class="stack" onsubmit={add}>
      <label class="field">
        <span>{t("mail-address")}</span>
        <input type="email" bind:value={form.address} required autocomplete="off" aria-invalid={taken} />
        {#if taken}<small class="bad">{t("mail-taken")}</small>{/if}
      </label>
      {#if browser}
        <p class="small muted">{t(`mail-browser-note-${provider}`)}</p>
        {#if ownClient}
          <p class="small bad">{t(`mail-own-client-${provider}`)}</p>
          <label class="field">
            <span>{t("mail-client-id")}</span>
            <input type="text" bind:value={form.client} required autocomplete="off" spellcheck="false" />
          </label>
          {#if provider === "google"}
            <label class="field">
              <span>{t("mail-client-secret")}</span>
              <input type="password" bind:value={form.secret} required autocomplete="off" />
            </label>
          {/if}
        {/if}
      {:else}
        <label class="field">
          <span>{t("mail-password")}</span>
          <input type="password" bind:value={form.password} required autocomplete="off" />
          <small>{t("mail-password-note")}</small>
        </label>
      {/if}
      {#if provider}
        <div><button type="button" class="btn quiet" onclick={() => (switched = !switched)}>{t(browser ? "mail-use-password" : "mail-use-browser")}</button></div>
      {/if}
      <label class="field">
        <span>{t("mail-name")}</span>
        <input type="text" bind:value={form.name} />
      </label>
      <div class="servers">
        <label class="field"><span>{t("mail-imap")}</span><input type="text" bind:value={form.imap} placeholder={guess[0]} spellcheck="false" /></label>
        <label class="field"><span>{t("mail-smtp")}</span><input type="text" bind:value={form.smtp} placeholder={guess[1]} spellcheck="false" /></label>
      </div>
      <div class="row">
        <button class="btn primary" disabled={taken}>{t(browser ? "mail-connect-browser" : "mail-connect")}</button>
        <button type="button" class="btn quiet" onclick={() => (adding = false)}>{t("cancel")}</button>
      </div>
    </form>
  {:else}
    <div><button class="btn" onclick={() => (adding = true)}>{t("mail-add")}</button></div>
  {/if}
</div>

<style>
  .account { display: flex; justify-content: space-between; gap: 1rem; align-items: center; }
  .account p { overflow-wrap: anywhere; }
  .account .small { color: var(--muted); }
  .account .bad, small.bad, p.bad { color: var(--spike); }
  .signin { display: flex; flex-wrap: wrap; align-items: center; gap: 0.6rem; margin-top: 0.4rem; }
  .servers { display: grid; grid-template-columns: 1fr 1fr; gap: 0.8rem; }
  @media (max-width: 30rem) { .servers { grid-template-columns: 1fr; } }
</style>
