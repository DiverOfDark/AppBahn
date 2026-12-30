// Where the canvas's nodes stand: where people placed them by hand, as the
// namespace's saved layout holds it, where each other node already showed
// in this view, and a node new to the canvas in its dependency column, at
// the nearest free cell of the grid. Positions snap to the grid, a saved
// layout starts at (0,0), each move can be undone, and guides show what a
// moving node lines up with. Plain functions, so their tests run in Node.
import { GRID, type Rect } from "./extent.ts";

/** A node's top left corner, in the canvas's pixels. */
export type XY = { x: number; y: number };

/** Every node's size, and the room kept clear between two. */
export type Box = { width: number; height: number; gap: number };

function overlaps(a: XY, b: XY, box: Box): boolean {
  return (
    a.x < b.x + box.width + box.gap &&
    b.x < a.x + box.width + box.gap &&
    a.y < b.y + box.height + box.gap &&
    b.y < a.y + box.height + box.gap
  );
}

/** `p` on the nearest point of the grid. */
export function snap(p: XY, step = GRID): XY {
  // `+ 0` turns -0 into 0.
  return {
    x: Math.round(p.x / step) * step + 0,
    y: Math.round(p.y / step) * step + 0,
  };
}

/** How far a cell may be from where the layout wants a node, in steps,
 * before the search gives up and goes below everything. */
const REACH = 1000;

/**
 * The position of each node of `order`: where `fixed` holds it, a saved
 * position; then where `kept` holds it, where it showed before, while
 * that is clear of every node placed before it; else, in `order`, the free
 * cell nearest to its automatic one from `auto`, or to where it was kept,
 * snapped to the grid: in the same column, a step of the grid at a time
 * below then above, until it is clear of every node placed before it. A
 * position of a node not in `order` is ignored. With nothing fixed or
 * kept, every node stands where the automatic layout puts it, on the
 * grid.
 */
export function place(
  order: string[],
  auto: Record<string, XY>,
  fixed: Record<string, XY>,
  box: Box,
  kept: Record<string, XY> = {},
  step = GRID,
): Record<string, XY> {
  const at: Record<string, XY> = {};
  const taken: XY[] = [];
  const clear = (p: XY) => !taken.some((t) => overlaps(p, t, box));
  for (const id of order) {
    const s = fixed[id];
    if (s) {
      at[id] = { x: s.x, y: s.y };
      taken.push(at[id]);
    }
  }
  for (const id of order) {
    const k = kept[id];
    if (at[id] || !k || !clear(k)) continue;
    at[id] = { x: k.x, y: k.y };
    taken.push(at[id]);
  }
  for (const id of order) {
    if (at[id]) continue;
    const want = snap(kept[id] ?? auto[id] ?? { x: 0, y: 0 }, step);
    const free = (y: number) => clear({ x: want.x, y });
    let y: number | undefined;
    for (let k = 0; k <= REACH && y === undefined; k++) {
      if (free(want.y + k * step)) y = want.y + k * step;
      else if (k > 0 && free(want.y - k * step)) y = want.y - k * step;
    }
    if (y === undefined) {
      y = Math.max(want.y, ...taken.map((t) => t.y + box.height + box.gap));
    }
    at[id] = { x: want.x, y };
    taken.push(at[id]);
  }
  return at;
}

/** `at` moved as a whole so its top left node stands at (0,0), and by how
 * much it moved. */
export function compact(at: Record<string, XY>): {
  at: Record<string, XY>;
  by: XY;
} {
  const all = Object.values(at);
  if (all.length === 0) return { at, by: { x: 0, y: 0 } };
  const by = {
    x: -Math.min(...all.map((p) => p.x)),
    y: -Math.min(...all.map((p) => p.y)),
  };
  if (by.x === 0 && by.y === 0) return { at, by: { x: 0, y: 0 } };
  return {
    at: Object.fromEntries(
      Object.entries(at).map(([id, p]) => [
        id,
        { x: p.x + by.x + 0, y: p.y + by.y + 0 },
      ]),
    ),
    by,
  };
}

/** A line a moving node lines up along: across at `y`, or down at `x`,
 * from `from` to `to` along it, through each node it lines up with. */
export type Guide = { axis: "x" | "y"; at: number; from: number; to: number };

/**
 * The guides of a node at `moving`: one down each line where its left
 * edge, centre or right edge is where another of `others` has one, and one
 * across each where its top, middle or bottom is, each long enough to
 * reach every node on it.
 */
export function guides(moving: Rect, others: Rect[]): Guide[] {
  const downs = (r: Rect) => [r.x, r.x + r.width / 2, r.x + r.width];
  const acrosses = (r: Rect) => [r.y, r.y + r.height / 2, r.y + r.height];
  const out: Guide[] = [];
  const add = (axis: "x" | "y", at: number, along: [number, number]) => {
    const g = out.find((o) => o.axis === axis && o.at === at);
    if (g) {
      g.from = Math.min(g.from, along[0]);
      g.to = Math.max(g.to, along[1]);
    } else out.push({ axis, at, from: along[0], to: along[1] });
  };
  for (const o of others) {
    for (const at of downs(moving)) {
      if (downs(o).includes(at)) {
        add("x", at, [
          Math.min(moving.y, o.y),
          Math.max(moving.y + moving.height, o.y + o.height),
        ]);
      }
    }
    for (const at of acrosses(moving)) {
      if (acrosses(o).includes(at)) {
        add("y", at, [
          Math.min(moving.x, o.x),
          Math.max(moving.x + moving.width, o.x + o.width),
        ]);
      }
    }
  }
  return out;
}

/** One step back: what it did, in a few words, and where the nodes it
 * moved stood before it. */
export type Step = { label: string; before: Record<string, XY> };

/** How many steps back a page keeps. */
const HISTORY = 20;

/** `history` with `step` last, keeping the last `limit` steps. A step that
 * moved nothing is not kept. */
export function remember(history: Step[], step: Step, limit = HISTORY): Step[] {
  if (Object.keys(step.before).length === 0) return history;
  return [...history, step].slice(-limit);
}

/** A position as a key, to compare two. */
export function spot(p: XY | undefined): string {
  return p ? `${Math.round(p.x)},${Math.round(p.y)}` : "";
}

/** Where `then` had each node `now` has elsewhere. */
export function displaced(
  then: Record<string, XY>,
  now: Record<string, XY>,
): Record<string, XY> {
  return Object.fromEntries(
    Object.entries(then).filter(([id, p]) => spot(p) !== spot(now[id])),
  );
}

/**
 * A move of the nodes `to` names there, on the layout `base` stands in:
 * every node placed as `place` does with them and `fixed` fixed and
 * `base` kept, so a node they leave no room for moves aside too; then the
 * whole moved so it starts at (0,0). `before` holds where each node that
 * then stands elsewhere stood: in `from`, else in `base`.
 */
export function stepOf(
  order: string[],
  auto: Record<string, XY>,
  fixed: Record<string, XY>,
  base: Record<string, XY>,
  to: Record<string, XY>,
  box: Box,
  from: Record<string, XY> = {},
): { at: Record<string, XY>; before: Record<string, XY> } {
  const { at } = compact(place(order, auto, { ...fixed, ...to }, box, base));
  const was = { ...base, ...from };
  const before = Object.fromEntries(
    Object.keys(at)
      .filter((id) => was[id] && spot(at[id]) !== spot(was[id]))
      .map((id) => [id, was[id]]),
  );
  return { at, before };
}

/** A node the person moved in this view: where to, and the saved
 * positions of it that may still show from before, until their save does:
 * the one saved when they moved it, and where they had put it before. */
export type Move = { at: XY; before: string[] };

/**
 * The positions to lay the canvas out with: the saved ones, and each node
 * the person moved where they put it, while the saved layout still shows
 * a position of it from before their move.
 */
export function withMoves(
  saved: Record<string, XY>,
  moves: Record<string, Move>,
): Record<string, XY> {
  const out: Record<string, XY> = { ...saved };
  for (const [id, m] of Object.entries(moves)) {
    if (m.before.includes(spot(saved[id]))) out[id] = m.at;
  }
  return out;
}

/**
 * The moves still waiting for the saved layout: a move is done once it
 * shows where the person put the node, their save, or a position not from
 * before, someone else's later one. Either way the saved layout stands
 * for that node from then on, whatever position it holds next. `moves`
 * itself when every move still waits.
 */
export function settled(
  moves: Record<string, Move>,
  saved: Record<string, XY>,
): Record<string, Move> {
  const done = Object.entries(moves).filter(([id, m]) => {
    const now = spot(saved[id]);
    return now === spot(m.at) || !m.before.includes(now);
  });
  if (done.length === 0) return moves;
  const out = { ...moves };
  for (const [id] of done) delete out[id];
  return out;
}

/** The move of `id` to `at`, over what the person moved before and the
 * position saved now. */
export function moved(
  moves: Record<string, Move>,
  saved: Record<string, XY>,
  id: string,
  at: XY,
): Record<string, Move> {
  const rounded = { x: Math.round(at.x), y: Math.round(at.y) };
  const earlier = moves[id];
  const before = new Set(earlier?.before ?? []);
  before.add(spot(saved[id]));
  if (earlier) before.add(spot(earlier.at));
  return { ...moves, [id]: { at: rounded, before: [...before] } };
}
