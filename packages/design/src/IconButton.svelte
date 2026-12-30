<!--
  A square button showing one Lucide icon. `label` names the action for
  assistive technology and as the tooltip.
-->
<script lang="ts">
  import type { LucideIcon } from "@lucide/svelte";
  import type { HTMLButtonAttributes } from "svelte/elements";
  import Glyph from "./Glyph.svelte";

  interface Props extends HTMLButtonAttributes {
    label: string;
    icon: LucideIcon;
  }

  let { label, icon, type = "button", ...rest }: Props = $props();
</script>

<button class="icon-button" {type} aria-label={label} title={label} {...rest}>
  <Glyph {icon} size={16} strokeWidth={1.5} aria-hidden="true" />
</button>

<style>
  .icon-button {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 32px;
    height: 32px;
    padding: 0;
    border: 1px solid transparent;
    border-radius: var(--radius-btn);
    background: transparent;
    color: var(--text-secondary);
    cursor: pointer;
  }

  .icon-button:hover:not(:disabled) {
    background: var(--bg-raised);
    color: var(--text-primary);
  }

  .icon-button:disabled {
    color: var(--text-tertiary);
    cursor: not-allowed;
  }
</style>
