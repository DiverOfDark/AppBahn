// The canvas's map: its bounds, the room scrolled around it, where the
// dot grid's dots stand, the overview's scale, and the badges at the view's edge for
// the nodes outside it. Run with `node --test frontend/tests/`.
import assert from "node:assert/strict";
import { test } from "node:test";
import {
  bounds,
  edgeBadges,
  fit,
  gridShift,
  nextOf,
  overflows,
  scrolled,
} from "../src/lib/extent.ts";

const node = (x: number, y: number) => ({ x, y, width: 248, height: 80 });

test("the bounds hold every node, and none without nodes", () => {
  assert.equal(bounds([]), undefined);
  assert.deepEqual(bounds([node(100, 50), node(-40, 300)]), {
    x: -40,
    y: 50,
    width: 388,
    height: 330,
  });
});

test("the view scrolls over the bounds with the margin, at least its own size", () => {
  const map = bounds([node(0, 0), node(2000, 1000)]);
  assert.deepEqual(scrolled(map, { width: 1280, height: 600 }), {
    origin: { x: -64, y: -64 },
    width: 2248 + 128,
    height: 1080 + 128,
  });
  // A small map sits at the top left of a view it does not fill.
  const small = bounds([node(300, 200)]);
  assert.deepEqual(scrolled(small, { width: 1280, height: 600 }), {
    origin: { x: 236, y: 136 },
    width: 1280,
    height: 600,
  });
  assert.equal(overflows(small, { width: 1280, height: 600 }), false);
  assert.equal(overflows(map, { width: 1280, height: 600 }), true);
  assert.equal(overflows(undefined, { width: 10, height: 10 }), false);
});

test("the grid's dots stand on the map's whole steps wherever its box starts", () => {
  // A box that starts on a step starts with a dot.
  for (const origin of [0, 16, -64, 320]) assert.equal(gridShift(origin), 0);
  // One that starts 10 past a step has its first dot 6 further on, and
  // one that starts 10 before a step, 10 further on.
  assert.equal(gridShift(10), 6);
  assert.equal(gridShift(-70), 6);
  assert.equal(gridShift(-10), 10);
  assert.equal(gridShift(54), 10);
});

test("the overview fits the whole map, never above 100%", () => {
  const map = bounds([node(0, 0), node(2000, 1000)]);
  assert.ok(map);
  const view = { width: 1000, height: 600 };
  const v = fit(map, view);
  assert.ok(v.zoom < 1);
  // Every corner of the map is inside the view.
  for (const [x, y] of [
    [map.x, map.y],
    [map.x + map.width, map.y + map.height],
  ]) {
    const sx = x * v.zoom + v.x;
    const sy = y * v.zoom + v.y;
    assert.ok(sx >= 0 && sx <= view.width, `x ${sx}`);
    assert.ok(sy >= 0 && sy <= view.height, `y ${sy}`);
  }
  // A small map stays at 100%, centred across, at the top.
  const small = bounds([node(100, 100)]);
  const s = fit(small, view);
  assert.equal(s.zoom, 1);
  assert.equal(s.x + 100, (1000 - 248) / 2);
  assert.equal(s.y + 100, 32);
});

const size = { across: 160, down: 32, gap: 8, inset: 8 };
const view = { x: 1000, y: 500, width: 800, height: 400 };

test("a node inside the view, or partly in it, has no badge", () => {
  assert.deepEqual(
    edgeBadges(
      [
        { id: "in", rect: node(1100, 600) },
        { id: "partly", rect: node(1700, 600) },
      ],
      view,
      size,
    ),
    [],
  );
});

test("a node outside the view has a badge at the edge it lies beyond", () => {
  const badges = edgeBadges(
    [
      { id: "right", rect: node(2400, 600) },
      { id: "left", rect: node(0, 700) },
      { id: "below", rect: node(1200, 1500) },
      { id: "above", rect: node(1300, 0) },
    ],
    view,
    size,
  );
  assert.deepEqual(badges, [
    { id: "above", side: "top", at: 1300 + 124 - 1000 },
    { id: "right", side: "right", at: 600 + 40 - 500 },
    { id: "below", side: "bottom", at: 1200 + 124 - 1000 },
    { id: "left", side: "left", at: 700 + 40 - 500 },
  ]);
});

test("beyond a corner, the badge goes to the edge the node is further past", () => {
  const [far] = edgeBadges([{ id: "far", rect: node(4000, 1000) }], view, size);
  assert.equal(far.side, "right");
  // Kept inside the edge, clear of its corner.
  assert.equal(far.at, 400 - 16 - 8);
  const [low] = edgeBadges([{ id: "low", rect: node(1900, 3000) }], view, size);
  assert.equal(low.side, "bottom");
  assert.equal(low.at, 800 - 80 - 8);
});

test("badges at one edge keep clear of each other", () => {
  const badges = edgeBadges(
    [
      { id: "a", rect: node(2400, 520) },
      { id: "b", rect: node(2400, 530) },
      { id: "c", rect: node(2400, 540) },
    ],
    view,
    size,
  );
  assert.deepEqual(
    badges.map((b) => b.id),
    ["a", "b", "c"],
  );
  for (let i = 1; i < badges.length; i++) {
    assert.ok(badges[i].at - badges[i - 1].at >= 40);
  }
  assert.ok(badges[0].at >= 24);
});

test("an edge with more badges than fit keeps each in view, the last for the rest", () => {
  // A phone-wide view with three nodes below it: one badge fits.
  const phone = { x: 0, y: 0, width: 390, height: 600 };
  const wide = { across: 192, down: 32, gap: 8, inset: 8 };
  const badges = edgeBadges(
    [
      { id: "a", rect: node(0, 900) },
      { id: "b", rect: node(100, 900) },
      { id: "c", rect: node(200, 900) },
    ],
    phone,
    wide,
  );
  assert.deepEqual(
    badges.map((b) => [b.id, b.more]),
    [["more:bottom", ["a", "b", "c"]]],
  );
  for (const b of badges) {
    assert.ok(b.at - wide.across / 2 >= wide.inset);
    assert.ok(b.at + wide.across / 2 <= phone.width - wide.inset);
  }
  // Two fit across 800: the first keeps its own, the second stands for the rest.
  const two = edgeBadges(
    [
      { id: "a", rect: node(1000, 1200) },
      { id: "b", rect: node(1300, 1200) },
      { id: "c", rect: node(1600, 1200) },
      { id: "d", rect: node(1700, 1200) },
      { id: "e", rect: node(1750, 1200) },
    ],
    view,
    size,
  );
  assert.deepEqual(
    two.map((b) => b.id),
    ["a", "b", "c", "more:bottom"],
  );
  assert.deepEqual(two[3].more, ["d", "e"]);
  for (const b of two) {
    assert.ok(b.at - size.across / 2 >= size.inset);
    assert.ok(b.at + size.across / 2 <= view.width - size.inset);
  }
});

test("the next one wraps around after the last", () => {
  assert.equal(nextOf([], undefined), undefined);
  assert.equal(nextOf(["a", "b"], undefined), "a");
  assert.equal(nextOf(["a", "b"], "a"), "b");
  assert.equal(nextOf(["a", "b"], "b"), "a");
  assert.equal(nextOf(["a", "b"], "gone"), "a");
});
