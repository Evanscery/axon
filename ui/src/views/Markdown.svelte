<script lang="ts">
  import { openLink } from "../lib/host";
  import { markdown } from "../lib/markdown";

  let { text }: { text: string } = $props();
  const html = $derived(markdown(text));

  /** Links open in the browser, never inside the app. */
  function click(e: MouseEvent) {
    const a = (e.target as HTMLElement).closest("a");
    if (!a?.href) return;
    e.preventDefault();
    void openLink(a.href);
  }
</script>

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
<div class="md" onclick={click}>{@html html}</div>

<style>
  .md { overflow-wrap: anywhere; }
  .md :global(> :first-child) { margin-top: 0; }
  .md :global(> :last-child) { margin-bottom: 0; }
  .md :global(p), .md :global(ul), .md :global(ol), .md :global(pre), .md :global(table), .md :global(blockquote) { margin: 0 0 0.6em; }
  .md :global(h1), .md :global(h2), .md :global(h3), .md :global(h4) { font-size: var(--text-m); font-weight: 650; margin: 0.9em 0 0.3em; }
  .md :global(ul), .md :global(ol) { padding-inline-start: 1.3em; }
  .md :global(li + li) { margin-top: 0.15em; }
  .md :global(code) {
    font-family: ui-monospace, "Cascadia Mono", Consolas, monospace; font-size: 0.9em;
    background: var(--fog); border-radius: 4px; padding: 0.05em 0.3em;
  }
  .md :global(pre) { background: var(--fog); border-radius: 8px; padding: 0.6rem 0.8rem; overflow-x: auto; }
  .md :global(pre code) { background: none; padding: 0; white-space: pre; overflow-wrap: normal; }
  .md :global(blockquote) { border-inline-start: 3px solid var(--line); padding-inline-start: 0.8em; color: var(--muted); }
  .md :global(table) { border-collapse: collapse; display: block; overflow-x: auto; max-width: 100%; }
  .md :global(th), .md :global(td) { border: 1px solid var(--line); padding: 0.3em 0.6em; text-align: start; }
  .md :global(hr) { border: 0; border-top: 1px solid var(--line); margin: 0.8em 0; }
</style>
