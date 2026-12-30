<!--
  The project page's sidebar, docked at the canvas's right and as tall as
  it: 560 pixels wide at first, which its left edge resizes, by a drag or
  the arrow keys, from 480 pixels to half the window, and which this
  browser remembers. Its head holds its close button; what it shows
  scrolls below. Below 640 pixels it is a sheet over the whole screen.
-->
<script lang="ts">
  import { IconButton } from "@appbahn/design";
  import X from "@lucide/svelte/icons/x";
  import type { Snippet } from "svelte";
  import { keepWidth, keptWidth } from "../lib/sidebar-width";

  let {
    label,
    closeLabel,
    onclose,
    children,
    form = false,
    ...rest
  }: {
    /** Whether it holds a form, whose head and actions stick to its top
     * and bottom with the room around them a form panel has. */
    form?: boolean;
    /** What it is called, for assistive technology. */
    label: string;
    /** Its close button's name. */
    closeLabel: string;
    onclose: () => void;
    children: Snippet;
    [attribute: `data-${string}`]: string | undefined;
    id?: string;
  } = $props();

  const MIN = 480;
  const START = 560;
  /** How far an arrow key resizes it, and with Shift. */
  const STEP = 16;
  const LEAP = 64;

  let windowWidth = $state(innerWidth);
  const max = $derived(Math.max(MIN, Math.floor(windowWidth / 2)));

  /** The width asked for; it shows held between the bounds. */
  let asked = $state(keptWidth(START));
  const width = $derived(Math.min(max, Math.max(MIN, Math.round(asked))));

  function keep(to: number) {
    asked = Math.min(max, Math.max(MIN, to));
    keepWidth(asked);
  }

  /** The pointer dragging its edge: where it started, and the width. */
  let dragging: { x: number; width: number } | undefined = $state();

  function down(event: PointerEvent) {
    if (event.button !== 0) return;
    event.preventDefault();
    dragging = { x: event.clientX, width };
    (event.currentTarget as HTMLElement).setPointerCapture(event.pointerId);
  }

  function move(event: PointerEvent) {
    if (!dragging) return;
    // The edge is on the left: dragging it left widens the sidebar.
    keep(dragging.width + dragging.x - event.clientX);
  }

  function up() {
    dragging = undefined;
  }

  function key(event: KeyboardEvent) {
    const by = event.shiftKey ? LEAP : STEP;
    const to =
      event.key === "ArrowLeft"
        ? width + by
        : event.key === "ArrowRight"
          ? width - by
          : event.key === "Home"
            ? MIN
            : event.key === "End"
              ? max
              : undefined;
    if (to === undefined) return;
    event.preventDefault();
    keep(to);
  }
</script>

<svelte:window bind:innerWidth={windowWidth} />

<aside
  class="sidebar"
  class:dragging={!!dragging}
  aria-label={label}
  style:--width="{width}px"
  data-sidebar
  {...rest}
>
  <!-- A focusable separator is a window splitter, which ARIA counts as a
       widget the keyboard moves; Svelte's check knows only its static
       form. -->
  <!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions -->
  <div
    class="edge"
    role="separator"
    aria-orientation="vertical"
    aria-label="Resize the sidebar"
    aria-valuemin={MIN}
    aria-valuemax={max}
    aria-valuenow={width}
    aria-keyshortcuts="ArrowLeft ArrowRight Home End"
    tabindex="0"
    data-sidebar-resize
    onpointerdown={down}
    onpointermove={move}
    onpointerup={up}
    onpointercancel={up}
    onkeydown={key}
  ></div>
  <div class="head">
    <IconButton
      label={closeLabel}
      icon={X}
      onclick={onclose}
      data-sidebar-close
    />
  </div>
  <div class="body" class:form>
    {@render children()}
  </div>
</aside>

<style>
  .sidebar {
    position: relative;
    display: flex;
    flex: none;
    flex-direction: column;
    box-sizing: border-box;
    width: var(--width);
    min-height: 0;
    border-left: 1px solid var(--border-strong);
    background: var(--bg-surface);
  }

  /* Its left edge, which a drag or the arrow keys resize it by: wider than
     the line it sits on, to be easy to take. */
  .edge {
    position: absolute;
    top: 0;
    bottom: 0;
    left: -5px;
    z-index: 2;
    width: 9px;
    cursor: col-resize;
    touch-action: none;
  }

  .edge:hover,
  .dragging .edge {
    background: linear-gradient(
      to right,
      transparent 4px,
      var(--accent-text) 4px,
      var(--accent-text) 5px,
      transparent 5px
    );
  }

  .edge:focus-visible {
    outline: 2px solid var(--accent-text);
    outline-offset: -2px;
  }

  .dragging {
    user-select: none;
  }

  /* The close button stays in view while what it shows scrolls. */
  .head {
    display: flex;
    flex: none;
    justify-content: flex-end;
    padding: var(--space-1) var(--space-1) 0;
  }

  .body {
    flex: 1;
    min-height: 0;
    overflow: auto;
    padding: 0 var(--space-3) var(--space-3);
  }

  .body.form {
    padding-top: var(--space-3);
  }

  /* A sheet over the whole screen, on a phone. */
  @media (max-width: 640px) {
    .sidebar {
      position: fixed;
      inset: 0;
      z-index: 20;
      width: auto;
      border-left: none;
    }

    .edge {
      display: none;
    }

    .body {
      padding: 0 var(--space-2) var(--space-2);
    }
  }
</style>
