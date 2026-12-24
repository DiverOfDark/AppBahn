<!--
  The editor of a text with `${{ }}` expressions. It colours them, underlines
  what is wrong, and completes: after `$`, a whole expression per output;
  inside one, what is used, its outputs, and the functions that fit there,
  each with what it does. Ctrl+Space asks for them anywhere, Enter picks one.
  With no list open, Enter submits the form as an input's does, and
  Shift+Enter starts a new line. Pointing at a name says what it is. Typing
  `${{` adds its `}}`.
-->
<script module lang="ts">
  import type { Expressions, Fault, Named, Suggestion } from "../lib/cel";
  import type { Used } from "../lib/form";

  export interface Props {
    /** The id of what takes the text; its label's is `<id>-label`. */
    id: string;
    value: string | undefined;
    engine: Expressions;
    uses: Record<string, Used>;
    /** What is wrong with the text, to underline. */
    faults: Fault[];
    /** Where the cursor goes at first, to take the focus. */
    cursor?: number;
    disabled?: boolean;
    described?: string;
    invalid?: "true";
    required?: "true";
  }
</script>

<script lang="ts">
  import {
    autocompletion,
    completionStatus,
    pickedCompletion,
    type Completion,
    type CompletionContext,
    type CompletionResult,
  } from "@codemirror/autocomplete";
  import {
    history,
    historyKeymap,
    insertNewline,
    standardKeymap,
  } from "@codemirror/commands";
  import {
    Compartment,
    EditorState,
    StateEffect,
    StateField,
    type Extension,
  } from "@codemirror/state";
  import {
    Decoration,
    EditorView,
    hoverTooltip,
    keymap,
    type DecorationSet,
  } from "@codemirror/view";
  import { onMount, untrack } from "svelte";
  import {
    detail,
    isNote,
    resourcesOf,
    visibleOf,
    within,
  } from "../lib/expressions";

  let {
    id,
    value = $bindable(),
    engine,
    uses,
    faults,
    cursor,
    disabled = false,
    described,
    invalid,
    required,
  }: Props = $props();

  let host: HTMLDivElement;
  let view: EditorView | undefined = $state.raw();
  /** The text as this editor last took or gave it. */
  let known = "";

  function colours(state: EditorState): DecorationSet {
    return Decoration.set(
      engine
        .marks(state.doc.toString())
        .map((m) =>
          Decoration.mark({ class: `expression-${m.kind}` }).range(...m.span),
        ),
    );
  }

  const coloured = StateField.define<DecorationSet>({
    create: colours,
    update: (held, tr) => (tr.docChanged ? colours(tr.state) : held),
    provide: (field) => EditorView.decorations.from(field),
  });

  const underline = StateEffect.define<Fault[]>();
  const underlined = StateField.define<DecorationSet>({
    create: () => Decoration.none,
    update(held, tr) {
      for (const effect of tr.effects) {
        if (!effect.is(underline)) continue;
        const length = tr.state.doc.length;
        return Decoration.set(
          effect.value
            .filter(({ span: [from, to] }) => from < to && to <= length)
            .map((f) =>
              Decoration.mark({
                class: isNote(f) ? "expression-note" : "expression-fault",
              }).range(...f.span),
            ),
          true,
        );
      }
      return held.map(tr.changes);
    },
    provide: (field) => EditorView.decorations.from(field),
  });

  function option(s: Suggestion, index: number): Completion {
    return {
      label: s.label,
      detail: detail(s, uses),
      info: s.kind === "function" && s.help ? s.help : undefined,
      type: s.kind,
      // The engine's order: outputs, then `deps`, then functions.
      boost: s.kind === "output" ? 2 : s.kind === "function" ? 0 : 1,
      sortText: String(index).padStart(4, "0"),
      apply: (view, picked) =>
        view.dispatch({
          changes: { from: s.span[0], to: s.span[1], insert: s.insert },
          selection: { anchor: s.span[0] + s.cursor },
          annotations: pickedCompletion.of(picked),
          userEvent: "input.complete",
          scrollIntoView: true,
        }),
    };
  }

  // It says nothing of how long its answer holds, so each key typed asks
  // again and every option's span is the text's as it stands.
  function complete(context: CompletionContext): CompletionResult | null {
    const found = engine.suggest(
      context.state.doc.toString(),
      context.pos,
      resourcesOf(uses),
    );
    if (found.options.length === 0 || !(found.eager || context.explicit)) {
      return null;
    }
    return { from: found.typed[0], options: found.options.map(option) };
  }

  /** What the name under the pointer is. */
  const explains = hoverTooltip((view, at) => {
    const text = view.state.doc.toString();
    const found = text.includes("${{") ? engine.meaning(text, at) : null;
    if (!found) return null;
    const lines =
      found.kind === "function"
        ? [found.signature, found.help]
        : [text.slice(...found.span), ...about(found)];
    return {
      pos: found.span[0],
      end: found.span[1],
      create: () => {
        const dom = document.createElement("div");
        dom.className = "expression-meaning";
        for (const line of lines.filter(Boolean)) {
          dom.appendChild(document.createElement("p")).textContent = line;
        }
        return { dom };
      },
    };
  });

  /** What there is to say of an output or a resource. */
  function about(named: Named): string[] {
    const said = detail(named, uses);
    if (named.kind !== "output") return [said];
    const from = detail({ kind: "resource", resource: named.resource }, uses);
    const value = visibleOf(uses)[named.resource]?.[named.key];
    return [from && `an output of ${from}`, said, value ? `now ${value}` : ""];
  }

  function inside(state: EditorState, at: number): boolean {
    const text = state.doc.toString();
    return within(text, engine.marks(text), at);
  }

  /** Writes `expression` where the cursor is: in the expression it is in, or
   * as one of its own. */
  export function insert(expression: string) {
    if (!view) return;
    const { from, to } = view.state.selection.main;
    const text = inside(view.state, from)
      ? expression
      : `\${{ ${expression} }}`;
    view.dispatch({
      changes: { from, to, insert: text },
      selection: { anchor: from + text.length },
      userEvent: "input",
      scrollIntoView: true,
    });
    view.focus();
  }

  /** Types `${{`'s `}}` with it, and passes over the one it typed. */
  const closes = EditorView.inputHandler.of((view, from, to, text) => {
    if (from !== to) return false;
    const { doc } = view.state;
    const before = doc.sliceString(Math.max(0, from - 4), from);
    const after = doc.sliceString(from, from + 3);
    const put = (insert: string, at: number) => {
      view.dispatch({
        changes: { from, insert },
        selection: { anchor: at },
        userEvent: "input.type",
      });
      return true;
    };
    if (text === "{" && /(^|[^$])\$\{$/.test(before)) {
      return put("{  }}", from + 2);
    }
    if (text === " " && before.endsWith("{{ ") && after === " }}") {
      return put("", from);
    }
    if (text === "}") {
      if (before.endsWith("}") && after.startsWith("}")) {
        return put("", from + 1);
      }
      const inside = doc.sliceString(0, from).split("${{").pop() ?? "";
      const open = inside.split("{").length === inside.split("}").length;
      const spaced = after.startsWith(" }}");
      // Those after a quoted text not closed yet are part of it.
      const at = spaced ? from + 1 : from;
      const closing = engine
        .marks(doc.toString())
        .some((m) => m.kind === "bracket" && m.span[0] === at);
      if (open && closing && (spaced || after.startsWith("}}"))) {
        // One space before the brackets, however many were typed.
        const extra = spaced && before.endsWith(" ") ? 1 : 0;
        view.dispatch({
          changes: { from, to: from + extra },
          selection: { anchor: from + (spaced ? 2 : 1) - extra },
          userEvent: "input.type",
        });
        return true;
      }
    }
    return false;
  });

  /** As in an input, Enter submits the form with its button, if it is
   * enabled. One pressed as a list opens, too soon to pick from it, does
   * nothing: it was not meant for the form. */
  function submit(view: EditorView): boolean {
    const { state } = view;
    const status = completionStatus(state);
    if (status === "active") return true;
    if (status === "pending" && inside(state, state.selection.main.head)) {
      return true;
    }
    view.dom
      .closest("form")
      ?.querySelector<HTMLButtonElement>('button[type="submit"]')
      ?.click();
    return true;
  }

  const changing = new Compartment();
  function attributes(): Extension {
    const all: Record<string, string> = {
      id,
      "aria-labelledby": `${id}-label`,
      spellcheck: "false",
    };
    if (described) all["aria-describedby"] = described;
    if (invalid) all["aria-invalid"] = invalid;
    if (required) all["aria-required"] = required;
    if (disabled) all["aria-disabled"] = "true";
    return [
      EditorView.contentAttributes.of(all),
      EditorState.readOnly.of(disabled),
      EditorView.editable.of(!disabled),
    ];
  }

  onMount(() => {
    known = value ?? "";
    const made = new EditorView({
      parent: host,
      state: EditorState.create({
        doc: known,
        extensions: [
          autocompletion({ override: [complete], icons: false }),
          closes,
          explains,
          history(),
          keymap.of([
            { key: "Enter", run: submit, shift: insertNewline },
            ...historyKeymap,
            ...standardKeymap,
          ]),
          EditorView.lineWrapping,
          coloured,
          underlined,
          changing.of(attributes()),
          EditorView.updateListener.of((update) => {
            if (!update.docChanged) return;
            const text = update.state.doc.toString();
            if (text === known) return;
            known = text;
            value = text;
          }),
        ],
      }),
    });
    view = made;
    if (cursor !== undefined) {
      made.focus();
      made.dispatch({ selection: { anchor: Math.min(cursor, known.length) } });
    }
    return () => made.destroy();
  });

  // A text set from outside, as when the form goes back to a default.
  $effect(() => {
    const text = value ?? "";
    if (!view || text === known) return;
    known = text;
    view.dispatch({
      changes: { from: 0, to: view.state.doc.length, insert: text },
    });
  });

  $effect(() => {
    const now = attributes();
    untrack(() => view)?.dispatch({ effects: changing.reconfigure(now) });
  });

  $effect(() => view?.dispatch({ effects: underline.of(faults) }));
</script>

<div class="editor" class:invalid class:disabled bind:this={host}></div>

<style>
  .editor {
    min-width: 0;
    border: 1px solid var(--border-control);
    border-radius: var(--radius-input);
    background: var(--bg-base);
  }

  .editor.invalid {
    border-color: var(--status-error);
  }

  .editor.disabled {
    opacity: 0.7;
  }

  .editor:focus-within {
    outline: 2px solid var(--accent-text);
    outline-offset: 2px;
  }

  .editor :global {
    .cm-editor.cm-focused {
      outline: none;
    }

    .cm-scroller {
      font: var(--text-sm) / 1.4 var(--font-mono);
    }

    /* One line is as high as an input. */
    .cm-content {
      min-height: calc(var(--space-4) - 2px);
      padding: 6px 0;
      caret-color: var(--text-primary);
    }

    .cm-line {
      padding: 0 var(--space-1);
      overflow-wrap: anywhere;
    }

    .expression-bracket {
      color: var(--text-tertiary);
    }

    .expression-name {
      color: var(--accent-text);
    }

    .expression-function {
      font-weight: 600;
    }

    .expression-text,
    .expression-constant {
      color: var(--text-secondary);
    }

    .expression-fault,
    .expression-note {
      text-decoration: underline wavy var(--status-error);
      text-underline-offset: 3px;
      text-decoration-skip-ink: none;
    }

    .expression-note {
      text-decoration: underline dotted var(--text-tertiary);
    }

    .cm-tooltip {
      z-index: 3;
      border: 1px solid var(--border-strong);
      border-radius: var(--radius-card);
      background: var(--bg-overlay);
      color: var(--text-primary);
      box-shadow: var(--shadow-float);
    }

    .cm-tooltip.cm-tooltip-autocomplete > ul {
      max-width: min(560px, 95vw);
      max-height: 16em;
      font: var(--text-sm) / 1.4 var(--font-mono);
    }

    .cm-tooltip.cm-tooltip-autocomplete > ul > li {
      display: flex;
      gap: var(--space-2);
      justify-content: space-between;
      padding: var(--space-1);
    }

    .cm-tooltip.cm-tooltip-autocomplete > ul > li[aria-selected] {
      background: var(--bg-raised);
      color: var(--text-primary);
    }

    .cm-completionMatchedText {
      color: var(--accent-text);
      text-decoration: none;
    }

    .cm-completionDetail {
      margin: 0;
      overflow: hidden;
      color: var(--text-secondary);
      font-style: normal;
      text-overflow: ellipsis;
    }

    .expression-meaning {
      display: grid;
      gap: 4px;
      max-width: min(420px, 95vw);
      padding: var(--space-1);
      font: var(--text-sm) / 1.4 var(--font-body);
      overflow-wrap: anywhere;
    }

    .expression-meaning p {
      margin: 0;
      color: var(--text-secondary);
    }

    .expression-meaning p:first-child {
      color: var(--text-primary);
      font-family: var(--font-mono);
    }

    .cm-tooltip.cm-completionInfo {
      padding: var(--space-1);
      font: var(--text-sm) / 1.4 var(--font-body);
    }
  }
</style>
