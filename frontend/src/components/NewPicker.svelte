<!--
  What can be created in a namespace: the catalog's templates the person may
  use, by category, each with its title, icon and one-line description from
  its UI hints. Templates that cannot be used yet, because the controller
  rejected them or an operator they need is missing, fold away below with
  the reason. Typing narrows the list; the arrows move the selection and
  Enter opens the chosen template's form in the namespace. A modal dialog:
  Escape, the close button or a click outside closes it, and the focus
  returns where it was. N opens it on a project's page.
-->
<script lang="ts">
  import { IconButton } from "@appbahn/design";
  import Search from "@lucide/svelte/icons/search";
  import X from "@lucide/svelte/icons/x";
  import type { CatalogEntry } from "../lib/api";
  import { currentNamespace } from "../lib/namespace.svelte";
  import { registerCommands } from "../lib/palette.svelte";
  import { createAddress, picker } from "../lib/picker.svelte";
  import { navigate } from "../lib/router.svelte";
  import {
    categories,
    templates,
    titleOf,
    usable,
  } from "../lib/templates.svelte";
  import TemplateIcon from "./TemplateIcon.svelte";

  let dialog: HTMLDialogElement;
  let input: HTMLInputElement;
  let query = $state("");
  let active = $state(0);
  let returnTo: HTMLElement | null = null;

  const words = $derived(
    query
      .trim()
      .toLowerCase()
      .split(/\s+/)
      .filter((w) => w !== ""),
  );

  function matches(t: CatalogEntry): boolean {
    const text =
      `${t.name} ${t.kind} ${t.title ?? ""} ${t.description ?? ""} ${t.category ?? ""}`.toLowerCase();
    return words.every((w) => text.includes(w));
  }

  const all = $derived(templates.catalog?.templates ?? []);
  const kept = $derived(all.filter((t) => usable(t) && matches(t)));
  const unusable = $derived(all.filter((t) => !usable(t) && matches(t)));

  /** The usable templates by category, in the categories' order. */
  const groups = $derived(
    categories
      .map((c) => ({
        ...c,
        entries: kept
          .filter((t) => (t.category ?? "other") === c.id)
          .sort((a, b) => titleOf(a).localeCompare(titleOf(b))),
      }))
      .filter((g) => g.entries.length > 0),
  );
  const shown = $derived(groups.flatMap((g) => g.entries));
  const selected = $derived(shown[Math.min(active, shown.length - 1)]);

  $effect(() => {
    if (picker.open && !dialog.open) show();
    else if (!picker.open && dialog.open) {
      dialog.close();
      restore();
    }
  });

  $effect(() => {
    if (!selected) return;
    document
      .getElementById(`new-option-${selected.name}`)
      ?.scrollIntoView({ block: "nearest" });
  });

  function show() {
    returnTo =
      document.activeElement instanceof HTMLElement
        ? document.activeElement
        : null;
    query = "";
    active = 0;
    dialog.showModal();
    input.focus();
  }

  function restore() {
    returnTo?.focus();
    returnTo = null;
  }

  function closed() {
    if (dialog.open || !picker.open) return;
    picker.open = false;
    restore();
  }

  function pick(t: CatalogEntry | undefined) {
    if (!t) return;
    returnTo = null;
    picker.open = false;
    navigate(createAddress(t.name, picker.namespace));
  }

  function keys(event: KeyboardEvent) {
    switch (event.key) {
      case "ArrowDown":
        event.preventDefault();
        if (shown.length > 0) active = (active + 1) % shown.length;
        break;
      case "ArrowUp":
        event.preventDefault();
        if (shown.length > 0) {
          active = (active - 1 + shown.length) % shown.length;
        }
        break;
      case "Enter":
        event.preventDefault();
        pick(selected);
        break;
    }
  }

  function trap(event: KeyboardEvent) {
    if (event.key === "Escape") {
      event.preventDefault();
      picker.open = false;
      return;
    }
    if (event.key !== "Tab") return;
    event.preventDefault();
    const stops = [
      ...dialog.querySelectorAll<HTMLElement>("input, button, summary"),
    ].filter((e) => !e.hasAttribute("disabled"));
    const at = stops.findIndex((e) => e === document.activeElement);
    const step = event.shiftKey ? -1 : 1;
    stops[(at + step + stops.length) % stops.length]?.focus();
  }

  function outside(event: MouseEvent) {
    if (event.target === dialog) picker.open = false;
  }

  // "New <template>" for each usable template, in the command palette.
  $effect(() =>
    registerCommands(() =>
      all.filter(usable).map((t) => ({
        id: `new/${t.name}`,
        group: "New",
        label: `New ${titleOf(t)}`,
        detail: currentNamespace(),
        keywords: [t.name, t.kind, "create"],
        run: () => navigate(createAddress(t.name, currentNamespace())),
      })),
    ),
  );

  /** Why a template cannot be used yet. */
  function why(t: CatalogEntry): string {
    if (t.status === "rejected") return "The controller rejected it";
    if (t.status === "pending") return "The controller has not accepted it yet";
    return "Its operator is not installed";
  }
</script>

<!-- svelte-ignore a11y_click_events_have_key_events -->
<dialog
  bind:this={dialog}
  class="picker"
  aria-label="New"
  onclose={closed}
  onkeydown={trap}
  onclick={outside}
  data-picker
>
  <div class="panel">
    <div class="field">
      <Search size={16} strokeWidth={1.5} aria-hidden="true" />
      <input
        bind:this={input}
        bind:value={query}
        oninput={() => (active = 0)}
        onkeydown={keys}
        type="text"
        role="combobox"
        aria-label="What do you need?"
        aria-expanded="true"
        aria-controls="new-results"
        aria-autocomplete="list"
        aria-activedescendant={selected
          ? `new-option-${selected.name}`
          : undefined}
        placeholder="What do you need?"
        autocomplete="off"
        spellcheck="false"
      />
      <IconButton
        label="Close"
        icon={X}
        onclick={() => (picker.open = false)}
      />
    </div>

    <p class="where text-secondary">
      In <span class="mono">{picker.namespace}</span>
    </p>

    <div id="new-results" class="results" role="listbox" aria-label="Templates">
      {#each groups as g (g.id)}
        <div class="group" role="group" aria-label={g.title}>
          <div class="heading" aria-hidden="true">{g.title}</div>
          {#each g.entries as t (t.name)}
            <!-- svelte-ignore a11y_click_events_have_key_events -->
            <div
              id={`new-option-${t.name}`}
              class="option"
              role="option"
              tabindex="-1"
              aria-selected={t === selected}
              data-new-template={t.name}
              onclick={() => pick(t)}
              onmousemove={() => (active = shown.indexOf(t))}
            >
              <TemplateIcon icon={t.icon} size={32} />
              <span class="text">
                <span class="name">{titleOf(t)}</span>
                <span class="description text-secondary">
                  {t.description || `A ${t.kind}, from the template ${t.name}`}
                </span>
              </span>
            </div>
          {/each}
        </div>
      {/each}
    </div>

    <div class="notes" aria-live="polite">
      {#if !templates.catalog}
        <p class="text-secondary">Loading templates</p>
      {:else if templates.catalog.denied}
        <p class="text-secondary" data-denied="templates">
          No access to templates: your account lacks
          <code>{templates.catalog.denied.permission}</code>.
        </p>
      {:else if shown.length === 0 && unusable.length === 0}
        <p class="text-secondary">
          {words.length > 0
            ? `Nothing matches “${query.trim()}”`
            : "The platform offers no templates yet."}
        </p>
      {/if}
    </div>

    {#if unusable.length > 0}
      <details class="unusable">
        <summary class="text-secondary">
          {unusable.length} more cannot be used yet:
          {unusable.map((t) => titleOf(t)).join(", ")}
        </summary>
        <ul>
          {#each unusable as t (t.name)}
            <li data-unusable={t.name}>
              <span class="name">{titleOf(t)}</span>
              <span class="text-secondary">
                {why(t)}. Ask your platform team.
              </span>
            </li>
          {/each}
        </ul>
      </details>
    {/if}

    <p class="keys" aria-hidden="true">
      <span><kbd>↑</kbd><kbd>↓</kbd> choose</span>
      <span><kbd>Enter</kbd> open the form</span>
      <span><kbd>Esc</kbd> close</span>
    </p>
  </div>
</dialog>

<style>
  .picker {
    width: min(560px, calc(100vw - 2 * var(--space-2)));
    max-height: min(640px, calc(100dvh - 2 * var(--space-6)));
    margin: var(--space-6) auto auto;
    padding: 0;
    border: 1px solid var(--border-strong);
    border-radius: var(--radius-card);
    background: var(--bg-overlay);
    color: var(--text-primary);
    box-shadow: var(--shadow-float);
    overflow: hidden;
  }

  .picker::backdrop {
    background: var(--bg-base);
    opacity: 0.7;
  }

  .panel {
    display: flex;
    flex-direction: column;
    max-height: inherit;
  }

  .field {
    display: flex;
    align-items: center;
    gap: var(--space-1);
    padding: var(--space-1) var(--space-1) var(--space-1) var(--space-2);
    border-bottom: 1px solid var(--border);
    color: var(--text-tertiary);
  }

  .field input {
    flex: 1;
    width: auto;
    min-width: 0;
    height: auto;
    padding: var(--space-1) 0;
    border: none;
    border-radius: 0;
    background: transparent;
    color: var(--text-primary);
    font: var(--text-md) / 1.4 var(--font-body);
  }

  .field input:focus-visible {
    outline: none;
  }

  .field:focus-within {
    border-bottom-color: var(--accent-text);
    box-shadow: inset 0 -1px 0 var(--accent-text);
  }

  .where {
    padding: var(--space-1) var(--space-2) 0;
    font-size: var(--text-xs);
  }

  .results {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 0 var(--space-1) var(--space-1);
  }

  .heading {
    padding: var(--space-1) var(--space-1) 0;
    font-size: var(--text-xs);
    color: var(--text-tertiary);
  }

  .option {
    display: flex;
    align-items: center;
    gap: var(--space-2);
    padding: var(--space-1);
    border-radius: var(--radius-card);
    cursor: pointer;
  }

  .option[aria-selected="true"] {
    background: var(--bg-raised);
  }

  .text {
    display: flex;
    flex: 1;
    flex-direction: column;
    min-width: 0;
  }

  .name {
    font-weight: 500;
  }

  .description {
    font-size: var(--text-sm);
  }

  .notes p {
    padding: 0 var(--space-2) var(--space-1);
    font-size: var(--text-sm);
  }

  .unusable {
    padding: var(--space-1) var(--space-2);
    border-top: 1px solid var(--border);
    font-size: var(--text-sm);
  }

  .unusable summary {
    cursor: pointer;
  }

  .unusable ul {
    margin: var(--space-1) 0 0;
    padding: 0;
    list-style: none;
  }

  .unusable li {
    display: flex;
    flex-wrap: wrap;
    gap: 0 var(--space-1);
    padding: calc(var(--space-1) / 2) 0;
  }

  .keys {
    display: flex;
    flex-wrap: wrap;
    gap: var(--space-2);
    margin: 0;
    padding: var(--space-1) var(--space-2);
    border-top: 1px solid var(--border);
    font-size: var(--text-xs);
    color: var(--text-tertiary);
  }

  kbd {
    padding: 0 calc(var(--space-1) / 2);
    border: 1px solid var(--border-control);
    border-radius: var(--radius-input);
    font-size: var(--text-xs);
  }

  kbd + kbd {
    margin-left: calc(var(--space-1) / 2);
  }

  @media (max-width: 640px) {
    .picker {
      width: 100%;
      max-width: 100%;
      max-height: 100dvh;
      margin: 0 0 auto;
      border-width: 0 0 1px;
    }

    .option {
      min-height: 44px;
    }
  }
</style>
