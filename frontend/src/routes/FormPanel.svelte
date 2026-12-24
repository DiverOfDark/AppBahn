<!--
  A panel at the side of the page, over it, for a form: a modal dialog, so
  the page behind is inert while it is open. Escape, its close button or a
  click beside it close it, through `onclose`.
-->
<script lang="ts">
  import { IconButton } from "@appbahn/design";
  import X from "@lucide/svelte/icons/x";
  import type { Snippet } from "svelte";

  let { onclose, children }: { onclose: () => void; children: Snippet } =
    $props();

  let dialog: HTMLDialogElement;

  $effect(() => {
    dialog.showModal();
    return () => dialog.close();
  });

  function cancel(event: Event) {
    event.preventDefault();
    onclose();
  }

  function outside(event: MouseEvent) {
    if (event.target === dialog) onclose();
  }
</script>

<dialog
  bind:this={dialog}
  class="form-panel"
  aria-labelledby="form-title"
  oncancel={cancel}
  onclick={outside}
  data-form-panel
>
  <div class="inner">
    <span class="close">
      <IconButton label="Close" icon={X} onclick={onclose} />
    </span>
    {@render children()}
  </div>
</dialog>

<style>
  .form-panel {
    width: min(720px, 100vw);
    max-width: 100vw;
    height: 100dvh;
    max-height: 100dvh;
    margin: 0 0 0 auto;
    padding: 0;
    border: none;
    border-left: 1px solid var(--border-strong);
    background: var(--bg-surface);
    color: var(--text-primary);
    box-shadow: var(--shadow-float);
  }

  .form-panel::backdrop {
    background: var(--bg-base);
    opacity: 0.7;
  }

  .inner {
    position: relative;
    min-height: 100%;
    padding: var(--space-3);
  }

  /* Above the form's sticky title, and in view while it scrolls: a row of
     no height, so the title's background runs under the button and
     nothing that scrolls shows beside it. */
  .close {
    position: sticky;
    top: var(--space-1);
    z-index: 2;
    display: flex;
    justify-content: flex-end;
    height: 0;
    margin-right: calc(-1 * var(--space-1));
    transform: translateY(calc(-1 * var(--space-1)));
  }

  @media (max-width: 640px) {
    .form-panel {
      border-left: none;
    }

    .inner {
      padding: var(--space-2);
    }
  }
</style>
