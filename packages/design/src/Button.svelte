<!--
  A text button. Its look is the global `.button` classes of base.css, which
  a link acting as a button takes too. Primary is the one amber action on a
  screen; secondary is outlined; ghost is for toolbars; danger destroys
  something. Sentence case labels ("Create project").
-->
<script lang="ts">
  import type { Snippet } from "svelte";
  import type { HTMLButtonAttributes } from "svelte/elements";

  interface Props extends HTMLButtonAttributes {
    variant?: "primary" | "secondary" | "ghost" | "danger";
    children: Snippet;
  }

  let {
    variant = "secondary",
    type = "button",
    children,
    ...rest
  }: Props = $props();
</script>

<button class="button {variant}" {type} {...rest}>{@render children()}</button>
