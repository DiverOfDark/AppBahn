<!--
  A picker of a resource in the namespace: a box to type its name in, and
  under it the instances a slot or a reference may take, each by name with
  its kind, narrowed as the person types. Arrow Down, Arrow Up and Enter, or
  a click, pick one; a name the list does not hold is kept as typed, for a
  resource not created yet, of the one kind that could have it, or of the
  kind picked beside it. The kind follows the name only once the person
  types or picks, so an instance's Edit keeps the kind it has. A resource
  of another namespace is not among this one's: its name is kept as typed,
  with its kind. Escape closes the list.
-->
<script lang="ts">
  import type { Offer } from "../lib/form";

  let {
    id,
    name = $bindable(),
    kind = $bindable(),
    offer,
    withKind,
    elsewhere = false,
    disabled = false,
    described,
    invalid,
    required,
  }: {
    id: string;
    name: string | undefined;
    /** The kind of the resource picked; unused without `withKind`. */
    kind?: string;
    offer?: Offer;
    /** Whether the kind matters: for a slot, not for a reference. */
    withKind: boolean;
    /** Whether the resource is of another namespace, which shares it. */
    elsewhere?: boolean;
    disabled?: boolean;
    described?: string;
    invalid?: "true";
    required?: "true";
  } = $props();

  let open = $state(false);
  let active = $state(0);
  /** Whether the person typed or picked since the picker opened. */
  let touched = $state(false);

  const instances = $derived(elsewhere ? [] : (offer?.instances ?? []));
  const kinds = $derived(offer?.kinds ?? []);
  const typed = $derived((name ?? "").trim().toLowerCase());
  const options = $derived(
    instances.filter((i) => i.name.toLowerCase().includes(typed)),
  );
  /** The instances of the name typed. */
  const matching = $derived(
    instances.filter((i) => i.name === (name ?? "").trim()),
  );
  /** Whether the kind must be picked: a name of several kinds, or one no
   * instance has, which more than one kind could be. */
  const pickKind = $derived(
    withKind &&
      (name ?? "").trim() !== "" &&
      (matching.length > 1 || (matching.length === 0 && kinds.length > 1)),
  );

  /** The kinds the list beside the name offers, the one held among them. */
  const kindChoices = $derived.by(() => {
    const fit = matching.length > 1 ? matching.map((i) => i.kind) : kinds;
    return kind && !fit.includes(kind) ? [kind, ...fit] : fit;
  });

  // Once the person types or picks, the kind follows the name: the one
  // kind that fits it, or the first of those that do until another is
  // picked.
  $effect(() => {
    if (!touched || !withKind || (name ?? "").trim() === "") return;
    const fits = matching.length > 0 ? matching.map((i) => i.kind) : [...kinds];
    if (fits.length > 0 && !fits.includes(kind ?? "")) kind = fits[0];
  });

  function pick(i: number) {
    const chosen = options[i];
    if (!chosen) return;
    name = chosen.name;
    kind = chosen.kind;
    touched = true;
    open = false;
  }

  function keys(event: KeyboardEvent) {
    switch (event.key) {
      case "ArrowDown":
        event.preventDefault();
        open = true;
        if (options.length > 0) active = (active + 1) % options.length;
        break;
      case "ArrowUp":
        event.preventDefault();
        open = true;
        if (options.length > 0) {
          active = (active - 1 + options.length) % options.length;
        }
        break;
      case "Enter":
        if (open && options.length > 0) {
          event.preventDefault();
          pick(Math.min(active, options.length - 1));
        }
        break;
      case "Escape":
        if (open) {
          event.preventDefault();
          event.stopPropagation();
          open = false;
        }
        break;
    }
  }
</script>

<div class="picker" data-resource-picker={id}>
  <div class="line">
    <input
      {id}
      class="mono"
      type="text"
      role="combobox"
      aria-autocomplete="list"
      aria-expanded={open && options.length > 0}
      aria-controls={`${id}-options`}
      aria-activedescendant={open && options.length > 0
        ? `${id}-option-${Math.min(active, options.length - 1)}`
        : undefined}
      aria-describedby={described}
      aria-invalid={invalid}
      aria-required={required}
      autocomplete="off"
      spellcheck="false"
      placeholder={instances.length > 0 ? "Pick or type a name" : "Name"}
      {disabled}
      bind:value={name}
      oninput={() => {
        touched = true;
        open = true;
        active = 0;
      }}
      onfocus={() => (open = true)}
      onblur={() => (open = false)}
      onkeydown={keys}
    />
    {#if pickKind}
      <select
        aria-label="Kind"
        {disabled}
        bind:value={kind}
        data-resource-kind={id}
      >
        {#each kindChoices as k (k)}
          <option value={k}>{k}</option>
        {/each}
      </select>
    {:else if withKind && kind}
      <span class="kind text-secondary" data-resource-kind={id}>{kind}</span>
    {/if}
  </div>
  {#if open && options.length > 0}
    <div id={`${id}-options`} class="options" role="listbox">
      {#each options as option, i (`${option.kind}/${option.name}`)}
        <!-- svelte-ignore a11y_click_events_have_key_events -->
        <div
          id={`${id}-option-${i}`}
          class="option"
          role="option"
          tabindex="-1"
          aria-selected={i === Math.min(active, options.length - 1)}
          data-resource-option={option.name}
          onmousedown={(e) => e.preventDefault()}
          onclick={() => pick(i)}
          onmousemove={() => (active = i)}
        >
          <span class="mono name">{option.name}</span>
          <span class="text-secondary">{option.kind}</span>
        </div>
      {/each}
    </div>
  {/if}
</div>

<style>
  .picker {
    position: relative;
    min-width: 0;
  }

  .line {
    display: flex;
    align-items: center;
    gap: var(--space-1);
  }

  .line input {
    flex: 1;
    min-width: 0;
  }

  /* The kind list as wide as its kinds, so the name keeps the rest. */
  .line select {
    flex: none;
    width: auto;
  }

  .kind {
    font-size: var(--text-sm);
    white-space: nowrap;
  }

  .options {
    position: absolute;
    z-index: 2;
    top: 100%;
    right: 0;
    left: 0;
    max-height: 14rem;
    margin-top: var(--space-1);
    padding: var(--space-1);
    border: 1px solid var(--border-strong);
    border-radius: var(--radius-card);
    background: var(--bg-overlay);
    box-shadow: var(--shadow-float);
    overflow-y: auto;
  }

  .option {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-1);
    padding: var(--space-1);
    border-radius: var(--radius-input);
    font-size: var(--text-sm);
    cursor: pointer;
  }

  .option[aria-selected="true"] {
    background: var(--bg-raised);
  }

  .name {
    overflow-wrap: anywhere;
  }

  @media (max-width: 640px) {
    .option {
      min-height: 44px;
    }
  }
</style>
