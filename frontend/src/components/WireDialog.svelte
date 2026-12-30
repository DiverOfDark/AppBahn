<!--
  Wires an instance's slot from the keyboard, and names an entry a drop
  makes: the slot, what fills it among the canvas's nodes that may, and,
  for an entry of the slot `*` or of a slot that takes several, its name.
  Adding makes the pending change a drop makes. Below, what fills its
  slots now, each opening its variables, as a click on its edge does.
-->
<script lang="ts">
  import { Button } from "@appbahn/design";
  import type { GraphNode, Instances } from "../lib/api";
  import { ANY } from "../lib/form";
  import { slotLabel } from "../lib/canvas";
  import { accepts, handles, needsName } from "../lib/wire";
  import { navigate } from "../lib/router.svelte";
  import { sidebarAddress } from "../lib/selection.svelte";
  import { addWiring, canvasEdit, openInstance } from "../lib/wiring.svelte";

  let { data }: { data: Instances } = $props();

  let dialog: HTMLDialogElement | undefined = $state();
  let slot = $state("");
  let target = $state("");
  let name = $state("");
  /** Whether the person typed the name: until then it follows the
   * target's. */
  let named = $state(false);
  let sending = $state(false);
  let problem = $state("");

  const from = $derived(canvasEdit.wire?.from);
  const slots = $derived(from ? handles(from) : []);
  const contract = $derived(from?.slots?.[slot]?.contract);
  const offered: GraphNode[] = $derived(
    from ? data.canvas.nodes.filter((n) => accepts(from, slot, n)) : [],
  );
  const to = $derived(offered.find((n) => n.id === target));
  const naming = $derived(!!from && needsName(from, slot));
  /** What fills its slots now. */
  const filled = $derived(
    from ? data.canvas.edges.filter((e) => e.source === from.id) : [],
  );
  const nameOf = (id: string) =>
    data.canvas.nodes.find((n) => n.id === id)?.name ?? id;

  $effect(() => {
    if (!dialog) return;
    const wire = canvasEdit.wire;
    if (wire && !dialog.open) {
      const all = handles(wire.from);
      slot = wire.slot ?? all[0] ?? "";
      target = wire.to?.id ?? "";
      name = wire.to?.name ?? "";
      named = false;
      problem = "";
      dialog.showModal();
    }
    if (!wire && dialog.open) dialog.close();
  });

  // A slot picked again offers its own targets.
  $effect(() => {
    if (target && !offered.some((n) => n.id === target)) target = "";
    if (!target && offered.length > 0) target = offered[0].id;
  });

  $effect(() => {
    if (!named) name = to?.name ?? "";
  });

  function slotText(s: string): string {
    if (s === ANY) return "Uses, under a name of your choice";
    const c = from?.slots?.[s]?.contract;
    return c ? `${s} · ${c}` : s;
  }

  function nodeText(n: GraphNode): string {
    return `${n.name} · ${n.kind}${n.namespace && n.namespace !== data.namespace ? ` · granted from ${n.namespace}` : ""}`;
  }

  async function add(event: SubmitEvent) {
    event.preventDefault();
    if (!from || !to) return;
    const entry = name.trim();
    if (naming && entry === "") {
      problem = "Give it a name.";
      return;
    }
    const template = data.instances.find(
      (i) => i.crd === from.crd && i.name === from.name,
    )?.template;
    if (!template) return;
    sending = true;
    problem = "";
    try {
      const o = await openInstance(from, data.namespace, template);
      if (!addWiring(o, slot, to, naming ? entry : "")) {
        problem = `${from.name}'s ${naming ? entry : slot} already uses ${to.name}.`;
        return;
      }
      canvasEdit.wire = undefined;
    } catch (e) {
      problem = e instanceof Error ? e.message : String(e);
    } finally {
      sending = false;
    }
  }
</script>

<dialog
  bind:this={dialog}
  aria-labelledby="wire-title"
  onclose={() => (canvasEdit.wire = undefined)}
  data-wire-dialog
>
  {#if from}
    <form onsubmit={add}>
      <h2 id="wire-title">Wire {from.name}</h2>
      <p class="text-secondary">
        Adds a pending change; nothing is applied until you review it.
      </p>
      {#if slots.length > 1}
        <label class="field">
          <span class="name">Slot</span>
          <select bind:value={slot} data-wire-slot>
            {#each slots as s (s)}
              <option value={s}>{slotText(s)}</option>
            {/each}
          </select>
        </label>
      {:else}
        <p class="field">
          <span class="name">Slot</span>
          <span data-wire-slot>
            {#if slot === ANY}
              Uses, under a name of your choice
            {:else}
              <span class="mono">{slot}</span>{#if contract}<span
                  class="text-secondary"
                >
                  · {contract}
                </span>{/if}
            {/if}
          </span>
        </p>
      {/if}
      {#if offered.length > 0}
        <label class="field">
          <span class="name">Uses</span>
          <select bind:value={target} data-wire-target>
            {#each offered as n (n.id)}
              <option value={n.id}>{nodeText(n)}</option>
            {/each}
          </select>
        </label>
      {:else}
        <p class="text-secondary" data-wire-none>
          Nothing on the canvas provides {contract ?? "a contract"}.
        </p>
      {/if}
      {#if naming}
        <label class="field">
          <span class="name">Name</span>
          <span class="help text-secondary">
            Its outputs reach {from.name} as
            <span class="mono">
              {"${{ deps." + (name.trim() || "<name>") + ".<key> }}"}
            </span>.
          </span>
          <input
            class="mono"
            spellcheck="false"
            autocomplete="off"
            bind:value={name}
            oninput={() => (named = true)}
            data-wire-name
          />
        </label>
      {/if}
      {#if problem}
        <p class="error" role="alert" data-wire-problem>{problem}</p>
      {/if}
      {#if filled.length > 0}
        <section class="filled" aria-labelledby="wire-filled">
          <h3 id="wire-filled">What {from.name} uses now</h3>
          <ul>
            {#each filled as e (e.id)}
              <li data-wire-filled={e.id}>
                <span class="mono">{slotLabel(e)}</span>
                <span class="text-secondary">{nameOf(e.target)}</span>
                <Button
                  type="button"
                  aria-label="Variables of {slotLabel(e)}, which {nameOf(
                    e.target,
                  )} fills"
                  data-wire-variables={e.id}
                  onclick={() => {
                    canvasEdit.wire = undefined;
                    navigate(sidebarAddress(data.namespace, { edge: e.id }));
                  }}
                >
                  Variables
                </Button>
              </li>
            {/each}
          </ul>
        </section>
      {/if}
      <div class="actions">
        <Button type="button" onclick={() => (canvasEdit.wire = undefined)}>
          Cancel
        </Button>
        <Button
          type="submit"
          variant="primary"
          disabled={!to || sending}
          data-wire-add
        >
          Add to pending changes
        </Button>
      </div>
    </form>
  {/if}
</dialog>

<style>
  dialog {
    width: min(32rem, calc(100vw - 2 * var(--space-2)));
    max-height: calc(100dvh - 2 * var(--space-2));
  }

  form {
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
  }

  h2 {
    margin: 0;
    font-size: var(--text-xl);
    overflow-wrap: anywhere;
  }

  p {
    margin: 0;
  }

  .field {
    display: flex;
    flex-direction: column;
    gap: var(--space-1);
    min-width: 0;
  }

  .name {
    font-weight: 500;
  }

  .help {
    font-size: var(--text-sm);
    overflow-wrap: anywhere;
  }

  select,
  input {
    min-width: 0;
    max-width: 100%;
  }

  .mono {
    font-family: var(--font-mono);
    overflow-wrap: anywhere;
  }

  .error {
    color: var(--status-error);
  }

  h3 {
    margin: 0 0 var(--space-1);
    font-size: var(--text-base);
  }

  .filled ul {
    display: flex;
    flex-direction: column;
    gap: var(--space-1);
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .filled li {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-1);
  }

  .filled li :global(button) {
    margin-left: auto;
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    justify-content: flex-end;
    gap: var(--space-1);
  }
</style>
