<script lang="ts">
  import { pending } from "../lib/undo.svelte";
  import { t } from "../lib/i18n.svelte";
</script>

{#if pending.length}
  <div class="undo" role="status" aria-live="polite">
    {#each pending as p (p.id)}
      <p><span>{p.text}</span><button class="btn quiet" onclick={p.undo}>{t("undo")}</button></p>
    {/each}
  </div>
{/if}

<style>
  .undo {
    position: fixed; z-index: 20; left: 50%; transform: translateX(-50%); bottom: calc(1.2rem + env(safe-area-inset-bottom));
    display: grid; gap: 0.4rem; width: min(100% - 2rem, 28rem);
  }
  p {
    margin: 0; display: flex; align-items: center; justify-content: space-between; gap: 0.8rem;
    background: var(--ink); color: var(--paper); border-radius: 8px; padding: 0.45rem 0.5rem 0.45rem 0.9rem;
    box-shadow: 0 4px 16px rgb(0 0 0 / 0.18);
  }
  span { overflow-wrap: anywhere; min-width: 0; }
  button { color: var(--paper); font-weight: 600; white-space: nowrap; }
</style>
