<!--
  A button of the canvas's toolbar and the popover it opens under the
  toolbar, at the page's right: titled, on the overlay surface. The button
  again, Escape or a click outside closes it, and Escape gives the button
  back the focus. The button carries `data-<name>-toggle` and the popover
  `data-<name>`. On a phone the button's label gives way; a `compact`
  button is then its icon alone.
-->
<script lang="ts">
  import type { Snippet } from "svelte";

  let {
    name,
    title,
    label = title,
    width = "24rem",
    compact = false,
    button,
    children,
  }: {
    /** Names its element ids and data attributes. */
    name: string;
    /** The popover's heading and the button's tooltip. */
    title: string;
    /** The button's accessible name. */
    label?: string;
    /** The popover's width, as far as the window allows. */
    width?: string;
    compact?: boolean;
    button: Snippet;
    children: Snippet;
  } = $props();

  let open = $state(false);

  const id = $derived(`canvas-${name}`);

  function toggled(event: ToggleEvent) {
    open = event.newState === "open";
  }
</script>

<button
  type="button"
  class="button ghost"
  class:compact
  aria-label={label}
  {title}
  aria-expanded={open}
  aria-controls={id}
  popovertarget={id}
  {...{ [`data-${name}-toggle`]: "" }}
>
  {@render button()}
</button>
<div
  {id}
  class="popover"
  style:--width={width}
  popover="auto"
  role="dialog"
  aria-labelledby="{id}-title"
  ontoggle={toggled}
  {...{ [`data-${name}`]: "" }}
>
  <h2 id="{id}-title">{title}</h2>
  {@render children()}
</div>

<style>
  .button[aria-expanded="true"] {
    background: var(--bg-raised);
    color: var(--text-primary);
  }

  /* Under the toolbar, at the page's right: below the 48-pixel top bar
     and the 48-pixel toolbar. */
  .popover {
    position: fixed;
    inset: calc(2 * var(--space-6) + var(--space-1)) var(--space-2) auto auto;
    width: min(var(--width), calc(100vw - 2 * var(--space-1)));
    max-height: calc(100vh - 2 * var(--space-6) - var(--space-3));
    overflow: auto;
    box-sizing: border-box;
    margin: 0;
    padding: var(--space-2);
    border: 1px solid var(--border-strong);
    border-radius: var(--radius-card);
    background: var(--bg-overlay);
    color: var(--text-primary);
    box-shadow: var(--shadow-float);
  }

  h2 {
    margin: 0 0 var(--space-1);
    font-family: var(--font-body);
    font-size: var(--text-sm);
    font-weight: 600;
    letter-spacing: normal;
  }

  @media (max-width: 640px) {
    .popover {
      right: var(--space-1);
    }

    .button :global(.wide) {
      display: none;
    }

    .compact {
      width: var(--space-4);
      padding: 0;
      justify-content: center;
    }
  }
</style>
