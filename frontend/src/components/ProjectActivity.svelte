<!--
  A project's latest changes of state, newest first, from its instances'
  conditions, without the templates' notes, which an instance's Activity
  tab shows: each a status dot, the instance, what changed and when. The
  change to not ready says why, in words; each is cut to two lines, with
  More to read the rest.
-->
<script lang="ts">
  import Clamped from "./Clamped.svelte";
  import { ago } from "../lib/age";
  import { changes } from "../lib/activity";
  import type { Instance } from "../lib/api";
  import { link } from "../lib/router.svelte";
  import { template, titleOf } from "../lib/templates.svelte";

  let {
    instances,
    namespace,
    now,
  }: { instances: Instance[]; namespace: string; now: number } = $props();

  const activity = $derived(
    changes(instances, 40)
      .filter((c) => !c.note)
      .slice(0, 8),
  );

  /** The view of an instance here. */
  function view(crd: string, name: string): string {
    return `/instances?${new URLSearchParams({ namespace, kind: crd, name }).toString()}`;
  }
</script>

{#if activity.length === 0}
  <p class="text-secondary">Nothing has changed yet.</p>
{:else}
  <ol class="events">
    {#each activity as e (`${e.instance.crd}/${e.instance.name}/${e.condition.type}`)}
      <li
        class="event {e.signal}"
        data-change={e.condition.type}
        data-instance={e.instance.name}
      >
        <span class="dot" aria-hidden="true"></span>
        <Clamped>
          <a href={view(e.instance.crd, e.instance.name)} use:link>
            {e.instance.name}
          </a>
          {e.said}{#if e.message}:
            <span class="text-secondary" data-message>{e.message}</span>{/if}
        </Clamped>
        <span class="when text-secondary">
          {titleOf(template(e.instance.template), e.instance.kind)} ·
          {ago(e.condition.lastTransitionTime, now)}
        </span>
      </li>
    {/each}
  </ol>
{/if}

<style>
  .events {
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .event {
    display: grid;
    grid-template-columns: var(--space-2) minmax(0, 1fr);
    gap: 0 var(--space-1);
    padding: var(--space-1) 0;
    font-size: var(--text-sm);
  }

  .event a {
    font-weight: 600;
    color: var(--text-primary);
    text-decoration: none;
  }

  .event a:hover {
    color: var(--accent-text);
    text-decoration: underline;
  }

  /* A signal dot, level with the first line of its message. */
  .dot {
    box-sizing: border-box;
    width: var(--space-1);
    height: var(--space-1);
    margin-top: calc((1lh - var(--space-1)) / 2);
    border-radius: var(--radius-card);
  }

  /* Stopped is a hollow ring, never a fill. */
  .stopped .dot {
    border: 1.5px solid var(--status-stopped);
  }

  .building .dot {
    background: var(--status-building);
  }

  .ready .dot {
    background: var(--status-ready);
  }

  .pending .dot {
    background: var(--status-pending);
  }

  .degraded .dot {
    background: var(--status-degraded);
  }

  .error .dot {
    background: var(--status-error);
  }

  .when {
    grid-column: 2;
    font-size: var(--text-xs);
  }
</style>
