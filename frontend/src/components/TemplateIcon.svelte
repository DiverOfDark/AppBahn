<!--
  The icon of a template's instances, from the fixed set its UI hints name,
  in a square tile; a generic box without one.
-->
<script lang="ts">
  import { Glyph } from "@appbahn/design";
  import Archive from "@lucide/svelte/icons/archive";
  import Box from "@lucide/svelte/icons/box";
  import Clock from "@lucide/svelte/icons/clock";
  import Database from "@lucide/svelte/icons/database";
  import Globe from "@lucide/svelte/icons/globe";
  import HardDrive from "@lucide/svelte/icons/hard-drive";
  import KeyRound from "@lucide/svelte/icons/key-round";
  import RadioTower from "@lucide/svelte/icons/radio-tower";
  import Send from "@lucide/svelte/icons/send";
  import Zap from "@lucide/svelte/icons/zap";
  import type { Icon } from "../lib/templates.svelte";

  let { icon, size = 32 }: { icon?: Icon | null; size?: 24 | 28 | 32 | 40 } =
    $props();

  const icons = {
    app: Globe,
    cron: Clock,
    database: Database,
    cache: Zap,
    queue: Send,
    stream: RadioTower,
    bucket: Archive,
    volume: HardDrive,
    secret: KeyRound,
    generic: Box,
  };

  const Shown = $derived(icons[icon ?? "generic"] ?? Box);
</script>

<span
  class="tile"
  style:--size={`${size}px`}
  data-icon={icon ?? "generic"}
  aria-hidden="true"
>
  <Glyph icon={Shown} size={size >= 40 ? 20 : 16} strokeWidth={1.5} />
</span>

<style>
  .tile {
    display: inline-grid;
    flex: none;
    place-items: center;
    width: var(--size);
    height: var(--size);
    border-radius: var(--radius-card);
    background: var(--bg-raised);
    color: var(--text-primary);
  }
</style>
