<!--
  What the canvas's marks mean, in a popover under the toolbar's Legend
  button: a dashed node, a slot's handle, a pending edge, a struck edge,
  and each status word. Legend again, Escape or a click outside closes it,
  and Escape gives Legend back the focus.
-->
<script lang="ts">
  import { Status, type StatusKind } from "@appbahn/design";
  import Shapes from "@lucide/svelte/icons/shapes";
  import ToolbarPopover from "./ToolbarPopover.svelte";

  const statuses: { status: StatusKind; says: string }[] = [
    { status: "ready", says: "Runs as asked." },
    { status: "pending", says: "On its way; the line under it says why." },
    { status: "degraded", says: "Runs, short of what was asked." },
    { status: "error", says: "Something failed; the node's edge is red." },
    { status: "stopped", says: "Does not run." },
  ];
</script>

<ToolbarPopover name="legend" title="Legend" compact>
  {#snippet button()}
    <Shapes size={16} strokeWidth={1.5} aria-hidden="true" />
    <span class="wide">Legend</span>
  {/snippet}
  <ul>
    <li data-legend-item="granted">
      <span class="mark"><span class="granted"></span></span>
      <span>A dashed node is granted from another namespace.</span>
    </li>
    <li data-legend-item="slot">
      <span class="mark"><span class="port">db</span></span>
      <span>A slot: drag it onto what it should use.</span>
    </li>
    <li data-legend-item="uses">
      <span class="mark"><span class="port">+ uses</span></span>
      <span>Uses any number of resources, each under a name.</span>
    </li>
    <li data-legend-item="pending">
      <span class="mark">
        <svg width="40" height="8" aria-hidden="true">
          <line class="pending" x1="0" y1="4" x2="40" y2="4" />
        </svg>
      </span>
      <span>A pending change fills this slot, once applied.</span>
    </li>
    <li data-legend-item="struck">
      <span class="mark">
        <svg width="40" height="8" aria-hidden="true">
          <line class="struck" x1="0" y1="4" x2="40" y2="4" />
        </svg>
      </span>
      <span>
        A pending change empties this slot; its label is <s>struck</s>.
      </span>
    </li>
    {#each statuses as s (s.status)}
      <li data-legend-item={s.status}>
        <span class="mark"><Status status={s.status} /></span>
        <span>{s.says}</span>
      </li>
    {/each}
  </ul>
</ToolbarPopover>

<style>
  ul {
    display: flex;
    flex-direction: column;
    gap: var(--space-1);
    margin: 0;
    padding: 0;
    list-style: none;
  }

  li {
    display: grid;
    grid-template-columns: 6rem minmax(0, 1fr);
    gap: var(--space-2);
    align-items: center;
    font-size: var(--text-sm);
  }

  .mark {
    display: flex;
    align-items: center;
  }

  .granted {
    width: 40px;
    height: 24px;
    border: 1px dashed var(--border-control);
    border-radius: var(--radius-card);
    background: var(--bg-base);
  }

  .port {
    display: inline-flex;
    align-items: center;
    height: 20px;
    padding: 0 var(--space-1);
    border: 1px solid var(--border-control);
    border-radius: var(--radius-input);
    background: var(--bg-raised);
    font: 500 var(--text-xs) / 1 var(--font-mono);
    white-space: nowrap;
  }

  line {
    stroke-width: 1;
  }

  .pending {
    stroke: var(--accent-text);
    stroke-dasharray: 6 4;
  }

  .struck {
    stroke: var(--text-tertiary);
  }

  s {
    color: var(--text-secondary);
  }
</style>
