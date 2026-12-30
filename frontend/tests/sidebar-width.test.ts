// The sidebar's width, kept in this browser, and a browser whose storage
// is blocked. Run with `node --test frontend/tests/`.
import assert from "node:assert/strict";
import { afterEach, test } from "node:test";
import { keepWidth, keptWidth } from "../src/lib/sidebar-width.ts";

afterEach(() => {
  delete (globalThis as { localStorage?: unknown }).localStorage;
});

test("a width kept is the width the sidebar opens at", () => {
  const kept = new Map<string, string>();
  (globalThis as { localStorage?: unknown }).localStorage = {
    getItem: (k: string) => kept.get(k) ?? null,
    setItem: (k: string, v: string) => kept.set(k, v),
  };
  assert.equal(keptWidth(560), 560);
  keepWidth(612.4);
  assert.equal(keptWidth(560), 612);
});

test("with storage blocked the sidebar opens at its first width", () => {
  const blocked = () => {
    throw new DOMException("The operation is insecure.", "SecurityError");
  };
  (globalThis as { localStorage?: unknown }).localStorage = {
    getItem: blocked,
    setItem: blocked,
  };
  assert.equal(keptWidth(560), 560);
  assert.doesNotThrow(() => keepWidth(600));
  // A browser that blocks even naming its storage.
  Object.defineProperty(globalThis, "localStorage", {
    configurable: true,
    get: blocked,
  });
  assert.equal(keptWidth(560), 560);
  assert.doesNotThrow(() => keepWidth(600));
});
