// Where the canvas's nodes stand: saved and shown positions over the
// automatic layout, a new node at the nearest free cell of its column, the
// grid, the layout compacted to (0,0), the guides and the steps back, and
// the person's own moves over what is saved until someone saves another.
// Run with `node --test frontend/tests/`.
import assert from "node:assert/strict";
import { test } from "node:test";
import {
  compact,
  displaced,
  guides,
  moved,
  place,
  remember,
  settled,
  snap,
  spot,
  stepOf,
  withMoves,
} from "../src/lib/placement.ts";

const box = { width: 96, height: 48, gap: 16 };

test("with nothing fixed, every node stands where the layout puts it, on the grid", () => {
  const auto = { a: { x: 0, y: 0 }, b: { x: 200, y: 3 }, c: { x: 205, y: 70 } };
  assert.deepEqual(place(["a", "b", "c"], auto, {}, box), {
    a: { x: 0, y: 0 },
    b: { x: 208, y: 0 },
    c: { x: 208, y: 64 },
  });
});

test("a fixed node stands where it is, even off the grid", () => {
  const auto = { a: { x: 0, y: 0 }, b: { x: 200, y: 0 } };
  const at = place(["a", "b"], auto, { b: { x: -401, y: 903 } }, box);
  assert.deepEqual(at, { a: { x: 0, y: 0 }, b: { x: -401, y: 903 } });
});

test("existing nodes stay put and only a new node is placed, in its column at the nearest free cell", () => {
  // The automatic layout would now move `a` and `b`; where they showed
  // before holds, saved or not.
  const shown = { a: { x: 0, y: 0 }, b: { x: 160, y: 64 } };
  const auto = {
    a: { x: 0, y: 128 },
    b: { x: 160, y: 0 },
    c: { x: 160, y: 80 },
  };
  const at = place(["a", "b", "c"], auto, {}, box, shown);
  assert.deepEqual(at.a, shown.a);
  assert.deepEqual(at.b, shown.b);
  // `c` stays in its column, at the nearest cell clear of `b`, which
  // stands from 64 to 112 with 16 clear around it: below it, at 128.
  assert.equal(at.c.x, 160);
  assert.deepEqual(at.c, { x: 160, y: 128 });
  const ids = Object.keys(at);
  for (const i of ids) {
    for (const j of ids) {
      if (i >= j) continue;
      const [p, q] = [at[i], at[j]];
      const apart =
        p.x + box.width + box.gap <= q.x ||
        q.x + box.width + box.gap <= p.x ||
        p.y + box.height + box.gap <= q.y ||
        q.y + box.height + box.gap <= p.y;
      assert.ok(apart, `${i} and ${j} are not clear of each other`);
    }
  }
});

test("a node kept where it showed makes room for a saved one there", () => {
  // `b` showed where someone now saved `a`: `b` takes the nearest free
  // cell from where it was, above, four steps away, nearer than below at
  // 80; `c` stays where it showed.
  const kept = { b: { x: 0, y: 0 }, c: { x: 400, y: 0 } };
  const at = place(["a", "b", "c"], {}, { a: { x: 8, y: 8 } }, box, kept);
  assert.deepEqual(at.a, { x: 8, y: 8 });
  assert.deepEqual(at.b, { x: 0, y: -64 });
  assert.deepEqual(at.c, { x: 400, y: 0 });
});

test("a new node goes up when the nearest free cell is above", () => {
  // Wanted at 80, beside `a` at 96: 32 is free above it, 160 below.
  const at = place(
    ["a", "c"],
    { c: { x: 0, y: 80 } },
    { a: { x: 0, y: 96 } },
    box,
  );
  assert.deepEqual(at.c, { x: 0, y: 32 });
});

test("a saved position of a node not on the canvas is ignored", () => {
  const auto = { a: { x: 0, y: 0 } };
  const at = place(["a"], auto, { gone: { x: 0, y: 0 } }, box);
  assert.deepEqual(at, { a: { x: 0, y: 0 } });
});

test("a position snaps to the nearest point of the 16-pixel grid", () => {
  assert.deepEqual(snap({ x: 7, y: 8 }), { x: 0, y: 16 });
  assert.deepEqual(snap({ x: 23.9, y: -7 }), { x: 16, y: 0 });
  assert.deepEqual(snap({ x: -9, y: -24.1 }), { x: -16, y: -32 });
  assert.deepEqual(snap({ x: 10, y: 9 }, 4), { x: 12, y: 8 });
});

test("a layout compacted starts at (0,0) and keeps where each node stands from the others", () => {
  const { at, by } = compact({
    a: { x: 96, y: 160 },
    b: { x: 400, y: 48 },
    c: { x: -32, y: 304 },
  });
  assert.deepEqual(by, { x: 32, y: -48 });
  assert.deepEqual(at, {
    a: { x: 128, y: 112 },
    b: { x: 432, y: 0 },
    c: { x: 0, y: 256 },
  });
  const same = { a: { x: 0, y: 16 }, b: { x: 32, y: 0 } };
  assert.equal(compact(same).at, same, "already compact: the same");
  assert.deepEqual(compact({}).by, { x: 0, y: 0 });
});

test("guides show where a node's edges or centre line up with another's", () => {
  const moving = { x: 100, y: 200, width: 100, height: 50 };
  const lined = [
    // Its left edge is the moving node's: one guide down at 100.
    { x: 100, y: 0, width: 100, height: 50 },
    // Its middle is the moving node's: one guide across at 225.
    { x: 400, y: 200, width: 100, height: 50 },
    // Nothing lines up.
    { x: 333, y: 333, width: 100, height: 50 },
  ];
  const g = guides(moving, lined);
  // Same sizes line up all three lines at once.
  assert.deepEqual(
    g.filter((x) => x.axis === "x").map((x) => x.at),
    [100, 150, 200],
  );
  assert.deepEqual(
    g.filter((x) => x.axis === "y").map((x) => x.at),
    [200, 225, 250],
  );
  const down = g.find((x) => x.axis === "x" && x.at === 100);
  assert.deepEqual(down, { axis: "x", at: 100, from: 0, to: 250 });
  const across = g.find((x) => x.axis === "y" && x.at === 225);
  assert.deepEqual(across, { axis: "y", at: 225, from: 100, to: 500 });
  // A right edge on another's left edge lines up too.
  assert.deepEqual(
    guides(moving, [{ x: 200, y: 600, width: 100, height: 50 }]).map(
      (x) => x.at,
    ),
    [200],
  );
  assert.deepEqual(guides(moving, []), []);
});

test("the steps back keep the last ones, and none that moved nothing", () => {
  let h = remember([], { label: "Move a", before: { a: { x: 0, y: 0 } } });
  h = remember(h, { label: "nothing", before: {} });
  assert.deepEqual(
    h.map((s) => s.label),
    ["Move a"],
  );
  for (let i = 0; i < 5; i++) {
    h = remember(h, { label: `Move ${i}`, before: { b: { x: i, y: 0 } } }, 3);
  }
  assert.deepEqual(
    h.map((s) => s.label),
    ["Move 2", "Move 3", "Move 4"],
  );
  // The last step is undone first: where its nodes stood before it.
  assert.deepEqual(h.at(-1)?.before, { b: { x: 4, y: 0 } });
});

test("a move stands until someone else saves another position", () => {
  const saved = { a: { x: 0, y: 0 } };
  let moves = moved({}, saved, "a", { x: 40.4, y: 59.6 });
  assert.deepEqual(moves.a.at, { x: 40, y: 60 });
  // Before the save shows, and once it does, the move stands.
  assert.deepEqual(withMoves(saved, moves).a, { x: 40, y: 60 });
  assert.deepEqual(withMoves({ a: { x: 40, y: 60 } }, moves).a, {
    x: 40,
    y: 60,
  });
  // A second move before the first save shows: neither saved position
  // seen sends the node back.
  moves = moved(moves, saved, "a", { x: 80, y: 60 });
  assert.deepEqual(withMoves({ a: { x: 40, y: 60 } }, moves).a, {
    x: 80,
    y: 60,
  });
  // Someone else's later save wins.
  assert.deepEqual(withMoves({ a: { x: 500, y: 0 } }, moves).a, {
    x: 500,
    y: 0,
  });
  // A node never saved, moved in this view only, stays put.
  const mine = moved({}, {}, "b", { x: 1, y: 2 });
  assert.deepEqual(withMoves({}, mine).b, { x: 1, y: 2 });
  assert.equal(spot(undefined), "");
});

test("once a move's save shows, a later move back to where it stood wins", () => {
  // Alice moves `a` from (0,0) to (40,60).
  const before = { a: { x: 0, y: 0 } };
  let moves = moved({}, before, "a", { x: 40, y: 60 });
  // Her save shows: her move is done.
  const hers = { a: { x: 40, y: 60 } };
  moves = settled(moves, hers);
  assert.deepEqual(moves, {});
  // Bob moves it back to (0,0): her canvas shows his move.
  assert.deepEqual(withMoves(before, settled(moves, before)).a, {
    x: 0,
    y: 0,
  });
});

test("a move waits for its save, and someone else's later save ends it", () => {
  const saved = { a: { x: 0, y: 0 } };
  const moves = moved({}, saved, "a", { x: 40, y: 60 });
  // Nothing new saved yet: the move waits, the same object.
  assert.equal(settled(moves, saved), moves);
  // Bob saves another position before Alice's save shows: his stands,
  // and so does any position saved after it, (0,0) included.
  const left = settled(moves, { a: { x: 500, y: 0 } });
  assert.deepEqual(left, {});
  assert.deepEqual(withMoves(saved, left).a, { x: 0, y: 0 });
  // Two moves before the first save shows: the first save does not end
  // the second move, the second does.
  let two = moved({}, saved, "a", { x: 40, y: 60 });
  two = moved(two, saved, "a", { x: 80, y: 60 });
  const first = { a: { x: 40, y: 60 } };
  two = settled(two, first);
  assert.deepEqual(withMoves(first, two).a, { x: 80, y: 60 });
  assert.deepEqual(settled(two, { a: { x: 80, y: 60 } }), {});
});

// The canvas's own nodes: 248 × 80, 32 pixels apart.
const node = { width: 248, height: 80, gap: 32 };
// `c` keeps the layout's top left where it is, so compacting it moves
// nothing.
const order = ["a", "b", "c"];
const start = { a: { x: 0, y: 0 }, b: { x: 0, y: 112 }, c: { x: 400, y: 0 } };

test("a step of the move mode pushes a node aside, and Escape puts both back", () => {
  // `a` a cell down leaves no room for `b`, unsaved: it moves aside.
  const during = place(order, {}, { a: { x: 0, y: 16 } }, node, start);
  assert.deepEqual(during, {
    a: { x: 0, y: 16 },
    b: { x: 0, y: 128 },
    c: { x: 400, y: 0 },
  });
  // Escape: every node the mode moved, kept where it stood, `a`'s move
  // gone.
  const pushed = displaced(start, during);
  assert.deepEqual(pushed, { a: { x: 0, y: 0 }, b: { x: 0, y: 112 } });
  assert.deepEqual(place(order, {}, {}, node, { ...during, ...pushed }), start);
});

test("a move put down is one step, which puts back every node it pushed aside", () => {
  const during = place(order, {}, { a: { x: 0, y: 16 } }, node, start);
  const pushed = displaced(start, during);
  // Enter: saved where they stand, with where both stood before.
  const put = stepOf(order, {}, {}, during, { a: during.a }, node, pushed);
  assert.deepEqual(put.at, during);
  assert.deepEqual(put.before, pushed);
  // Undo, with both saved where they were put.
  const back = stepOf(order, {}, put.at, put.at, put.before, node);
  assert.deepEqual(back.at, start);
});

test("a node dragged next to another pushes it aside in the same step", () => {
  const drop = stepOf(order, {}, {}, start, { a: { x: 0, y: 16 } }, node);
  assert.deepEqual(drop.at.b, { x: 0, y: 128 });
  assert.deepEqual(drop.before, { a: { x: 0, y: 0 }, b: { x: 0, y: 112 } });
  const back = stepOf(order, {}, drop.at, drop.at, drop.before, node);
  assert.deepEqual(back.at, start);
});
