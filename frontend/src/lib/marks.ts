// The person's pending changes as the canvas draws them: a slot a change
// fills is an edge of its own, waiting; a slot a change empties, or fills
// with something else, is struck; and each node with changes waiting
// counts them. Each mark knows the change it comes from, which the review
// opens at. Plain functions, so their tests run in Node.
import type { GraphEdge, GraphNode, InstanceChange } from "./api";
import { ANY, isObject } from "./form.ts";
import { waiting, type Change } from "./queue.ts";

/** A slot a pending change fills: an edge not on the canvas yet. */
type PendingWire = {
  /** The id the edge will have once applied. */
  id: string;
  source: string;
  target: string;
  slot: string;
  entry?: string;
  /** The change that fills it, the last one when several do. */
  change: string;
};

/** What the pending changes draw on a canvas. */
export type Marks = {
  wires: PendingWire[];
  /** The edges a change empties, or fills with something else: by the
   * edge's id, the change's. */
  removed: Record<string, string>;
  /** The nodes with changes waiting: how many, and the first of them. */
  tags: Record<string, { count: number; change: string }>;
};

/** What a slot or entry holds, as a merge patch says it: a reference, or
 * `null` to empty it. */
type Ref = { kind?: string; name?: string; namespace?: string | null };

/** An edge's id: `<source>><slot>/<entry>`, as the backend makes it. */
export function edgeId(source: string, slot: string, entry?: string): string {
  return `${source}>${slot}/${entry ?? ""}`;
}

/** What a merge patch's value for one slot or entry does to it: `null`
 * empties it, a reference fills it, and anything else, its mount alone,
 * leaves what fills it as it is. */
function filling(value: unknown): Ref | null | undefined {
  if (value === null) return null;
  if (!isObject(value) || !("ref" in value)) return undefined;
  const ref = value.ref;
  if (!isObject(ref) || !ref.name) return null;
  return ref as Ref;
}

/**
 * The marks the changes of `list` that wait make on the canvas of
 * `namespace`, whose nodes and edges `canvas` holds: each change to one
 * of its instances tags that node, and each slot or entry its merge patch
 * fills or empties is a pending wire or a struck edge. A later change to
 * a slot stands over an earlier one; a slot filled with what already
 * fills it marks nothing.
 */
export function marks(
  list: Change[],
  canvas: { nodes: GraphNode[]; edges: GraphEdge[] },
  namespace: string,
): Marks {
  const out: Marks = { wires: [], removed: {}, tags: {} };
  /** What each slot or entry will hold, by the edge's id. */
  const slots = new Map<
    string,
    {
      source: string;
      slot: string;
      entry?: string;
      target: string | null | undefined;
      change: string;
    }
  >();
  const nodeOf = (ref: Ref): string | undefined => {
    const at =
      ref.namespace && ref.namespace !== namespace ? ref.namespace : null;
    return canvas.nodes.find(
      (n) =>
        n.kind === ref.kind &&
        n.name === ref.name &&
        (n.namespace ?? null) === at,
    )?.id;
  };
  for (const c of list) {
    if (!waiting(c) || c.namespace !== namespace) continue;
    const node = canvas.nodes.find(
      (n) => n.listed && !n.namespace && n.crd === c.crd && n.name === c.name,
    );
    if (!node) continue;
    const tag = out.tags[node.id];
    out.tags[node.id] = tag
      ? { ...tag, count: tag.count + 1 }
      : { count: 1, change: c.id };
    const spec = (c.body as InstanceChange | undefined)?.spec as
      Record<string, unknown> | undefined;
    const deps = spec?.dependencies;
    const set = (slot: string, entry: string | undefined, value: unknown) => {
      const f = filling(value);
      if (f === undefined) return;
      slots.set(edgeId(node.id, slot, entry), {
        source: node.id,
        slot,
        entry,
        target: f === null ? null : nodeOf(f),
        change: c.id,
      });
    };
    if (deps === null) {
      // Every slot emptied.
      for (const e of canvas.edges.filter((e) => e.source === node.id)) {
        set(e.slot, e.entry ?? undefined, null);
      }
      continue;
    }
    if (!isObject(deps)) continue;
    const declared = node.slots ?? {};
    for (const [key, value] of Object.entries(deps)) {
      if (ANY in declared) {
        set(key, undefined, value);
      } else if (declared[key]?.multiple) {
        if (value === null) {
          for (const e of canvas.edges.filter(
            (e) => e.source === node.id && e.slot === key,
          )) {
            set(key, e.entry ?? undefined, null);
          }
        } else if (isObject(value)) {
          for (const [entry, v] of Object.entries(value)) set(key, entry, v);
        }
      } else {
        set(key, undefined, value);
      }
    }
  }
  for (const [id, s] of slots) {
    const now = canvas.edges.find((e) => e.id === id);
    if (now && now.target === s.target) continue;
    if (now) out.removed[id] = s.change;
    if (typeof s.target === "string") {
      out.wires.push({
        id,
        source: s.source,
        target: s.target,
        slot: s.slot,
        entry: s.entry,
        change: s.change,
      });
    }
  }
  return out;
}
