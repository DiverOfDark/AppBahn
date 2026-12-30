// The tree a selected node of the canvas unfolds beside it: the objects
// its instance rendered and what they own, as the Kubernetes tab lists
// them, in compact rows, every one of them; where the nodes to its right
// stand while it shows, and when they slide back. Plain functions, so their tests run
// in Node.
import type { Rect } from "./extent.ts";

/** What the tree needs of one object of an instance's tree, in the order
 * the backend lists them: each followed by what it owns, one level
 * deeper. */
export type TreeItem = {
  depth: number;
  kind: string;
  name: string;
  group: string;
  health?: string | null;
};

/** One row of the tree on the canvas. */
export type TreeRow =
  | {
      type: "object";
      key: string;
      depth: number;
      /** The row of its owner, or -1 for the node itself. */
      owner: number;
      item: TreeItem;
    }
  | {
      type: "fold";
      key: string;
      depth: number;
      owner: number;
      kind: string;
      group: string;
      count: number;
      /** The worst health among them. */
      health: string | null;
      open: boolean;
    };

/** How bad a health is: the worst of a fold shows. */
const worse: Record<string, number> = {
  degraded: 4,
  missing: 3,
  progressing: 2,
  healthy: 1,
};

type Branch = { item: TreeItem; children: Branch[] };

/** The tree of `items`, from their depths. */
function branches(items: TreeItem[]): Branch[] {
  const roots: Branch[] = [];
  const path: Branch[] = [];
  for (const item of items) {
    const branch = { item, children: [] };
    path.length = Math.min(path.length, item.depth);
    const owner = path.at(-1);
    if (owner) owner.children.push(branch);
    else roots.push(branch);
    path.push(branch);
  }
  return roots;
}

/**
 * The rows of the tree of `items`: siblings of one kind, two or more,
 * fold into one row, which lists them below it, one level deeper, when
 * `open` holds its key. Every row is there, however many: the tree
 * scrolls past what its box shows.
 */
export function treeRows(
  items: TreeItem[],
  open: ReadonlySet<string> = new Set(),
): TreeRow[] {
  const rows: TreeRow[] = [];
  const add = (
    siblings: Branch[],
    depth: number,
    owner: number,
    path: string,
  ) => {
    const counts = new Map<string, number>();
    for (const b of siblings) {
      const k = `${b.item.group}/${b.item.kind}`;
      counts.set(k, (counts.get(k) ?? 0) + 1);
    }
    const folded = new Set<string>();
    for (const b of siblings) {
      const kind = `${b.item.group}/${b.item.kind}`;
      if ((counts.get(kind) ?? 0) < 2) {
        const key = `${path}/${kind}/${b.item.name}`;
        rows.push({ type: "object", key, depth, owner, item: b.item });
        add(b.children, depth + 1, rows.length - 1, key);
        continue;
      }
      if (folded.has(kind)) continue;
      folded.add(kind);
      const members = siblings.filter(
        (s) => `${s.item.group}/${s.item.kind}` === kind,
      );
      const key = `${path}/${kind}/*`;
      const health = members
        .map((m) => m.item.health ?? null)
        .reduce<string | null>(
          (a, h) => ((worse[h ?? ""] ?? 0) > (worse[a ?? ""] ?? 0) ? h : a),
          null,
        );
      const isOpen = open.has(key);
      rows.push({
        type: "fold",
        key,
        depth,
        owner,
        kind: b.item.kind,
        group: b.item.group,
        count: members.length,
        health,
        open: isOpen,
      });
      if (isOpen) {
        const fold = rows.length - 1;
        for (const m of members) {
          const mine = `${key}/${m.item.name}`;
          rows.push({
            type: "object",
            key: mine,
            depth: depth + 1,
            owner: fold,
            item: m.item,
          });
          add(m.children, depth + 2, rows.length - 1, mine);
        }
      }
    }
  };
  add(branches(items), 0, -1, "");
  return rows;
}

/**
 * Where the tree of the node `selected` stands, `gap` to the right of its
 * box, its top at the node's; and how far right each node to its right
 * moves to make room for it: those whose left edge is right of the
 * selected node's, all by as much, so that the nearest stands `gap` clear
 * of the tree, and none when they already do. Nothing else moves. Every
 * node is as wide as another, so that is the nodes whose centre is right
 * of its; a box may be wider by its slots' handles, which says nothing of
 * where the node stands.
 */
export function pushAside(
  nodes: { id: string; rect: Rect }[],
  selected: string,
  tree: { width: number; height: number },
  gap: number,
): { tree: Rect; shift: Record<string, number> } | undefined {
  const own = nodes.find((n) => n.id === selected)?.rect;
  if (!own) return undefined;
  const at: Rect = {
    x: own.x + own.width + gap,
    y: own.y,
    width: tree.width,
    height: tree.height,
  };
  const right = nodes.filter((n) => n.id !== selected && n.rect.x > own.x);
  if (right.length === 0) return { tree: at, shift: {} };
  const nearest = Math.min(...right.map((n) => n.rect.x));
  const by = Math.max(0, at.x + at.width + gap - nearest);
  if (by === 0) return { tree: at, shift: {} };
  return {
    tree: at,
    shift: Object.fromEntries(right.map((n) => [n.id, by])),
  };
}

/** The tree's size on the canvas: its head's height, each row's, the
 * room above and below the rows, how far each level is indented, its
 * width, and how many rows its box shows at most, the others a scroll
 * away. */
export const TREE = {
  head: 32,
  row: 32,
  pad: 8,
  indent: 16,
  width: 320,
  shown: 12,
};

/** The height of the box of a tree of `rows` rows: its head, and as many
 * rows as it shows at once. */
export function treeHeight(rows: number): number {
  return TREE.head + Math.min(rows, TREE.shown) * TREE.row + 2 * TREE.pad;
}

/** What the address says for an object of a tree:
 * `<Kind>[.<group>]/<name>`. */
export function objectRef(o: {
  kind: string;
  group: string;
  name: string;
}): string {
  return `${o.group ? `${o.kind}.${o.group}` : o.kind}/${o.name}`;
}

/** The kind, group and name an object's reference names. */
export function parseObjectRef(
  ref: string,
): { kind: string; group: string; name: string } | undefined {
  const at = ref.indexOf("/");
  if (at <= 0 || at === ref.length - 1) return undefined;
  const type = ref.slice(0, at);
  const dot = type.indexOf(".");
  return {
    kind: dot < 0 ? type : type.slice(0, dot),
    group: dot < 0 ? "" : type.slice(dot + 1),
    name: ref.slice(at + 1),
  };
}

/**
 * Follows whether a node is selected, and says when the nodes pushed
 * aside for its tree slide back: once one was selected and none is now.
 * The first state it sees, as the canvas shows, slides nothing, so a node
 * moved right after stands where it is put at once.
 */
export function slideBack(): (selected: boolean) => boolean {
  let was = false;
  return (now) => {
    const back = was && !now;
    was = now;
    return back;
  };
}
