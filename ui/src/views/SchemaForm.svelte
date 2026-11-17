<script lang="ts">
  // Every setting a plugin declares, drawn from its config schema. The hand-made pages
  // cover what most people need; this covers the rest without a line of UI per field.
  import { apply, attempt, type PluginState } from "../lib/app.svelte";
  import { locale, maybe, t } from "../lib/i18n.svelte";
  import Self from "./SchemaForm.svelte";

  let { plugin, schema = plugin.schema, path = [] }: { plugin: PluginState; schema?: any; path?: string[] } = $props();

  function resolve(s: any): any {
    if (!s || typeof s !== "object") return {};
    if (s.$ref) {
      const name = String(s.$ref).split("/").pop()!;
      return { ...resolve(plugin.schema?.$defs?.[name]), ...s, $ref: undefined };
    }
    const options = s.anyOf ?? s.oneOf;
    if (options && !options.every((o: any) => "const" in o)) {
      const real = options.filter((o: any) => o.type !== "null");
      if (real.length === 1) return { ...resolve(real[0]), description: s.description, default: s.default, "x-level": s["x-level"] };
    }
    return s;
  }

  function kind(s: any): "group" | "choice" | "flag" | "number" | "secret" | "text" | "json" {
    const type = Array.isArray(s.type) ? s.type.find((x: string) => x !== "null") : s.type;
    if (s.enum || s.oneOf?.every((o: any) => "const" in o)) return "choice";
    if (s["x-secret"]) return "secret";
    if (type === "object" && s.properties) return "group";
    if (type === "boolean") return "flag";
    if (type === "integer" || type === "number") return "number";
    if (type === "string") return "text";
    return "json";
  }

  const choices = (s: any): string[] => s.enum ?? s.oneOf.map((o: any) => o.const);
  const fields = $derived(Object.entries<any>(resolve(schema).properties ?? {}).map(([name, raw]) => {
    const s = resolve(raw);
    return { name, s, kind: kind(s), at: [...path, name] };
  }));

  const value = (at: string[], s: any) => at.reduce((v, k) => v?.[k], plugin.config) ?? s.default;
  const origin = (at: string[]) => {
    const dotted = at.join(".");
    const own = plugin.origin[dotted] ?? Object.entries(plugin.origin).find(([k]) => k.startsWith(dotted + "."))?.[1];
    return own ?? "default";
  };
  const label = (at: string[]) => maybe(`cfg-${plugin.name}-${at.join("-")}`) ?? at.at(-1)!.replaceAll("_", " ");
  // In the user's language when there is a translation; else the settings' own text.
  const note = (at: string[], s: any): string | undefined => {
    const key = `cfg-${plugin.name}-${at.join("-")}-note`;
    return (locale() !== "en" ? maybe(key) : null) ?? s.description ?? maybe(key) ?? undefined;
  };
  const isSet = (at: string[]) => plugin.secrets.includes(at.join("."));

  const set = (at: string[], v: unknown) => attempt(() => apply([{ id: plugin.id, path: at, value: v }]));
  const reset = (at: string[]) => attempt(() => apply([{ id: plugin.id, path: at }]));
  const secret = (at: string[], v: string) => attempt(() => apply([], [{ id: plugin.id, field: at.join("."), value: v }]));

  function json(at: string[], text: string, input: HTMLTextAreaElement) {
    try {
      input.setCustomValidity("");
      void set(at, JSON.parse(text));
    } catch {
      input.setCustomValidity(t("settings-json-invalid"));
      input.reportValidity();
    }
  }
</script>

<div class="fields">
  {#each fields as f (f.name)}
    {#if f.kind === "group"}
      <fieldset>
        <legend>{label(f.at)}</legend>
        <Self {plugin} schema={f.s} path={f.at} />
      </fieldset>
    {:else}
      {@const v = value(f.at, f.s)}
      {@const from = origin(f.at)}
      <label class="field" class:flag={f.kind === "flag"}>
        <span>
          {label(f.at)}
          {#if from === "evolved"}<em>{t("settings-learned")}</em>{:else if from === "user"}<em class="yours">{t("settings-yours")}</em>{/if}
        </span>
        {#if f.kind === "choice"}
          <select value={v} onchange={(e) => set(f.at, e.currentTarget.value)}>
            {#each choices(f.s) as c}<option value={c}>{c}</option>{/each}
          </select>
        {:else if f.kind === "flag"}
          <input type="checkbox" checked={!!v} onchange={(e) => set(f.at, e.currentTarget.checked)} />
        {:else if f.kind === "number"}
          <input type="number" step="any" value={v} onchange={(e) => set(f.at, Number(e.currentTarget.value))} />
        {:else if f.kind === "secret"}
          <input type="password" autocomplete="off" placeholder={isSet(f.at) ? t("settings-secret-set") : t("settings-secret-unset")}
            onchange={(e) => secret(f.at, e.currentTarget.value)} />
        {:else if f.kind === "text"}
          <input type="text" value={v ?? ""} spellcheck="false" onchange={(e) => set(f.at, e.currentTarget.value)} />
        {:else}
          <textarea spellcheck="false" rows="4" value={JSON.stringify(v ?? null, null, 2)} onchange={(e) => json(f.at, e.currentTarget.value, e.currentTarget)}></textarea>
        {/if}
        {#if note(f.at, f.s)}<small>{note(f.at, f.s)}</small>{/if}
        {#if from === "user" || from === "evolved"}
          <button type="button" class="btn quiet reset" onclick={() => reset(f.at)}>{t("settings-reset")}</button>
        {/if}
      </label>
    {/if}
  {/each}
</div>

<style>
  .fields { display: grid; gap: 1rem; }
  fieldset { border: 0; border-left: 2px solid var(--line); margin: 0; padding: 0 0 0 0.9rem; min-width: 0; }
  legend { padding: 0; font-weight: 650; font-size: var(--text-m); margin-bottom: 0.5rem; float: left; width: 100%; }
  legend + :global(*) { clear: both; }
  .field > span { display: flex; gap: 0.5rem; align-items: baseline; }
  em { font-style: normal; font-weight: 400; color: var(--stain); }
  em.yours { color: var(--muted); }
  .flag { grid-template-columns: 1fr auto; align-items: center; }
  .flag small { grid-column: 1 / -1; }
  .reset { justify-self: start; font-size: var(--text-s); margin-inline: -0.5rem; padding-block: 0.1rem; }
  textarea { font-family: ui-monospace, "Cascadia Mono", Consolas, monospace; font-size: var(--text-s); }
</style>
