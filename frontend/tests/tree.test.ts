// The tree a selected node unfolds on the canvas: its rows, siblings of
// one kind folded, and the height of its box; the nodes it pushes aside,
// and when they slide back. Run with `node --test frontend/tests/`.
import assert from "node:assert/strict";
import { test } from "node:test";
import {
  pushAside,
  slideBack,
  treeHeight,
  treeRows,
  type TreeItem,
} from "../src/lib/tree.ts";

const item = (
  depth: number,
  kind: string,
  name: string,
  health: string | null = "healthy",
  group = kind === "Deployment" || kind === "ReplicaSet" ? "apps" : "",
): TreeItem => ({ depth, kind, name, group, health });

/** A toy app: a Service, and a Deployment whose ReplicaSet runs three
 * pods, one of them still starting. */
const app: TreeItem[] = [
  item(0, "Service", "shop"),
  item(0, "Deployment", "shop"),
  item(1, "ReplicaSet", "shop-1"),
  item(2, "Pod", "shop-1-a"),
  item(2, "Pod", "shop-1-b", "progressing"),
  item(2, "Pod", "shop-1-c"),
];

const shown = (rows: ReturnType<typeof treeRows>) =>
  rows.map((r) =>
    r.type === "object"
      ? `${r.depth} ${r.item.kind} ${r.item.name}`
      : `${r.depth} ${r.kind} ×${r.count} ${r.health}${r.open ? " open" : ""}`,
  );

test("siblings of one kind fold into one row, with the worst health", () => {
  const rows = treeRows(app);
  assert.deepEqual(shown(rows), [
    "0 Service shop",
    "0 Deployment shop",
    "1 ReplicaSet shop-1",
    "2 Pod ×3 progressing",
  ]);
  // Each row's owner: the node itself, the Deployment, the ReplicaSet.
  assert.deepEqual(
    rows.map((r) => r.owner),
    [-1, -1, 1, 2],
  );
});

test("an open fold lists its members below it, one level deeper", () => {
  const fold = treeRows(app)[3];
  assert.equal(fold.type, "fold");
  const rows = treeRows(app, new Set([fold.key]));
  assert.deepEqual(shown(rows), [
    "0 Service shop",
    "0 Deployment shop",
    "1 ReplicaSet shop-1",
    "2 Pod ×3 progressing open",
    "3 Pod shop-1-a",
    "3 Pod shop-1-b",
    "3 Pod shop-1-c",
  ]);
  assert.deepEqual(
    rows.slice(4).map((r) => r.owner),
    [3, 3, 3],
  );
});

test("one of a kind does not fold, and kinds of two groups stay apart", () => {
  const rows = treeRows([
    item(0, "Pod", "lone"),
    item(0, "Cluster", "a", "healthy", "postgresql.cnpg.io"),
    item(0, "Cluster", "b", "healthy", "other.example.com"),
  ]);
  assert.deepEqual(shown(rows), ["0 Pod lone", "0 Cluster a", "0 Cluster b"]);
});

test("a long tree lists every row, in a box of twelve rows at most", () => {
  const many = [
    item(0, "Deployment", "shop"),
    ...Array.from({ length: 15 }, (_, i) => item(0, "ConfigMap", `c${i}`)),
  ];
  const fold = treeRows(many)[1];
  assert.deepEqual(shown(treeRows(many)), [
    "0 Deployment shop",
    "0 ConfigMap ×15 healthy",
  ]);
  const rows = treeRows(many, new Set([fold.key]));
  assert.equal(rows.length, 17);
  assert.deepEqual(shown(rows).at(-1), "1 ConfigMap c14");
  // The box: its head, a row's height for each row up to twelve, and the
  // room above and below them.
  assert.equal(treeHeight(2), 32 + 2 * 32 + 16);
  assert.equal(treeHeight(12), 32 + 12 * 32 + 16);
  assert.equal(treeHeight(17), treeHeight(12));
});

const box = (x: number, y: number) => ({ x, y, width: 248, height: 80 });

test("the nodes slide back once a selected node is not, never as the canvas shows", () => {
  const first = slideBack();
  assert.equal(first(false), false, "nothing selected as it shows");
  assert.equal(first(true), false, "a node selected");
  assert.equal(first(false), true, "and then none");
  assert.equal(first(false), false, "still none");
  const selectedAtFirst = slideBack();
  assert.equal(selectedAtFirst(true), false, "a node selected as it shows");
  assert.equal(selectedAtFirst(false), true, "and then none");
});

test("the nodes to the right move right by as much as the tree needs", () => {
  const nodes = [
    { id: "shop", rect: { ...box(0, 0), width: 328 } },
    { id: "db", rect: box(472, 0) },
    { id: "cache", rect: box(472, 160) },
    { id: "spare", rect: box(0, 160) },
  ];
  const tree = { width: 288, height: 160 };
  const pushed = pushAside(nodes, "shop", tree, 32);
  assert.deepEqual(pushed?.tree, { x: 360, y: 0, width: 288, height: 160 });
  // The nearest stands 32 clear of the tree: 360 + 288 + 32 = 680.
  assert.deepEqual(pushed?.shift, { db: 208, cache: 208 });
  // The rects given stay as they were: nothing is saved or moved.
  assert.deepEqual(nodes[1].rect, box(472, 0));
});

test("nothing moves when the nodes to the right are already clear", () => {
  const nodes = [
    { id: "shop", rect: box(0, 0) },
    { id: "far", rect: box(2000, 0) },
  ];
  assert.deepEqual(
    pushAside(nodes, "shop", { width: 288, height: 96 }, 32)?.shift,
    {},
  );
  assert.equal(
    pushAside(nodes, "gone", { width: 1, height: 1 }, 32),
    undefined,
  );
});

test("a node of the same column, wider by its slots' handles, stays where it stands", () => {
  // The selected database has no slots; the app above it, in its column,
  // does, so its box reaches 80 further right.
  const nodes = [
    { id: "db", rect: { x: 0, y: 160, width: 248, height: 80 } },
    { id: "app", rect: { x: 0, y: 0, width: 328, height: 80 } },
    { id: "next", rect: { x: 400, y: 0, width: 248, height: 80 } },
  ];
  const pushed = pushAside(nodes, "db", { width: 320, height: 96 }, 32);
  // Only the next column moves: to 32 clear of the tree, 280 + 320 + 32.
  assert.deepEqual(pushed?.shift, { next: 232 });
});
