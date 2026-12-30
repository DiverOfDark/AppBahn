// The pending changes' queue: the order changes apply in, what a failure
// leaves, retrying one, discarding one, and the instance laid over with
// what waits for it. Run with `node --test frontend/tests/`.
import assert from "node:assert/strict";
import { test } from "node:test";
import {
  add,
  apply,
  clearApplied,
  discard,
  earlier,
  merged,
  replace,
  restored,
  type Change,
  type NewChange,
  type Outcome,
} from "../src/lib/queue.ts";

function change(name: string, spec: object, generation = 1): NewChange {
  return {
    kind: "patch",
    namespace: "shop",
    crd: "webapps.templates.appbahn.cloud",
    name,
    template: "webapp",
    title: `Change ${name}`,
    diff: "",
    command: "",
    body: { spec },
    generation,
  };
}

/** A list kept as `apply` updates it, and what was sent from it. */
function holder(list: Change[]) {
  const held = { list, sent: [] as string[], seen: [] as string[][] };
  return {
    held,
    current: () => held.list,
    update: (l: Change[]) => {
      held.list = l;
      held.seen.push(l.map((c) => `${c.id}:${c.state}`));
    },
  };
}

function three(): Change[] {
  let list: Change[] = [];
  list = add(list, change("shop", { replicas: 3 }), "a");
  list = add(list, change("cart", { note: "x" }), "b");
  list = add(list, change("shop", { note: "y" }), "c");
  return list;
}

test("changes apply one at a time, in the order they were made", async () => {
  const { held, current, update } = holder(three());
  let running = 0;
  await apply(
    current,
    undefined,
    async (c) => {
      running += 1;
      assert.equal(running, 1, "one at a time");
      held.sent.push(c.id);
      await new Promise((r) => setTimeout(r, 1));
      running -= 1;
      return { applied: true, generation: c.generation + 1 };
    },
    update,
  );
  assert.deepEqual(held.sent, ["a", "b", "c"]);
  assert.deepEqual(
    held.list.map((c) => c.state),
    ["applied", "applied", "applied"],
  );
  // Each shows applying while it is sent, and nothing after it does.
  assert.deepEqual(held.seen[0], ["a:applying", "b:pending", "c:pending"]);
});

test("a change applied moves the generation of the later ones to its instance", async () => {
  const { current, update } = holder(three());
  const generations: Record<string, number> = {};
  await apply(
    current,
    undefined,
    async (c) => {
      generations[c.id] = c.generation;
      return { applied: true, generation: c.name === "shop" ? 2 : 7 };
    },
    update,
  );
  // shop's second change is made against what shop's first one left;
  // cart's write moves nothing of shop.
  assert.deepEqual(generations, { a: 1, b: 1, c: 2 });
});

test("a failed change stays with its reason, and the ones after it still apply", async () => {
  const { held, current, update } = holder(three());
  await apply(
    current,
    undefined,
    async (c): Promise<Outcome> =>
      c.id === "a"
        ? {
            applied: false,
            reason: "It changed since you opened it",
            causes: [{ field: "spec.replicas", message: "too many" }],
          }
        : { applied: true, generation: 2 },
    update,
  );
  const [a, b, c] = held.list;
  assert.equal(a.state, "failed");
  assert.equal(a.reason, "It changed since you opened it");
  assert.deepEqual(a.causes, [{ field: "spec.replicas", message: "too many" }]);
  assert.equal(b.state, "applied");
  assert.equal(c.state, "applied");
  // The failed one moved no generation: the next change to shop is sent
  // against the one it was made against.
  assert.equal(c.generation, 1);
  // And one that threw fails the same way.
  const thrown = holder(add([], change("shop", {}), "d"));
  await apply(
    thrown.current,
    undefined,
    () => Promise.reject(new Error("offline")),
    thrown.update,
  );
  assert.equal(thrown.held.list[0].state, "failed");
  assert.equal(thrown.held.list[0].reason, "offline");
});

test("retrying sends only the failed change, which then applies", async () => {
  const { held, current, update } = holder(three());
  let refuse = true;
  await apply(
    current,
    undefined,
    async (c): Promise<Outcome> =>
      c.id === "b" && refuse
        ? { applied: false, reason: "forbidden" }
        : { applied: true },
    update,
  );
  assert.deepEqual(
    held.list.map((c) => c.state),
    ["applied", "failed", "applied"],
  );
  refuse = false;
  const sent: string[] = [];
  await apply(
    current,
    ["b"],
    async (c) => {
      sent.push(c.id);
      return { applied: true };
    },
    update,
  );
  assert.deepEqual(sent, ["b"]);
  assert.equal(held.list[1].state, "applied");
  assert.equal(held.list[1].reason, undefined);
  // Applying again sends nothing already applied.
  sent.length = 0;
  await apply(
    current,
    undefined,
    async (c) => {
      sent.push(c.id);
      return { applied: true };
    },
    update,
  );
  assert.deepEqual(sent, []);
});

test("discarding drops one change and leaves the others in order", async () => {
  const list = discard(three(), "b");
  assert.deepEqual(
    list.map((c) => c.id),
    ["a", "c"],
  );
  // One discarded while the others apply is not sent.
  const { held, current, update } = holder(three());
  const sent: string[] = [];
  await apply(
    current,
    undefined,
    async (c) => {
      sent.push(c.id);
      if (c.id === "a") held.list = discard(held.list, "c");
      return { applied: true };
    },
    update,
  );
  assert.deepEqual(sent, ["a", "b"]);
  assert.deepEqual(
    held.list.map((c) => c.id),
    ["a", "b"],
  );
  // One being applied is not dropped.
  const applying = three().map((c) =>
    c.id === "a" ? { ...c, state: "applying" as const } : c,
  );
  assert.equal(discard(applying, "a").length, 3);
  // The applied ones leave once seen.
  assert.deepEqual(
    clearApplied(
      held.list.map((c, i) => ({
        ...c,
        state: i === 0 ? "applied" : "failed",
      })),
    ).map((c) => c.id),
    ["b"],
  );
});

test("a fixed change waits again in its place", () => {
  const failed = three().map((c) =>
    c.id === "a" ? { ...c, state: "failed" as const, reason: "conflict" } : c,
  );
  const list = replace(failed, "a", change("shop", { replicas: 4 }, 5));
  assert.deepEqual(
    list.map((c) => c.id),
    ["a", "b", "c"],
  );
  assert.equal(list[0].state, "pending");
  assert.equal(list[0].reason, undefined);
  assert.equal(list[0].generation, 5);
});

test("a change being applied when the page closed shows as failed when read back", () => {
  const list = restored(
    three().map((c) =>
      c.id === "b" ? { ...c, state: "applying" as const } : c,
    ),
  );
  assert.deepEqual(
    list.map((c) => c.state),
    ["pending", "failed", "pending"],
  );
  assert.match(list[1].reason ?? "", /closed while it was being applied/);
});

test("an instance's earlier changes are those before, to it, not applied", () => {
  const list = three().map((c) =>
    c.id === "a" ? { ...c, state: "applied" as const } : c,
  );
  const shop = {
    namespace: "shop",
    crd: "webapps.templates.appbahn.cloud",
    name: "shop",
  };
  assert.deepEqual(
    earlier(list, shop).map((c) => c.id),
    ["c"],
  );
  assert.deepEqual(
    earlier(three(), shop, "c").map((c) => c.id),
    ["a"],
  );
  assert.deepEqual(
    earlier(three(), shop).map((c) => c.id),
    ["a", "c"],
  );
});

test("a merge patch merges objects, removes nulls and replaces the rest", () => {
  assert.deepEqual(
    merged(
      { replicas: 1, env: { A: "1", B: "2" }, ports: [1, 2], note: "x" },
      {
        replicas: 3,
        env: { B: null, C: "3" },
        ports: [3],
        note: null,
        size: "large",
      },
    ),
    { replicas: 3, env: { A: "1", C: "3" }, ports: [3], size: "large" },
  );
  assert.deepEqual(merged(undefined, { a: { b: 1 } }), { a: { b: 1 } });
});
