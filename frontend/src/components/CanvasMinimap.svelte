<!--
  The canvas's minimap, shown while its map is larger than the view: the
  whole map small, each node a square in its status's colour, and the part
  the view shows outlined. A press or a drag on it scrolls the view there.
  The pointer's alone: the keyboard reaches each node by Tab, and the
  command palette shows any of them.
-->
<script lang="ts">
  import type { StatusKind } from "@appbahn/design";
  import type { Rect } from "../lib/extent";

  let {
    nodes,
    width,
    height,
    view,
    onjump,
  }: {
    /** Each node, in the scrolled map's pixels, with its status. */
    nodes: { id: string; rect: Rect; status: StatusKind }[];
    /** The scrolled map's size. */
    width: number;
    height: number;
    /** What the view shows of it. */
    view: Rect;
    /** Scrolls the view so this point of the scrolled map is in its
     * middle. */
    onjump: (x: number, y: number) => void;
  } = $props();

  /** The minimap's largest size. */
  const MAX_WIDTH = 192;
  const MAX_HEIGHT = 128;
  /** A node's square is never smaller than this. */
  const SQUARE = 4;

  const scale = $derived(
    Math.min(MAX_WIDTH / Math.max(width, 1), MAX_HEIGHT / Math.max(height, 1)),
  );

  let dragging = false;

  function jump(event: PointerEvent) {
    const box = (event.currentTarget as HTMLElement).getBoundingClientRect();
    onjump(
      (event.clientX - box.left) / scale,
      (event.clientY - box.top) / scale,
    );
  }
</script>

<div
  class="minimap"
  aria-hidden="true"
  data-minimap
  style:width="{Math.round(width * scale)}px"
  style:height="{Math.round(height * scale)}px"
  onpointerdown={(event) => {
    if (event.button !== 0) return;
    dragging = true;
    (event.currentTarget as HTMLElement).setPointerCapture(event.pointerId);
    jump(event);
  }}
  onpointermove={(event) => {
    if (dragging) jump(event);
  }}
  onpointerup={() => (dragging = false)}
  onpointercancel={() => (dragging = false)}
>
  <svg width="100%" height="100%">
    {#each nodes as n (n.id)}
      {@const side = Math.max(SQUARE, n.rect.height * scale)}
      <rect
        class="node {n.status}"
        data-minimap-node={n.id}
        x={(n.rect.x + n.rect.width / 2) * scale - side / 2}
        y={(n.rect.y + n.rect.height / 2) * scale - side / 2}
        width={side}
        height={side}
        rx="1"
      />
    {/each}
    <rect
      class="view"
      x={view.x * scale + 0.5}
      y={view.y * scale + 0.5}
      width={Math.max(0, view.width * scale - 1)}
      height={Math.max(0, view.height * scale - 1)}
    />
  </svg>
</div>

<style>
  .minimap {
    position: absolute;
    right: var(--space-2);
    bottom: var(--space-2);
    z-index: 4;
    box-sizing: content-box;
    border: 1px solid var(--border-strong);
    border-radius: var(--radius-card);
    background: var(--bg-surface);
    cursor: pointer;
    touch-action: none;
  }

  svg {
    display: block;
  }

  .node {
    fill: var(--status-stopped);
  }

  .ready {
    fill: var(--status-ready);
  }

  .pending {
    fill: var(--status-pending);
  }

  .building {
    fill: var(--status-building);
  }

  .degraded {
    fill: var(--status-degraded);
  }

  .error {
    fill: var(--status-error);
  }

  /* Stopped is a hollow ring, as its status dot is. */
  .stopped {
    fill: none;
    stroke: var(--status-stopped);
    stroke-width: 1.5;
  }

  .view {
    fill: none;
    stroke: var(--accent-text);
    stroke-width: 1;
  }
</style>
