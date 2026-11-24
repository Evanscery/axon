// Senders the user muted: wake's `rules.blocked`, stored without asking anyone. A hard
// rule, so "don't tell me about this" works from the next mail on, and is undone here too.
import { apply, plugin } from "./app.svelte";

/** The bare address of `Name <a@b>`, lower case. */
export const address = (from: string) => (from.match(/<([^>]+)>/)?.[1] ?? from).trim().toLowerCase();

export const muted = (): string[] => plugin("wake")?.config?.rules?.blocked ?? [];

const save = (list: string[]) => apply([{ id: "wake", path: ["rules", "blocked"], value: list }]);

export async function mute(from: string) {
  const a = address(from);
  if (a && !muted().some((m) => m.toLowerCase() === a)) await save([...muted(), a]);
  return a;
}

export const unmute = (a: string) => save(muted().filter((m) => m.toLowerCase() !== a.toLowerCase()));
