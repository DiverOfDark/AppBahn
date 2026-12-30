<!--
  The env mapping of one edge, in the project page's sidebar: the
  variables of the instance whose slot it is that read what fills the
  slot, each editable with the expression
  editor of its form, and the variables its pod gets, every one, with the
  value each has now. A secret or masked output, and what is computed from
  one, shows as dots until the person reveals the outputs of what fills the
  slot: a masked one from its status, a secret one read from the API server
  as the person, when they may read its Secret. Two variables of one
  parameter may not share a name. Adding puts one
  merge patch of the variables in the pending changes, as the form's Save
  does; Stop using puts the one that empties the slot there.
-->
<script lang="ts">
  import { Button, IconButton } from "@appbahn/design";
  import Trash from "@lucide/svelte/icons/trash-2";
  import { untrack } from "svelte";
  import { revealSecret, type GraphEdge, type Instances } from "../lib/api";
  import { instanceOf } from "../lib/canvas";
  import { expressions, type Expressions, type Shown } from "../lib/cel";
  import { visibleOf } from "../lib/expressions";
  import { ANY, used, type Used } from "../lib/form";
  import { addChange } from "../lib/pending.svelte";
  import {
    clashes,
    mapped,
    patchChange,
    readAs,
    reads,
    remapping,
    revealable,
    variables,
    type Opened,
    type Variable,
  } from "../lib/wire";
  import { addUnwiring, openInstance } from "../lib/wiring.svelte";
  import ExpressionField from "./ExpressionField.svelte";

  let {
    data,
    edge,
    onclose,
  }: {
    data: Instances;
    /** The edge whose variables show. */
    edge: GraphEdge;
    /** Closes it: Cancel, or a change added. */
    onclose: () => void;
  } = $props();
  let o: Opened | undefined = $state.raw();
  let failed = $state("");
  /** The variables of each parameter, as the person edits them. */
  let rows: Record<string, Variable[]> = $state({});
  /** The rows the editor shows: those that read what fills the slot when
   * it opened, and those the person added. */
  let mine: Record<string, number[]> = $state({});
  let engine: Expressions | undefined = $state.raw();
  /** The outputs of what fills the slot, once revealed. */
  let revealed: Record<string, string> | undefined = $state();
  let revealing = $state(false);
  let revealFailed = $state("");

  const node = (id?: string) => data.canvas.nodes.find((n) => n.id === id);
  const source = $derived(node(edge.source));
  const target = $derived(node(edge.target));
  const instance = (id?: string) => {
    const n = node(id);
    return n && instanceOf(data, n);
  };
  const app = $derived(instance(edge.source));
  const provider = $derived(instance(edge.target));
  /** The name its variables read it under. */
  const as = $derived(readAs(source, edge));
  const params = $derived(o ? mapped(o.form) : []);
  const what = $derived(
    edge.entry ? `${edge.slot} · ${edge.entry}` : edge.slot,
  );
  const allowed = $derived(!!o?.form.instance.update.allowed);
  /** A named slot of one resource that the instance may not leave
   * empty. */
  const required = $derived.by(() => {
    const slots = o?.form.slots ?? {};
    if (ANY in slots) return false;
    const s = slots[edge.slot];
    return !!s && !s.optional && !s.multiple;
  });

  /** What the instance uses, as its variables read it. */
  const uses: Record<string, Used> = $derived(
    o ? used(o.form.slots, o.start, data.instances) : {},
  );

  // Each edge opens afresh: its variables as they are now.
  const shownEdge = $derived(edge.id);
  $effect(() => {
    void shownEdge;
    o = undefined;
    failed = "";
    revealed = undefined;
    revealFailed = "";
    untrack(() => void load());
  });

  async function load() {
    const from = source;
    const template = app?.template;
    const asked = edge.id;
    if (!from || !template) return;
    try {
      const opened = await openInstance(from, data.namespace, template);
      const all: Record<string, Variable[]> = {};
      const shown: Record<string, number[]> = {};
      for (const p of mapped(opened.form)) {
        all[p] = variables(opened, p);
        shown[p] = all[p]
          .map((v, i) => (as && reads(v.value, as) ? i : -1))
          .filter((i) => i >= 0);
      }
      if (asked !== edge.id) return;
      rows = all;
      mine = shown;
      o = opened;
    } catch (e) {
      if (asked !== edge.id) return;
      failed = e instanceof Error ? e.message : String(e);
    }
  }

  void expressions().then(
    (loaded) => (engine = loaded),
    () => undefined,
  );

  function addRow(param: string) {
    rows[param] = [...(rows[param] ?? []), { name: "", value: "" }];
    mine[param] = [...(mine[param] ?? []), rows[param].length - 1];
  }

  function removeRow(param: string, i: number) {
    rows[param] = rows[param].filter((_, j) => j !== i);
    mine[param] = mine[param]
      .filter((j) => j !== i)
      .map((j) => (j > i ? j - 1 : j));
  }

  /** The merge patch of every parameter's variables as they stand. */
  const patch = $derived.by(() => {
    if (!o) return {};
    let spec: Record<string, unknown> = {};
    for (const p of params)
      spec = { ...spec, ...remapping(o, p, rows[p] ?? []) };
    return spec;
  });
  const changed = $derived(Object.keys(patch).length > 0);
  /** The rows of each parameter whose name another of its variables has,
   * shown or not. */
  const clashing: Record<string, Set<number>> = $derived(
    Object.fromEntries(params.map((p) => [p, clashes(rows[p] ?? [])])),
  );
  const clash = $derived(params.some((p) => clashing[p].size > 0));

  function addMapping() {
    if (!o || !changed || clash) return;
    addChange(
      patchChange(
        o.form,
        patch,
        `Change ${o.form.instance.name}'s variables: ${Object.keys(patch).join(", ")}`,
      ),
    );
    onclose();
  }

  function stopUsing() {
    if (!o || !target) return;
    addUnwiring(o, edge, target.name);
    onclose();
  }

  /** What may be seen of each resource's outputs, with those of what fills
   * the slot once revealed. */
  const visible = $derived.by(() => {
    const seen = visibleOf(uses);
    if (as && revealed && seen[as]) seen[as] = { ...seen[as], ...revealed };
    return seen;
  });

  /** Whether what fills the slot has an output kept from view. */
  const kept = $derived(
    !!provider?.outputs.some((out) => out.secret || out.masked),
  );
  /** The outputs of what fills the slot the person may reveal. */
  const showable = $derived(
    provider ? revealable(provider.outputs, !!provider.reveal?.allowed) : [],
  );

  async function reveal() {
    if (revealed) {
      revealed = undefined;
      return;
    }
    const p = provider;
    if (!p) return;
    revealing = true;
    revealFailed = "";
    try {
      const values: Record<string, string> = {};
      for (const out of showable) {
        if (!out.secret) {
          values[out.name] = out.value ?? "";
        } else if (p.bindingSecret) {
          values[out.name] = await revealSecret(
            data.namespace,
            p.bindingSecret,
            out.name,
          );
        }
      }
      revealed = values;
    } catch (e) {
      revealFailed = e instanceof Error ? e.message : String(e);
    } finally {
      revealing = false;
    }
  }

  /** The value a text has now, as far as the person sees it. */
  function now(text: string): { shown: string; known: boolean } {
    if (!text.includes("${{") || !engine) {
      return { shown: text.replaceAll("$${{", "${{"), known: true };
    }
    const parts: Shown[] = engine.preview(text, visible);
    if (parts.length === 0 || parts.some((s) => s.kind === "unknown")) {
      return { shown: "", known: false };
    }
    return {
      shown: parts.map((s) => (s.kind === "text" ? s.text : "••••")).join(""),
      known: true,
    };
  }

  /** Every variable the pod gets, by name. */
  const env = $derived(
    params
      .flatMap((p) =>
        (rows[p] ?? []).map((v, i) => ({ key: `${p}/${i}`, ...v })),
      )
      .filter((v) => v.name.trim() !== "")
      .map((v) => ({ key: v.key, name: v.name.trim(), ...now(v.value) }))
      .sort((a, b) => a.name.localeCompare(b.name)),
  );
</script>

<section
  class="env-mapping"
  aria-labelledby="env-title"
  data-env-mapping={edge.id}
>
  {#if source && target}
    <h2 id="env-title" tabindex="-1" data-sidebar-title>
      {source.name} uses {target.name} as <span class="mono">{what}</span>
    </h2>
    {#if failed}
      <p class="error" role="alert">{failed}</p>
    {:else if !o}
      <p class="text-secondary" aria-live="polite">Loading its variables</p>
    {:else}
      {#if !allowed}
        <p class="text-secondary" data-env-denied>
          You may not change {source.name}: it takes
          <span class="mono">{o.form.instance.update.permission}</span>.
        </p>
      {/if}
      {#if params.length === 0 || !as}
        <p class="text-secondary" data-env-none>
          {source.name}'s template reads what fills {what} itself: it has no variables
          of its own to map.
        </p>
      {:else}
        {#each params as param (param)}
          <section class="vars" aria-labelledby="env-vars-{param}">
            <h3 id="env-vars-{param}">
              Variables of <span class="mono">{param}</span> that read
              <span class="mono">{as}</span>
            </h3>
            {#if (mine[param] ?? []).length === 0}
              <p class="text-secondary" data-env-empty>
                None reads <span class="mono">{as}</span> yet.
              </p>
            {/if}
            {#each mine[param] ?? [] as i (i)}
              {@const row = rows[param][i]}
              {@const taken = clashing[param].has(i)}
              <div class="row" data-env-var={row.name}>
                <label class="key">
                  <span class="visually-hidden">Name</span>
                  <input
                    class="mono"
                    spellcheck="false"
                    autocomplete="off"
                    placeholder="NAME"
                    disabled={!allowed}
                    aria-invalid={taken || undefined}
                    aria-describedby={taken
                      ? `env-${param}-${i}-clash`
                      : undefined}
                    bind:value={rows[param][i].name}
                    data-env-name
                  />
                </label>
                <div class="value">
                  <label
                    class="visually-hidden"
                    id="env-{param}-{i}-label"
                    for="env-{param}-{i}"
                  >
                    Value of {row.name || "the new variable"}
                  </label>
                  <ExpressionField
                    id="env-{param}-{i}"
                    bind:value={rows[param][i].value}
                    {uses}
                    disabled={!allowed}
                  />
                </div>
                <IconButton
                  label="Remove {row.name || 'the new variable'}"
                  icon={Trash}
                  disabled={!allowed}
                  onclick={() => removeRow(param, i)}
                />
                {#if taken}
                  <p
                    class="error clash"
                    id="env-{param}-{i}-clash"
                    role="alert"
                    data-env-clash
                  >
                    Another variable of <span class="mono">{param}</span> is
                    named <span class="mono">{row.name.trim()}</span>.
                  </p>
                {/if}
              </div>
            {/each}
            <Button
              type="button"
              disabled={!allowed}
              onclick={() => addRow(param)}
              data-env-add
            >
              Add a variable
            </Button>
          </section>
        {/each}
        <section class="pod" aria-labelledby="env-pod">
          <div class="pod-head">
            <h3 id="env-pod">What the pod gets</h3>
            {#if kept}
              <Button
                type="button"
                disabled={revealing || showable.length === 0}
                aria-pressed={!!revealed}
                onclick={reveal}
                data-env-reveal
              >
                {revealed ? "Hide values" : "Reveal values"}
              </Button>
            {/if}
          </div>
          {#if kept && provider?.reveal && !provider.reveal.allowed}
            <p class="text-secondary" data-env-reveal-denied>
              Revealing {target.name}'s secret outputs takes
              <span class="mono">{provider.reveal.permission}</span>.
            </p>
          {/if}
          {#if revealFailed}
            <p class="error" role="alert">{revealFailed}</p>
          {/if}
          {#if env.length === 0}
            <p class="text-secondary">No variables.</p>
          {:else}
            <dl class="env" data-env-preview>
              {#each env as v (v.key)}
                <div data-env-preview-var={v.name}>
                  <dt class="mono">{v.name}</dt>
                  <dd class="mono" data-env-value>
                    {#if v.known}{v.shown}{:else}<span class="text-secondary">
                        not known yet
                      </span>{/if}
                  </dd>
                </div>
              {/each}
            </dl>
          {/if}
        </section>
      {/if}
    {/if}
    <div class="actions">
      {#if o}
        <Button
          type="button"
          disabled={!allowed || required}
          title={required
            ? `${what} is required: drag it onto another resource to change what fills it.`
            : undefined}
          onclick={stopUsing}
          data-env-unwire
        >
          Stop using {target.name}
        </Button>
      {/if}
      <span class="spacer"></span>
      <Button type="button" onclick={onclose}>Cancel</Button>
      <Button
        type="button"
        variant="primary"
        disabled={!allowed || !changed || clash}
        onclick={addMapping}
        data-env-save
      >
        Add to pending changes
      </Button>
    </div>
    {#if required && o}
      <p class="text-secondary note">
        <span class="mono">{what}</span> is required: drag it onto another resource
        to change what fills it.
      </p>
    {/if}
  {/if}
</section>

<style>
  .env-mapping {
    container-type: inline-size;
  }

  h2 {
    margin: 0 0 var(--space-2);
    font-size: var(--text-xl);
    overflow-wrap: anywhere;
  }

  h2:focus {
    outline: none;
  }

  h3 {
    margin: 0;
    font-size: var(--text-base);
  }

  p {
    margin: 0;
  }

  section {
    display: flex;
    flex-direction: column;
    gap: var(--space-1);
    margin-bottom: var(--space-2);
  }

  .row {
    display: grid;
    grid-template-columns: minmax(6rem, 12rem) minmax(0, 1fr) auto;
    align-items: start;
    gap: var(--space-1);
  }

  .key input {
    width: 100%;
    box-sizing: border-box;
  }

  .value {
    min-width: 0;
  }

  .clash {
    grid-column: 1 / -1;
    font-size: var(--text-sm);
  }

  .pod-head {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-1);
  }

  .env {
    display: flex;
    flex-direction: column;
    gap: var(--space-1);
    margin: 0;
    padding: var(--space-1) var(--space-2);
    border: 1px solid var(--border);
    border-radius: var(--radius-card);
    background: var(--bg-surface);
  }

  .env div {
    display: flex;
    flex-wrap: wrap;
    gap: 0 var(--space-1);
    min-width: 0;
  }

  .env dt {
    font-weight: 600;
  }

  .env dt::after {
    content: "=";
    margin-left: var(--space-1);
    color: var(--text-tertiary);
  }

  .env dd {
    min-width: 0;
    margin: 0;
    overflow-wrap: anywhere;
  }

  .mono {
    font-family: var(--font-mono);
  }

  .error {
    color: var(--status-error);
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-1);
  }

  .spacer {
    flex: 1;
  }

  .note {
    margin-top: var(--space-1);
    font-size: var(--text-sm);
  }

  .visually-hidden {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip-path: inset(50%);
    white-space: nowrap;
  }

  @container (max-width: 480px) {
    .row {
      grid-template-columns: minmax(0, 1fr) auto;
    }

    .row .value {
      grid-column: 1 / -1;
      grid-row: 2;
    }
  }
</style>
