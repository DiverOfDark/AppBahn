<!--
  Nothing here yet, said plainly: a title and one sentence on what would
  appear. No illustration, no emoji.
-->
<script lang="ts">
  import type { Snippet } from "svelte";

  let { title, children }: { title: string; children: Snippet } = $props();
</script>

<section class="empty">
  <h1>{title}</h1>
  <p class="text-secondary">{@render children()}</p>
</section>

<style>
  .empty {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: var(--space-1);
    padding: var(--space-6) var(--space-3);
    border: 1px dashed var(--border-strong);
    border-radius: var(--radius-card);
    background: var(--bg-surface);
    text-align: center;
  }

  h1 {
    font-size: var(--text-md);
    font-weight: 600;
    letter-spacing: 0;
  }
</style>
