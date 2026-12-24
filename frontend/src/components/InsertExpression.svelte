<!--
  Writes an expression for a person who does not know how: they pick an
  output of what the instance uses and what to do with it, see the
  expression, and insert it where the cursor is in the value. Escape closes
  it.
-->
<script lang="ts">
  import { Button } from "@appbahn/design";
  import type { Expressions } from "../lib/cel";
  import {
    detail,
    resourcesOf,
    USES_OF_AN_OUTPUT as ways,
  } from "../lib/expressions";
  import type { Used } from "../lib/form";

  let {
    id,
    engine,
    uses,
    oninsert,
    onclose,
  }: {
    id: string;
    engine: Expressions;
    uses: Record<string, Used>;
    oninsert: (expression: string) => void;
    onclose: () => void;
  } = $props();

  /** Each output, with how an expression reads it. */
  const outputs = $derived(
    engine
      .suggest("${{ ", 4, resourcesOf(uses))
      .options.flatMap((o) => (o.kind === "output" ? [o] : [])),
  );
  const resources = $derived([...new Set(outputs.map((o) => o.resource))]);

  let picked = $state("");
  let way = $state(0);
  const path = $derived(
    outputs.some((o) => o.insert === picked)
      ? picked
      : (outputs[0]?.insert ?? ""),
  );
  const expression = $derived(ways[way]?.expression(path) ?? path);

  let panel: HTMLDivElement;
  $effect(() => panel.querySelector<HTMLElement>("select, button")?.focus());

  function keys(event: KeyboardEvent) {
    if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      onclose();
    } else if (event.key === "Enter" && path && event.target !== null) {
      // Not the whole form's Enter.
      if (event.target instanceof HTMLButtonElement) return;
      event.preventDefault();
      oninsert(expression);
    }
  }
</script>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div {id} class="insert" bind:this={panel} onkeydown={keys} data-insert={id}>
  {#if outputs.length === 0}
    <p class="text-secondary">
      There is no output to insert yet: pick a resource that is ready under
      Uses.
    </p>
    <div><Button onclick={onclose}>Close</Button></div>
  {:else}
    <label>
      <span>Output</span>
      <select
        value={path}
        onchange={(e) => (picked = e.currentTarget.value)}
        data-insert-output
      >
        {#each resources as resource (resource)}
          <optgroup
            label={`${resource}: ${detail({ kind: "resource", resource }, uses)}`}
          >
            {#each outputs.filter((o) => o.resource === resource) as o (o.insert)}
              <option value={o.insert}>
                {o.key}{detail(o, uses) ? ` (${detail(o, uses)})` : ""}
              </option>
            {/each}
          </optgroup>
        {/each}
      </select>
    </label>
    <label>
      <span>Use</span>
      <select bind:value={way} data-insert-use>
        {#each ways as w, i (w.title)}
          <option value={i}>{w.title}</option>
        {/each}
      </select>
    </label>
    <code data-insert-expression>{expression}</code>
    <div class="actions">
      <Button onclick={() => oninsert(expression)}>Insert</Button>
      <Button variant="ghost" onclick={onclose}>Cancel</Button>
    </div>
  {/if}
</div>

<style>
  .insert {
    display: flex;
    flex-direction: column;
    gap: var(--space-1);
    padding: var(--space-1);
    border: 1px solid var(--border);
    border-radius: var(--radius-card);
    font-size: var(--text-sm);
  }

  .insert p {
    margin: 0;
  }

  label {
    display: grid;
    grid-template-columns: 5em minmax(0, 1fr);
    align-items: center;
  }

  code {
    overflow-wrap: anywhere;
  }

  .actions {
    display: flex;
    gap: var(--space-1);
  }
</style>
