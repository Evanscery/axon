// Names the user knows for things the program keys by id: a model service, a mail account.
// Ids (`own`, `device`, `example2`) never reach the screen.
import { plugin } from "./app.svelte";
import { maybe, t } from "./i18n.svelte";

/** A model service: its product name, or the host of a self-run server. */
export function serviceName(provider: string | undefined): string {
  if (!provider) return "";
  const known = maybe(`service-${provider}`);
  if (known) return known;
  const url = plugin("models")?.config?.providers?.[provider]?.base_url as string | undefined;
  if (url) {
    try {
      return new URL(url).host;
    } catch {
      /* not a URL: fall through */
    }
  }
  return t("service-custom");
}

/** A mail account: its address. */
export function accountName(id: string): string {
  const accounts = (plugin("mail")?.config?.accounts ?? []) as { id: string; address: string }[];
  return accounts.find((a) => a.id === id)?.address ?? id;
}
