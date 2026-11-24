// Removals that wait a few seconds before they happen, with "undo" until then. The view
// hides the thing at once; if the user takes it back, nothing was ever removed.
import { attempt } from "./app.svelte";

export interface Pending { id: number; text: string; undo: () => void }

export const pending = $state<Pending[]>([]);
let next = 0;

/** Shows `text` with an undo for `ms`; then `run` does the removal. `restore` puts the
 *  thing back in the view, on undo or when the removal failed. */
export function later(text: string, run: () => Promise<unknown>, restore: () => void, ms = 5000) {
  const id = ++next;
  const drop = () => {
    const i = pending.findIndex((p) => p.id === id);
    if (i >= 0) pending.splice(i, 1);
  };
  const timer = setTimeout(async () => {
    drop();
    if ((await attempt(async () => (await run(), true))) !== true) restore();
  }, ms);
  pending.push({ id, text, undo: () => (clearTimeout(timer), drop(), restore()) });
}
