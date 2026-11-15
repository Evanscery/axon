<script lang="ts">
  import { onMount } from "svelte";
  import { apply, attempt, plugin } from "../lib/app.svelte";
  import { call, onEvent } from "../lib/host";
  import { t } from "../lib/i18n.svelte";

  interface Account { id: string; address: string; name?: string; imap_host: string; smtp_host: string }
  interface Status { account: string; state: string; error?: string | null }

  // Servers of the common providers, so most people type an address and a password.
  const known: Record<string, [string, string]> = {
    "gmail.com": ["imap.gmail.com", "smtp.gmail.com"],
    "googlemail.com": ["imap.gmail.com", "smtp.gmail.com"],
    "outlook.com": ["outlook.office365.com", "smtp-mail.outlook.com"],
    "hotmail.com": ["outlook.office365.com", "smtp-mail.outlook.com"],
    "live.com": ["outlook.office365.com", "smtp-mail.outlook.com"],
    "icloud.com": ["imap.mail.me.com", "smtp.mail.me.com"],
    "me.com": ["imap.mail.me.com", "smtp.mail.me.com"],
    "yahoo.com": ["imap.mail.yahoo.com", "smtp.mail.yahoo.com"],
    "yahoo.co.jp": ["imap.mail.yahoo.co.jp", "smtp.mail.yahoo.co.jp"],
    "qq.com": ["imap.qq.com", "smtp.qq.com"],
    "163.com": ["imap.163.com", "smtp.163.com"],
    "126.com": ["imap.126.com", "smtp.126.com"],
    "fastmail.com": ["imap.fastmail.com", "smtp.fastmail.com"],
  };

  const accounts = $derived<Account[]>(plugin("mail")?.config?.accounts ?? []);
  let status = $state<Record<string, Status>>({});
  let adding = $state(false);
  let form = $state({ address: "", name: "", password: "", imap: "", smtp: "" });

  const domain = $derived(form.address.split("@")[1]?.trim().toLowerCase() ?? "");
  const guess = $derived(known[domain] ?? (domain ? [`imap.${domain}`, `smtp.${domain}`] : ["", ""]));

  async function load() {
    const list = (await attempt(() => call<Status[]>("mail.accounts"))) ?? [];
    status = Object.fromEntries(list.map((s) => [s.account, s]));
  }

  onMount(() => {
    void load();
    return onEvent((e) => {
      if (e.topic === "mail.state") status[e.payload.account] = e.payload;
    });
  });

  async function add(e: SubmitEvent) {
    e.preventDefault();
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
    const ok = await attempt(async () => {
      await apply(
        [{ id: "mail", path: ["accounts"], value: [...accounts, account] }],
        [{ id: "mail", field: `accounts.${id}.password`, value: form.password }],
      );
      return true;
    });
    if (!ok) return;
    form = { address: "", name: "", password: "", imap: "", smtp: "" };
    adding = false;
    await load();
  }

  async function remove(id: string) {
    await attempt(() => apply(
      [{ id: "mail", path: ["accounts"], value: accounts.filter((a) => a.id !== id) }],
      [{ id: "mail", field: `accounts.${id}.password`, value: "" }],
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
        <p class="small" class:bad={!!s?.error} title={s?.error ?? undefined}>{s ? t(`mail-state-${s.state}`) : ""}</p>
      </div>
      <button class="btn quiet danger" onclick={() => remove(a.id)}>{t("remove")}</button>
    </div>
  {/each}

  {#if adding}
    <form class="stack" onsubmit={add}>
      <label class="field">
        <span>{t("mail-address")}</span>
        <input type="email" bind:value={form.address} required autocomplete="off" />
      </label>
      <label class="field">
        <span>{t("mail-password")}</span>
        <input type="password" bind:value={form.password} required autocomplete="off" />
        <small>{t("mail-password-note")}</small>
      </label>
      <label class="field">
        <span>{t("mail-name")}</span>
        <input type="text" bind:value={form.name} />
      </label>
      <div class="servers">
        <label class="field"><span>{t("mail-imap")}</span><input type="text" bind:value={form.imap} placeholder={guess[0]} spellcheck="false" /></label>
        <label class="field"><span>{t("mail-smtp")}</span><input type="text" bind:value={form.smtp} placeholder={guess[1]} spellcheck="false" /></label>
      </div>
      <div class="row">
        <button class="btn primary">{t("mail-connect")}</button>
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
  .account .bad { color: var(--spike); }
  .servers { display: grid; grid-template-columns: 1fr 1fr; gap: 0.8rem; }
  @media (max-width: 30rem) { .servers { grid-template-columns: 1fr; } }
</style>
