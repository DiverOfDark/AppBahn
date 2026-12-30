<!--
  The pending changes: a bar at the bottom of the page while any wait,
  with how many, and the review it opens. The review lists them in the
  order they were made, each with what it sends and the `kubectl` command
  that makes the same change, and applies them one by one in that order.
  Each then shows as applied, or failed with the API server's reason; a
  failed one stays to fix in its form, retry or discard, and those applied
  before it stay applied. Closing the review drops the applied ones.
-->
<script lang="ts">
  import { Button } from "@appbahn/design";
  import {
    applyChanges,
    discardChange,
    dismissApplied,
    pending,
    type Change,
  } from "../lib/pending.svelte";
  import { navigate } from "../lib/router.svelte";
  import { sidebarAddress } from "../lib/selection.svelte";

  let dialog: HTMLDialogElement | undefined = $state();

  const waiting = $derived(pending.list.filter((c) => c.state !== "applied"));
  const failed = $derived(pending.list.filter((c) => c.state === "failed"));
  const applied = $derived(
    pending.list.filter((c) => c.state === "applied").length,
  );

  function plural(n: number, word: string): string {
    return `${n} ${word}${n === 1 ? "" : "s"}`;
  }

  /** What the bar says. */
  const label = $derived(
    (waiting.length > 0
      ? plural(waiting.length, "change")
      : `${plural(applied, "change")} applied`) +
      (failed.length > 0 ? ` · ${failed.length} failed` : ""),
  );

  const words: Record<Change["state"], string> = {
    pending: "PENDING",
    applying: "APPLYING",
    applied: "APPLIED",
    failed: "FAILED",
  };

  $effect(() => {
    if (!dialog) return;
    if (pending.open && !dialog.open) dialog.showModal();
    if (!pending.open && dialog.open) dialog.close();
  });

  // Opened at a change, from the canvas: that change scrolls into view,
  // its title with the focus.
  $effect(() => {
    const id = pending.focus;
    if (!id || !pending.open || !dialog) return;
    const title = dialog.querySelector<HTMLElement>(
      `[data-change-id="${CSS.escape(id)}"] .title`,
    );
    title?.focus({ preventScroll: true });
    title?.closest("li")?.scrollIntoView({ block: "start" });
  });

  function closed() {
    pending.open = false;
    pending.focus = undefined;
    dismissApplied();
  }

  /** Opens the change's form to fix it, in the sidebar of its
   * namespace's project page, its instance selected. */
  function fix(change: Change) {
    pending.open = false;
    navigate(
      sidebarAddress(change.namespace, {
        select: `${change.crd}/${change.name}`,
        edit: "1",
        change: change.id,
      }),
    );
  }
</script>

{#if pending.list.length > 0}
  <section
    class="bar"
    aria-label="Pending changes"
    data-changes-bar
    data-count={waiting.length}
    data-failed={failed.length}
  >
    <span class="dot" class:failed={failed.length > 0} aria-hidden="true"
    ></span>
    <span class="count" aria-live="polite">{label}</span>
    <Button
      variant="primary"
      aria-haspopup="dialog"
      onclick={() => (pending.open = true)}
      data-changes-review
    >
      Review
    </Button>
  </section>
{/if}

<dialog
  bind:this={dialog}
  aria-labelledby="changes-title"
  onclose={closed}
  data-changes
>
  <h2 id="changes-title">Pending changes</h2>
  {#if pending.list.length === 0}
    <p class="text-secondary">No changes wait to be applied.</p>
  {:else}
    <ol class="changes">
      {#each pending.list as change, i (change.id)}
        {@const titleId = `change-title-${change.id}`}
        <li
          class="change"
          data-change={i}
          data-change-id={change.id}
          data-state={change.state}
          data-instance={change.name}
          data-focused={pending.focus === change.id ? "" : undefined}
        >
          <div class="head">
            <span class="index mono" aria-hidden="true">{i + 1}</span>
            <div class="what">
              <span class="title" id={titleId} tabindex="-1">
                {change.title}
              </span>
              <span class="text-secondary where">
                in <span class="mono">{change.namespace}</span>
              </span>
            </div>
            <span class="state {change.state}" data-change-state>
              <span class="state-dot" aria-hidden="true"></span>{words[
                change.state
              ]}
            </span>
          </div>
          {#if change.state === "failed"}
            <div class="reason" role="alert" data-change-reason>
              <p>{change.reason}</p>
              {#if change.causes && change.causes.length > 0}
                <ul>
                  {#each change.causes as cause, j (j)}
                    <li>
                      {#if cause.field}<span class="mono">{cause.field}</span>:
                      {/if}{cause.message}
                    </li>
                  {/each}
                </ul>
              {/if}
            </div>
          {/if}
          <details class="diff" open>
            <summary>What it sends</summary>
            <pre class="code-block" data-change-diff><code>{change.diff}</code
              ></pre>
            <p class="text-secondary note">The same change with kubectl:</p>
            <pre class="code-block" data-change-command><code
                >{change.command}</code
              ></pre>
          </details>
          {#if change.state === "pending" || change.state === "failed"}
            <div class="actions">
              {#if change.state === "failed"}
                <Button
                  disabled={pending.applying}
                  aria-describedby={titleId}
                  onclick={() => void applyChanges([change.id])}
                  data-change-action="retry"
                >
                  Retry
                </Button>
              {/if}
              <Button
                variant="ghost"
                aria-describedby={titleId}
                onclick={() => fix(change)}
                data-change-action="edit"
              >
                Edit
              </Button>
              <Button
                variant="ghost"
                aria-describedby={titleId}
                onclick={() => discardChange(change.id)}
                data-change-action="discard"
              >
                Discard
              </Button>
            </div>
          {/if}
        </li>
      {/each}
    </ol>
  {/if}
  <p class="text-secondary note">
    Applying sends each change as one request, as you, in this order. One that
    fails stays here to fix, retry or discard; those applied before it stay
    applied.
  </p>
  <div class="buttons">
    <!-- Clears the applied changes at once: the dialog's close event comes
         a task later, after a page that leaves at once has gone. -->
    <Button onclick={closed}>Close</Button>
    <Button
      variant="primary"
      disabled={waiting.length === 0 || pending.applying}
      onclick={() => void applyChanges()}
      data-changes-apply
    >
      {pending.applying
        ? "Applying"
        : waiting.length === 0
          ? "Applied"
          : `Apply ${plural(waiting.length, "change")}`}
    </Button>
  </div>
</dialog>

<style>
  .bar {
    position: fixed;
    bottom: var(--space-2);
    left: 50%;
    z-index: 5;
    display: flex;
    align-items: center;
    gap: var(--space-2);
    max-width: calc(100vw - 2 * var(--space-2));
    padding: var(--space-1) var(--space-1) var(--space-1) var(--space-2);
    border: 1px solid var(--border-strong);
    border-radius: var(--radius-card);
    background: var(--bg-overlay);
    box-shadow: var(--shadow-float);
    transform: translateX(-50%);
  }

  .dot {
    flex: none;
    width: 8px;
    height: 8px;
    border-radius: var(--radius-card);
    background: var(--status-pending);
  }

  .dot.failed {
    background: var(--status-error);
  }

  .count {
    min-width: 0;
    font-weight: 500;
    white-space: nowrap;
  }

  dialog {
    width: min(44rem, calc(100vw - 2 * var(--space-2)));
    max-height: calc(100dvh - 2 * var(--space-2));
  }

  h2 {
    margin-bottom: var(--space-2);
    font-size: var(--text-xl);
  }

  .changes {
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
    margin: 0 0 var(--space-2);
    padding: 0;
    list-style: none;
  }

  .change {
    display: flex;
    flex-direction: column;
    gap: var(--space-1);
    min-width: 0;
    padding: var(--space-2);
    border: 1px solid var(--border);
    border-radius: var(--radius-card);
    background: var(--bg-surface);
  }

  /* The change the canvas opened the review at. */
  .change[data-focused] {
    border-color: var(--accent-text);
  }

  .title:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 2px;
  }

  .change[data-state="failed"] {
    border-color: var(--status-error);
  }

  .head {
    display: flex;
    align-items: baseline;
    gap: var(--space-1);
    min-width: 0;
  }

  .index {
    flex: none;
    color: var(--text-tertiary);
  }

  .what {
    display: flex;
    flex: 1;
    flex-wrap: wrap;
    column-gap: var(--space-1);
    min-width: 0;
    overflow-wrap: anywhere;
  }

  .title {
    font-weight: 500;
  }

  .where {
    font-size: var(--text-sm);
  }

  .state {
    display: inline-flex;
    flex: none;
    align-items: center;
    gap: var(--space-1);
    font: 500 var(--text-xs) / 1 var(--font-body);
    letter-spacing: 0.08em;
    white-space: nowrap;
  }

  .state-dot {
    width: 8px;
    height: 8px;
    border-radius: var(--radius-card);
    background: var(--signal);
  }

  .pending {
    --signal: var(--status-pending);
  }

  .applying {
    --signal: var(--status-building);
  }

  .applied {
    --signal: var(--status-ready);
  }

  .failed {
    --signal: var(--status-error);
  }

  @media (prefers-reduced-motion: no-preference) {
    .applying .state-dot {
      animation: pulse 1.4s ease-in-out infinite;
    }
  }

  @keyframes pulse {
    50% {
      opacity: 0.35;
    }
  }

  .reason {
    padding-left: var(--space-1);
    border-left: 2px solid var(--status-error);
    font-size: var(--text-sm);
    overflow-wrap: anywhere;
  }

  .reason ul {
    margin: var(--space-1) 0 0;
    padding-left: var(--space-2);
  }

  .diff summary {
    color: var(--text-secondary);
    font-size: var(--text-sm);
    cursor: pointer;
  }

  .diff pre {
    margin: var(--space-1) 0;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }

  .note {
    margin: 0 0 var(--space-2);
    font-size: var(--text-sm);
  }

  .diff .note {
    margin: 0;
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: var(--space-1);
  }

  .buttons {
    display: flex;
    flex-wrap: wrap;
    justify-content: flex-end;
    gap: var(--space-1);
  }
</style>
