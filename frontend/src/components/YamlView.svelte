<!--
  YAML to read: the text the UI writes, in a code block, its keys, strings,
  numbers and words each in a colour of their own, and every line that
  opens a block with a button before it that folds the block away and
  shows it again; a folded line says how many lines it hides. The text is
  the YAML itself, so selecting it copies YAML: the buttons hold no text.
  What is folded stays folded when the text changes, by where the block
  is in it.
-->
<script lang="ts">
  import ChevronDown from "@lucide/svelte/icons/chevron-down";
  import ChevronRight from "@lucide/svelte/icons/chevron-right";
  import type { HTMLAttributes } from "svelte/elements";
  import { shownLines, yamlLines } from "../lib/yamlview";

  let {
    text,
    folds,
    onfold,
    ...rest
  }: {
    text: string;
    /** The blocks folded, by their paths, when whoever shows the view
     * keeps them, as one that takes the view away while it reads the
     * text again does; `onfold` then says what to keep. */
    folds?: string[];
    onfold?: (folds: string[]) => void;
  } & HTMLAttributes<HTMLPreElement> = $props();

  const lines = $derived(yamlLines(text));
  /** The blocks folded, when the view keeps them itself. */
  let own: string[] = $state([]);
  const folded = $derived(folds ?? own);
  const shown = $derived(shownLines(lines, new Set(folded)));

  function toggle(path: string) {
    const next = folded.includes(path)
      ? folded.filter((p) => p !== path)
      : [...folded, path];
    if (onfold) onfold(next);
    else own = next;
  }
</script>

<pre class="code-block yaml" data-yaml {...rest}><code
    >{#each lines as l, i (i)}{#if shown[i]}{@const closed =
          l.block > 0 && folded.includes(l.path)}<span
          class="line"
          data-yaml-line={l.block > 0 ? l.path : undefined}
          >{#if l.block > 0}<button
              type="button"
              class="fold"
              aria-expanded={!closed}
              aria-label={closed
                ? `Show the ${l.block} ${l.block === 1 ? "line" : "lines"} of ${l.label}`
                : `Fold ${l.label}`}
              data-yaml-fold={l.path}
              onclick={() => toggle(l.path)}
              >{#if closed}<ChevronRight
                  size={12}
                  strokeWidth={1.5}
                  aria-hidden="true"
                />{:else}<ChevronDown
                  size={12}
                  strokeWidth={1.5}
                  aria-hidden="true"
                />{/if}</button
            >{/if}{#each l.tokens as t, n (n)}<span class={t.kind}
              >{t.text}</span
            >{/each}{#if closed}<span class="hides" data-hides={l.block}
            ></span>{/if}
</span>{/if}{/each}</code
  ></pre>

<style>
  pre {
    /* Room for the fold buttons, left of the text. */
    padding-left: var(--space-3);
  }

  .line {
    position: relative;
    display: block;
  }

  /* A folded line says how many lines it hides, in text that is not the
     YAML's. */
  .hides::after {
    content: "  ⋯ " attr(data-hides) " hidden";
    color: var(--text-tertiary);
  }

  .fold {
    position: absolute;
    top: 0;
    left: calc(-1 * var(--space-2) - 2px);
    display: flex;
    align-items: center;
    justify-content: center;
    width: var(--space-2);
    height: 100%;
    padding: 0;
    border: none;
    border-radius: var(--radius-input);
    background: none;
    color: var(--text-tertiary);
    cursor: pointer;
  }

  .fold:hover {
    background: var(--bg-raised);
    color: var(--text-primary);
  }

  .fold:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 0;
  }

  /* The colours of the terminal palette, which reach 4.5:1 on every
     background. */
  .key {
    color: var(--ansi-4);
  }

  .string {
    color: var(--ansi-2);
  }

  .number {
    color: var(--ansi-3);
  }

  .keyword {
    color: var(--ansi-5);
  }

  .mark {
    color: var(--text-tertiary);
  }
</style>
