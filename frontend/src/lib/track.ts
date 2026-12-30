// The canvas's edges as track: right-angled lines from a slot's handle, on
// the right of its node, to the side of what fills it that faces the
// handle, so a line never runs back through either node; and what a node
// uses and what uses it, in words, for assistive technology. Plain data,
// so its tests run in Node.
import type { GraphEdge } from "./api";
import type { Rect } from "./extent.ts";

/** A side of a node, as Svelte Flow names it. */
export type Side = "left" | "top" | "bottom";

/** How far a line runs straight out of a handle, or into a node, before it
 * turns: one step of the grid. */
export const LEAD = 16;

/** The corners of the track. */
export const CORNER = 4;

/**
 * The side of `target` an edge from the handle at `from`, on the right of
 * `source`, enters by: its left when it stands wholly right of the handle,
 * with room for the line to turn; else its top or bottom, whichever faces
 * the handle, so the line runs above or below both nodes rather than back
 * through them. A node beside the source, neither above nor below it,
 * takes the line on the top when it stands no lower, else on the bottom.
 */
export function entrySide(
  source: Rect,
  from: { x: number },
  target: Rect,
): Side {
  if (target.x >= from.x + 2 * LEAD) return "left";
  if (target.y >= source.y + source.height) return "top";
  if (target.y + target.height <= source.y) return "bottom";
  return target.y <= source.y ? "top" : "bottom";
}

/** The point of `target`'s side `side` an edge ends at: its middle. */
export function entryPoint(target: Rect, side: Side): { x: number; y: number } {
  switch (side) {
    case "left":
      return { x: target.x, y: target.y + target.height / 2 };
    case "top":
      return { x: target.x + target.width / 2, y: target.y };
    case "bottom":
      return { x: target.x + target.width / 2, y: target.y + target.height };
  }
}

/** What a slot is called in a sentence: an entry by its name. */
function slotWords(e: GraphEdge): string {
  if (e.slot === "*" || !e.entry) return e.entry ?? e.slot;
  return `${e.slot} ${e.entry}`;
}

/**
 * What the node `id` uses and what uses it, as a screen reader says it:
 * "uses orders-db as db, ledger as ledger; used by admin". `names` gives
 * each node's name. Empty for a node with no edge.
 */
export function relations(
  id: string,
  edges: GraphEdge[],
  names: (id: string) => string,
): string {
  const uses = edges
    .filter((e) => e.source === id)
    .map((e) => `${names(e.target)} as ${slotWords(e)}`);
  const users = [
    ...new Set(
      edges.filter((e) => e.target === id).map((e) => names(e.source)),
    ),
  ];
  return [
    uses.length > 0 ? `uses ${uses.join(", ")}` : "",
    users.length > 0 ? `used by ${users.join(", ")}` : "",
  ]
    .filter(Boolean)
    .join("; ");
}
