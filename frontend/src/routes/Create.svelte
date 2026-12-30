<!--
  A new instance of a template, from a form generated from its parameter
  schema and UI hints: the hints' groups in order, one at a time as steps
  for a wizard, then the parameters no group shows, in the order the schema
  lists them. A group or a field shows while its `visibleWhen` holds, and
  takes input while its `enabledWhen` does, evaluated as the person types;
  a hidden one goes back to its default. Beside it, the instance as YAML:
  what Create sends, which `kubectl create -f` creates the same. The form
  checks the instance's name as the person types, once they have; the API
  server validates the rest: what it refuses shows next to the field it
  names, and the first field it refuses takes the focus.
  Create runs as the person; one who may not create the kind in the
  namespace sees it disabled, with the permission it takes.

  To edit an instance, the same form starts from its current parameters,
  with the changes to it still pending laid over them in order: a
  parameter its template fixes once the instance exists shows disabled,
  with the rule's message. Save writes nothing: it adds one merge patch of
  what changed to the pending changes, which the person applies from the
  bar, as themselves, and which the `kubectl patch` beside the form
  repeats. Opened to fix a pending change, the form starts from that
  change, with what the API server refused of it next to its fields, and
  Save makes the change anew in its place.
-->
<script lang="ts">
  import { Button, EmptyState } from "@appbahn/design";
  import {
    createInstance,
    form as loadForm,
    watch,
    type Form,
    type Instance,
    type InstanceChange,
    type NewInstance,
  } from "../lib/api";
  import { tick } from "svelte";
  import { SvelteSet } from "svelte/reactivity";
  import { evaluate } from "../lib/cel";
  import {
    current,
    changes,
    expression,
    fixed,
    initial,
    NAME_RULE,
    nameProblem,
    owner,
    parametersSecret,
    paths,
    same,
    sections as sectionsOf,
    Unparsed,
    used,
    value,
    withUses,
    yaml,
    type Schema,
    type Section,
  } from "../lib/form";
  import { currentNamespace, rememberNamespace } from "../lib/namespace.svelte";
  import {
    addChange,
    changeOf,
    pending,
    replaceChange,
    type NewChange,
  } from "../lib/pending.svelte";
  import { earlier, merged, type Cause } from "../lib/queue";
  import { navigate, param } from "../lib/router.svelte";
  import { patchChange, patchCommand } from "../lib/wire";
  import TemplateIcon from "../components/TemplateIcon.svelte";
  import YamlView from "../components/YamlView.svelte";
  import ChevronRight from "@lucide/svelte/icons/chevron-right";
  import { template as templateEntry, titleOf } from "../lib/templates.svelte";
  import Field from "./Field.svelte";

  let {
    edit = false,
    of,
    saved,
  }: {
    edit?: boolean;
    /** In edit, the instance, when the address does not name it: in the
     * project page's sidebar. */
    of?: { template: string; name: string; change?: string };
    /** In edit, what follows Save, in place of the instance's view. */
    saved?: () => void;
  } = $props();

  const template = $derived(of?.template ?? param("template"));
  /** The instance edited, in edit. */
  const editing = $derived(edit ? (of?.name ?? param("name")) : "");
  /** The pending change the form fixes, in edit. */
  const fixing = $derived(
    edit ? (of ? (of.change ?? "") : param("change")) : "",
  );

  let namespace = $state(param("namespace") || currentNamespace());
  /** The namespace the form is loaded for. */
  let loadedFor = $state(param("namespace") || currentNamespace());
  // The namespace the form is for is the one the person works in.
  $effect(() => rememberNamespace(loadedFor));
  let form: Form | undefined = $state();
  let failed = $state("");
  let name = $state("");
  /** What the form holds, the instance's spec before defaults are left
   * out. */
  let held: Record<string, unknown> = $state({});
  /** In edit, what the form held when it opened on the instance. */
  let start: Record<string, unknown> = {};
  /** In edit, the instance's spec as it will be when this change applies:
   * as the API server keeps it, with the pending changes before it laid
   * over it. */
  let base: Record<string, unknown> = $state({});
  /** In edit, how many pending changes `base` lays over the instance. */
  let laid = $state(0);
  /** Why applying the change the form fixes failed. */
  let fixReason = $state("");
  let errors: Record<string, string[]> = $state({});
  let refused = $state("");
  let sending = $state(false);
  let copied = $state(false);
  /** Whether the person has typed a name, or tried to create without one:
   * from then on, what is wrong with it shows. */
  let touched = $state(false);
  let element: HTMLFormElement | undefined = $state();
  /** The folded sections opened, by their place. */
  const opened = new SvelteSet<number>();

  /** Whether the API server refused a field of the section. */
  function errorIn(section: Section): boolean {
    return Object.keys(errors).some((at) =>
      section.fields.some(
        (f) =>
          at === `spec.${f}` ||
          at.startsWith(`spec.${f}.`) ||
          at.startsWith(`spec.${f}[`),
      ),
    );
  }

  // A new instance's form starts at its name.
  let focused = false;
  $effect(() => {
    if (focused || !element) return;
    focused = true;
    if (!edit) {
      document.getElementById("field-metadata.name")?.focus();
      return;
    }
    element
      .querySelector<HTMLElement>(
        "input:not([readonly]):not([disabled]), select:not([disabled]), textarea:not([disabled])",
      )
      ?.focus();
  });

  /** What is wrong with the new instance's name, once it shows. */
  const nameError = $derived(edit || !touched ? "" : nameProblem(name.trim()));
  /** The ids the name's input is described by. */
  const nameDescribed = $derived(
    [
      edit ? "" : "field-metadata.name-help",
      nameError ? "field-metadata.name-problem" : "",
      ...(errors["metadata.name"] ?? []).map(
        (_, i) => `field-metadata.name-error-${i}`,
      ),
    ]
      .filter((d) => d !== "")
      .join(" "),
  );
  const nameInvalid = $derived(
    !!nameError || (errors["metadata.name"] ?? []).length > 0,
  );

  function typed() {
    touched = true;
    // What the API server said of the name was of the one before.
    if (errors["metadata.name"]) delete errors["metadata.name"];
  }

  /** The template's parameters, which its conditions read. */
  const parameters = $derived((form?.parameters ?? {}) as Schema);
  /** What the form shows: the parameters, and what the instance uses. */
  const schema = $derived(withUses(parameters, form?.slots));
  /** Where the values of secret parameters go. */
  const secretOf = $derived(
    form
      ? {
          name: parametersSecret(
            (form.instance?.name ?? name.trim()) || "<name>",
            form.kind,
          ),
          namespace: form.instance ? form.namespace : namespace.trim(),
        }
      : undefined,
  );

  $effect(() => {
    // A new template starts afresh; a new namespace only asks again whether
    // the person may create there.
    const t = template;
    const ns = loadedFor;
    void loadForm(t, ns, editing || undefined).then(
      (f) => {
        if (t !== template) return;
        let fixed: { spec: unknown; causes?: Cause[] } | undefined;
        if (form?.template !== f.template) {
          const schema = withUses(f.parameters as Schema, f.slots);
          let spec = f.instance?.spec as Record<string, unknown> | undefined;
          if (f.instance) {
            // What waits to apply to it first, and what the form fixes.
            const before = earlier(
              pending.list,
              { namespace: f.namespace, crd: f.crd, name: f.instance.name },
              fixing || undefined,
            );
            for (const c of before) {
              spec = merged(spec, (c.body as InstanceChange).spec) as Record<
                string,
                unknown
              >;
            }
            laid = before.length;
            base = spec ?? {};
            const change = fixing ? changeOf(fixing) : undefined;
            fixReason = change?.state === "failed" ? (change.reason ?? "") : "";
            if (change) {
              fixed = {
                spec: (change.body as InstanceChange).spec,
                causes: change.causes,
              };
            }
          }
          const opened = (over?: unknown) =>
            initial(
              schema,
              over === undefined ? spec : merged(spec, over),
            ) as Record<string, unknown>;
          held = opened(fixed?.spec);
          start = opened();
        }
        if (f.instance) name = f.instance.name;
        form = f;
        failed = "";
        // What the API server refused of the change fixed shows by its
        // fields.
        const causes = fixed?.causes;
        if (causes) void tick().then(() => show({ message: "", causes }));
      },
      (e: unknown) => {
        failed = e instanceof Error ? e.message : String(e);
      },
    );
  });

  function recheck() {
    const ns = namespace.trim();
    if (ns !== "" && ns !== loadedFor) loadedFor = ns;
  }

  /** The instance, as Create sends it, or in edit the change Save sends;
   * or the field whose JSON does not parse. */
  const built = $derived.by(() => {
    if (!form) return undefined;
    try {
      if (form.instance) {
        const before = base;
        return {
          change: {
            apiVersion: form.apiVersion,
            kind: form.kind,
            metadata: {
              name: form.instance.name,
              namespace: form.namespace,
              generation: form.instance.generation,
            },
            spec: changes(schema, held, start, before),
          } satisfies InstanceChange,
        };
      }
      const spec = value({ ...schema, default: undefined }, held, "spec");
      return {
        object: {
          apiVersion: form.apiVersion,
          kind: form.kind,
          metadata: { name: name.trim(), namespace: namespace.trim() },
          spec: (spec ?? {}) as Record<string, unknown>,
        } satisfies NewInstance,
      };
    } catch (e) {
      if (e instanceof Unparsed) return { unparsed: e };
      throw e;
    }
  });

  /** In edit, the command that makes the same change. */
  const command = $derived.by(() => {
    const change = built?.change;
    if (!change || !form?.instance) return "";
    return patchCommand(
      form.crd,
      change.metadata.name,
      change.metadata.namespace,
      form.instance.resourceVersion,
      change.spec,
    );
  });
  const unchanged = $derived(
    !!built?.change && Object.keys(built.change.spec).length === 0,
  );

  const preview = $derived(
    built?.object
      ? yaml(built.object)
      : built?.change
        ? yaml({ spec: built.change.spec })
        : "",
  );
  const unparsed = $derived(built?.unparsed);

  /** The action the form takes, and whether the person may. */
  const action = $derived(form?.instance ? form.instance.update : form?.create);
  const allowed = $derived(!!action?.allowed);

  /** The namespace's instances, followed while the form has a text whose
   * expressions may read their outputs: one just created gets them while
   * the form is open. */
  let instances: Instance[] = $state.raw([]);
  const reads = $derived((form?.expressions ?? []).length > 0);
  $effect(() => {
    if (!reads) return;
    const stop = watch({
      namespace: loadedFor,
      onInstances: (all) => (instances = all.instances),
    });
    return () => {
      stop();
      instances = [];
    };
  });

  /** The parameters whose texts may hold expressions, and what those
   * read. */
  const expressions = $derived({
    params: form?.expressions ?? [],
    uses: used(form?.slots, held, instances),
  });

  const widgets = $derived(form?.ui?.widgets ?? {});
  const sections = $derived(
    form ? sectionsOf(schema, form.ui ?? undefined) : [],
  );

  /** Each condition's value, by its text; one the engine could not
   * evaluate holds. */
  let truth: Record<string, boolean | undefined> = $state({});
  /** The form and conditions `truth` holds the values of. */
  let evaluatedFor: string | undefined = $state();
  let asked = 0;

  const conditions = $derived.by(() => {
    const all = new SvelteSet<string>();
    const add = (c?: string | null) => c && all.add(c);
    for (const section of sections) {
      add(section.visibleWhen);
      add(section.enabledWhen);
    }
    for (const w of Object.values(widgets)) {
      add(w.visibleWhen);
      add(w.enabledWhen);
    }
    return [...all];
  });

  /** The form and its conditions, as `truth` must be evaluated for. */
  const evaluating = $derived(
    form ? JSON.stringify([form.template, conditions]) : undefined,
  );
  /** Whether `truth` holds the values of this form's own conditions: until
   * then, the form shows none of its parameters, rather than every one. */
  const evaluated = $derived(
    evaluating !== undefined && evaluatedFor === evaluating,
  );

  $effect(() => {
    const key = evaluating;
    if (key === undefined) return;
    const texts = conditions;
    const mine = ++asked;
    if (texts.length === 0) {
      truth = {};
      evaluatedFor = key;
      return;
    }
    let params: unknown;
    try {
      params = current(parameters, held);
    } catch (e) {
      // A JSON field that does not parse shows its error; the conditions
      // keep their values until it parses.
      if (e instanceof Unparsed) return;
      throw e;
    }
    void evaluate(parameters, params, texts.map(expression)).then((values) => {
      if (mine !== asked) return;
      truth = Object.fromEntries(texts.map((t, i) => [t, values[i]]));
      evaluatedFor = key;
    });
  });

  /** Whether a condition holds: one not set, or one the engine could not
   * evaluate, does. */
  function holds(condition?: string | null): boolean {
    return !condition || truth[condition] !== false;
  }

  /** The sections that show, in order. */
  const shown = $derived(sections.filter((s) => holds(s.visibleWhen)));

  /** Whether a parameter shows. */
  function visible(param: string): boolean {
    return (
      shown.some((s) => s.fields.includes(param)) &&
      holds(widgets[param]?.visibleWhen)
    );
  }

  // A hidden parameter goes back to its default, once the conditions say
  // which are hidden.
  $effect(() => {
    if (!evaluated) return;
    for (const [param, s] of Object.entries(schema.properties ?? {})) {
      if (visible(param)) continue;
      const fresh = initial(s);
      if (!same(held[param], fresh)) held[param] = fresh;
    }
  });

  const wizard = $derived(form?.ui?.layout === "wizard" && shown.length > 1);
  let step = $state(0);
  const last = $derived(!wizard || step >= shown.length - 1);

  /** Whether a section shows now: every one, or a wizard's current step. */
  function stepShows(section: Section): boolean {
    return (
      !wizard || shown.indexOf(section) === Math.min(step, shown.length - 1)
    );
  }

  function next(event: Event) {
    event.preventDefault();
    step = Math.min(step + 1, shown.length - 1);
  }

  async function copy() {
    await navigator.clipboard.writeText(command || preview);
    copied = true;
    setTimeout(() => (copied = false), 2000);
  }

  async function create(event: SubmitEvent) {
    event.preventDefault();
    if (!last) {
      next(event);
      return;
    }
    if (!form || (!built?.object && !built?.change)) return;
    if (!edit && nameProblem(name.trim()) !== "") {
      touched = true;
      await tick();
      document.getElementById("field-metadata.name")?.focus();
      return;
    }
    if (built.change && form.instance) {
      // Collected with the other pending changes, written when applied.
      const change: NewChange = patchChange(
        { ...form, instance: form.instance },
        built.change.spec,
        `Change ${form.instance.name}: ${Object.keys(built.change.spec).join(", ")}`,
      );
      if (fixing && changeOf(fixing)) replaceChange(fixing, change);
      else addChange(change);
      if (saved) {
        saved();
        return;
      }
      const query = new URLSearchParams({
        namespace: form.namespace,
        kind: form.crd,
        name: form.instance.name,
      });
      navigate(`/instances?${query.toString()}`);
      return;
    }
    sending = true;
    refused = "";
    errors = {};
    const outcome = built.object ? await createInstance(built.object) : {};
    sending = false;
    if (outcome.created) {
      const query = new URLSearchParams({
        namespace: outcome.created.namespace,
        kind: outcome.created.crd,
        name: outcome.created.name,
      });
      navigate(`/instances?${query.toString()}`);
      return;
    }
    await show(outcome.refusal ?? { message: "The change failed." });
  }

  /** Shows what the API server refused: each field it names next to the
   * field, the rest above the buttons; the first field refused takes the
   * focus. */
  async function show(refusal: { message: string; causes?: Cause[] | null }) {
    const known = ["metadata.name", ...paths(schema, held, "spec")].filter(
      (p) => p !== "spec",
    );
    const placed: Record<string, string[]> = {};
    const unplaced: string[] = [];
    for (const cause of refusal.causes ?? []) {
      const at = owner(cause.field ?? "", known);
      const text = cause.field
        ? `${cause.field}: ${cause.message}`
        : cause.message;
      if (at === "") unplaced.push(text);
      else (placed[at] ??= []).push(cause.message);
    }
    errors = placed;
    // A wizard goes to the first step with a refused field.
    const first = shown.findIndex((section) =>
      Object.keys(placed).some((at) =>
        section.fields.some(
          (f) =>
            at === `spec.${f}` ||
            at.startsWith(`spec.${f}.`) ||
            at.startsWith(`spec.${f}[`),
        ),
      ),
    );
    if (wizard && first >= 0) step = first;
    refused =
      unplaced.length > 0 || Object.keys(placed).length === 0
        ? refusal.message
        : "";
    // The first field refused takes the focus; a radio group, its first
    // button.
    await tick();
    element
      ?.querySelector<HTMLElement>(
        ':is(input, select, textarea, [role="textbox"])[aria-invalid="true"], [role="radiogroup"][aria-invalid="true"] input',
      )
      ?.focus();
  }
</script>

{#if failed}
  <h1 id="form-title" class="form-title-plain">{edit ? "Edit" : "New"}</h1>
  <EmptyState title={edit ? "No such instance" : "No form for this template"}>
    {failed}
  </EmptyState>
{:else if !form}
  <h1 id="form-title" class="form-title-plain">{edit ? "Edit" : "New"}</h1>
  <p class="text-secondary" aria-live="polite">Loading the form</p>
{:else}
  {@const entry = templateEntry(form.template)}
  <header class="form-head">
    <TemplateIcon icon={entry?.icon} size={40} />
    <div>
      {#if form.instance}
        <h1 id="form-title">Edit {form.instance.name}</h1>
      {:else}
        <h1 id="form-title">New {titleOf(entry, form.kind)}</h1>
      {/if}
      <p class="text-secondary">
        In <span class="mono">{loadedFor}</span> · template
        <span class="mono">{form.template}</span>
        {form.templateVersion}
      </p>
    </div>
  </header>

  <div class="layout">
    <form
      class="form"
      novalidate
      onsubmit={create}
      bind:this={element}
      data-form={form.template}
      data-evaluated={evaluated}
    >
      {#if form.instance && (laid > 0 || fixing)}
        <p class="text-secondary pending-note" data-laid={laid}>
          {#if fixing}
            Fixing a pending change{fixReason
              ? `, which failed: ${fixReason}`
              : ""}. Save makes it anew in its place.
          {/if}
          {#if laid > 0}
            It starts from {form.instance.name} with the {laid === 1
              ? "pending change"
              : `${laid} pending changes`} before this one laid over it.
          {/if}
        </p>
      {/if}
      <div class="field" data-field="metadata.namespace">
        <label class="name" for="field-metadata.namespace">Namespace</label>
        <input
          id="field-metadata.namespace"
          class="mono"
          spellcheck="false"
          readonly={edit}
          bind:value={namespace}
          onchange={recheck}
        />
      </div>
      <div class="field" data-field="metadata.name">
        <div class="head">
          <label class="name" for="field-metadata.name">Name</label>
          {#if !edit}
            <span class="label" aria-hidden="true">Required</span>
          {/if}
        </div>
        {#if !edit}
          <p class="help text-secondary" id="field-metadata.name-help">
            {NAME_RULE}
          </p>
        {/if}
        <input
          id="field-metadata.name"
          class="mono"
          spellcheck="false"
          autocomplete="off"
          readonly={edit}
          aria-required={edit ? undefined : "true"}
          aria-describedby={nameDescribed}
          aria-invalid={nameInvalid ? "true" : undefined}
          bind:value={name}
          oninput={typed}
        />
        {#if nameError}
          <p
            class="error"
            id="field-metadata.name-problem"
            data-error="metadata.name"
            data-name-problem
          >
            {nameError}
          </p>
        {/if}
        {#each errors["metadata.name"] ?? [] as message, i (i)}
          <p
            class="error"
            id={`field-metadata.name-error-${i}`}
            data-error="metadata.name"
          >
            {message}
          </p>
        {/each}
      </div>

      {#if !evaluated}
        <p class="text-secondary" aria-live="polite" data-evaluating>
          Loading the form
        </p>
      {:else}
        {#if wizard}
          <p
            class="steps label"
            data-step={Math.min(step, shown.length - 1) + 1}
            data-steps={shown.length}
          >
            Step {Math.min(step, shown.length - 1) + 1} of {shown.length}
          </p>
        {/if}
        {#each shown as section, i (i)}
          {#if stepShows(section)}
            {@const enabled = holds(section.enabledWhen)}
            {@const folded =
              !!section.collapsed && !wizard && sections.length > 1}
            <fieldset
              class="section"
              class:titled={sections.length > 1}
              class:folded
              class:open={!folded || opened.has(i) || errorIn(section)}
              data-section={section.title}
              disabled={!enabled}
            >
              {#if sections.length > 1}
                <legend class="title">
                  {#if folded}
                    <button
                      type="button"
                      class="fold"
                      aria-expanded={opened.has(i) || errorIn(section)}
                      onclick={() =>
                        opened.has(i) ? opened.delete(i) : opened.add(i)}
                    >
                      <ChevronRight
                        size={16}
                        strokeWidth={1.5}
                        aria-hidden="true"
                      />
                      {section.title}
                    </button>
                  {:else}
                    {section.title || "Other parameters"}
                  {/if}
                </legend>
              {/if}
              {#each section.fields as param (param)}
                {#if visible(param)}
                  <Field
                    schema={(schema.properties ?? {})[param]}
                    holder={held}
                    key={param}
                    name={param}
                    path={`spec.${param}`}
                    widget={widgets[param]}
                    choices={form.choices?.[param]}
                    offers={form.offers}
                    {expressions}
                    disabled={!enabled ||
                      !holds(widgets[param]?.enabledWhen) ||
                      (edit && !!fixed((schema.properties ?? {})[param]))}
                    fixed={edit
                      ? fixed((schema.properties ?? {})[param])
                      : undefined}
                    required={(schema.required ?? []).includes(param)}
                    parametersSecret={secretOf}
                    {errors}
                    unparsed={unparsed?.path}
                  />
                {/if}
              {/each}
            </fieldset>
          {/if}
        {/each}
      {/if}

      {#if refused}
        <p class="error refused" role="alert" data-refused>{refused}</p>
      {/if}
      {#if unparsed}
        <p
          class="error"
          id="form-unparsed"
          role="alert"
          data-error={unparsed.path}
        >
          {unparsed.path}: {unparsed.message}
        </p>
      {/if}

      <div class="actions">
        {#if wizard && step > 0}
          <Button onclick={() => (step = Math.max(step - 1, 0))}>Back</Button>
        {/if}
        {#if last}
          <Button
            variant="primary"
            type="submit"
            disabled={!allowed ||
              sending ||
              !!unparsed ||
              !evaluated ||
              unchanged ||
              !!nameError}
          >
            {#if sending}
              {edit ? "Saving" : "Creating"}
            {:else}
              {edit ? "Save" : "Create"}
            {/if}
          </Button>
        {:else}
          <Button variant="primary" onclick={next}>Next</Button>
        {/if}
        {#if unchanged && allowed}
          <p class="text-secondary unchanged" data-unchanged>
            No changes to save
          </p>
        {/if}
        {#if action && !action.allowed}
          <p
            class="text-secondary missing"
            data-missing-permission={edit ? "edit" : "create"}
          >
            {edit ? "Changing" : "Creating"} it takes
            <span class="mono">{action.permission}</span>, which you do not
            have.
          </p>
        {/if}
      </div>
    </form>

    <details class="preview" data-yaml>
      <summary>
        <ChevronRight size={16} strokeWidth={1.5} aria-hidden="true" />
        <span class="summary-title" id="preview-title">YAML</span>
        <span class="text-secondary">
          {edit
            ? "the change Save adds, to copy into Git instead"
            : "what Create sends, to copy into Git instead"}
        </span>
      </summary>
      <div class="preview-head">
        <Button variant="ghost" onclick={copy} disabled={!preview}>
          {copied ? "Copied" : "Copy"}
        </Button>
      </div>
      <YamlView text={preview} data-preview />
      {#if edit}
        <p class="text-secondary note">
          Applied from the pending changes, it is one merge patch, as you, which
          this command repeats:
        </p>
        <pre class="code-block" data-command><code>{command}</code></pre>
      {:else}
        <p class="text-secondary note">
          Create sends this as one request, as you. <span class="mono">
            kubectl create -f
          </span> with it creates the same instance.
        </p>
      {/if}
    </details>
  </div>
{/if}

<style>
  .form-head {
    display: flex;
    gap: var(--space-2);
    align-items: center;
    margin: 0 0 var(--space-4);
  }

  .form-head h1,
  .form-title-plain {
    font-size: var(--text-xl);
    overflow-wrap: anywhere;
  }

  .form-title-plain {
    margin-bottom: var(--space-3);
    padding-right: var(--space-6);
  }

  .layout {
    display: flex;
    flex-direction: column;
    gap: var(--space-4);
  }

  .form {
    display: flex;
    flex-direction: column;
    gap: var(--space-3);
    min-width: 0;
  }

  .field {
    display: flex;
    flex-direction: column;
    gap: var(--space-1);
  }

  /* The label and its Required marker. */
  .head {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: var(--space-1);
  }

  .name {
    font-weight: 500;
  }

  .help {
    font-size: var(--text-sm);
    overflow-wrap: anywhere;
  }

  .pending-note {
    margin: 0;
    padding-left: var(--space-1);
    border-left: 2px solid var(--accent-muted);
    font-size: var(--text-sm);
    overflow-wrap: anywhere;
  }

  .section {
    display: flex;
    flex-direction: column;
    gap: var(--space-3);
    min-inline-size: 0;
    margin: 0;
    padding: 0;
    border: none;
  }

  .section.titled {
    padding-top: var(--space-2);
    border-top: 1px solid var(--border-strong);
  }

  .title {
    padding: 0 var(--space-1) 0 0;
    font: 600 var(--text-lg) / var(--leading-heading) var(--font-heading);
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-2);
  }

  .missing,
  .unchanged,
  .note {
    font-size: var(--text-sm);
    overflow-wrap: anywhere;
  }

  .preview {
    display: flex;
    flex-direction: column;
    gap: var(--space-1);
    min-width: 0;
    padding-top: var(--space-2);
    border-top: 1px solid var(--border);
  }

  .preview summary {
    list-style: none;
    display: flex;
    flex-wrap: wrap;
    gap: var(--space-1);
    align-items: baseline;
    cursor: pointer;
    font-size: var(--text-sm);
  }

  .summary-title {
    font-weight: 600;
  }

  .preview summary::-webkit-details-marker {
    display: none;
  }

  .preview summary :global(svg),
  .fold :global(svg) {
    align-self: center;
    transition: transform 150ms ease-out;
  }

  .preview[open] summary :global(svg),
  .folded.open .fold :global(svg) {
    transform: rotate(90deg);
  }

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

  /* A folded section shows its title only, until opened. */
  .folded:not(.open) > :global(:not(legend)) {
    display: none;
  }

  /* The panel's title and its actions stay in view while the form
     scrolls. */
  .form-head {
    position: sticky;
    top: calc(-1 * var(--space-3));
    z-index: 1;
    padding: var(--space-3) var(--space-6) var(--space-2) 0;
    margin-top: calc(-1 * var(--space-3));
    background: var(--bg-surface);
  }

  .actions {
    position: sticky;
    bottom: calc(-1 * var(--space-3));
    z-index: 1;
    padding: var(--space-2) 0 var(--space-3);
    margin-bottom: calc(-1 * var(--space-3));
    border-top: 1px solid var(--border);
    background: var(--bg-surface);
  }

  /* What cannot change reads as text, not as a field. */
  .field input[readonly] {
    padding-left: 0;
    border-color: transparent;
    background: none;
  }

  .preview-head {
    display: flex;
    justify-content: flex-end;
    margin-top: var(--space-1);
  }
</style>
