// What the canvas edits now: a slot being dragged, and the dialog that
// wires a slot from the keyboard or names an entry. Each edit becomes a pending change, made from the instance's
// form as its Save makes one (`wire.ts`).
import { form as loadForm, type GraphEdge, type GraphNode } from "./api";
import { addChange, pending } from "./pending.svelte";
import {
  opened,
  patchChange,
  unwiring,
  wiring,
  type Opened,
  type Target,
} from "./wire";

/** The canvas's edit in progress. */
export const canvasEdit: {
  /** The slot being dragged, from its node. */
  dragging: { from: GraphNode; slot: string } | undefined;
  /** The wiring dialog, with what it starts from. */
  wire: { from: GraphNode; slot?: string; to?: GraphNode } | undefined;
} = $state({ dragging: undefined, wire: undefined });

/** The instance of `node`, in `namespace`, as its form opens it to edit,
 * over the person's pending changes to it. */
export async function openInstance(
  node: GraphNode,
  namespace: string,
  template: string,
): Promise<Opened> {
  const form = await loadForm(template, namespace, node.name);
  const instance = form.instance;
  if (!instance) throw new Error(`No instance ${node.name} in ${namespace}.`);
  return opened({ ...form, instance }, pending.list);
}

/** What fills a slot with `node`, seen from `namespace`. */
function targetOf(node: GraphNode, namespace: string): Target {
  return {
    kind: node.kind,
    name: node.name,
    namespace:
      node.namespace && node.namespace !== namespace
        ? node.namespace
        : undefined,
  };
}

/** Adds the change that fills the slot `slot` of the instance `o` with
 * `to`, under `name` for an entry; false when the slot already holds
 * it. */
export function addWiring(
  o: Opened,
  slot: string,
  to: GraphNode,
  name = "",
): boolean {
  const spec = wiring(o, slot, targetOf(to, o.form.namespace), name);
  if (Object.keys(spec).length === 0) return false;
  const what = name ? `${slot === "*" ? "" : `${slot} · `}${name}` : slot;
  addChange(
    patchChange(
      o.form,
      spec,
      `Wire ${o.form.instance.name}'s ${what} to ${to.name}`,
    ),
  );
  return true;
}

/** Adds the change that empties the slot of `edge` of the instance `o`. */
export function addUnwiring(o: Opened, edge: GraphEdge, target: string): void {
  const spec = unwiring(o, edge.slot, edge.entry ?? undefined);
  const what = edge.entry ? `${edge.slot} · ${edge.entry}` : edge.slot;
  addChange(
    patchChange(
      o.form,
      spec,
      `Stop ${o.form.instance.name} using ${target} as ${what}`,
    ),
  );
}
