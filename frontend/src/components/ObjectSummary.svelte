<!--
  The summary of a Kubernetes object of a built-in kind, in the sidebar:
  what it says about itself as a list of facts, then its parts as tables,
  a pod's containers or a Service's ports, to read without its manifest.
  Nothing in it changes the object.
-->
<script lang="ts">
  import { ago } from "../lib/age";
  import type { Summary } from "../lib/summary";

  let {
    summary,
    created,
    now,
  }: {
    summary: Summary;
    /** When the object was created, as it says. */
    created?: string;
    now: number;
  } = $props();
</script>

<div class="summary" data-object-summary>
  <dl class="facts">
    {#each summary.facts as f (f.label)}
      <div data-fact={f.label}>
        <dt>{f.label}</dt>
        <dd class:mono={f.mono}>{f.value}</dd>
      </div>
    {/each}
    {#if created}
      <div data-fact="Created">
        <dt>Created</dt>
        <dd>
          {ago(created, now)}
          <span class="text-secondary mono when">{created}</span>
        </dd>
      </div>
    {/if}
  </dl>
  {#each summary.tables as t (t.title)}
    <section data-summary-table={t.title}>
      <h3 class="part">{t.title}</h3>
      <div class="scroll">
        <table>
          <thead>
            <tr>
              {#each t.columns as c (c)}
                <th scope="col">{c}</th>
              {/each}
            </tr>
          </thead>
          <tbody>
            {#each t.rows as row, i (i)}
              <tr>
                {#each row as cell, n (n)}
                  <td class:mono={t.mono[n] && cell !== "–"}>{cell}</td>
                {/each}
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    </section>
  {/each}
</div>

<style>
  .summary {
    display: flex;
    flex-direction: column;
    gap: var(--space-3);
    font-size: var(--text-sm);
  }

  .facts {
    display: grid;
    grid-template-columns: max-content minmax(0, 1fr);
    gap: var(--space-1) var(--space-3);
    margin: 0;
  }

  .facts > div {
    display: contents;
  }

  dt {
    color: var(--text-secondary);
  }

  dd {
    min-width: 0;
    margin: 0;
    overflow-wrap: anywhere;
  }

  .mono {
    font-family: var(--font-mono);
  }

  .when {
    margin-left: var(--space-1);
    font-size: var(--text-xs);
  }

  .part {
    margin: 0 0 var(--space-1);
    font-size: var(--text-sm);
    font-weight: 600;
  }

  /* A wide table scrolls in its own box, not the sidebar. */
  .scroll {
    overflow-x: auto;
  }

  th,
  td {
    padding: var(--space-1) var(--space-2) var(--space-1) 0;
  }

  td {
    overflow-wrap: anywhere;
  }

  /* A row's name stays whole; the columns after it wrap. */
  td:first-child {
    overflow-wrap: normal;
    white-space: nowrap;
  }
</style>
