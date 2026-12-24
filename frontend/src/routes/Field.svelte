<!--
  One field of a template's form, for the value `holder[key]` of `schema`:
  an input fit for its type, or the widget its hint names among those that
  fit: radio buttons or a list for an enum, a slider for a number with a
  minimum and a maximum, a list of the names a cluster picker offers, a
  picker of the instances what fills a slot or a reference may name; an
  object as the fields of its properties, a list or a map as rows to add
  and remove; a text that may hold expressions, an editor that knows them.
  Its label is the schema's title over its name, or its name;
  a required one without a default is marked. Its title, help and labels
  are plain text. Under it, what the API server said of it, by its path,
  which its input is described by. A disabled field shows its value and
  takes no input. A secret parameter is not set from the form: it shows
  the commands that put its value in the instance's parameters Secret.
-->
<script lang="ts">
  import { words } from "../lib/templates.svelte";
  import Field from "./Field.svelte";
  import ExpressionField from "../components/ExpressionField.svelte";
  import ResourcePicker from "../components/ResourcePicker.svelte";
  import { Button, IconButton } from "@appbahn/design";
  import X from "@lucide/svelte/icons/x";
  import ChevronRight from "@lucide/svelte/icons/chevron-right";
  import type { Choices } from "../lib/api";
  import {
    item,
    PARAMETERS_LABEL,
    type Filled,
    type Offer,
    shape,
    type Entries,
    type Schema,
    type Used,
    type Widget,
  } from "../lib/form";

  let {
    schema,
    holder,
    key,
    name,
    path,
    widget,
    errors,
    choices,
    offers,
    disabled = false,
    fixed,
    required = false,
    parametersSecret,
    unparsed,
    expressions,
    expands = false,
    bare = false,
  }: {
    /** The parameters whose texts may hold expressions, by their path, and
     * what those read. */
    expressions?: { params: string[]; uses: Record<string, Used> };
    /** Whether its own text is one of those. */
    expands?: boolean;
    /** Whether it shows its input alone, its name read by screen readers
     * only, as a value in a list of names and values. */
    bare?: boolean;
    schema: Schema;
    holder: Record<string | number, unknown>;
    key: string | number;
    /** The label: the parameter's name, or the item's. */
    name: string;
    /** As the API server names the field: `spec.size`, `spec.mounts[0]`. */
    path: string;
    widget?: Widget;
    /** What the API server refused, by field path. */
    errors: Record<string, string[]>;
    /** What a cluster picker offers. */
    choices?: Choices;
    /** What pickers of resources offer, by contract. */
    offers?: Record<string, Offer>;
    disabled?: boolean;
    /** Why it cannot change, for a parameter fixed once the instance
     * exists. */
    fixed?: string;
    /** Whether its object lists it as required. */
    required?: boolean;
    /** The Secret a secret parameter's value goes in, and its namespace. */
    parametersSecret?: { name: string; namespace: string };
    /** The path of the JSON field that does not parse, whose error shows
     * above the form's buttons as `form-unparsed`. */
    unparsed?: string;
  } = $props();

  const kind = $derived(shape(schema, widget));
  /** What a picker of resources offers here. */
  const offer = $derived(
    kind === "slot"
      ? offers?.[schema["x-appbahn-slot"] ?? ""]
      : kind === "reference"
        ? offers?.[schema["x-appbahn-ref"] ?? ""]
        : undefined,
  );
  /** The permissions it lacks to offer them all. */
  const lacking = $derived(offer?.denied ?? []);
  const id = $derived(`field-${path}`);
  const help = $derived(schema.description ?? "");
  const title = $derived(schema.title ?? "");
  const mine = $derived(errors[path] ?? []);
  /** Whether it must be filled in: required, with no default the API
   * server fills in, and not a switch, which always has a value. */
  const mandatory = $derived(
    required && schema.default === undefined && kind !== "toggle",
  );
  /** The ids of the help, the rule and the errors its input is described
   * by. */
  const described = $derived(
    [
      help ? `${id}-help` : "",
      fixed ? `${id}-fixed` : "",
      choices?.denied || lacking.length > 0 ? `${id}-denied` : "",
      ...mine.map((_, i) => `${id}-error-${i}`),
      unparsed === path ? "form-unparsed" : "",
    ]
      .filter((d) => d !== "")
      .join(" ") || undefined,
  );
  const invalid = $derived(
    mine.length > 0 || unparsed === path ? "true" : undefined,
  );
  const asRequired = $derived(mandatory ? "true" : undefined);

  /** The label of an enum's value: the hint's, or the value. */
  function label(value: unknown): string {
    const text = typeof value === "string" ? value : JSON.stringify(value);
    return widget?.labels?.[text] ?? text;
  }

  const chosen = $derived(
    (schema.enum ?? []).findIndex(
      (v) => JSON.stringify(v) === JSON.stringify(holder[key]),
    ),
  );

  function choose(event: Event) {
    const index = Number((event.currentTarget as HTMLSelectElement).value);
    holder[key] = index < 0 ? undefined : schema.enum?.[index];
  }

  /** The names a picker offers, with the one held now. */
  const offered = $derived.by(() => {
    const names = [...(choices?.names ?? [])];
    const now = holder[key];
    if (typeof now === "string" && now !== "" && !names.includes(now)) {
      names.unshift(now);
    }
    return names;
  });

  const list = $derived(
    Array.isArray(holder[key]) ? (holder[key] as unknown[]) : [],
  );
  const entries = $derived(
    Array.isArray(holder[key]) ? (holder[key] as Entries) : [],
  );
  const valueSchema = $derived(
    typeof schema.additionalProperties === "object"
      ? schema.additionalProperties
      : {},
  );

  /** A secret parameter's key in the parameters Secret: its path in the
   * spec. */
  const secretKey = $derived(path.replace(/^spec\./, ""));
  const secretCommand = $derived.by(() => {
    if (!parametersSecret) return "";
    const { name: secret, namespace } = parametersSecret;
    return [
      `kubectl create secret generic ${secret} -n ${namespace} --from-literal=${secretKey}=<value>`,
      `kubectl label secret ${secret} -n ${namespace} ${PARAMETERS_LABEL}=true`,
    ].join("\n");
  });

  /** Whether a value holds anything set: a scalar, or a list or an object
   * with something set in it. */
  function filled(v: unknown): boolean {
    if (v === undefined || v === null || v === "") return false;
    if (Array.isArray(v)) return v.some(filled);
    if (typeof v === "object") return Object.values(v).some(filled);
    return true;
  }

  /** An object nested two levels deep that nobody filled in folds, opened
   * by a click, so the parameters people set show first; one level deep,
   * such as a source's Git repository, it stays open. */
  const foldable = $derived(
    kind === "object" &&
      path.split(".").length > 3 &&
      !mandatory &&
      !filled(holder[key]) &&
      !Object.keys(errors).some((at) => at.startsWith(path)),
  );
  let opened = $state(false);
  const unfolded = $derived(!foldable || opened);
</script>

{#snippet caption()}
  <span class="caption">
    {#if title}
      <span class="title">{title}</span>
      <span class="mono key">{name}</span>
    {:else if /^[a-zA-Z]+$/.test(name)}
      <span class="title" title={name}>{words(name)}</span>
    {:else}
      <span class="mono name">{name}</span>
    {/if}
  </span>
{/snippet}

{#snippet marker()}
  {#if mandatory}
    <span class="label" aria-hidden="true">Required</span>
  {/if}
{/snippet}

{#snippet said()}
  {#if fixed}
    <p class="note text-secondary" id={`${id}-fixed`} data-fixed={path}>
      {fixed}
    </p>
  {/if}
  {#each mine as message, i (i)}
    <p class="error" id={`${id}-error-${i}`} data-error={path}>{message}</p>
  {/each}
{/snippet}

{#if kind === "object" || kind === "list" || kind === "map"}
  <fieldset
    class="group"
    class:folded={foldable && !unfolded}
    data-field={path}
    data-shape={kind}
    {disabled}
    aria-describedby={described}
  >
    <legend class="head">
      {#if foldable}
        <button
          type="button"
          class="fold"
          aria-expanded={unfolded}
          onclick={() => (opened = !opened)}
        >
          <ChevronRight size={16} strokeWidth={1.5} aria-hidden="true" />
          {@render caption()}
        </button>
      {:else}
        {@render caption()}{@render marker()}
      {/if}
    </legend>
    {#if help}
      <p class="help text-secondary" id={`${id}-help`}>{help}</p>
    {/if}
    {@render said()}
    {#if kind === "object"}
      {#each Object.entries(schema.properties ?? {}) as [child, s] (child)}
        <Field
          schema={s}
          holder={holder[key] as Record<string, unknown>}
          key={child}
          name={child}
          path={`${path}.${child}`}
          {errors}
          {unparsed}
          {offers}
          {expressions}
          {disabled}
          required={(schema.required ?? []).includes(child)}
          {parametersSecret}
        />
      {/each}
    {:else if kind === "list"}
      {#each list, i (i)}
        <div class="row" data-item={i}>
          <Field
            schema={schema.items ?? {}}
            holder={list as unknown as Record<number, unknown>}
            key={i}
            name={`${name}[${i}]`}
            path={`${path}[${i}]`}
            {errors}
            {unparsed}
            {offers}
          />
          <Button
            variant="ghost"
            aria-label={`Remove ${name}[${i}]`}
            onclick={() => list.splice(i, 1)}
          >
            Remove
          </Button>
        </div>
      {/each}
      <div>
        <Button onclick={() => list.push(item(schema))}>Add to {name}</Button>
      </div>
    {:else}
      {#if entries.length > 0}
        <div class="row entry pairs-head" aria-hidden="true">
          <span>Name</span>
          <span>Value</span>
          <span></span>
        </div>
      {/if}
      {#each entries as entry, i (i)}
        <div class="row entry pairs" data-entry={i}>
          <label class="pair">
            <span class="visually-hidden">Name</span>
            <input class="mono" bind:value={entry.key} spellcheck="false" />
          </label>
          <Field
            bare
            schema={valueSchema}
            holder={entry as unknown as Record<string, unknown>}
            key="value"
            name={valueSchema["x-appbahn-slot"] !== undefined
              ? "resource"
              : "value"}
            path={`${path}.${entry.key}`}
            {errors}
            {unparsed}
            {offers}
            {expressions}
            expands={(expressions?.params ?? []).some(
              (param) => path === `spec.${param}`,
            )}
          />
          <IconButton
            label={`Remove ${entry.key || "entry"}`}
            icon={X}
            onclick={() => entries.splice(i, 1)}
          />
        </div>
      {/each}
      <div>
        <Button
          onclick={() =>
            entries.push({ key: "", value: item({ items: valueSchema }) })}
        >
          Add to {title || name}
        </Button>
      </div>
    {/if}
  </fieldset>
{:else}
  <div
    class="field"
    data-field={path}
    data-shape={kind}
    data-disabled={disabled}
  >
    {#if kind === "toggle"}
      <label class="switch">
        <input
          {id}
          type="checkbox"
          role="switch"
          {disabled}
          aria-describedby={described}
          aria-invalid={invalid}
          bind:checked={holder[key] as boolean}
        />
        {@render caption()}
      </label>
    {:else if kind === "radio" || kind === "secret"}
      <div class="head">
        <span id={`${id}-label`}>{@render caption()}</span>
        {@render marker()}
      </div>
    {:else}
      <div class="head" class:visually-hidden={bare}>
        <label for={id} id={`${id}-label`}>{@render caption()}</label>
        {@render marker()}
      </div>
    {/if}
    {#if help && !bare}
      <p class="help text-secondary" id={`${id}-help`}>{help}</p>
    {/if}
    {#if expands && (kind === "text" || kind === "textarea")}
      <ExpressionField
        {id}
        bind:value={holder[key] as string}
        uses={expressions?.uses ?? {}}
        {disabled}
        {described}
        {invalid}
        required={asRequired}
      />
    {:else if kind === "text"}
      <input
        {id}
        class="mono"
        spellcheck="false"
        {disabled}
        aria-describedby={described}
        aria-invalid={invalid}
        aria-required={asRequired}
        bind:value={holder[key] as string}
      />
    {:else if kind === "textarea"}
      <textarea
        {id}
        class="mono"
        rows="4"
        spellcheck="false"
        {disabled}
        aria-describedby={described}
        aria-invalid={invalid}
        aria-required={asRequired}
        bind:value={holder[key] as string}></textarea>
    {:else if kind === "number"}
      <input
        {id}
        class="mono"
        type="number"
        {disabled}
        aria-describedby={described}
        aria-invalid={invalid}
        aria-required={asRequired}
        bind:value={holder[key]}
      />
    {:else if kind === "slider"}
      <div class="slider">
        <input
          {id}
          type="range"
          min={schema.minimum}
          max={schema.maximum}
          step={widget?.step ?? 1}
          {disabled}
          aria-describedby={described}
          aria-invalid={invalid}
          bind:value={holder[key]}
        />
        <output class="mono" for={id}>{holder[key] ?? "–"}</output>
      </div>
    {:else if kind === "radio"}
      <div
        class="radios"
        role="radiogroup"
        aria-labelledby={`${id}-label`}
        aria-describedby={described}
        aria-invalid={invalid}
        aria-required={asRequired}
        {id}
      >
        {#each schema.enum ?? [] as v, i (i)}
          <label class="radio">
            <input
              type="radio"
              name={id}
              value={i}
              checked={i === chosen}
              {disabled}
              onchange={choose}
            />
            <span>{label(v)}</span>
          </label>
        {/each}
      </div>
    {:else if kind === "picker"}
      <select
        {id}
        {disabled}
        aria-describedby={described}
        aria-invalid={invalid}
        aria-required={asRequired}
        bind:value={holder[key]}
      >
        <option value={schema.default ?? ""}>–</option>
        {#each offered as n (n)}
          <option value={n}>{n}</option>
        {/each}
      </select>
      {#if choices?.denied}
        <p
          class="note text-secondary"
          id={`${id}-denied`}
          data-missing-permission={path}
        >
          Listing them takes <span class="mono">{choices.denied}</span>, which
          you do not have.
        </p>
      {/if}
    {:else if kind === "slot" || kind === "reference"}
      {#if kind === "slot"}
        {@const filled = holder[key] as Filled}
        <ResourcePicker
          {id}
          bind:name={filled.name}
          bind:kind={filled.kind}
          {offer}
          withKind={true}
          elsewhere={filled.namespace.trim() !== ""}
          {disabled}
          {described}
          {invalid}
          required={asRequired}
        />
        <details
          class="more"
          open={filled.namespace !== "" || filled.mount !== ""}
        >
          <summary class="text-secondary">Namespace and mount</summary>
          <label class="pair">
            <span class="label">Namespace</span>
            <input
              class="mono"
              spellcheck="false"
              placeholder="This one"
              {disabled}
              bind:value={filled.namespace}
              data-slot-namespace={path}
            />
            <span class="help text-secondary">
              Of a resource another namespace shares with this one.
            </span>
          </label>
          <label class="pair">
            <span class="label">Mount</span>
            <input
              class="mono"
              spellcheck="false"
              placeholder="/bindings/<name>"
              {disabled}
              bind:value={filled.mount}
              data-slot-mount={path}
            />
            <span class="help text-secondary">
              Where an app mounts its binding Secret.
            </span>
          </label>
        </details>
      {:else}
        <ResourcePicker
          {id}
          bind:name={holder[key] as string}
          {offer}
          withKind={false}
          {disabled}
          {described}
          {invalid}
          required={asRequired}
        />
      {/if}
      {#if lacking.length > 0}
        <p
          class="note text-secondary"
          id={`${id}-denied`}
          data-missing-permission={path}
        >
          Listing them takes <span class="mono">{lacking.join(", ")}</span>,
          which you do not have. You can still type a name.
        </p>
      {/if}
    {:else if kind === "select"}
      <select
        {id}
        value={chosen}
        onchange={choose}
        {disabled}
        aria-describedby={described}
        aria-invalid={invalid}
        aria-required={asRequired}
      >
        {#if schema.default === undefined}
          <option value={-1}>–</option>
        {/if}
        {#each schema.enum ?? [] as v, i (i)}
          <option value={i}>{label(v)}</option>
        {/each}
      </select>
    {:else if kind === "json"}
      <textarea
        {id}
        class="mono"
        rows="4"
        spellcheck="false"
        placeholder="JSON"
        {disabled}
        aria-describedby={described}
        aria-invalid={invalid}
        aria-required={asRequired}
        bind:value={holder[key] as string}></textarea>
    {:else if kind === "secret"}
      <p class="note text-secondary" data-secret>
        Set outside the form, under the key <span class="mono">
          {secretKey}
        </span>
        {#if parametersSecret}
          of the Secret <span class="mono">{parametersSecret.name}</span>,
        {:else}
          of the instance's parameters Secret,
        {/if}
        which AppBahn reads while it has the label
        <span class="mono">{PARAMETERS_LABEL}=true</span>{secretCommand
          ? ":"
          : "."}
      </p>
      {#if secretCommand}
        <pre class="code-block" data-secret-command={path}><code
            >{secretCommand}</code
          ></pre>
      {/if}
    {/if}
    {@render said()}
  </div>
{/if}

<style>
  .fold {
    display: inline-flex;
    align-items: center;
    gap: var(--space-1);
    padding: 0;
    border: none;
    background: none;
    color: inherit;
    font: inherit;
    cursor: pointer;
  }

  .fold :global(svg) {
    transition: transform 150ms ease-out;
  }

  .fold[aria-expanded="true"] :global(svg) {
    transform: rotate(90deg);
  }

  .group.folded > :global(:not(legend)) {
    display: none;
  }

  /* Names and values in two columns, labelled once above them. */
  .row.pairs,
  .row.pairs-head {
    display: grid;
    grid-template-columns: minmax(0, 2fr) minmax(0, 3fr) var(--space-4);
    gap: var(--space-1);
    align-items: start;
  }

  .pairs-head {
    font-size: var(--text-xs);
    color: var(--text-tertiary);
  }

  .field,
  .group {
    display: flex;
    flex-direction: column;
    gap: var(--space-1);
    min-width: 0;
  }

  .group {
    min-inline-size: 0;
    margin: 0;
    padding: var(--space-2);
    border: 1px solid var(--border);
    border-radius: var(--radius-card);
    gap: var(--space-2);
  }

  legend {
    padding: 0 var(--space-1);
  }

  /* The label and, for a required field, its marker. */
  .head {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: var(--space-1);
  }

  .caption {
    display: inline-flex;
    flex-direction: column;
    min-width: 0;
    overflow-wrap: anywhere;
  }

  .title,
  .name {
    font-weight: 500;
  }

  .key {
    color: var(--text-secondary);
  }

  .help,
  .note {
    font-size: var(--text-sm);
    overflow-wrap: anywhere;
    white-space: pre-line;
  }

  .row {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-end;
    gap: var(--space-1);
  }

  .row > :global(:first-child) {
    flex: 1 1 12em;
  }

  .entry > :global(.field) {
    flex: 2 1 12em;
  }

  .pair {
    display: flex;
    flex-direction: column;
    gap: var(--space-1);
  }

  .more {
    display: flex;
    flex-direction: column;
    gap: var(--space-1);
    font-size: var(--text-sm);
  }

  .more[open] {
    gap: var(--space-2);
  }

  .slider {
    display: flex;
    align-items: center;
    gap: var(--space-2);
  }

  .slider input {
    flex: 1;
  }

  .radios {
    display: flex;
    flex-wrap: wrap;
    gap: var(--space-1) var(--space-3);
  }

  .radio {
    display: inline-flex;
    align-items: center;
    gap: var(--space-1);
  }

  .switch {
    display: inline-flex;
    align-items: center;
    gap: var(--space-1);
  }
</style>
