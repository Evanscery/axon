// The one door to the assistant. On a device it is Tauri IPC, in a browser the dev
// server; nothing else in the UI knows which.

export interface BusEvent {
  id: string;
  ts: number;
  topic: string;
  source: string;
  corr?: string | null;
  payload: any;
}

export class HostError extends Error {
  constructor(
    public kind: string,
    message: string,
  ) {
    super(message);
  }
}

const tauri = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

export async function rpc<T = any>(method: string, params: unknown = {}): Promise<T> {
  if (tauri) {
    const { invoke } = await import("@tauri-apps/api/core");
    try {
      return await invoke<T>("rpc", { method, params });
    } catch (e: any) {
      throw new HostError(e?.kind ?? "plugin", e?.message ?? String(e));
    }
  }
  const res = await fetch("/rpc", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ method, params }),
  });
  const body = await res.json().catch(() => null);
  if (!body) throw new HostError("io", `HTTP ${res.status}`);
  if (body.error) throw new HostError(body.error.kind, body.error.message);
  return body.result as T;
}

/** Whether this is the app on a device (not a browser against the dev server). */
export const onDevice = tauri;

/** Asks the shell itself, for what only the app has (start with the system). */
export async function shell<T = any>(command: string, args: Record<string, unknown> = {}): Promise<T | undefined> {
  if (!tauri) return undefined;
  const { invoke } = await import("@tauri-apps/api/core");
  return invoke<T>(command, args);
}

/** Opens a link in the system's browser. */
export async function openLink(url: string) {
  if (tauri) {
    const { openUrl } = await import("@tauri-apps/plugin-opener");
    await openUrl(url);
  } else {
    window.open(url, "_blank", "noreferrer");
  }
}

/** Calls a capability as the user. */
export const call = <T = any>(capability: string, args: unknown = {}) =>
  rpc<T>("invoke", { capability, arguments: args });

type Listener = (e: BusEvent) => void;
const listeners = new Set<Listener>();
let started = false;

async function start() {
  started = true;
  const deliver = (e: BusEvent) => listeners.forEach((l) => l(e));
  if (tauri) {
    const { listen } = await import("@tauri-apps/api/event");
    await listen<BusEvent>("axon:event", (m) => deliver(m.payload));
    return;
  }
  const open = () => {
    const source = new EventSource("/events");
    source.onmessage = (m) => deliver(JSON.parse(m.data));
    source.onerror = () => {
      source.close();
      setTimeout(open, 2000);
    };
  };
  open();
}

/** Every event on the assistant's bus. Returns the function that stops listening. */
export function onEvent(listener: Listener): () => void {
  listeners.add(listener);
  if (!started) void start();
  return () => listeners.delete(listener);
}
