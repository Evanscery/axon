<script lang="ts">
  // One problem: the sentence, a way to where it is fixed, and the original words folded away.
  import { app, open } from "../lib/app.svelte";
  import { t } from "../lib/i18n.svelte";
  import type { Problem } from "../lib/problem";

  let { problem }: { problem: Problem } = $props();
</script>

<div class="problem-note">
  <p>{problem.text}</p>
  {#if problem.fix && (problem.fix !== app.tab || problem.section)}
    <button type="button" class="btn quiet go" onclick={() => open(problem.fix!, problem.section)}>{t(`problem-go-${problem.fix}`)}</button>
  {/if}
  {#if problem.detail && problem.detail !== problem.text}
    <details><summary class="small muted">{t("details")}</summary><p class="small muted raw">{problem.detail}</p></details>
  {/if}
</div>

<style>
  .problem-note { display: grid; gap: 0.25rem; justify-items: start; min-width: 0; }
  .problem-note p { margin: 0; }
  .go { padding-inline: 0; white-space: nowrap; }
  .raw { overflow-wrap: anywhere; user-select: text; }
  summary { cursor: pointer; }
</style>
