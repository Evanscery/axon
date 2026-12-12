import { rpc } from "./host";
import { setLocale } from "./i18n.svelte";
import { explain, type Problem } from "./problem";

export interface PluginState {
  id: string;
  name: string;
  state: "started" | "disabled" | "refused" | "failed";
  why?: string;
  detail?: string;
  error?: string;
  missing: string[];
  egress: string | null;
  config: any;
  origin: Record<string, string>;
  schema: any;
  secrets: string[];
}

export interface HostState {
  locale: string;
  locales: string[];
  privacy: "cloud" | "self-hosted" | "on-device";
  ready: boolean;
  plugins: PluginState[];
}

export type Tab = "briefs" | "chat" | "calls" | "tasks" | "settings";

export const app = $state({
  host: null as HostState | null,
  tab: "briefs" as Tab,
  /** A settings section to bring into view once the settings are on screen. */
  section: null as string | null,
  /** What went wrong last, shown until dismissed. */
  error: null as Problem | null,
  advanced: localStorage.getItem("axon.advanced") === "1",
  /** The first-run setup stays on screen until its model answered or the user went on. */
  welcoming: false,
});

function take(state: HostState) {
  app.host = state;
  setLocale(state.locale);
}

/** Goes to a tab, and on the settings tab to one section of it. */
export function open(tab: Tab, section?: string) {
  app.tab = tab;
  app.section = section ?? null;
}

export const plugin = (id: string) => app.host?.plugins.find((p) => p.id === id);

export async function refresh() {
  take(await rpc<HostState>("state"));
}

export interface Change {
  id: string;
  path?: string[];
  value?: unknown;
  disabled?: boolean | null;
}

export interface SecretChange {
  id: string;
  field: string;
  value: string;
}

/** Changes settings; the plugins restart with them. */
export async function apply(changes: Change[], secrets: SecretChange[] = []) {
  take(await rpc<HostState>("apply", { changes, secrets }));
}

export async function setup(params: Record<string, unknown>) {
  take(await rpc<HostState>("setup", params));
}

/** Runs something and shows the reason if it fails. A shown reason stays until the user
 *  closes it or another failure replaces it: a refresh that works must not hide it. */
export async function attempt<T>(work: () => Promise<T>): Promise<T | undefined> {
  try {
    return await work();
  } catch (e) {
    app.error = explain(e);
    return undefined;
  }
}

export function setAdvanced(on: boolean) {
  app.advanced = on;
  localStorage.setItem("axon.advanced", on ? "1" : "0");
}
