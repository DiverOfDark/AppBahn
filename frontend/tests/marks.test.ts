// What the pending changes draw on the canvas: a pending wire for each
// slot a change fills, a struck edge for each it empties or fills anew,
// and a tag on each node with changes waiting. Run with
// `node --test frontend/tests/`.
import assert from "node:assert/strict";
import { test } from "node:test";
import type { GraphEdge, GraphNode } from "../src/lib/api";
import { edgeId, marks } from "../src/lib/marks.ts";
import { add, type Change, type NewChange } from "../src/lib/queue.ts";

const NS = "shop";
const CRD = "toyapps.templates.example.com";

function node(name: string, extra: Partial<GraphNode> = {}): GraphNode {
  return {
    id: `${NS}/${extra.crd ?? `${name}s.templates.example.com`}/${name}`,
    kind: "Postgres",
    name,
    listed: true,
    app: false,
    ready: true,
    readable: true,
    ...extra,
  };
}

const shop = node("shop", {
  kind: "ToyApp",
  crd: CRD,
  app: true,
  slots: {
    db: { contract: "toy/v1", optional: true, multiple: false },
    topics: { contract: "toy/v1", optional: true, multiple: true },
  },
});
const anyApp = node("any", {
  kind: "AnyApp",
  crd: "anyapps.templates.example.com",
  app: true,
  slots: { "*": { contract: null, optional: true, multiple: false } },
});
const ordersDb = node("orders-db", { crd: "postgres.example.com" });
const oldDb = node("old-db", { crd: "postgres.example.com" });
const events = node("orders-events", {
  kind: "KafkaTopic",
  crd: "topics.example.com",
  namespace: "data",
  listed: false,
});

const dbEdge: GraphEdge = {
  id: edgeId(shop.id, "db"),
  source: shop.id,
  target: oldDb.id,
  slot: "db",
  ready: true,
};
const topicEdge: GraphEdge = {
  id: edgeId(shop.id, "topics", "orders"),
  source: shop.id,
  target: events.id,
  slot: "topics",
  entry: "orders",
  ready: true,
};
const canvas = {
  nodes: [shop, anyApp, ordersDb, oldDb, events],
  edges: [dbEdge, topicEdge],
};

/** A change to the instance `of` that sends `spec`. */
function change(of: GraphNode, spec: Record<string, unknown>): NewChange {
  return {
    kind: "patch",
    namespace: NS,
    crd: of.crd ?? "",
    name: of.name,
    template: "t",
    title: `Change ${of.name}`,
    diff: "",
    command: "",
    body: { spec },
    generation: 1,
  };
}

function list(...changes: NewChange[]): Change[] {
  let out: Change[] = [];
  changes.forEach((c, i) => (out = add(out, c, `c${i + 1}`)));
  return out;
}

test("a slot filled anew is a pending wire, and what filled it is struck", () => {
  const m = marks(
    list(
      change(shop, {
        dependencies: { db: { ref: { kind: "Postgres", name: "orders-db" } } },
      }),
    ),
    canvas,
    NS,
  );
  assert.deepEqual(m.wires, [
    {
      id: dbEdge.id,
      source: shop.id,
      target: ordersDb.id,
      slot: "db",
      entry: undefined,
      change: "c1",
    },
  ]);
  assert.deepEqual(m.removed, { [dbEdge.id]: "c1" });
  assert.deepEqual(m.tags, { [shop.id]: { count: 1, change: "c1" } });
});

test("a slot emptied is struck, and draws no wire", () => {
  const m = marks(
    list(
      change(shop, { dependencies: { db: null } }),
      change(shop, { dependencies: { topics: { orders: null } } }),
    ),
    canvas,
    NS,
  );
  assert.deepEqual(m.wires, []);
  assert.deepEqual(m.removed, { [dbEdge.id]: "c1", [topicEdge.id]: "c2" });
  assert.deepEqual(m.tags, { [shop.id]: { count: 2, change: "c1" } });
});

test("an entry of the slot * is a slot of its own name, and a granted target is found in its namespace", () => {
  const m = marks(
    list(
      change(anyApp, {
        dependencies: {
          // Sent whole, as the form does: the entry kept marks nothing.
          db: {
            ref: {
              kind: "KafkaTopic",
              name: "orders-events",
              namespace: "data",
            },
          },
        },
      }),
      change(shop, {
        dependencies: {
          topics: {
            orders: {
              ref: {
                kind: "KafkaTopic",
                name: "orders-events",
                namespace: "data",
              },
            },
          },
        },
      }),
    ),
    canvas,
    NS,
  );
  assert.deepEqual(m.wires, [
    {
      id: edgeId(anyApp.id, "db"),
      source: anyApp.id,
      target: events.id,
      slot: "db",
      entry: undefined,
      change: "c1",
    },
  ]);
  // The topic entry already holds the topic: nothing struck or drawn.
  assert.deepEqual(m.removed, {});
  assert.equal(m.tags[shop.id].count, 1, "it is still a change to shop");
});

test("a later change to a slot stands over an earlier one", () => {
  const m = marks(
    list(
      change(shop, { dependencies: { db: null } }),
      change(shop, {
        dependencies: { db: { ref: { kind: "Postgres", name: "old-db" } } },
      }),
    ),
    canvas,
    NS,
  );
  // Emptied, then filled again with what fills it: nothing to draw.
  assert.deepEqual(m.wires, []);
  assert.deepEqual(m.removed, {});
  assert.equal(m.tags[shop.id].count, 2);
});

test("a change of anything but the slots only tags its node", () => {
  const m = marks(list(change(ordersDb, { size: "2Gi" })), canvas, NS);
  assert.deepEqual(m, {
    wires: [],
    removed: {},
    tags: { [ordersDb.id]: { count: 1, change: "c1" } },
  });
});

test("only the changes that wait, to the canvas's namespace, mark it", () => {
  let l = list(
    change(shop, { dependencies: { db: null } }),
    { ...change(shop, { dependencies: { db: null } }), namespace: "elsewhere" },
    change(ordersDb, { size: "1Gi" }),
  );
  l = l.map((c) => (c.id === "c1" ? { ...c, state: "applied" } : c));
  l = l.map((c) =>
    c.id === "c3" ? { ...c, state: "failed", reason: "no" } : c,
  );
  const m = marks(l, canvas, NS);
  assert.deepEqual(m.removed, {});
  assert.deepEqual(m.tags, { [ordersDb.id]: { count: 1, change: "c3" } });
});

test("a target not on the canvas draws no wire, but what it replaces is struck", () => {
  const m = marks(
    list(
      change(shop, {
        dependencies: { db: { ref: { kind: "Postgres", name: "elsewhere" } } },
      }),
    ),
    canvas,
    NS,
  );
  assert.deepEqual(m.wires, []);
  assert.deepEqual(m.removed, { [dbEdge.id]: "c1" });
});

test("a mount changed alone leaves what fills the slot", () => {
  const m = marks(
    list(change(shop, { dependencies: { db: { mount: "/db" } } })),
    canvas,
    NS,
  );
  assert.deepEqual(m.wires, []);
  assert.deepEqual(m.removed, {});
});
