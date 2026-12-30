// The canvas's edges as track: which side of what fills a slot its line
// enters by, and what a node uses and what uses it, in words.
// Run with `node --test frontend/tests/`.
import assert from "node:assert/strict";
import { test } from "node:test";
import type { GraphEdge } from "../src/lib/api";
import type { Rect } from "../src/lib/extent.ts";
import { entryPoint, entrySide, LEAD, relations } from "../src/lib/track.ts";

const size = { width: 248, height: 80 };
const at = (x: number, y: number): Rect => ({ x, y, ...size });
/** The source node at (0, 0), its handle's end 64 pixels right of it. */
const source = at(0, 0);
const from = { x: 248 + 64, y: 40 };

test("a node wholly right of the handle takes the line on its left", () => {
  assert.equal(entrySide(source, from, at(400, 0)), "left");
  assert.equal(entrySide(source, from, at(400, 320)), "left");
  assert.equal(entrySide(source, from, at(400, -320)), "left");
  // Just room for the line to leave the handle and turn into it.
  assert.equal(entrySide(source, from, at(from.x + 2 * LEAD, 0)), "left");
});

test("a node too near the handle to turn into from the left is entered from above or below", () => {
  assert.equal(entrySide(source, from, at(from.x + 2 * LEAD - 1, 160)), "top");
  assert.equal(entrySide(source, from, at(from.x, -160)), "bottom");
});

test("a node below the source, left of the handle, takes the line on its top", () => {
  assert.equal(entrySide(source, from, at(0, 128)), "top");
  assert.equal(entrySide(source, from, at(-400, 96)), "top");
  // Its top on the source's bottom edge is below it.
  assert.equal(entrySide(source, from, at(-400, 80)), "top");
});

test("a node above the source, left of the handle, takes the line on its bottom", () => {
  assert.equal(entrySide(source, from, at(0, -128)), "bottom");
  assert.equal(entrySide(source, from, at(-400, -80)), "bottom");
});

test("a node beside the source on its left takes the line on the side away from the source", () => {
  // Level with it, or higher: the line runs above both.
  assert.equal(entrySide(source, from, at(-400, 0)), "top");
  assert.equal(entrySide(source, from, at(-400, -32)), "top");
  // Lower: below both.
  assert.equal(entrySide(source, from, at(-400, 32)), "bottom");
});

test("the line ends in the middle of the side it enters by", () => {
  const t = at(400, 160);
  assert.deepEqual(entryPoint(t, "left"), { x: 400, y: 200 });
  assert.deepEqual(entryPoint(t, "top"), { x: 524, y: 160 });
  assert.deepEqual(entryPoint(t, "bottom"), { x: 524, y: 240 });
});

test("a line that enters from above or below runs clear of the source", () => {
  // A line into the top runs at the target's top less a lead; into the
  // bottom, at its bottom plus one. Either is outside the source's height
  // whenever the side is picked so.
  for (const y of [-400, -128, -32, 0, 32, 96, 128, 400]) {
    const t = at(-400, y);
    const side = entrySide(source, from, t);
    const run = side === "top" ? t.y - LEAD : t.y + t.height + LEAD;
    const clear = run <= source.y || run >= source.y + source.height;
    assert.ok(clear, `a node at y ${y}: the line at ${run} crosses the source`);
  }
});

const edge = (
  source: string,
  target: string,
  slot: string,
  entry?: string,
): GraphEdge => ({
  id: `${source}>${slot}/${entry ?? ""}`,
  source,
  target,
  slot,
  entry,
  ready: true,
});
const names = (id: string) => id.toUpperCase();

test("a node says what it uses, by slot, and what uses it", () => {
  const edges = [
    edge("shop", "orders-db", "db"),
    edge("shop", "ledger", "*", "ledger"),
    edge("admin", "shop", "api"),
    edge("admin", "orders-db", "db"),
  ];
  assert.equal(
    relations("shop", edges, (id) => id),
    "uses orders-db as db, ledger as ledger; used by admin",
  );
  assert.equal(relations("orders-db", edges, names), "used by SHOP, ADMIN");
  assert.equal(
    relations("admin", edges, (id) => id),
    "uses shop as api, orders-db as db",
  );
});

test("an entry of a slot that takes several is named with its slot", () => {
  assert.equal(
    relations("shop", [edge("shop", "orders", "topics", "orders")], (id) => id),
    "uses orders as topics orders",
  );
});

test("a node used twice by one other names it once; a node with no edge says nothing", () => {
  const edges = [edge("a", "b", "x"), edge("a", "b", "y")];
  assert.equal(
    relations("b", edges, (id) => id),
    "used by a",
  );
  assert.equal(
    relations("c", edges, (id) => id),
    "",
  );
});
