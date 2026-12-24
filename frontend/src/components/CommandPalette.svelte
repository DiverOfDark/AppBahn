<!--
  The command palette: Cmd-K on macOS, Ctrl-K elsewhere, or the top bar's
  search button. It finds the templates and instances the person may read,
  fetched from the UI backend each time it opens, and every command the app
  registered; Enter, or a tap, runs the selected one. A modal dialog: the
  page behind it is inert, Tab stays inside, and closing it gives the focus
  back to where it was.
-->
<script lang="ts">
  import { IconButton, Status } from "@appbahn/design";
  import X from "@lucide/svelte/icons/x";
  import { search, type Search } from "../lib/api";
  import { stateSignal } from "../lib/health";
  import {
    commands,
    filter,
    onMac,
    palette,
    registerCommands,
    type Command,
  } from "../lib/palette.svelte";
  import { navigate } from "../lib/router.svelte";

  let dialog: HTMLDialogElement;
  let input: HTMLInputElement;

  let query = $state("");
  let found: Search | undefined = $state();
  let failed = $state("");
  let active = $state(0);
  /** Which opening the search in flight belongs to. */
  let opening = 0;
  /** Where the focus was when the palette opened. */
  let returnTo: HTMLElement | null = null;

  const groups = $derived(filter(commands(found), query));
  const shown = $derived(groups.flatMap((g) => g.commands));
  const selected = $derived(shown[Math.min(active, shown.length - 1)]);

  // The jumps to what the search found.
  $effect(() =>
    registerCommands((f) =>
      (f?.templates ?? []).map((t): Command => ({
        id: `template/${t.name}`,
        group: "Templates",
        label: t.name,
        detail: `${t.kind} · ${t.group}`,
        keywords: ["template"],
        run: () => navigate(`/platform?template=${encodeURIComponent(t.name)}`),
      })),
    ),
  );
  $effect(() =>
    registerCommands((f) =>
      (f?.instances ?? []).map((i): Command => ({
        id: `instance/${i.namespace}/${i.crd}/${i.name}`,
        group: "Instances",
        label: i.name,
        detail: `${i.kind} in ${i.namespace}`,
        keywords: [i.template, "instance"],
        status: stateSignal[i.state],
        run: () =>
          navigate(
            `/instances?namespace=${encodeURIComponent(i.namespace)}` +
              `&kind=${encodeURIComponent(i.crd)}` +
              `&name=${encodeURIComponent(i.name)}`,
          ),
      })),
    ),
  );

  $effect(() => {
    if (palette.open && !dialog.open) show();
    else if (!palette.open && dialog.open) {
      dialog.close();
      restore();
    }
  });

  // Keeps the selected option in view.
  $effect(() => {
    if (!selected) return;
    const at = shown.indexOf(selected);
    document
      .getElementById(`palette-option-${at}`)
      ?.scrollIntoView({ block: "nearest" });
  });

  function show() {
    returnTo =
      document.activeElement instanceof HTMLElement
        ? document.activeElement
        : null;
    query = "";
    active = 0;
    found = undefined;
    failed = "";
    dialog.showModal();
    input.focus();
    const mine = ++opening;
    search().then(
      (f) => {
        if (mine === opening) found = f;
      },
      (e: unknown) => {
        if (mine === opening) {
          failed = e instanceof Error ? e.message : String(e);
        }
      },
    );
  }

  /** Gives the focus back to where it was when the palette opened. */
  function restore() {
    opening++;
    returnTo?.focus();
    returnTo = null;
  }

  /** The dialog's close event, which comes after the dialog closed and
   * may come after it opened again, as input goes first: only a close
   * the palette did not make itself changes anything. */
  function closed() {
    if (dialog.open || !palette.open) return;
    palette.open = false;
    restore();
  }

  function run(command: Command | undefined) {
    if (!command || command.disabled) return;
    palette.open = false;
    command.run();
  }

  function shortcut(event: KeyboardEvent) {
    const modifier = onMac() ? event.metaKey : event.ctrlKey;
    if (
      event.key.toLowerCase() === "k" &&
      modifier &&
      !event.altKey &&
      !event.shiftKey
    ) {
      event.preventDefault();
      palette.open = !palette.open;
    }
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
        run(selected);
        break;
    }
  }

  /** Escape closes; Tab and Shift-Tab cycle inside the dialog. */
  function trap(event: KeyboardEvent) {
    if (event.key === "Escape") {
      event.preventDefault();
      palette.open = false;
      return;
    }
    if (event.key !== "Tab") return;
    event.preventDefault();
    const stops = [
      ...dialog.querySelectorAll<HTMLElement>("input, button"),
    ].filter((e) => !e.hasAttribute("disabled"));
    const at = stops.findIndex((e) => e === document.activeElement);
    const step = event.shiftKey ? -1 : 1;
    stops[(at + step + stops.length) % stops.length]?.focus();
  }

  /** A click on the backdrop, outside the panel, closes. */
  function outside(event: MouseEvent) {
    if (event.target === dialog) palette.open = false;
  }

  function optionId(command: Command): string {
    return `palette-option-${shown.indexOf(command)}`;
  }
</script>

<svelte:window onkeydown={shortcut} />

<!-- svelte-ignore a11y_click_events_have_key_events -->
<dialog
  bind:this={dialog}
  class="palette"
  aria-label="Command palette"
  onclose={closed}
  onkeydown={trap}
  onclick={outside}
>
  <div class="panel">
    <div class="field">
      <input
        bind:this={input}
        bind:value={query}
        oninput={() => (active = 0)}
        onkeydown={keys}
        type="text"
        role="combobox"
        aria-label="Search templates, instances and actions"
        aria-expanded="true"
        aria-controls="palette-results"
        aria-autocomplete="list"
        aria-activedescendant={selected ? optionId(selected) : undefined}
        placeholder="Search templates, instances and actions"
        autocomplete="off"
        spellcheck="false"
      />
      <span class="close">
        <IconButton
          label="Close"
          icon={X}
          onclick={() => (palette.open = false)}
        />
      </span>
    </div>

    <div
      id="palette-results"
      class="results"
      role="listbox"
      aria-label="Results"
    >
      {#each groups as g (g.name)}
        <div class="group" role="group" aria-label={g.name}>
          <div class="heading" aria-hidden="true">{g.name}</div>
          {#each g.commands as c (c.id)}
            <!-- svelte-ignore a11y_click_events_have_key_events -->
            <div
              id={optionId(c)}
              class="option"
              role="option"
              tabindex="-1"
              aria-selected={c === selected}
              aria-disabled={c.disabled ? "true" : undefined}
              data-palette-command={c.id}
              onclick={() => run(c)}
              onmousemove={() => (active = shown.indexOf(c))}
            >
              <span
                class="name"
                class:mono={c.group === "Instances" || c.group === "Templates"}
              >
                {c.label}
              </span>
              {#if c.detail}
                <span class="detail text-secondary">{c.detail}</span>
              {/if}
              {#if c.disabled}
                <span class="detail text-secondary">
                  Needs <code>{c.disabled}</code>
                </span>
              {/if}
              {#if c.status}
                <span class="status"><Status status={c.status} /></span>
              {/if}
            </div>
          {/each}
          {#if g.more > 0}
            <!-- Said again in the notes below, which a screen reader reads:
                 a listbox holds only options. -->
            <div class="more text-secondary" aria-hidden="true">
              {g.more} more; keep typing to narrow
            </div>
          {/if}
        </div>
      {/each}
    </div>

    <div class="notes" aria-live="polite">
      {#if failed}
        <p class="text-secondary">Cannot search: {failed}</p>
      {:else if !found}
        <p class="text-secondary">Loading templates and instances</p>
      {:else}
        {#if found.templatesDenied}
          <p class="text-secondary" data-denied="templates">
            No access to templates: your account lacks
            <code>{found.templatesDenied}</code>.
          </p>
        {/if}
        {#if shown.length === 0}
          <p class="text-secondary">Nothing matches “{query.trim()}”</p>
        {/if}
        {#each groups.filter((g) => g.more > 0) as g (g.name)}
          <span class="visually-hidden">
            {g.name}: {g.more} more; keep typing to narrow
          </span>
        {/each}
      {/if}
    </div>

    <p class="keys" aria-hidden="true">
      <span><kbd>↑</kbd><kbd>↓</kbd> select</span>
      <span><kbd>Enter</kbd> open</span>
      <span><kbd>Esc</kbd> close</span>
      <span><kbd>{onMac() ? "⌘" : "Ctrl"}</kbd><kbd>K</kbd> toggle</span>
    </p>
  </div>
</dialog>

<style>
  .palette {
    width: min(640px, calc(100vw - 2 * var(--space-2)));
    max-height: min(560px, calc(100dvh - 2 * var(--space-6)));
    margin: var(--space-6) auto auto;
    padding: 0;
    border: 1px solid var(--border-strong);
    border-radius: var(--radius-card);
    background: var(--bg-overlay);
    color: var(--text-primary);
    box-shadow: var(--shadow-float);
    overflow: hidden;
  }

  .palette::backdrop {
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
  }

  /* Borderless body text, not a boxed data field. */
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

  /* The focus shows as a 2px Amber Ink rule under the field. */
  .field:focus-within {
    border-bottom-color: var(--accent-text);
    box-shadow: inset 0 -1px 0 var(--accent-text);
  }

  .results {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: var(--space-1) 0;
  }

  .heading {
    padding: var(--space-1) var(--space-2) 0;
    font-size: var(--text-xs);
    color: var(--text-tertiary);
  }

  .option {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 0 var(--space-1);
    margin: 0 var(--space-1);
    padding: var(--space-1);
    border-radius: var(--radius-card);
    cursor: pointer;
  }

  .option[aria-selected="true"] {
    background: var(--bg-raised);
  }

  .option[aria-disabled="true"] {
    cursor: not-allowed;
  }

  .option[aria-disabled="true"] .name {
    color: var(--text-secondary);
  }

  .name {
    overflow-wrap: anywhere;
  }

  .detail {
    font-size: var(--text-sm);
    overflow-wrap: anywhere;
  }

  .status {
    margin-left: auto;
  }

  .more {
    padding: 0 var(--space-2) var(--space-1);
    font-size: var(--text-sm);
  }

  .notes p {
    padding: 0 var(--space-2) var(--space-1);
    font-size: var(--text-sm);
  }

  .keys {
    font-size: var(--text-xs);
    color: var(--text-tertiary);
    display: flex;
    flex-wrap: wrap;
    gap: var(--space-2);
    margin: 0;
    padding: var(--space-1) var(--space-2);
    border-top: 1px solid var(--border);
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
    .palette {
      width: 100%;
      max-width: 100%;
      max-height: 100dvh;
      margin: 0 0 auto;
      border-width: 0 0 1px;
      border-radius: 0;
    }

    .option {
      min-height: 44px;
      align-items: center;
    }

    .keys {
      display: none;
    }
  }
</style>
