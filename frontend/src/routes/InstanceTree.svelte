<!--
  An instance's tree: each object it rendered, with its manifest and key,
  and below each, indented, what it owns in turn, each with its health and
  a short status, and for a pod a link to its logs. The backend decides
  what shows and how each kind reads; this view knows no kind. Names each
  permission the person lacks to see all of it.
-->
<script lang="ts">
  import { Status } from "@appbahn/design";
  import { SvelteURLSearchParams } from "svelte/reactivity";
  import type { Panel } from "../lib/api";
  import { signal, words } from "../lib/health";
  import { link, route } from "../lib/router.svelte";

  let { panel }: { panel: Panel } = $props();

  /** The Logs tab of this view, on the pod `name`. */
  function logs(name: string): string {
    const query = new SvelteURLSearchParams(route.search);
    query.set("tab", "logs");
    query.set("pod", name);
    return `${route.path}?${query.toString()}`;
  }
</script>

{#if panel.denied?.length}
  <p class="text-secondary missing" data-missing-permission="tree">
    Seeing all of its objects takes
    <span class="mono">{panel.denied.join(", ")}</span>, which you do not have.
  </p>
{/if}
{#if panel.objects.length === 0}
  <p class="text-secondary">It has rendered no objects yet.</p>
{:else}
  <ul class="tree">
    {#each panel.objects as o, i (`${i}/${o.group}/${o.kind}/${o.name}`)}
      <li
        data-object={o.name}
        data-kind={o.kind}
        data-depth={o.depth}
        data-health={o.health ?? ""}
        data-manifest={o.manifest}
        data-key={o.manifest ? (o.key ?? "") : undefined}
        style:--depth={Math.min(o.depth, 6)}
      >
        <div class="title">
          <span class="kind">{o.kind}</span>
          <span class="mono name">{o.name}</span>
          {#if o.health}
            <span class="health">
              <Status status={signal[o.health]} />
              {#if o.status && o.status.toLowerCase() !== words[o.health].toLowerCase()}
                <span class="text-secondary note" data-status>{o.status}</span>
              {:else if words[o.health]}
                <span class="text-secondary note" data-status>
                  {words[o.health]}
                </span>
              {/if}
            </span>
          {:else if o.status}
            <span class="text-secondary note" data-status>{o.status}</span>
          {/if}
          {#if o.kind === "Pod" && o.containers?.length}
            <a class="logs note" href={logs(o.name)} use:link data-logs-link>
              Logs
            </a>
          {/if}
        </div>
        {#if o.manifest}
          <p class="text-secondary rendered">
            manifest <span class="mono">{o.manifest}</span>{#if o.key}, key
              <span class="mono">{o.key}</span>{/if}
          </p>
        {/if}
        {#if o.message}
          <p class="text-secondary message">{o.message}</p>
        {/if}
      </li>
    {/each}
  </ul>
{/if}

<style>
  .tree {
    display: flex;
    flex-direction: column;
    margin: 0 0 var(--space-4);
    padding: 0;
    list-style: none;
  }

  li {
    display: flex;
    flex-direction: column;
    min-width: 0;
    padding: var(--space-1) 0 var(--space-1) calc(var(--depth) * var(--space-3));
    border-bottom: 1px solid var(--border);
  }

  li[data-depth="0"] {
    padding-top: var(--space-2);
  }

  li:not([data-depth="0"]) .title::before {
    content: "└";
    color: var(--text-tertiary);
    font-family: var(--font-mono);
  }

  .title {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-1) var(--space-2);
    min-width: 0;
  }

  .kind {
    font-weight: 500;
  }

  .name,
  .message,
  .rendered {
    overflow-wrap: anywhere;
  }

  .health {
    display: inline-flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-1);
  }

  .note,
  .rendered,
  .message {
    margin: 0;
    font-size: var(--text-sm);
  }

  .missing {
    margin: 0 0 var(--space-2);
    overflow-wrap: anywhere;
  }

  @container detail (max-width: 640px) {
    li {
      padding-left: calc(var(--depth) * var(--space-2));
    }
  }
</style>
