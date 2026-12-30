// How big the canvas's map is and what of it the view shows: the box
// around its nodes, the room scrolled around it, the dot grid inside it,
// the scale that fits it all in the view, and the badges at the view's
// edge for the nodes outside it. Plain functions, so their tests run in
// Node.

/** A box, in the canvas's pixels. */
export type Rect = { x: number; y: number; width: number; height: number };

/** The step of the grid: the dots stand this far apart. */
export const GRID = 16;

/** The room scrolled around the map's nodes on every side. */
export const MARGIN = 64;

/** The box around every one of `rects`, or undefined without any. */
export function bounds(rects: Rect[]): Rect | undefined {
  if (rects.length === 0) return undefined;
  let left = Infinity;
  let top = Infinity;
  let right = -Infinity;
  let bottom = -Infinity;
  for (const r of rects) {
    left = Math.min(left, r.x);
    top = Math.min(top, r.y);
    right = Math.max(right, r.x + r.width);
    bottom = Math.max(bottom, r.y + r.height);
  }
  return { x: left, y: top, width: right - left, height: bottom - top };
}

/**
 * What the view scrolls over: the map's point at its top left corner, and
 * its size, the map's bounds with `margin` all round, and at least the
 * view's size, so the canvas fills the view however small the map is.
 * A map of no node is the margin alone.
 */
export function scrolled(
  map: Rect | undefined,
  view: { width: number; height: number },
  margin = MARGIN,
): { origin: { x: number; y: number }; width: number; height: number } {
  const b = map ?? { x: 0, y: 0, width: 0, height: 0 };
  return {
    origin: { x: b.x - margin, y: b.y - margin },
    width: Math.max(view.width, b.width + 2 * margin),
    height: Math.max(view.height, b.height + 2 * margin),
  };
}

/** Whether the map, with its margin, is larger than the view: then it
 * scrolls, and the minimap shows. */
export function overflows(
  map: Rect | undefined,
  view: { width: number; height: number },
  margin = MARGIN,
): boolean {
  if (!map) return false;
  return (
    map.width + 2 * margin > view.width || map.height + 2 * margin > view.height
  );
}

/**
 * How far right of, or below, the left or top edge of what the scroll box
 * scrolls over the first dot of the grid stands, when that edge is the
 * map's point `origin`: the dots stand on the whole steps of the map,
 * wherever the edge is.
 */
export function gridShift(origin: number, step = GRID): number {
  return ((-origin % step) + step) % step;
}

/**
 * The view of the whole map at once: the scale that fits it in `view`
 * with `pad` all round, never above 1, and the translation that puts it
 * at the top, centred across.
 */
export function fit(
  map: Rect | undefined,
  view: { width: number; height: number },
  pad = MARGIN / 2,
): { x: number; y: number; zoom: number } {
  if (!map || map.width === 0 || map.height === 0) {
    return { x: pad - (map?.x ?? 0), y: pad - (map?.y ?? 0), zoom: 1 };
  }
  const zoom = Math.min(
    1,
    Math.max(0, view.width - 2 * pad) / map.width,
    Math.max(0, view.height - 2 * pad) / map.height,
  );
  return {
    x: (view.width - map.width * zoom) / 2 - map.x * zoom,
    y: pad - map.y * zoom,
    zoom,
  };
}

/** Which edge of the view a badge stands at. */
export type Side = "top" | "right" | "bottom" | "left";

/** A badge for a node outside the view: the edge it stands at, and where
 * along it its centre is, from the view's left (top and bottom) or top
 * (left and right) edge. */
export type Badge = {
  id: string;
  side: Side;
  at: number;
  /** For the last badge of an edge that has more than fit: the nodes it
   * stands for, which have no badge of their own. */
  more?: string[];
};

/** How long a badge is along each edge, the gap kept between two, and how
 * far the first and last stay from the view's corners. */
export type BadgeSize = {
  /** Along the top and bottom edges: its width. */
  across: number;
  /** Along the left and right edges: its height. */
  down: number;
  gap: number;
  inset: number;
};

function intersects(a: Rect, b: Rect): boolean {
  return (
    a.x < b.x + b.width &&
    b.x < a.x + a.width &&
    a.y < b.y + b.height &&
    b.y < a.y + a.height
  );
}

/**
 * Moves the centres `at`, sorted, apart by `spacing` at least, inside
 * `from` to `to`: first each clear of the one before, then back from the
 * end. The caller passes no more than fit.
 */
function spread(at: number[], spacing: number, from: number, to: number) {
  const out = at.map((a) => Math.min(Math.max(a, from), to));
  for (let i = 1; i < out.length; i++) {
    out[i] = Math.max(out[i], out[i - 1] + spacing);
  }
  if (out.length > 0) out[out.length - 1] = Math.min(out[out.length - 1], to);
  for (let i = out.length - 2; i >= 0; i--) {
    out[i] = Math.min(out[i], out[i + 1] - spacing);
  }
  return out;
}

/**
 * A badge for each of `nodes` wholly outside `view`, at the edge it lies
 * beyond, the one it is further past for a node beyond a corner, as far
 * along that edge as its centre, kept inside the edge and clear of the
 * other badges there. In the order of `nodes` along each edge's badges
 * when they tie. An edge with more than fit gives its last badge to the
 * rest, as `more`.
 */
export function edgeBadges(
  nodes: { id: string; rect: Rect }[],
  view: Rect,
  size: BadgeSize,
): Badge[] {
  const by: Record<Side, { id: string; at: number }[]> = {
    top: [],
    right: [],
    bottom: [],
    left: [],
  };
  for (const { id, rect } of nodes) {
    if (intersects(rect, view)) continue;
    const cx = rect.x + rect.width / 2;
    const cy = rect.y + rect.height / 2;
    const pastX =
      cx < view.x
        ? view.x - cx
        : cx > view.x + view.width
          ? cx - view.x - view.width
          : 0;
    const pastY =
      cy < view.y
        ? view.y - cy
        : cy > view.y + view.height
          ? cy - view.y - view.height
          : 0;
    const across = pastX / view.width >= pastY / view.height;
    if (across) {
      by[cx < view.x ? "left" : "right"].push({ id, at: cy - view.y });
    } else {
      by[cy < view.y ? "top" : "bottom"].push({ id, at: cx - view.x });
    }
  }
  const out: Badge[] = [];
  for (const side of ["top", "right", "bottom", "left"] as Side[]) {
    const list = by[side].sort((a, b) => a.at - b.at);
    const length =
      side === "top" || side === "bottom" ? view.width : view.height;
    const extent =
      side === "top" || side === "bottom" ? size.across : size.down;
    const half = extent / 2 + size.inset;
    // As many as fit along the edge; past that, the last stands for the
    // rest, so no badge is pushed out of the view.
    const fits = Math.max(
      0,
      Math.floor((length - 2 * size.inset + size.gap) / (extent + size.gap)),
    );
    if (fits === 0) continue;
    const shown = list.length > fits ? list.slice(0, fits - 1) : list;
    const rest = list.length > fits ? list.slice(fits - 1) : [];
    const at = spread(
      [...shown.map((b) => b.at), ...(rest.length > 0 ? [rest[0].at] : [])],
      extent + size.gap,
      half,
      length - half,
    );
    shown.forEach((b, i) => out.push({ id: b.id, side, at: at[i] }));
    if (rest.length > 0) {
      out.push({
        id: `more:${side}`,
        side,
        at: at[shown.length],
        more: rest.map((b) => b.id),
      });
    }
  }
  return out;
}

/** The one after `current` in `order`, from the first again after the
 * last; the first when `current` is not in it. */
export function nextOf(order: string[], current: string | undefined) {
  if (order.length === 0) return undefined;
  const at = current === undefined ? -1 : order.indexOf(current);
  return order[(at + 1) % order.length];
}
