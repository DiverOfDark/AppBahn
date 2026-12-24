<!--
  Nothing here yet, said plainly: a title and one sentence on what would
  appear. No illustration, no emoji.
-->
<script lang="ts">
  import type { Snippet } from "svelte";

  let { title, children }: { title: string; children: Snippet } = $props();
</script>

<section class="empty">
  <h2>{title}</h2>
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

  /* A centred line holds no wider than the box: a long name, such as a
     permission in code, wraps anywhere rather than push the page wider. */
  p {
    max-width: 100%;
    overflow-wrap: anywhere;
  }

  h2 {
    font-size: var(--text-md);
    font-weight: 600;
    letter-spacing: 0;
  }
</style>
