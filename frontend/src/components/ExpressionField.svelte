<!--
  A text that may hold `${{ }}` expressions over the outputs of what the
  instance uses. Its editor, which colours, completes and checks them, loads
  when the first such text shows; until then, and when it cannot load, it is
  a plain input. What is wrong with an expression shows under it, a moment
  after the person stops typing; it stops nobody from saving, as the
  controller decides. Under it too, the value the text has now, with what the
  person may not see dotted out. The button beside it opens a small form that
  writes an expression from an output and what to do with it.
-->
<script lang="ts">
  import { IconButton } from "@appbahn/design";
  import Braces from "@lucide/svelte/icons/braces";
  import type { Component } from "svelte";
  import {
    expressions,
    type Expressions,
    type Fault,
    type Shown,
  } from "../lib/cel";
  import { isNote, resourcesOf, says, visibleOf } from "../lib/expressions";
  import type { Used } from "../lib/form";
  import type { Props } from "./ExpressionEditor.svelte";
  import InsertExpression from "./InsertExpression.svelte";

  let {
    id,
    value = $bindable(),
    uses,
    disabled = false,
    described,
    invalid,
    required,
  }: {
    id: string;
    value: string | undefined;
    uses: Record<string, Used>;
    disabled?: boolean;
    described?: string;
    invalid?: "true";
    required?: "true";
  } = $props();

  /** How long after the last change what is wrong shows. */
  const SETTLES = 500;

  let engine: Expressions | undefined = $state.raw();
  type Inserts = { insert: (expression: string) => void };
  let Editor: Component<Props, Inserts, "value"> | undefined = $state.raw();
  let editor: Inserts | undefined = $state.raw();
  let inserting = $state(false);
  let plain: HTMLInputElement | undefined = $state();
  /** Where the cursor stood in the plain input, when it had the focus. */
  let cursor: number | undefined = $state();

  void Promise.all([expressions(), import("./ExpressionEditor.svelte")]).then(
    ([loaded, editor]) => {
      if (plain && document.activeElement === plain) {
        cursor = plain.selectionStart ?? 0;
      }
      engine = loaded;
      Editor = editor.default;
    },
    () => undefined,
  );

  let faults: Fault[] = $state.raw([]);
  /** The value the text has now, when an expression in it has one. */
  let preview: Shown[] = $state.raw([]);
  let checked = false;
  $effect(() => {
    if (!engine) return;
    const [cel, text, resources, visible] = [
      engine,
      value ?? "",
      resourcesOf(uses),
      visibleOf(uses),
    ];
    const timer = setTimeout(
      () => {
        checked = true;
        const holds = text.includes("${{");
        faults = holds ? cel.faults(text, resources) : [];
        const shown = holds ? cel.preview(text, visible) : [];
        // Nothing to see in a value that is all hidden, or not known.
        preview =
          shown.some((s) => s.kind === "text") &&
          !shown.some((s) => s.kind === "unknown")
            ? shown
            : [];
      },
      checked ? SETTLES : 0,
    );
    return () => clearTimeout(timer);
  });

  /** Each thing said once, however many expressions it is wrong with. */
  const said = $derived([
    ...new Map(faults.map((f) => [says(f, uses), isNote(f)])),
  ]);
  const describedBy = $derived(
    [described, said.length > 0 ? `${id}-expressions` : ""]
      .filter(Boolean)
      .join(" ") || undefined,
  );
</script>

<div class="line">
  {#if Editor && engine}
    <Editor
      {id}
      bind:value
      bind:this={editor}
      {engine}
      {uses}
      {faults}
      {cursor}
      {disabled}
      described={describedBy}
      {invalid}
      {required}
    />
  {:else}
    <input
      {id}
      class="mono"
      spellcheck="false"
      {disabled}
      aria-describedby={describedBy}
      aria-invalid={invalid}
      aria-required={required}
      bind:value
      bind:this={plain}
    />
  {/if}
  <IconButton
    label="Insert an output"
    icon={Braces}
    disabled={disabled || !editor}
    aria-expanded={inserting}
    aria-controls={`${id}-insert`}
    onclick={() => (inserting = !inserting)}
  />
</div>
{#if inserting && engine}
  <InsertExpression
    id={`${id}-insert`}
    {engine}
    {uses}
    oninsert={(expression) => {
      inserting = false;
      editor?.insert(expression);
    }}
    onclose={() => (inserting = false)}
  />
{/if}
{#if preview.length > 0}
  <p class="now text-secondary" data-expression-value={id}>
    Now <span class="mono">
      {preview.map((s) => (s.kind === "text" ? s.text : "••••")).join("")}
    </span>
  </p>
{/if}
<div id={`${id}-expressions`} class="said" aria-live="polite">
  {#each said as [message, note] (message)}
    <p
      class={note ? "note text-secondary" : "error"}
      data-expression-fault={id}
      data-note={note}
    >
      {message}
    </p>
  {/each}
</div>

<style>
  .line {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    align-items: start;
  }

  .now {
    margin: 0;
    font-size: var(--text-sm);
    overflow-wrap: anywhere;
  }

  .said:empty {
    display: none;
  }

  .note {
    margin: 0;
    font-size: var(--text-sm);
    overflow-wrap: anywhere;
  }
</style>
