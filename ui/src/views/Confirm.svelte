<script lang="ts">
  // A second step for what cannot be taken back: says what will happen, then asks.
  import { t } from "../lib/i18n.svelte";

  let { text, yes, onyes, onno }: { text: string; yes: string; onyes: () => void; onno: () => void } = $props();
</script>

<div class="confirm" role="alertdialog" aria-label={yes}>
  <p class="small">{text}</p>
  <div class="row">
    <button class="btn danger-solid" onclick={onyes}>{yes}</button>
    <button class="btn quiet" onclick={onno}>{t("cancel")}</button>
  </div>
</div>

<style>
  .confirm { display: grid; gap: 0.5rem; background: var(--spike-soft); border-left: 3px solid var(--spike); border-radius: 6px; padding: 0.6rem 0.8rem; }
  .confirm p { margin: 0; }
  .danger-solid { background: var(--spike); border-color: var(--spike); color: var(--paper); font-weight: 600; }
  .row { flex-wrap: wrap; }
</style>
