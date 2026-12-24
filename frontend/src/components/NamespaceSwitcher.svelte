<!--
  The top bar's project switcher: the namespace the person works in, and a
  list of the others it knows, those that hold instances the person may
  read and, when they may list namespaces, every one. A filter narrows the
  list; Enter opens the one selected, or the name typed, for a namespace
  the list does not know. A popover, so it escapes the bar; Escape or a
  click outside closes it.
-->
<script lang="ts">
  import Check from "@lucide/svelte/icons/check";
  import ChevronsUpDown from "@lucide/svelte/icons/chevrons-up-down";
  import { search } from "../lib/api";
  import {
    currentNamespace,
    known,
    learnNamespaces,
    projectAddress,
  } from "../lib/namespace.svelte";
  import { navigate } from "../lib/router.svelte";

  let panel: HTMLDivElement;
  let input: HTMLInputElement | undefined = $state();
  let query = $state("");
  let active = $state(0);
  let open = $state(false);

  const current = $derived(currentNamespace());
  /** The namespaces that hold instances the person may read. */
  let busy: Set<string> = $state(new Set());
  /** Those that hold instances first, then the rest, each by name. */
  const names = $derived(
    [...new Set([current, ...known.names])].sort(
      (a, b) =>
        Number(!busy.has(a)) - Number(!busy.has(b)) || a.localeCompare(b),
    ),
  );
  const typed = $derived(query.trim().toLowerCase());
  const shown = $derived(names.filter((n) => n.includes(typed)));
  /** The name typed, offered when the list does not hold it. */
  const other = $derived(
    typed !== "" && !names.includes(typed) && /^[a-z0-9-]+$/.test(typed)
      ? typed
      : "",
  );
  const options = $derived(other ? [...shown, other] : shown);

  // Before it shows, as the browser fires `toggle` only later: by then the
  // person may have typed a name, which must not be cleared.
  function opening(event: ToggleEvent) {
    open = event.newState === "open";
    if (!open) return;
    query = "";
    active = Math.max(0, names.indexOf(current));
    void search().then(
      (found) => {
        const held = found.instances.map((i) => i.namespace);
        busy = new Set(held);
        learnNamespaces(held);
      },
      () => {},
    );
  }

  function toggled(event: ToggleEvent) {
    if (event.newState === "open") input?.focus();
  }

  function go(name: string | undefined) {
    if (!name) return;
    panel.hidePopover();
    navigate(projectAddress(name));
  }

  function keys(event: KeyboardEvent) {
    switch (event.key) {
      case "ArrowDown":
        event.preventDefault();
        if (options.length > 0) active = (active + 1) % options.length;
        break;
      case "ArrowUp":
        event.preventDefault();
        if (options.length > 0) {
          active = (active - 1 + options.length) % options.length;
        }
        break;
      case "Enter":
        event.preventDefault();
        go(options[Math.min(active, options.length - 1)]);
        break;
    }
  }
</script>

<button
  type="button"
  class="switch"
  popovertarget="namespace-switcher"
  aria-label={`Project ${current}, switch`}
  aria-expanded={open}
  data-namespace-switcher
>
  <span class="current">{current}</span>
  <ChevronsUpDown size={14} strokeWidth={1.5} aria-hidden="true" />
</button>

<div
  bind:this={panel}
  id="namespace-switcher"
  class="panel"
  popover="auto"
  onbeforetoggle={opening}
  ontoggle={toggled}
>
  <input
    bind:this={input}
    bind:value={query}
    oninput={() => (active = 0)}
    onkeydown={keys}
    type="text"
    role="combobox"
    aria-label="Find a project"
    aria-expanded="true"
    aria-controls="namespace-options"
    aria-activedescendant={options.length > 0
      ? `namespace-option-${Math.min(active, options.length - 1)}`
      : undefined}
    placeholder="Find a project"
    autocomplete="off"
    spellcheck="false"
  />
  <div id="namespace-options" role="listbox" aria-label="Projects">
    {#each options as name, i (name)}
      {@const first = i === 0 || busy.has(options[i - 1]) !== busy.has(name)}
      {#if busy.size > 0 && first && name !== other}
        <div class="heading" role="presentation">
          {busy.has(name) ? "With apps and resources" : "Other namespaces"}
        </div>
      {/if}
      <!-- svelte-ignore a11y_click_events_have_key_events -->
      <div
        id={`namespace-option-${i}`}
        class="option"
        role="option"
        tabindex="-1"
        aria-selected={i === Math.min(active, options.length - 1)}
        data-namespace-option={name}
        onclick={() => go(name)}
        onmousemove={() => (active = i)}
      >
        <span class="name" class:empty={busy.size > 0 && !busy.has(name)}>
          {name}
        </span>
        {#if name === other}
          <span class="hint text-secondary">Open</span>
        {:else if name === current}
          <Check size={14} strokeWidth={1.5} aria-label="Current" />
        {/if}
      </div>
    {/each}
  </div>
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
    anchor-name: --namespace-switch;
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
    position-anchor: --namespace-switch;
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

  input {
    width: 100%;
    margin-bottom: var(--space-1);
  }

  .option {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-1);
    padding: var(--space-1);
    border-radius: var(--radius-input);
    cursor: pointer;
  }

  .option[aria-selected="true"] {
    background: var(--bg-raised);
  }

  .name {
    overflow-wrap: anywhere;
  }

  .heading {
    padding: var(--space-1) var(--space-1) calc(var(--space-1) / 2);
    font-size: var(--text-xs);
    color: var(--text-tertiary);
  }

  .empty {
    color: var(--text-secondary);
  }

  .hint {
    font-size: var(--text-xs);
  }

  @media (max-width: 640px) {
    .option {
      min-height: 44px;
    }
  }
</style>
