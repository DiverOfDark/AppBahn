<!--
  A text button. Primary is the one amber action on a screen; secondary is
  outlined; ghost is for toolbars. Sentence case labels ("Create project").
-->
<script lang="ts">
  import type { Snippet } from "svelte";
  import type { HTMLButtonAttributes } from "svelte/elements";

  interface Props extends HTMLButtonAttributes {
    variant?: "primary" | "secondary" | "ghost";
    children: Snippet;
  }

  let {
    variant = "secondary",
    type = "button",
    children,
    ...rest
  }: Props = $props();
</script>

<button class="button {variant}" {type} {...rest}>{@render children()}</button>

<style>
  .button {
    display: inline-flex;
    align-items: center;
    gap: var(--space-1);
    padding: 7px var(--space-2);
    border: 1px solid transparent;
    border-radius: var(--radius-btn);
    font: 500 var(--text-sm) / 1 var(--font-body);
    cursor: pointer;
  }

  .button:disabled {
    opacity: 0.4;
    cursor: not-allowed;
  }

  .primary {
    background: var(--accent);
    color: var(--accent-fg);
  }

  .primary:hover:not(:disabled) {
    background: var(--accent-hover);
  }

  .secondary {
    background: transparent;
    color: var(--text-primary);
    border-color: var(--border-control);
  }

  .secondary:hover:not(:disabled) {
    color: var(--accent-text);
    border-color: var(--accent-text);
  }

  .ghost {
    background: transparent;
    color: var(--text-secondary);
  }

  .ghost:hover:not(:disabled) {
    background: var(--bg-raised);
    color: var(--text-primary);
  }
</style>
