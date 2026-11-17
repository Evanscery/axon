// The same Fluent files the kernel reads, so a notification written in the background
// and the screen it opens speak one language.
import { FluentBundle, FluentResource, type FluentVariable } from "@fluent/bundle";

// ui.ftl: the screens; settings.ftl: the names of the settings in the advanced form.
const files = import.meta.glob<string>("../../../locales/*/{ui,settings}.ftl", {
  query: "?raw",
  import: "default",
  eager: true,
});

const bundles = new Map<string, FluentBundle>();
for (const [path, text] of Object.entries(files)) {
  const locale = path.split("/").at(-2)!;
  if (!bundles.has(locale)) bundles.set(locale, new FluentBundle(locale, { useIsolating: false }));
  bundles.get(locale)!.addResource(new FluentResource(text));
}

/** Each language under its own name. */
export const languages: [string, string][] = [
  ["zh-CN", "简体中文"],
  ["en", "English"],
  ["ja", "日本語"],
];

const current = $state({ locale: "en" });

export function setLocale(locale: string) {
  current.locale = bundles.has(locale) ? locale : "en";
  document.documentElement.lang = current.locale;
}

export const locale = () => current.locale;

function format(bundle: FluentBundle | undefined, key: string, args?: Record<string, FluentVariable>) {
  const message = bundle?.getMessage(key);
  return message?.value ? bundle!.formatPattern(message.value, args) : null;
}

export function t(key: string, args?: Record<string, FluentVariable>): string {
  return format(bundles.get(current.locale), key, args) ?? format(bundles.get("en"), key, args) ?? key;
}

/** A message that may not exist, for labels looked up by a computed key. */
export function maybe(key: string): string | null {
  return format(bundles.get(current.locale), key) ?? format(bundles.get("en"), key);
}

export function time(ms: number): string {
  const d = new Date(ms);
  const sameDay = new Date().toDateString() === d.toDateString();
  return new Intl.DateTimeFormat(current.locale, sameDay
    ? { hour: "2-digit", minute: "2-digit" }
    : { month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" }).format(d);
}
