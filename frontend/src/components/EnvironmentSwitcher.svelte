<!--
  The top bar's environment switcher, beside the project switcher on a
  namespace of a project: the environment the person works in, and the
  project's others, each a link to its namespace's page with the namespace
  beside it; then, under Orphaned, the namespaces of the environments the
  project no longer has, which keep running. A popover, so it escapes the
  bar; Escape or a click outside closes it.
-->
<script lang="ts">
  import Check from "@lucide/svelte/icons/check";
  import ChevronsUpDown from "@lucide/svelte/icons/chevrons-up-down";
  import type { Place } from "../lib/projects.svelte";
  import { projectAddress } from "../lib/namespace.svelte";
  import { link } from "../lib/router.svelte";

  let { place, namespace }: { place: Place; namespace: string } = $props();

  let panel: HTMLDivElement;
  let open = $state(false);

  const name = $derived(place.environment?.name ?? place.orphaned?.name ?? "");
  const project = $derived(place.project);

  function toggled(event: ToggleEvent) {
    open = event.newState === "open";
    if (!open) return;
    // The current environment's link, else the first, takes the focus.
    const links = panel.querySelectorAll<HTMLAnchorElement>("a");
    const here = panel.querySelector<HTMLAnchorElement>("a[aria-current]");
    (here ?? links[0])?.focus();
  }
</script>

<button
  type="button"
  class="switch"
  popovertarget="environment-switcher"
  aria-label={`Environment ${name}${place.orphaned ? ", orphaned" : ""}, switch`}
  aria-expanded={open}
  data-environment-switcher
>
  <span class="current">{name}</span>
  {#if place.orphaned}
    <span class="tag" aria-hidden="true">Orphaned</span>
  {/if}
  <ChevronsUpDown size={14} strokeWidth={1.5} aria-hidden="true" />
</button>

<div
  bind:this={panel}
  id="environment-switcher"
  class="panel"
  popover="auto"
  ontoggle={toggled}
>
  <nav aria-label={`Environments of ${project.name}`}>
    <div class="heading" id="environments-heading">Environments</div>
    {#if project.environments.length === 0}
      <p class="none text-secondary">{project.name} has no environment.</p>
    {:else}
      <ul aria-labelledby="environments-heading">
        {#each project.environments as e (e.name)}
          <li>
            <a
              href={projectAddress(e.namespace)}
              use:link
              onclick={() => panel.hidePopover()}
              aria-current={e.namespace === namespace ? "page" : undefined}
              data-environment-option={e.name}
            >
              <span class="name">
                {e.name}
                <span class="namespace text-secondary">{e.namespace}</span>
              </span>
              {#if e.namespace === namespace}
                <Check size={14} strokeWidth={1.5} aria-label="Current" />
              {/if}
            </a>
          </li>
        {/each}
      </ul>
    {/if}
    {#if project.orphaned.length > 0}
      <div class="heading" id="orphaned-heading">Orphaned</div>
      <ul aria-labelledby="orphaned-heading">
        {#each project.orphaned as o (o.namespace)}
          <li>
            <a
              href={projectAddress(o.namespace)}
              use:link
              onclick={() => panel.hidePopover()}
              aria-current={o.namespace === namespace ? "page" : undefined}
              data-environment-option={o.name}
              data-orphaned
            >
              <span class="name">
                {o.name}
                <span class="namespace text-secondary">{o.namespace}</span>
              </span>
              <span class="tag">Orphaned</span>
            </a>
          </li>
        {/each}
      </ul>
    {/if}
  </nav>
</div>

<style>
  .switch {
    display: inline-flex;
    align-items: center;
    gap: var(--space-1);
    min-width: 0;
    height: var(--space-4);
    padding: 0 var(--space-1);
    border: none;
    border-radius: var(--radius-btn);
    background: none;
    color: var(--text-primary);
    font: 500 var(--text-base) var(--font-body);
    cursor: pointer;
    anchor-name: --environment-switch;
  }

  .switch:hover {
    background: var(--bg-raised);
  }

  .current {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .panel {
    position: fixed;
    position-anchor: --environment-switch;
    top: anchor(bottom);
    left: anchor(left);
    width: min(20rem, calc(100vw - 2 * var(--space-2)));
    max-height: min(24rem, 70dvh);
    margin: var(--space-1) 0 0;
    padding: var(--space-1);
    border: 1px solid var(--border-strong);
    border-radius: var(--radius-card);
    background: var(--bg-overlay);
    color: var(--text-primary);
    box-shadow: var(--shadow-float);
    overflow-y: auto;
  }

  ul {
    margin: 0;
    padding: 0;
    list-style: none;
  }

  a {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-1);
    padding: var(--space-1);
    border-radius: var(--radius-input);
    color: var(--text-primary);
    text-decoration: none;
  }

  a:hover,
  a:focus-visible {
    background: var(--bg-raised);
  }

  a[aria-current="page"] {
    font-weight: 600;
  }

  .name {
    overflow-wrap: anywhere;
  }

  .namespace {
    margin-left: var(--space-1);
    font-family: var(--font-mono);
    font-size: var(--text-xs);
    font-weight: 400;
  }

  .heading {
    padding: var(--space-1) var(--space-1) calc(var(--space-1) / 2);
    font-size: var(--text-xs);
    color: var(--text-tertiary);
  }

  .none {
    margin: 0;
    padding: var(--space-1);
    font-size: var(--text-sm);
  }

  .tag {
    flex: none;
    padding: 0 calc(var(--space-1) / 2);
    border: 1px solid var(--status-degraded);
    border-radius: var(--radius-input);
    color: var(--text-primary);
    font: 500 var(--text-xs) / 1.4 var(--font-body);
    letter-spacing: 0.04em;
    text-transform: uppercase;
  }

  @media (max-width: 640px) {
    /* Across the screen: the switcher sits too far right on a phone for a
       list that starts below it. */
    .panel {
      left: var(--space-2);
      width: calc(100vw - 2 * var(--space-2));
    }

    a {
      min-height: 44px;
    }

    /* The bar has no room for the word; the list and the page say it. */
    .switch .tag {
      display: none;
    }
  }
</style>
