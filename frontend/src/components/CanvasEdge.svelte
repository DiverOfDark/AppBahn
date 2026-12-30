<!--
  One edge of the project canvas: a filled slot, from the handle of the
  instance whose slot it is to what fills it, drawn as track: 1-pixel
  right-angled lines with 4-pixel corners, entering the side of what fills
  it that faces the handle, so it never runs back through either node. An
  edge to a resource another namespace grants is dashed, as that node is.
  The handle names its slot, so the edge has no label of its own, except
  an entry of the slot `*`, whose handle reads "+ uses": its label names
  the entry. A click on the edge, or on its label, opens, in the sidebar,
  the variables that read what fills the slot. The edge is out of the Tab
  order, which goes through the nodes in reading order: the keyboard
  reaches its variables from the node's view, which lists what it uses,
  and from the Wire dialog of the node whose slot it is.

  The person's pending changes show on the edges too: a slot a change
  fills is an edge of its own, dashed in Amber Ink and labelled
  "pending", and one a change empties, or fills anew, is struck through
  in a tertiary colour. A click on either opens the review at that
  change.
-->
<script lang="ts">
  import {
    BaseEdge,
    EdgeLabel,
    getSmoothStepPath,
    Position,
    useInternalNode,
    type EdgeProps,
  } from "@xyflow/svelte";
  import type { CanvasEdge } from "../lib/canvas";
  import type { Rect } from "../lib/extent";
  import { CORNER, entryPoint, entrySide, LEAD } from "../lib/track";
  import { currentNamespace } from "../lib/namespace.svelte";
  import { reviewChange } from "../lib/pending.svelte";
  import { navigate, param } from "../lib/router.svelte";
  import { sidebarAddress } from "../lib/selection.svelte";

  let {
    id,
    data,
    label,
    markerEnd,
    source,
    target,
    sourceX,
    sourceY,
    targetX,
    targetY,
    targetPosition,
  }: EdgeProps<CanvasEdge> = $props();

  const from = useInternalNode(() => ({ id: source }));
  const to = useInternalNode(() => ({ id: target }));

  /** A node's box on the map, once drawn. */
  function box(n: typeof from.current): Rect | undefined {
    const w = n?.measured.width ?? n?.width;
    const h = n?.measured.height ?? n?.height;
    if (!n || !w || !h) return undefined;
    return { ...n.internals.positionAbsolute, width: w, height: h };
  }

  /** Where it ends: the middle of the side of what fills the slot that
   * faces the handle; until both nodes are drawn, their left side. */
  const end = $derived.by(() => {
    const s = box(from.current);
    const t = box(to.current);
    if (!s || !t) {
      return { x: targetX, y: targetY, side: targetPosition };
    }
    const side = entrySide(s, { x: sourceX }, t);
    return { ...entryPoint(t, side), side: side as Position };
  });

  const path = $derived(
    getSmoothStepPath({
      sourceX,
      sourceY,
      sourcePosition: Position.Right,
      targetX: end.x,
      targetY: end.y,
      targetPosition: end.side,
      borderRadius: CORNER,
      offset: LEAD,
    }),
  );

  /** The change it waits for: one that fills the slot so, or one that
   * empties it. */
  const change = $derived(data?.pending ?? data?.removed);
  const look = $derived(
    data?.pending ? "pending" : data?.removed ? "removed" : "",
  );
  /** Its own arrowhead, in its colour, while a change waits. */
  const arrow = $derived(`arrow-${id.replace(/[^A-Za-z0-9_-]/g, "_")}`);
</script>

{#if look}
  <defs>
    <marker
      id={arrow}
      class="arrow {look}"
      viewBox="-10 -10 20 20"
      markerWidth="16"
      markerHeight="16"
      markerUnits="userSpaceOnUse"
      orient="auto-start-reverse"
      refX="0"
      refY="0"
    >
      <polyline points="-5,-4 0,0 -5,4 -5,-4" />
    </marker>
  </defs>
{/if}
<BaseEdge
  {id}
  path={path[0]}
  markerEnd={look ? `url(#${arrow})` : markerEnd}
  class={[data?.shared ? "shared" : "", look].filter(Boolean).join(" ") ||
    undefined}
  interactionWidth={LEAD}
/>
{#if !label}
  <!-- An edge without a label still has, in the middle of its track, a
       place a click surely lands, above every other edge as labels are:
       a square with nothing drawn, which opens its variables as any part
       of it does. -->
  <EdgeLabel
    x={path[1]}
    y={path[2]}
    class="hit"
    data-edge-mark
    data-edge={id}
    data-slot={data?.edge.slot}
    data-entry={data?.edge.entry}
    data-source={data?.edge.source}
    data-target={data?.edge.target}
  >
    <button
      type="button"
      class="nopan"
      tabindex="-1"
      aria-label="{data?.says}: its variables"
      aria-pressed={param("edge") === data?.edge.id}
      data-edge-open={data?.edge.id}
      onclick={() => {
        if (data)
          navigate(
            sidebarAddress(param("namespace") || currentNamespace(), {
              edge: data.edge.id,
            }),
          );
      }}
    ></button>
  </EdgeLabel>
{:else}
  <EdgeLabel
    x={path[1]}
    y={path[2]}
    class={["slot", data?.shared ? "shared" : "", look]
      .filter(Boolean)
      .join(" ")}
    data-edge-mark
    data-edge={id}
    data-pending-edge={data?.pending}
    data-removed-edge={data?.removed}
    data-slot={data?.edge.slot}
    data-entry={data?.edge.entry}
    data-source={data?.edge.source}
    data-target={data?.edge.target}
  >
    {#if change}
      <button
        type="button"
        class="nopan"
        tabindex="-1"
        aria-label={data?.pending
          ? `${data.says}: pending, open its change in the review`
          : `${data?.says}: a pending change stops it, open it in the review`}
        data-edge-change={change}
        onclick={() => reviewChange(change)}
      >
        {label}
      </button>
    {:else}
      <button
        type="button"
        class="nopan"
        tabindex="-1"
        aria-label="{data?.says}: its variables"
        aria-pressed={param("edge") === data?.edge.id}
        data-edge-open={data?.edge.id}
        onclick={() => {
          if (data)
            navigate(
              sidebarAddress(param("namespace") || currentNamespace(), {
                edge: data.edge.id,
              }),
            );
        }}
      >
        {label}
      </button>
    {/if}
  </EdgeLabel>
{/if}

<style>
  .arrow polyline {
    stroke-width: 1;
    stroke-linejoin: round;
  }

  .arrow.pending polyline {
    fill: var(--accent-text);
    stroke: var(--accent-text);
  }

  .arrow.removed polyline {
    fill: var(--text-tertiary);
    stroke: var(--text-tertiary);
  }

  button {
    padding: 0;
    border: none;
    background: none;
    color: inherit;
    font: inherit;
    cursor: pointer;
  }

  button:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 4px;
  }
</style>
