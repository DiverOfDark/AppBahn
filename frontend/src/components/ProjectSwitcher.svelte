<!--
  The top bar's project switcher: the project the person works in, and a
  list of the others it knows. The projects the person may read come
  first; picking one opens the environment of it opened last in this
  browser, or its first, and one with no environment left its orphaned
  one. Then the namespaces outside them: those that hold
  instances the person may read and, when they may list namespaces, every
  other one. A filter narrows the list; Enter opens the one selected, or
  the name typed, for a namespace the list does not know. A popover, so it
  escapes the bar; Escape or a click outside closes it.
-->
<script lang="ts">
  import Check from "@lucide/svelte/icons/check";
  import ChevronsUpDown from "@lucide/svelte/icons/chevrons-up-down";
  import { projects as fetchProjects, search, type Project } from "../lib/api";
  import {
    currentNamespace,
    known,
    learnNamespaces,
    projectAddress,
  } from "../lib/namespace.svelte";
  import {
    environmentToOpen,
    inProject,
    placeOf,
    projects,
  } from "../lib/projects.svelte";
  import { navigate } from "../lib/router.svelte";

  /** One entry of the list: a project, or a namespace outside them. */
  type Option =
    | { kind: "project"; name: string; detail: string }
    | { kind: "namespace"; name: string; busy: boolean; typed: boolean };

  let panel: HTMLDivElement;
  let input: HTMLInputElement | undefined = $state();
  let query = $state("");
  let active = $state(0);
  let open = $state(false);

  const current = $derived(currentNamespace());
  const place = $derived(placeOf(current));
  /** What the button names: the project, or the namespace outside one. */
  const shown = $derived(place?.project.name ?? current);
  /** The namespaces that hold instances the person may read. */
  let busy: Set<string> = $state(new Set());
  const typed = $derived(query.trim().toLowerCase());
  const projectOptions: Option[] = $derived(
    projects.list
      .filter(
        (p) =>
          p.name.includes(typed) ||
          [...p.environments, ...p.orphaned].some((e) =>
            e.namespace.includes(typed),
          ),
      )
      .map((p) => ({ kind: "project", name: p.name, detail: count(p) })),
  );

  /** How many environments `project` has, or, with none left, how many
   * orphaned ones it keeps. */
  function count(project: Project): string {
    const n = project.environments.length;
    if (n === 0 && project.orphaned.length > 0) {
      return project.orphaned.length === 1
        ? "1 orphaned environment"
        : `${project.orphaned.length} orphaned environments`;
    }
    return n === 1 ? "1 environment" : `${n} environments`;
  }
  /** The namespaces outside the projects listed: those that hold
   * instances first, then the rest, each by name. */
  const names = $derived(
    [...new Set([current, ...known.names])]
      .filter((n) => !inProject(n))
      .sort(
        (a, b) =>
          Number(!busy.has(a)) - Number(!busy.has(b)) || a.localeCompare(b),
      ),
  );
  /** The name typed, offered when the list does not hold it. */
  const other = $derived(
    typed !== "" &&
      !names.includes(typed) &&
      !projects.list.some((p) => p.name === typed) &&
      /^[a-z0-9-]+$/.test(typed)
      ? typed
      : "",
  );
  const options: Option[] = $derived([
    ...projectOptions,
    ...names
      .filter((n) => n.includes(typed))
      .map((n): Option => ({
        kind: "namespace",
        name: n,
        busy: busy.has(n),
        typed: false,
      })),
    ...(other
      ? [{ kind: "namespace", name: other, busy: false, typed: true } as Option]
      : []),
  ]);
  const selected = $derived(Math.min(active, options.length - 1));

  /** The group an option shows under, if any. */
  function group(o: Option | undefined): string | undefined {
    if (!o) return undefined;
    if (o.kind === "project") return "Projects";
    if (o.typed) return undefined;
    if (busy.size > 0) {
      return o.busy ? "With apps and resources" : "Other namespaces";
    }
    return projectOptions.length > 0 ? "Namespaces" : undefined;
  }

  /** The heading above the option at `i`, when a group starts there. */
  function heading(i: number): string | undefined {
    const title = group(options[i]);
    return title !== group(options[i - 1]) ? title : undefined;
  }

  function isCurrent(o: Option): boolean {
    return o.kind === "project"
      ? place?.project.name === o.name
      : !place && o.name === current;
  }

  // Before it shows, as the browser fires `toggle` only later: by then the
  // person may have typed a name, which must not be cleared.
  function opening(event: ToggleEvent) {
    open = event.newState === "open";
    if (!open) return;
    query = "";
    active = Math.max(0, options.findIndex(isCurrent));
    void search().then(
      (found) => {
        const held = found.instances.map((i) => i.namespace);
        busy = new Set(held);
        learnNamespaces(held);
      },
      () => {},
    );
    void fetchProjects().catch(() => {});
  }

  function toggled(event: ToggleEvent) {
    if (event.newState === "open") input?.focus();
  }

  function go(option: Option | undefined) {
    if (!option) return;
    let namespace = option.name;
    if (option.kind === "project") {
      const project = projects.list.find((p) => p.name === option.name);
      const to = project && environmentToOpen(project);
      if (!to) return;
      namespace = to;
    }
    panel.hidePopover();
    navigate(projectAddress(namespace));
  }

  function keys(event: KeyboardEvent) {
    switch (event.key) {
      case "ArrowDown":
        event.preventDefault();
        if (options.length > 0) active = (selected + 1) % options.length;
        break;
      case "ArrowUp":
        event.preventDefault();
        if (options.length > 0) {
          active = (selected - 1 + options.length) % options.length;
        }
        break;
      case "Enter":
        event.preventDefault();
        go(options[selected]);
        break;
    }
  }
</script>

<button
  type="button"
  class="switch"
  popovertarget="namespace-switcher"
  aria-label={`Project ${shown}, switch`}
  aria-expanded={open}
  data-namespace-switcher
>
  <span class="current">{shown}</span>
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
      ? `namespace-option-${selected}`
      : undefined}
    placeholder="Find a project"
    autocomplete="off"
    spellcheck="false"
  />
  <div id="namespace-options" role="listbox" aria-label="Projects">
    {#each options as option, i (`${option.kind}/${option.name}`)}
      {@const title = heading(i)}
      {#if title}
        <div class="heading" role="presentation">{title}</div>
      {/if}
      <!-- svelte-ignore a11y_click_events_have_key_events -->
      <div
        id={`namespace-option-${i}`}
        class="option"
        role="option"
        tabindex="-1"
        aria-selected={i === selected}
        data-project-option={option.kind === "project"
          ? option.name
          : undefined}
        data-namespace-option={option.kind === "namespace"
          ? option.name
          : undefined}
        onclick={() => go(option)}
        onmousemove={() => (active = i)}
      >
        <span
          class="name"
          class:empty={option.kind === "namespace" &&
            busy.size > 0 &&
            !option.busy}
        >
          {option.name}
          {#if option.kind === "project"}
            <span class="detail text-secondary">{option.detail}</span>
          {/if}
        </span>
        {#if option.kind === "namespace" && option.typed}
          <span class="hint text-secondary">Open</span>
        {:else if isCurrent(option)}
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

  .hint,
  .detail {
    font-size: var(--text-xs);
  }

  .detail {
    margin-left: var(--space-1);
  }

  @media (max-width: 640px) {
    .option {
      min-height: 44px;
    }
  }
</style>
