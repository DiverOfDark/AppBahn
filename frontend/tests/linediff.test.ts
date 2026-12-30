// The line diff of what AppBahn applied and the live object. Run with
// `node --test frontend/tests/`.
import assert from "node:assert/strict";
import { test } from "node:test";
import { lineDiff } from "../src/lib/linediff.ts";

const marks = (before: string, after: string) =>
  lineDiff(before, after).map(
    (l) => `${{ same: " ", gone: "-", added: "+" }[l.kind]}${l.text}`,
  );

test("lines both texts share stay, the others are marked", () => {
  assert.deepEqual(
    marks(
      "kind: A\nspec:\n  replicas: 2",
      "kind: A\nspec:\n  paused: true\n  replicas: 3",
    ),
    [
      " kind: A",
      " spec:",
      "-  replicas: 2",
      "+  paused: true",
      "+  replicas: 3",
    ],
  );
});

test("empty texts have no lines", () => {
  assert.deepEqual(marks("", ""), []);
  assert.deepEqual(marks("", "a"), ["+a"]);
  assert.deepEqual(marks("a", ""), ["-a"]);
});

/** The length of the longest run of lines `a` and `b` share, the slow way. */
function common(a: string[], b: string[]): number {
  let row = new Array<number>(b.length + 1).fill(0);
  for (let i = a.length - 1; i >= 0; i--) {
    const next = new Array<number>(b.length + 1).fill(0);
    for (let j = b.length - 1; j >= 0; j--)
      next[j] = a[i] === b[j] ? row[j + 1] + 1 : Math.max(row[j], next[j + 1]);
    row = next;
  }
  return row[0];
}

test("the diff keeps a longest common run and both texts in order", () => {
  // A fixed seed, so a failure shows again.
  let seed = 7;
  const random = (n: number) => {
    seed = (seed * 1103515245 + 12345) % 2147483648;
    return seed % n;
  };
  for (let round = 0; round < 2000; round++) {
    const text = () =>
      Array.from({ length: random(12) }, () => "abcd"[random(4)]);
    const a = text();
    const b = text();
    const diff = lineDiff(a.join("\n"), b.join("\n"));
    assert.ok(diff, `${a} / ${b}`);
    const kept = (kind: string) =>
      diff
        .filter((l) => l.kind === "same" || l.kind === kind)
        .map((l) => l.text);
    // An empty text joins to "", which has no lines.
    assert.deepEqual(kept("gone"), a.join("\n") === "" ? [] : a, `${a} / ${b}`);
    assert.deepEqual(
      kept("added"),
      b.join("\n") === "" ? [] : b,
      `${a} / ${b}`,
    );
    assert.equal(
      diff.filter((l) => l.kind === "same").length,
      common(a.join("\n") === "" ? [] : a, b.join("\n") === "" ? [] : b),
      `${a} / ${b}`,
    );
  }
});

/** A manifest of `n` lines, its fields numbered. */
const manifest = (n: number, mark = "") =>
  Array.from({ length: n }, (_, i) => `  field${i}: value${i}${mark}`);

test("two large manifests a few lines apart diff quickly in little memory", () => {
  const before = manifest(6000);
  const after = [...before];
  for (const at of [10, 1500, 3000, 4500, 5990]) after[at] += " changed";
  after.splice(2000, 0, "  inserted: true");
  // Its work is counted, not timed: it must finish within 16 rounds of
  // about as many steps as both texts have lines, a budget that cuts off
  // anything quadratic.
  const budget = 16 * (before.length + after.length + 1);
  const heap = process.memoryUsage().heapUsed;
  const diff = lineDiff(before.join("\n"), after.join("\n"), budget);
  const grew = process.memoryUsage().heapUsed - heap;
  assert.ok(diff, "it diffs within 16 rounds");
  assert.equal(diff.filter((l) => l.kind === "gone").length, 5);
  assert.equal(diff.filter((l) => l.kind === "added").length, 6);
  assert.ok(grew < 32 * 2 ** 20, `took ${Math.round(grew / 2 ** 20)} MB`);
});

test("what AppBahn applied, a few lines of a large live object, diffs", () => {
  const live = manifest(3000);
  const applied = live.filter((_, i) => i % 30 === 0);
  const diff = lineDiff(applied.join("\n"), live.join("\n"));
  assert.ok(diff);
  assert.equal(diff.filter((l) => l.kind === "added").length, 2900);
  assert.equal(diff.filter((l) => l.kind === "gone").length, 0);
});

test("texts too different to compare within the budget get no diff", () => {
  // Giving up costs no more than the budget, by construction: the search
  // stops after its rounds.
  assert.equal(
    lineDiff(manifest(6000).join("\n"), manifest(6000, "x").join("\n")),
    undefined,
  );
  // The same pair, small enough to fit the budget, compares.
  const small = lineDiff(manifest(20).join("\n"), manifest(20, "x").join("\n"));
  assert.equal(small?.length, 40);
  assert.equal(lineDiff("a\nb\nc", "x\ny\nz", 3), undefined);
});
