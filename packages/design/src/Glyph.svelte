<!--
  One Lucide icon, as Lucide's own component draws it, from markup made
  once for each icon and look: the component builds each icon from its
  parts at every use, which a page of many, such as a canvas of fifty
  nodes, pays for many times over.
-->
<script lang="ts" module>
  import type { LucideIcon, LucideProps } from "@lucide/svelte";
  import { mount, unmount } from "svelte";

  /** The markup of each icon drawn, by its look. Nothing reads it
   * reactively: a look, once made, never changes. */
  const made = new WeakMap<LucideIcon, Record<string, string>>();

  /** The markup Lucide's component `icon` draws with `props`. */
  function markup(icon: LucideIcon, props: LucideProps): string {
    let looks = made.get(icon);
    if (!looks) {
      looks = {};
      made.set(icon, looks);
    }
    const look = JSON.stringify(props);
    let html = looks[look];
    if (html === undefined) {
      const box = document.createElement("div");
      const drawn = mount(icon, { target: box, props });
      // Without Svelte's anchors, which mark nothing here.
      html = box.innerHTML.replace(/<!--[^]*?-->/g, "");
      void unmount(drawn);
      looks[look] = html;
    }
    return html;
  }
</script>

<script lang="ts">
  let { icon, ...props }: LucideProps & { icon: LucideIcon } = $props();
</script>

{@html markup(icon, props)}
