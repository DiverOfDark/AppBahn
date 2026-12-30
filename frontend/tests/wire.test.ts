// The canvas's edits: which nodes a slot accepts, and the merge patch a
// drop, an unwiring and a change of variables make, which are what the
// instance's form would send for the same edit. Run with
// `node --test frontend/tests/`.
import assert from "node:assert/strict";
import { test } from "node:test";
import type { GraphEdge, GraphNode, Output } from "../src/lib/api.ts";
import type { components } from "../src/lib/api/schema";
import { add, type Change } from "../src/lib/queue.ts";
import {
  accepts,
  clashes,
  handleOf,
  handles,
  mapped,
  needsName,
  opened,
  ports,
  patchChange,
  readAs,
  reads,
  relaid,
  reused,
  remapping,
  revealable,
  unwiring,
  variables,
  wiring,
} from "../src/lib/wire.ts";

type Form = components["schemas"]["Form"];
type Editing = components["schemas"]["Editing"];

function node(name: string, more: Partial<GraphNode> = {}): GraphNode {
  return {
    id: `shop/${name}`,
    kind: "Thing",
    name,
    listed: true,
    app: false,
    ready: true,
    readable: true,
    ...more,
  };
}

const app = node("shop", {
  kind: "ToyApp",
  app: true,
  slots: {
    db: { contract: "postgresql/v1", optional: false, multiple: false },
    topics: { contract: "kafka-topic/v1", optional: true, multiple: true },
  },
});
const anyApp = node("worker", {
  kind: "WebApp",
  app: true,
  slots: {
    "*": { optional: false, multiple: false },
    cache: { contract: "redis/v1", optional: true, multiple: false },
  },
});
const postgres = node("orders-db", {
  kind: "Postgres",
  provides: ["postgresql/v1"],
});
const cache = node("cache", { kind: "Cache", provides: ["redis/v1"] });
const plain = node("note", { kind: "Note" });
const granted = node("shared-pg", {
  id: "data/shared-pg",
  kind: "Postgres",
  namespace: "data",
  listed: false,
  provides: ["postgresql/v1"],
});

test("a slot accepts only the nodes whose template provides its contract", () => {
  assert.equal(accepts(app, "db", postgres), true);
  assert.equal(accepts(app, "db", granted), true, "a granted one too");
  assert.equal(accepts(app, "db", cache), false);
  assert.equal(accepts(app, "db", plain), false);
  assert.equal(accepts(app, "db", app), false, "never itself");
  assert.equal(accepts(app, "nothing", postgres), false, "no such slot");
});

test("the slot * accepts any node that provides a contract, and is its only handle", () => {
  assert.deepEqual(handles(anyApp), ["*"]);
  assert.deepEqual(handles(app), ["db", "topics"]);
  assert.deepEqual(handles(postgres), []);
  assert.equal(accepts(anyApp, "*", postgres), true);
  assert.equal(accepts(anyApp, "*", cache), true);
  assert.equal(accepts(anyApp, "*", plain), false);
  assert.equal(needsName(anyApp, "*"), true);
  assert.equal(needsName(app, "topics"), true);
  assert.equal(needsName(app, "db"), false);
});

test("an edge leaves from its slot's handle, and is read under its name", () => {
  const edge = (slot: string, entry?: string): GraphEdge => ({
    id: `${slot}/${entry ?? ""}`,
    source: app.id,
    target: postgres.id,
    slot,
    entry,
    ready: true,
  });
  assert.equal(handleOf(app, edge("db")), "db");
  assert.equal(handleOf(anyApp, edge("orders")), "*");
  assert.equal(handleOf(postgres, edge("db")), undefined);
  assert.equal(readAs(app, edge("db")), "db");
  assert.equal(readAs(app, edge("topics", "orders")), undefined);
  assert.equal(readAs(anyApp, edge("orders")), "orders");
});

test("a node laid out again keeps its drawn size while its slots stay, so a drag can start from them", () => {
  const size = { width: 248, height: 84 };
  const drawn = (n: GraphNode, measured?: typeof size) => ({
    id: n.id,
    data: { node: n },
    ...(measured ? { measured } : {}),
  });
  const kept = relaid(
    [drawn(app, size), drawn(postgres, size), drawn(granted, size)],
    [drawn({ ...app, ready: false }), drawn(postgres), drawn(cache)],
  );
  assert.deepEqual(
    kept[0]?.measured,
    size,
    "its status changed, not its slots",
  );
  assert.deepEqual(kept[1]?.measured, size, "a node without slots too");
  assert.equal(kept[2]?.measured, undefined, "a new node is drawn first");
  const reslotted = relaid(
    [drawn(app, size)],
    [drawn({ ...app, slots: { db: app.slots!.db! } })],
  );
  assert.equal(reslotted[0]?.measured, undefined, "other slots: drawn again");
  assert.deepEqual(ports(granted), [], "a resource only used has no handles");
  assert.deepEqual(ports(app), ["db", "topics"]);
});

test("an update keeps each node that did not change, and only those", () => {
  const node = (id: string, x: number, ready = true) => ({
    id,
    position: { x, y: 0 },
    data: { node: { id, ready } },
  });
  const before = [node("app", 0), node("db", 400), node("cache", 400)];
  const after = reused(before, [
    node("app", 0),
    node("db", 400, false),
    node("cache", 432),
    node("queue", 800),
  ]);
  assert.equal(after[0], before[0], "unchanged: the same node");
  assert.notEqual(after[1], before[1], "its status changed");
  assert.equal(after[1]?.data.node.ready, false);
  assert.notEqual(after[2], before[2], "it moved");
  assert.deepEqual(after[2]?.position, { x: 432, y: 0 });
  assert.equal(after[3]?.id, "queue", "a new node");
});

function form(
  slots: Form["slots"],
  spec: Record<string, unknown>,
): Form & { instance: Editing } {
  return {
    template: "toyapp",
    templateVersion: "1.0.0",
    apiVersion: "templates.example.com/v1",
    kind: "ToyApp",
    crd: "toyapps.templates.example.com",
    namespace: "shop",
    parameters: {
      type: "object",
      properties: {
        note: { type: "string", default: "" },
        env: {
          type: "object",
          additionalProperties: { type: "string" },
          default: {},
        },
      },
    },
    create: { allowed: true, permission: "" },
    slots,
    expressions: ["env"],
    instance: {
      name: "shop",
      resourceVersion: "41",
      generation: 3,
      spec,
      update: { allowed: true, permission: "" },
    },
  };
}

const named = form(app.slots, { note: "", env: {} });

test("a drop on a named slot fills it with the node's kind and name", () => {
  const o = opened(named, []);
  assert.deepEqual(wiring(o, "db", { kind: "Postgres", name: "orders-db" }), {
    dependencies: { db: { ref: { kind: "Postgres", name: "orders-db" } } },
  });
});

test("a drop of a granted node names its namespace", () => {
  const o = opened(named, []);
  assert.deepEqual(
    wiring(o, "db", { kind: "Postgres", name: "shared-pg", namespace: "data" }),
    {
      dependencies: {
        db: { ref: { kind: "Postgres", name: "shared-pg", namespace: "data" } },
      },
    },
  );
});

test("a drop on a filled slot replaces what fills it, keeping its mount", () => {
  const o = opened(
    form(app.slots, {
      dependencies: {
        db: {
          ref: { kind: "Postgres", name: "old", namespace: "data" },
          mount: "/db",
        },
      },
    }),
    [],
  );
  assert.deepEqual(wiring(o, "db", { kind: "Postgres", name: "orders-db" }), {
    dependencies: {
      db: {
        ref: { kind: "Postgres", name: "orders-db", namespace: null },
        mount: "/db",
      },
    },
  });
  assert.deepEqual(
    wiring(o, "db", { kind: "Postgres", name: "old", namespace: "data" }),
    {},
    "nothing to change",
  );
});

test("a drop on the slot * adds an entry under its name, as the form's Uses does", () => {
  // The form sends a map whole, the entries it keeps included.
  const o = opened(
    form(anyApp.slots, {
      dependencies: { cache: { ref: { kind: "Cache", name: "cache" } } },
    }),
    [],
  );
  assert.deepEqual(
    wiring(o, "*", { kind: "Postgres", name: "orders-db" }, "db"),
    {
      dependencies: {
        cache: { ref: { kind: "Cache", name: "cache" } },
        db: { ref: { kind: "Postgres", name: "orders-db" } },
      },
    },
  );
});

test("a drop on a list slot adds its entry", () => {
  const o = opened(named, []);
  assert.deepEqual(
    wiring(
      o,
      "topics",
      { kind: "KafkaTopic", name: "orders-events" },
      "orders",
    ),
    {
      dependencies: {
        topics: {
          orders: { ref: { kind: "KafkaTopic", name: "orders-events" } },
        },
      },
    },
  );
});

test("a drop is made over the pending changes to the instance", () => {
  const first = patchChange(named, { note: "hi" }, "Change shop: note");
  const list: Change[] = add([], first, "1");
  const o = opened(named, list);
  assert.equal(o.base.note, "hi");
  const spec = wiring(o, "db", { kind: "Postgres", name: "orders-db" });
  assert.deepEqual(
    Object.keys(spec),
    ["dependencies"],
    "the earlier change is not sent again",
  );
});

test("unwiring sends the slot or the entry as null", () => {
  const filled = form(anyApp.slots, {
    dependencies: {
      db: { ref: { kind: "Postgres", name: "orders-db" } },
      cache: { ref: { kind: "Cache", name: "cache" } },
    },
  });
  assert.deepEqual(unwiring(opened(filled, []), "db"), {
    dependencies: {
      cache: { ref: { kind: "Cache", name: "cache" } },
      db: null,
    },
  });
  const one = form(app.slots, {
    dependencies: {
      db: { ref: { kind: "Postgres", name: "orders-db" } },
      topics: {
        orders: { ref: { kind: "KafkaTopic", name: "orders-events" } },
      },
    },
  });
  assert.deepEqual(unwiring(opened(one, []), "topics", "orders"), {
    dependencies: { topics: { orders: null } },
  });
  assert.deepEqual(unwiring(opened(one, []), "db"), {
    dependencies: { db: null },
  });
});

test("the variables are the map its template expands, and a change of them is its merge patch", () => {
  const f = form(anyApp.slots, {
    env: { DB_HOST: "${{ deps.db.host }}", LOG: "info" },
  });
  assert.deepEqual(mapped(f), ["env"]);
  const o = opened(f, []);
  const now = variables(o, "env");
  assert.deepEqual(now, [
    { name: "DB_HOST", value: "${{ deps.db.host }}" },
    { name: "LOG", value: "info" },
  ]);
  assert.deepEqual(remapping(o, "env", now), {}, "unchanged");
  assert.deepEqual(
    remapping(o, "env", [
      { name: "DB_URL", value: "${{ deps.db.uri }}" },
      { name: "LOG", value: "info" },
    ]),
    { env: { DB_URL: "${{ deps.db.uri }}", LOG: "info", DB_HOST: null } },
  );
});

test("a variable named as another of its parameter clashes, whether the editor shows it or not", () => {
  const f = form(anyApp.slots, {
    env: { DB_HOST: "${{ deps.db.host }}", LOG: "info" },
  });
  const now = variables(opened(f, []), "env");
  assert.deepEqual([...clashes(now)], [], "names are unique");
  // DB_HOST, the one the editor shows, renamed to LOG, which it hides.
  const renamed = [{ ...now[0], name: " LOG " }, now[1]];
  assert.deepEqual([...clashes(renamed)], [0, 1]);
  assert.deepEqual(
    [...clashes([...now, { name: "", value: "" }, { name: " ", value: "" }])],
    [],
    "unnamed rows clash with nothing",
  );
});

test("revealing shows masked outputs to anyone, and secret ones only to who may read the Secret", () => {
  const output = (name: string, more: Partial<Output>): Output => ({
    name,
    secret: false,
    masked: false,
    copy: false,
    link: false,
    ...more,
  });
  const outputs = [
    output("host", { value: "db" }),
    output("port", { value: "5432", masked: true }),
    output("token", { masked: true }),
    output("password", { secret: true, masked: true }),
  ];
  const names = (secrets: boolean) =>
    revealable(outputs, secrets).map((o) => o.name);
  assert.deepEqual(names(false), ["port"], "without the Secret");
  assert.deepEqual(names(true), ["port", "password"], "with it");
  assert.deepEqual(
    revealable(outputs.slice(0, 2), false).map((o) => o.name),
    ["port"],
    "a provider without secret outputs reveals its masked ones",
  );
});

test("a variable reads a resource in an expression, and not in plain or escaped text", () => {
  assert.equal(reads("${{ deps.db.host }}", "db"), true);
  assert.equal(
    reads("jdbc://${{deps.db.host}}:${{ deps.db.port }}", "db"),
    true,
  );
  assert.equal(reads("${{ deps['db'].password }}", "db"), true);
  assert.equal(reads("${{ deps.dbx.host }}", "db"), false);
  assert.equal(reads("deps.db.host", "db"), false);
  assert.equal(reads("$${{ deps.db.host }}", "db"), false);
  assert.equal(reads("${{ deps.cache.host }} ${{ deps.db.port }}", "db"), true);
});

test("the change a canvas edit adds is the one the form's Save adds", () => {
  const change = patchChange(
    named,
    { dependencies: { db: { ref: { kind: "Postgres", name: "orders-db" } } } },
    "t",
  );
  assert.equal(change.kind, "patch");
  assert.equal(change.generation, 3);
  assert.deepEqual(change.body.metadata, {
    name: "shop",
    namespace: "shop",
    generation: 3,
  });
  assert.equal(
    change.command,
    `kubectl patch toyapps.templates.example.com shop -n shop --type merge -p '{"metadata":{"resourceVersion":"41"},"spec":{"dependencies":{"db":{"ref":{"kind":"Postgres","name":"orders-db"}}}}}'`,
  );
  assert.equal(
    change.diff,
    "spec:\n  dependencies:\n    db:\n      ref:\n        kind: Postgres\n        name: orders-db",
  );
});
