<!--
  A paragraph cut to two lines, with More after it while it is cut, which
  shows all of it, and Less then, which cuts it again. It measures itself
  as its width or its text changes, so More shows only when something is
  cut.
-->
<script lang="ts">
  import type { Snippet } from "svelte";

  let { children }: { children: Snippet } = $props();

  let paragraph: HTMLParagraphElement | undefined = $state();
  let open = $state(false);
  let cut = $state(false);

  $effect(() => {
    const p = paragraph;
    if (!p) return;
    const measure = () => {
      if (!open) cut = p.scrollHeight > p.clientHeight + 1;
    };
    measure();
    // A new message can need more lines at the same size, which no resize
    // reports, so a change to the text measures it again too.
    const resized = new ResizeObserver(measure);
    resized.observe(p);
    const changed = new MutationObserver(measure);
    changed.observe(p, { childList: true, subtree: true, characterData: true });
    return () => {
      resized.disconnect();
      changed.disconnect();
    };
  });
</script>

<div class="clamped">
  <p bind:this={paragraph} class:open data-clamped={open ? undefined : ""}>
    {@render children()}
  </p>
  {#if cut || open}
    <button
      type="button"
      class="more"
      aria-expanded={open}
      data-more
      onclick={() => (open = !open)}
    >
      {open ? "Less" : "More"}
    </button>
  {/if}
</div>

<style>
  .clamped {
    min-width: 0;
  }

  p {
    display: -webkit-box;
    margin: 0;
    overflow: hidden;
    overflow-wrap: anywhere;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 2;
    line-clamp: 2;
  }

  p.open {
    display: block;
  }

  .more {
    padding: 0;
    border: none;
    background: none;
    color: var(--accent-text);
    font: 500 var(--text-xs) / 1.5 var(--font-body);
    cursor: pointer;
  }

  .more:hover {
    text-decoration: underline;
  }

  .more:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 2px;
  }
</style>
