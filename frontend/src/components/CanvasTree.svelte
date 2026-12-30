<!--
  The tree the selected node of the canvas unfolds to its right: what its
  instance rendered and what those own, one compact row each, with its
  kind's icon, its name and its health, joined to its owner by a thin line
  in a tertiary colour, which no dependency edge uses. Its box is the
  selected node's: it has the node's Amber Ink edge, a line in Amber Ink
  joins the two, and its head names the node and counts the objects, so
  what is in the node reads apart from the nodes around it. Siblings of
  one kind fold into one row, which shows them on a click. Every row is
  there: the box shows twelve at most and scrolls inside past that, by
  the wheel or as Tab reaches a row. A click on an object's row shows it
  in the sidebar. The rows come right after their node in the Tab order.
-->
<script lang="ts" module>
  import type { TreeRow } from "../lib/tree";

  export type TreeData = {
    rows: TreeRow[];
    /** The node's name, which the list is named after. */
    owner: string;
    /** How many objects the tree holds, folded or not. */
    objects: number;
    /** How far left of the tree the node's right edge is. */
    lead: number;
    /** The object the sidebar shows, as its address names it. */
    shown: string;
    /** A row of an object, a fold or the last row, clicked. */
    onrow: (row: TreeRow) => void;
  };
</script>

<script lang="ts">
  import { Status } from "@appbahn/design";
  import ChevronDown from "@lucide/svelte/icons/chevron-down";
  import ChevronRight from "@lucide/svelte/icons/chevron-right";
  import type { Node, NodeProps } from "@xyflow/svelte";
  import { signal } from "../lib/health";
  import type { Health } from "../lib/api";
  import { kindIcon } from "../lib/kinds";
  import { objectRef, TREE, treeHeight } from "../lib/tree";

  let { data }: NodeProps<Node<TreeData, "tree">> = $props();

  const height = $derived(treeHeight(data.rows.length));
  const mid = (i: number) => TREE.pad + i * TREE.row + TREE.row / 2;
  /** Where a row of `depth` starts its icon. */
  const start = (depth: number) => TREE.pad + depth * TREE.indent + 16;

  /** The lines from each row's owner, which scroll with the rows: down
   * from under the owner's icon, then right to the row; for the node
   * itself, from the first row. */
  const lines = $derived(
    data.rows.map((r, i) => {
      const x = start(r.depth) - 8;
      const from = r.owner < 0 ? mid(0) : mid(r.owner) + 8;
      return `M ${x} ${from} V ${mid(i)} H ${x + 8}`;
    }),
  );

  function status(health: string | null | undefined) {
    return health ? signal[health as Health] : undefined;
  }
</script>

<div
  class="tree nodrag nopan nowheel"
  style:height="{height}px"
  data-canvas-tree={data.owner}
>
  <!-- From the node's edge to the tree's. -->
  <svg
    class="lines lead"
    aria-hidden="true"
    width={data.lead}
    {height}
    style:left="{-data.lead}px"
  >
    <path d="M 0 {TREE.head / 2} H {data.lead}" />
  </svg>
  <p class="head" aria-hidden="true" data-tree-head>
    <span class="owner">{data.owner}</span>
    <span class="count">
      {data.objects}
      {data.objects === 1 ? "object" : "objects"}
    </span>
  </p>
  <div class="rows" data-tree-rows>
    <svg
      class="lines"
      aria-hidden="true"
      width={TREE.width}
      height={data.rows.length * TREE.row + 2 * TREE.pad}
    >
      {#each lines as d, i (i)}
        <path {d} />
      {/each}
    </svg>
    <ul aria-label="What {data.owner} runs in Kubernetes">
      {#each data.rows as r (r.key)}
        <li style:--start="{start(r.depth)}px">
          {#if r.type === "object"}
            {@const Icon = kindIcon(r.item.kind)}
            {@const s = status(r.item.health)}
            <button
              type="button"
              class="row"
              aria-current={objectRef(r.item) === data.shown
                ? "true"
                : undefined}
              data-tree-row={r.item.name}
              data-kind={r.item.kind}
              data-depth={r.depth}
              onclick={() => data.onrow(r)}
            >
              <Icon size={16} strokeWidth={1.5} aria-hidden="true" />
              <span class="name" title={r.item.name}>
                <span class="visually-hidden">{r.item.kind}</span>
                {r.item.name}
              </span>
              {#if s}<Status status={s} />{/if}
            </button>
          {:else}
            {@const Icon = kindIcon(r.kind)}
            {@const s = status(r.health)}
            {@const Chevron = r.open ? ChevronDown : ChevronRight}
            <button
              type="button"
              class="row fold"
              aria-expanded={r.open}
              data-tree-fold={r.kind}
              data-count={r.count}
              data-depth={r.depth}
              onclick={() => data.onrow(r)}
            >
              <Icon size={16} strokeWidth={1.5} aria-hidden="true" />
              <span class="name">
                <span aria-hidden="true">{r.kind} ×{r.count}</span>
                <span class="visually-hidden">{r.count} of kind {r.kind}</span>
              </span>
              <Chevron
                class="chevron"
                size={16}
                strokeWidth={1.5}
                aria-hidden="true"
              />
              {#if s}<Status status={s} />{/if}
            </button>
          {/if}
        </li>
      {/each}
    </ul>
  </div>
</div>

<style>
  /* The selected node's box: its edge is the node's. */
  .tree {
    position: relative;
    display: flex;
    flex-direction: column;
    box-sizing: border-box;
    width: 100%;
    border: 1px solid var(--accent-text);
    border-radius: var(--radius-card);
    background: var(--bg-surface);
    cursor: default;
  }

  .lines {
    position: absolute;
    top: 0;
    left: 0;
    pointer-events: none;
  }

  .lines path {
    fill: none;
    stroke: var(--text-tertiary);
    stroke-width: 1;
  }

  /* Over the tree's own edge, so the line meets the box. */
  .lead {
    top: -1px;
  }

  .lead path {
    stroke: var(--accent-text);
  }

  .head {
    display: flex;
    flex: none;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-1);
    box-sizing: border-box;
    height: var(--space-4);
    margin: 0;
    padding: 0 var(--space-1) 0 var(--space-2);
    border-bottom: 1px solid var(--border);
    font-size: var(--text-xs);
  }

  .owner {
    min-width: 0;
    overflow: hidden;
    color: var(--accent-text);
    font-weight: 600;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .count {
    flex: none;
    color: var(--text-secondary);
  }

  /* Past what the box shows, the rows scroll inside it, and the canvas
     stays where it is. */
  .rows {
    position: relative;
    flex: 1;
    box-sizing: border-box;
    min-height: 0;
    padding: var(--space-1) 0;
    overflow-x: hidden;
    overflow-y: auto;
    overscroll-behavior: contain;
  }

  ul {
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .row {
    position: relative;
    display: flex;
    align-items: center;
    gap: var(--space-1);
    box-sizing: border-box;
    width: 100%;
    height: var(--space-4);
    padding: 0 var(--space-1) 0 var(--start);
    border: none;
    background: transparent;
    color: var(--text-primary);
    font: inherit;
    font-size: var(--text-sm);
    text-align: left;
    cursor: pointer;
  }

  .row :global(svg) {
    flex: none;
    color: var(--text-secondary);
  }

  .row:hover,
  .row[aria-current="true"] {
    background: var(--bg-raised);
  }

  .row[aria-current="true"] .name {
    color: var(--accent-text);
  }

  .row:focus-visible {
    outline: 2px solid var(--accent-text);
    outline-offset: -2px;
  }

  .name {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    font-family: var(--font-mono);
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .fold .name {
    font-family: var(--font-body);
    font-weight: 500;
  }

  .row :global(.status) {
    flex: none;
  }
</style>
