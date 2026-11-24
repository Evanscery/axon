// What went wrong, in the user's language. The host's errors are written for developers;
// the user gets one sentence by kind (and for the few they meet most, by what it was), and
// the original text only under "details".
import { HostError } from "./host";
import { t } from "./i18n.svelte";
import type { Tab } from "./app.svelte";

export interface Problem {
  /** One sentence the user can act on. */
  text: string;
  /** The error as the host wrote it. */
  detail: string;
  /** Where the user can do something about it. */
  fix?: Tab;
}

const KINDS = ["config", "no_capability", "contract", "invalid_args", "refused", "store", "json", "io", "plugin"];

/** Known errors by what they say; first match wins. */
const KNOWN: [RegExp, string, Tab?][] = [
  [/there is no mail account/, "problem-no-account", "settings"],
  [/there is no draft/, "problem-no-draft"],
  [/no account holds mail/, "problem-no-mail"],
  [/at most every \d+ minutes/, "problem-too-often"],
  [/is not a cron expression/, "problem-cron"],
  [/^models: role /, "problem-model", "settings"],
  [/^no such capability: /, "problem-off", "settings"],
];

export function explain(e: unknown): Problem {
  const kind = e instanceof HostError ? e.kind : (e as any)?.kind ?? "plugin";
  const detail = (e as any)?.message ?? String(e);
  for (const [pattern, key, fix] of KNOWN) if (pattern.test(detail)) return { text: t(key), detail, fix };
  return { text: t(`problem-${KINDS.includes(kind) ? kind : "plugin"}`), detail };
}
