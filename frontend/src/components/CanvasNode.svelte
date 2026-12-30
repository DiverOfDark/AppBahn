<!--
  One node of the project canvas: a resource, with its template's icon, its
  name, its state and the template version it runs; an app also shows its
  address. Its name is a link to its view, which covers the whole node, so
  a click anywhere on it, or Enter on it, selects it, and the sidebar opens
  on its view; a click with ⌘ or Ctrl, or with the middle button, opens
  its own page, where the link goes. Tab reaches it. A resource
  another namespace grants is dashed, and says where it comes from and
  whether this namespace's claim on it is ready.

  A node that is not ready says why as its third line, in a few words,
  and all of it in its tooltip; one whose reason says something failed is
  ERROR, with a red edge. Its link describes it to assistive technology:
  why it is not ready, what it uses and what uses it.

  Its edge is neutral, and stays so under the pointer: Amber Ink marks only
  the node selected, with the box of its tree, one in its move mode and
  one that takes a dragged slot. An app's name is heavier than a resource's.

  An instance's slots are handles on its right, each labelled with its
  slot, which the edges of what fills them leave from: dragging one onto
  another node fills the slot. While a slot is dragged, the nodes that may
  fill it light up, and the others turn to a quiet edge and tertiary text,
  still legible, and refuse it; the whole node takes the drop. Its
  Wire button, or W on its link, does the same from the keyboard, in a
  dialog. The slot `*` reads "+ uses".

  Dragging the node moves it. From the keyboard it moves in its move mode
  alone, which M on its link or its Move button starts: the arrow keys
  then move it a step of the grid, four with Shift, Enter puts it down
  and Escape puts it back; the canvas saves where it stands. A bare arrow
  key moves nothing. With the person's changes to it waiting, a tag
  counts them and opens the review at the first. In the canvas's
  overview it only shows: nothing on it moves or wires.
-->
<script lang="ts">
  import { IconButton, Status } from "@appbahn/design";
  import Cable from "@lucide/svelte/icons/cable";
  import Move from "@lucide/svelte/icons/move";
  import { Handle, Position, type NodeProps } from "@xyflow/svelte";
  import ExternalLink from "@lucide/svelte/icons/external-link";
  import { nodeMoves, nodeStatus, type CanvasNode } from "../lib/canvas";
  import { canvasActions, canvasView } from "../lib/canvasView.svelte";
  import { select } from "../lib/selection.svelte";
  import { template, templateOfKind, titleOf } from "../lib/templates.svelte";
  import { accepts, ports } from "../lib/wire";
  import { reviewChange } from "../lib/pending.svelte";
  import { canvasEdit } from "../lib/wiring.svelte";
  import TemplateIcon from "./TemplateIcon.svelte";

  let { data }: NodeProps<CanvasNode> = $props();

  const node = $derived(data.node);
  const instance = $derived(data.instance);
  const t = $derived(
    instance
      ? template(instance.template)
      : templateOfKind(node.kind, node.crd),
  );
  const status = $derived(nodeStatus(node, instance));
  /** Why it is not ready, for one of the namespace's instances. */
  const why = $derived(instance?.why ?? undefined);
  const version = $derived(instance?.templateVersion);

  /** Its slots' handles, for one of the namespace's instances. */
  const slots = $derived(ports(node));
  /** Whether the person may fill its slots: change it, outside the
   * overview, which only shows. */
  const wirable = $derived(
    slots.length > 0 && !!instance?.edit?.allowed && !canvasView.overview,
  );
  /** While a slot is dragged: whether this node may fill it. */
  const drag = $derived(canvasEdit.dragging);
  const lit = $derived(
    drag && drag.from.id !== node.id
      ? accepts(drag.from, drag.slot, node)
      : undefined,
  );

  /** Its view, when the person may read it. */
  const view = $derived(
    node.readable && node.crd
      ? `/instances?${new URLSearchParams({
          namespace: node.namespace ?? data.namespace,
          kind: node.crd,
          name: node.name,
        }).toString()}`
      : undefined,
  );

  /** The address an app serves at: its first output shown as a link. */
  const address = $derived(
    node.app
      ? instance?.outputs.find(
          (o) =>
            o.link &&
            !o.masked &&
            !o.secret &&
            /^https?:\/\//.test(o.value ?? ""),
        )?.value
      : undefined,
  );

  /** How far an arrow key moves the node in its move mode. */
  const STEP = 16;
  const arrows: Record<string, [number, number]> = {
    ArrowLeft: [-1, 0],
    ArrowRight: [1, 0],
    ArrowUp: [0, -1],
    ArrowDown: [0, 1],
  };

  /** Whether it is in its move mode. */
  const moving = $derived(canvasView.moving === node.id);

  /** In its move mode, an arrow key moves the node, Shift four times as
   * far, Enter puts it down and Escape puts it back; M on its link starts
   * the mode. */
  function keys(event: KeyboardEvent) {
    if (canvasView.overview || event.altKey || event.ctrlKey || event.metaKey)
      return;
    if (moving) {
      const d = arrows[event.key];
      if (d) {
        event.preventDefault();
        const step = event.shiftKey ? STEP * 4 : STEP;
        nodeMoves.nudge?.(node.id, d[0] * step, d[1] * step);
      } else if (event.key === "Enter" || event.key === "Escape") {
        event.preventDefault();
        nodeMoves.end?.(node.id, event.key === "Escape");
      }
      return;
    }
    if (event.shiftKey || !(event.currentTarget as Element).matches("a.name"))
      return;
    const key = event.key.toLowerCase();
    if (key === "m") {
      event.preventDefault();
      nodeMoves.start?.(node.id);
    } else if (key === "w" && wirable) {
      event.preventDefault();
      canvasEdit.wire = { from: node };
    }
  }

  /** The focus leaving the node puts it down where it stands. */
  function left(event: FocusEvent) {
    const to = event.relatedTarget as Node | null;
    if (moving && !(event.currentTarget as Element).contains(to)) {
      nodeMoves.end?.(node.id, false);
    }
  }

  /** The Move button starts the move mode, or puts the node down. */
  function toggleMove() {
    if (moving) nodeMoves.end?.(node.id, false);
    else nodeMoves.start?.(node.id);
  }

  /** A plain click, or Enter, on its link selects it; any other click
   * keeps the link's own page. */
  function open(event: MouseEvent) {
    if (
      event.button !== 0 ||
      event.metaKey ||
      event.ctrlKey ||
      event.shiftKey ||
      event.altKey ||
      canvasView.overview
    ) {
      return;
    }
    event.preventDefault();
    select(data.namespace, node.id);
  }

  /** Brings the whole node into the view when the keyboard reaches it:
   * the browser scrolls only its link into view, which is its name. */
  function shown(event: FocusEvent) {
    if (canvasView.overview || canvasActions.quiet) return;
    (event.currentTarget as HTMLElement)
      .closest(".svelte-flow__node")
      ?.scrollIntoView({ block: "nearest", inline: "nearest" });
  }
</script>

<Handle
  type="target"
  id="drop"
  class="drop"
  position={Position.Left}
  isConnectableStart={false}
  isConnectableEnd={lit === true}
  aria-hidden="true"
/>
<div
  class="resource"
  class:shared={!!node.namespace}
  class:app={node.app}
  class:wirable
  class:accepts={lit === true}
  class:refuses={lit === false}
  class:selected={data.selected}
  class:broken={status === "error"}
  class:moving
  data-accepts={lit === undefined ? undefined : String(lit)}
  data-node={node.id}
  data-instance={node.name}
  data-kind={node.kind}
  data-state={instance?.state}
  data-status={status}
  data-shared={node.namespace}
  data-app={node.app ? "" : undefined}
  data-moving={moving ? "" : undefined}
  data-pending={data.pending?.count}
  onfocusin={shown}
  onfocusout={left}
>
  <TemplateIcon icon={t?.icon ?? (node.app ? "app" : undefined)} size={32} />
  <div class="body">
    <div class="top">
      {#if view}
        <a
          class="name"
          href={view}
          onclick={open}
          aria-current={data.selected ? "true" : undefined}
          draggable="false"
          title={why ? `${node.name}: ${why.detail}` : node.name}
          aria-keyshortcuts={wirable ? "M W" : "M"}
          onkeydown={keys}
          aria-describedby={[
            why ? `why-${node.id}` : "",
            data.relations ? `relations-${node.id}` : "",
            moving ? `moving-${node.id}` : "",
          ]
            .filter(Boolean)
            .join(" ") || undefined}
        >
          {node.name}
        </a>
      {:else}
        <span
          class="name"
          title={why ? `${node.name}: ${why.detail}` : node.name}
        >
          {node.name}
        </span>
      {/if}
      <Status {status} />
    </div>
    {#if data.relations}
      <span class="visually-hidden" id="relations-{node.id}">
        {data.relations}
      </span>
    {/if}
    <p class="facts">
      <span>{titleOf(t, node.kind)}</span>
      {#if version}
        <span class="version" title="Template version">v{version}</span>
      {/if}
      {#if node.namespace}
        <span data-claim>{node.ready ? "claim ready" : "claim not ready"}</span>
      {/if}
      {#each instance?.columns ?? [] as c, n (n)}
        <span data-cell={c.name} title={c.name}>{c.value ?? "–"}</span>
      {/each}
    </p>
    {#if node.namespace}
      <p class="facts" data-grant>
        <span class="from">
          Granted from <span class="mono">{node.namespace}</span>
        </span>
      </p>
    {:else if why}
      <p class="why" data-why={why.source} data-failed={why.failed}>
        <span aria-hidden="true">{why.short}</span>
        <span class="visually-hidden" id="why-{node.id}">
          {why.short}: {why.detail}
        </span>
      </p>
    {:else if address}
      <a
        class="address nodrag"
        href={address}
        target="_blank"
        rel="noopener noreferrer"
        draggable="false"
      >
        <span class="cut">
          {address.replace(/^https?:\/\//, "").replace(/\/$/, "")}
        </span>
        <ExternalLink size={12} strokeWidth={1.5} aria-hidden="true" />
      </a>
    {/if}
  </div>
  {#if wirable || (view && !canvasView.overview)}
    <!-- The Wire button comes first in the Tab order; Move shows left of
         it, on hover, on the focus and in the move mode. -->
    <span class="tools nodrag">
      {#if wirable}
        <IconButton
          label="Wire {node.name}"
          title="Wire {node.name} (W)"
          aria-keyshortcuts="W"
          icon={Cable}
          aria-haspopup="dialog"
          data-wire={node.name}
          onclick={() => (canvasEdit.wire = { from: node })}
        />
      {/if}
      {#if view && !canvasView.overview}
        <span class="move">
          <IconButton
            label="Move {node.name}"
            icon={Move}
            aria-pressed={moving}
            aria-keyshortcuts="M"
            data-move={node.name}
            onkeydown={keys}
            onclick={toggleMove}
          />
        </span>
      {/if}
    </span>
  {/if}
  {#if moving}
    <span class="moving-says" id="moving-{node.id}">
      Moving: arrow keys, then Enter
    </span>
  {/if}
  {#if data.pending && !canvasView.overview}
    <button
      type="button"
      class="tag nodrag"
      data-pending-tag={data.pending.count}
      aria-label="{data.pending.count} pending {data.pending.count === 1
        ? 'change'
        : 'changes'} to {node.name}: review"
      onclick={() => data.pending && reviewChange(data.pending.change)}
    >
      {data.pending.count} pending
    </button>
  {/if}
</div>
<Handle
  type="source"
  position={Position.Right}
  isConnectable={false}
  aria-hidden="true"
/>
{#each slots as port, i (port)}
  <Handle
    type="source"
    id={port}
    class={wirable ? "port" : "port fixed"}
    position={Position.Right}
    isConnectableStart={wirable}
    isConnectableEnd={false}
    style="top: {((i + 1) / (slots.length + 1)) * 100}%"
    aria-hidden="true"
    data-port={port}
    title={wirable ? `Drag ${port} onto what fills it` : port}
  >
    {port === "*" ? "+ uses" : port}
  </Handle>
{/each}

<style>
  .resource {
    position: relative;
    display: flex;
    gap: var(--space-1);
    box-sizing: border-box;
    width: 100%;
    height: 100%;
    padding: var(--space-1);
    border: 1px solid var(--border-strong);
    border-radius: var(--radius-card);
    background: var(--bg-surface);
    color: var(--text-primary);
    text-align: left;
  }

  .shared {
    border-style: dashed;
    border-color: var(--border-control);
    background: var(--bg-base);
  }

  .resource:hover,
  .resource:focus-within {
    border-color: var(--border-control);
  }

  /* Clear of the Wire button. */
  .wirable .facts,
  .wirable .why,
  .wirable .address {
    margin-right: calc(var(--space-4) + var(--space-1));
  }

  /* The address is a link, so nothing may cover it: while Move shows, it
     ends before that button too. */
  .resource:has(.move):hover .address,
  .resource:has(.move):focus-within .address,
  .moving .address {
    margin-right: calc(var(--space-4) + var(--space-1));
  }

  .wirable:has(.move):hover .address,
  .wirable:has(.move):focus-within .address,
  .wirable.moving .address {
    margin-right: calc(2 * (var(--space-4) + var(--space-1)));
  }

  /* A node whose reason says something failed. */
  .broken,
  .broken:hover,
  .broken:focus-within {
    border-color: var(--status-error);
  }

  /* The node whose view the sidebar shows. */
  .selected,
  .selected:hover {
    border-color: var(--accent-text);
  }

  /* While a slot is dragged: a node that takes it lights up, its edge in
     Amber Ink on a raised bench; one that refuses it goes quiet, a plain
     edge and tertiary text, still legible. */
  .accepts,
  .accepts:hover {
    border-color: var(--accent-text);
    background: var(--bg-raised);
  }

  .refuses,
  .refuses:hover {
    border-color: var(--border);
  }

  .refuses,
  .refuses .name,
  .refuses .facts,
  .refuses .why,
  .refuses .address,
  .refuses :global(.status),
  .refuses :global(.tile) {
    color: var(--text-tertiary);
  }

  .tools {
    /* Above the link that covers the node. */
    position: absolute;
    right: var(--space-1);
    bottom: var(--space-1);
    z-index: 1;
    display: flex;
    flex-direction: row-reverse;
    gap: var(--space-1);
  }

  /* Move shows on hover, on the focus and in the move mode, over the
     facts it then hides; an app's address ends before it. */
  .move {
    border-radius: var(--radius-btn);
    background: var(--bg-surface);
    opacity: 0;
  }

  .resource:hover .move,
  .resource:focus-within .move,
  .moving .move {
    opacity: 1;
  }

  /* In its move mode: a dashed Amber Ink edge, and what moves it. */
  .moving,
  .moving:hover {
    border-style: dashed;
    border-color: var(--accent-text);
  }

  .moving-says {
    position: absolute;
    bottom: calc(100% + var(--space-1));
    left: 0;
    padding: 0 var(--space-1);
    border-radius: var(--radius-input);
    background: var(--bg-raised);
    color: var(--text-primary);
    font-size: var(--text-xs);
    line-height: 20px;
    white-space: nowrap;
  }

  /* The person's changes waiting: a tag on the node's top edge. */
  .tag {
    position: absolute;
    top: -10px;
    right: var(--space-2);
    z-index: 1;
    height: 20px;
    padding: 0 var(--space-1);
    border: 1px dashed var(--accent-text);
    border-radius: var(--radius-input);
    background: var(--bg-surface);
    color: var(--accent-text);
    font: 500 var(--text-xs) / 1 var(--font-body);
    cursor: pointer;
  }

  .tag:hover {
    background: var(--bg-raised);
  }

  .tag:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 2px;
  }

  /* The line height spaces the lines. */
  .body {
    display: flex;
    flex: 1;
    flex-direction: column;
    min-width: 0;
  }

  .top {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-1);
  }

  .name {
    overflow: hidden;
    font-weight: 500;
    color: var(--text-primary);
    text-decoration: none;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  /* An app is told from a resource by weight, beside its icon. */
  .app .name {
    font-weight: 600;
  }

  /* The link covers the node, so a click anywhere opens the view. */
  a.name::after {
    content: "";
    position: absolute;
    inset: 0;
  }

  a.name:focus-visible {
    outline: none;
  }

  .resource:has(a.name:focus-visible) {
    outline: 2px solid var(--accent);
    outline-offset: 2px;
  }

  /* One line of facts, cut with an ellipsis where the node ends. */
  .facts {
    display: block;
    overflow: hidden;
    margin: 0;
    font-size: var(--text-xs);
    color: var(--text-secondary);
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .facts > span + span::before {
    content: "·";
    margin: 0 var(--space-1);
    color: var(--text-tertiary);
  }

  .version {
    color: var(--text-tertiary);
  }

  /* Why it is not ready: a secondary line, cut short; its tooltip has
     all of it. */
  .why {
    overflow: hidden;
    margin: 0;
    font-size: var(--text-xs);
    font-weight: 300;
    color: var(--text-secondary);
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  /* The address, cut with an ellipsis, its icon after it. */
  .address {
    /* Above the link that covers the node. */
    position: relative;
    z-index: 1;
    display: flex;
    align-items: center;
    gap: var(--space-1);
    max-width: max-content;
    min-width: 0;
    font-size: var(--text-xs);
    font-weight: 500;
    white-space: nowrap;
  }

  .address :global(svg) {
    flex: none;
  }

  .cut {
    display: block;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .from {
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .mono {
    font-family: var(--font-mono);
  }

  .resource :global(.status) {
    flex: none;
  }
</style>
