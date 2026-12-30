<!--
  The events of an instance and of the objects of its tree, newest first:
  each with its type, a warning marked as one, its reason, the object it is
  about, its message, how often and when it last happened. Names the
  permission the person lacks to see them.
-->
<script lang="ts">
  import type { Panel } from "../lib/api";
  import { age } from "../lib/age";

  let { panel, now }: { panel: Panel; now: number } = $props();
</script>

{#if panel.eventsDenied}
  <p class="text-secondary missing" data-missing-permission="events">
    Seeing its events takes
    <span class="mono">{panel.eventsDenied}</span>, which you do not have.
  </p>
{:else if panel.events.length === 0}
  <p class="text-secondary">
    Kubernetes has reported no events about it lately.
  </p>
{:else}
  <table class="events">
    <thead>
      <tr>
        <th scope="col">Type</th>
        <th scope="col">Reason</th>
        <th scope="col">Object</th>
        <th scope="col">Message</th>
        <th scope="col">Count</th>
        <th scope="col">Last</th>
      </tr>
    </thead>
    <tbody>
      {#each panel.events as e, i (i)}
        <tr
          data-event={e.reason}
          data-type={e.type}
          data-kind={e.kind}
          data-name={e.name}
        >
          <td data-label="Type">
            <span class:warning={e.type === "Warning"} class="type">
              {#if e.type === "Warning"}<span class="mark" aria-hidden="true">
                  ▲
                </span>{/if}
              {e.type}
            </span>
          </td>
          <td class="mono reason" data-label="Reason">{e.reason}</td>
          <td data-label="Object">
            <span class="kind">{e.kind}</span>
            <span class="mono">{e.name}</span>
          </td>
          <td class="message" data-label="Message">{e.message}</td>
          <td class="mono" data-label="Count">{e.count}</td>
          <td class="text-secondary" data-label="Last">
            {e.last ? age(e.last, now) : "–"}
          </td>
        </tr>
      {/each}
    </tbody>
  </table>
{/if}

<style>
  .missing {
    margin: 0 0 var(--space-2);
    overflow-wrap: anywhere;
  }

  .events {
    margin-bottom: var(--space-4);
  }

  td {
    overflow-wrap: anywhere;
    vertical-align: top;
  }

  .type {
    display: inline-flex;
    align-items: center;
    gap: var(--space-1);
    white-space: nowrap;
  }

  .warning {
    font-weight: 500;
  }

  .mark {
    color: var(--status-degraded);
  }

  .kind,
  .reason {
    font-weight: 500;
  }

  @container detail (max-width: 640px) {
    thead {
      display: none;
    }

    tr {
      display: flex;
      flex-direction: column;
      gap: var(--space-1);
      padding: var(--space-2) 0;
      border-bottom: 1px solid var(--border);
    }

    td {
      display: flex;
      gap: var(--space-2);
      padding: 0;
      border-bottom: none;
    }

    td::before {
      flex: 0 0 6em;
      content: attr(data-label);
      font-family: var(--font-body);
      font-size: var(--text-xs);
      font-weight: 400;
      color: var(--text-tertiary);
      text-transform: uppercase;
      letter-spacing: 0.08em;
    }
  }
</style>
