<!--
  The quotas and limits of the environment's namespace, read-only, in a
  popover under the toolbar's Quota button. The button carries how full the
  fullest resource is; the popover lists each quota's resources, fullest
  first, as "used of hard" with a meter, then each LimitRange's defaults and
  bounds. Each is headed by its kind and name and says whether the project
  sets it. A resource's name shows whole, never cut. A share of 80% or more
  reads amber, 100% or more red, always with its number beside it.
-->
<script lang="ts">
  import Gauge from "@lucide/svelte/icons/gauge";
  import type { Quotas } from "../lib/api";
  import ToolbarPopover from "./ToolbarPopover.svelte";

  let { quotas }: { quotas: Quotas } = $props();

  /** The fullest resource of every quota. */
  const fullest = $derived(
    quotas.quotas
      .flatMap((q) => q.resources)
      .reduce<number | undefined>(
        (most, r) =>
          most === undefined || r.percent > most ? r.percent : most,
        undefined,
      ),
  );

  function level(percent: number): "full" | "near" | "fine" {
    if (percent >= 100) return "full";
    if (percent >= 80) return "near";
    return "fine";
  }

  function source(project: boolean): string {
    return project ? "set by the project" : "set in the cluster";
  }
</script>

<ToolbarPopover
  name="quota"
  title="Quota"
  label={fullest === undefined ? "Quota" : `Quota, fullest ${fullest}%`}
  width="28rem"
>
  {#snippet button()}
    <Gauge size={16} strokeWidth={1.5} aria-hidden="true" />
    <span class="wide">Quota</span>
    {#if fullest !== undefined}
      <span class="meter small" data-level={level(fullest)} aria-hidden="true">
        <span style:width="{Math.min(fullest, 100)}%"></span>
      </span>
      <span class="share" data-level={level(fullest)} data-quota-fullest>
        {fullest}%
      </span>
    {/if}
  {/snippet}
  {#each quotas.quotas as quota (quota.name + quota.project)}
    <section data-quota-name={quota.name}>
      <h3>
        <span>ResourceQuota</span>
        <span class="mono">{quota.name}</span>
        <span class="source">{source(quota.project)}</span>
      </h3>
      <ul>
        {#each quota.resources as r (r.resource)}
          <li data-quota-resource={r.resource} data-level={level(r.percent)}>
            <span class="mono resource">{r.resource}</span>
            <span class="used">{r.used} of {r.hard}</span>
            <span class="meter" aria-hidden="true">
              <span style:width="{Math.min(r.percent, 100)}%"></span>
            </span>
            <span class="share">{r.percent}%</span>
          </li>
        {/each}
      </ul>
    </section>
  {/each}
  {#each quotas.limits as limits (limits.name + limits.project)}
    <section data-limits-name={limits.name}>
      <h3>
        <span>LimitRange</span>
        <span class="mono">{limits.name}</span>
        <span class="source">{source(limits.project)}</span>
      </h3>
      <table>
        <thead>
          <tr>
            <th scope="col">Resource</th>
            <th scope="col">Request</th>
            <th scope="col">Limit</th>
            <th scope="col">Max</th>
          </tr>
        </thead>
        <tbody>
          {#each limits.items as item (item.of + item.resource)}
            <tr data-limit={`${item.of}/${item.resource}`}>
              <th scope="row" class="mono">
                {item.resource}
                {#if item.of !== "Container"}<span class="of">
                    {item.of}
                  </span>{/if}
              </th>
              <td>{item.defaultRequest ?? "—"}</td>
              <td>{item.defaultLimit ?? "—"}</td>
              <td>{item.max ?? "—"}</td>
            </tr>
          {/each}
        </tbody>
      </table>
      <p class="note">
        Request and Limit are what a container gets when it sets none.
      </p>
    </section>
  {/each}
  {#if quotas.denied && quotas.denied.length > 0}
    <p class="note" data-quota-denied>
      You may not see all of it: you lack
      {#each quotas.denied as permission, i (permission)}{i > 0
          ? ", "
          : ""}<span class="mono">{permission}</span>{/each}.
    </p>
  {/if}
</ToolbarPopover>

<style>
  section + section {
    margin-top: var(--space-2);
    padding-top: var(--space-2);
    border-top: 1px solid var(--border);
  }

  h3 {
    display: flex;
    flex-wrap: wrap;
    gap: var(--space-1);
    align-items: baseline;
    margin: 0 0 var(--space-1);
    font-family: var(--font-body);
    font-size: var(--text-sm);
    font-weight: 500;
    letter-spacing: normal;
  }

  .source,
  .of,
  .note {
    color: var(--text-secondary);
    font-weight: 300;
  }

  .mono {
    font-family: var(--font-mono);
    font-size: var(--text-xs);
  }

  /* One grid for every row, so each column is as wide as its longest
     entry: a resource's name gets the room it needs and wraps only when the
     popover has none. */
  ul {
    display: grid;
    grid-template-columns: auto auto minmax(2rem, 1fr) 2.75rem;
    gap: var(--space-1);
    margin: 0;
    padding: 0;
    list-style: none;
  }

  li {
    display: grid;
    grid-column: 1 / -1;
    grid-template-columns: subgrid;
    align-items: center;
    font-size: var(--text-sm);
  }

  .resource {
    overflow-wrap: anywhere;
  }

  .used {
    font-variant-numeric: tabular-nums;
  }

  .meter {
    display: block;
    height: 6px;
    border: 1px solid var(--border-control);
    border-radius: 2px;
    overflow: hidden;
  }

  .meter.small {
    width: 32px;
  }

  .meter > span {
    display: block;
    height: 100%;
    background: var(--text-secondary);
  }

  .share {
    text-align: right;
    font-variant-numeric: tabular-nums;
  }

  [data-level="near"] .meter > span,
  .meter[data-level="near"] > span {
    background: var(--status-degraded);
  }

  [data-level="full"] .meter > span,
  .meter[data-level="full"] > span {
    background: var(--status-error);
  }

  [data-level="full"] .share,
  .share[data-level="full"] {
    color: var(--status-error);
    font-weight: 500;
  }

  table {
    width: 100%;
    border-collapse: collapse;
    font-size: var(--text-sm);
    font-variant-numeric: tabular-nums;
  }

  th,
  td {
    padding: 2px var(--space-1) 2px 0;
    text-align: left;
    font-weight: 400;
  }

  tbody th {
    border-bottom: 1px solid var(--border);
    color: var(--text-primary);
    text-transform: none;
    letter-spacing: normal;
  }

  thead th {
    color: var(--text-tertiary);
    font-size: var(--text-xs);
  }

  .note {
    margin: var(--space-1) 0 0;
    font-size: var(--text-xs);
  }

  @media (max-width: 640px) {
    .meter.small {
      display: none;
    }

    ul {
      grid-template-columns: auto auto 2.75rem;
    }

    li .meter {
      display: none;
    }
  }
</style>
