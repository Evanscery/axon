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
  /** The settings section, when `fix` is the settings. */
  section?: string;
}

const KINDS = ["config", "no_capability", "contract", "invalid_args", "refused", "store", "json", "io", "plugin"];

/** Known errors by what they say; first match wins. */
const KNOWN: [RegExp, string, Tab?, string?][] = [
  [/there is no mail account/, "problem-no-account", "settings", "mail"],
  [/there is no draft/, "problem-no-draft"],
  [/no account holds mail/, "problem-no-mail"],
  [/at most every \d+ minutes/, "problem-too-often"],
  [/is not a cron expression/, "problem-cron"],
  [/^models: role /, "problem-model", "settings", "service"],
  [/^no such capability: /, "problem-off", "settings"],
];

export function explain(e: unknown): Problem {
  const kind = e instanceof HostError ? e.kind : (e as any)?.kind ?? "plugin";
  const detail = (e as any)?.message ?? String(e);
  for (const [pattern, key, fix, section] of KNOWN) if (pattern.test(detail)) return { text: t(key), detail, fix, section };
  return { text: t(`problem-${KINDS.includes(kind) ? kind : "plugin"}`), detail };
}

/** A problem a plugin reported in its status (a string, not a failed call). Plugins
 *  write the ones they expect from their messages, a sentence in the user's language,
 *  often followed by `: <raw error>`; that sentence is shown and the rest folded away.
 *  Anything else (a raw error from a library) gets the `fallback` sentence. */
export function reported(text: string | null | undefined, fallback = "problem-plugin", fix?: Tab, section?: string): Problem {
  const detail = text ?? "";
  for (const [pattern, key, to, at] of KNOWN) if (pattern.test(detail)) return { text: t(key), detail, fix: to ?? fix, section: at ?? section };
  const head = detail.split(/[:：]\s/)[0].split("：")[0].trim();
  const readable = head.length > 1 && head.length <= 160 && !/^[a-z]/.test(head) && !/[_/\\{}<>=`]|::|os error|\berror\b|\(\w+\)$/i.test(head);
  return { text: readable ? head : t(fallback), detail, fix, section };
}
