// What went wrong with a model service, in words the user can act on (models.health,
// models.check).
import { call } from "./host";
import { t } from "./i18n.svelte";

export type Trouble = "key" | "quota" | "busy" | "model" | "unreachable" | "privacy" | "other";
export interface Failing { provider: string; model: string; trouble: Trouble; detail: string; ts: number }
export interface Checked { ok: boolean; provider: string; model: string; trouble?: Trouble; detail?: string }

export const troubleText = (trouble: Trouble | undefined) => t(`trouble-${trouble ?? "other"}`);

/** Providers whose last call failed; empty when the models plugin is not running. */
export const failing = () => call<{ failing: Failing[] }>("models.health").then((h) => h.failing, () => [] as Failing[]);

export const check = (role = "chat") => call<Checked>("models.check", { role });
