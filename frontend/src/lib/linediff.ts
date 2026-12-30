// A line-by-line diff of two texts, as `diff -u` reads: the lines both
// share, those only the first has and those only the second has, in
// order. Plain functions, so their tests run in Node.
//
// It is Myers' diff, which takes time in proportion to the lines times
// how many differ and memory in proportion to the lines alone: the common
// head and tail are set aside first, then each part is split at the
// middle of its shortest edit path, found from both ends at once. Texts
// so different that the search would cost more than `BUDGET` steps get no
// diff at all, so reading a large object never holds up the page.

/** One line of a diff: in both texts, only the first, or only the
 * second. */
export type DiffLine = { kind: "same" | "gone" | "added"; text: string };

/** How many steps the search may take, about the lines of both texts
 * times the lines that differ: a few tens of milliseconds. */
const BUDGET = 20_000_000;

/** The lines of `before` and `after`, the longest run they share kept as
 * it is, and the rest marked as gone from `before` or added in `after`;
 * none when they differ too much to compare within `budget`. */
export function lineDiff(
  before: string,
  after: string,
  budget: number = BUDGET,
): DiffLine[] | undefined {
  const gone = before === "" ? [] : before.split("\n");
  const lines = [...gone, ...(after === "" ? [] : after.split("\n"))];
  // Each line as a number, the same for equal lines, so comparing two is
  // cheap.
  const ids = new Map<string, number>();
  const all = Int32Array.from(lines, (l) => {
    let id = ids.get(l);
    if (id === undefined) ids.set(l, (id = ids.size));
    return id;
  });
  const n = gone.length;
  const a = all.subarray(0, n);
  const b = all.subarray(n);
  const out: DiffLine[] = [];
  const emit = (kind: DiffLine["kind"], from: number, to: number) => {
    for (let i = from; i < to; i++) out.push({ kind, text: lines[i] });
  };
  // At most this many rounds of the first search: its rounds each cost
  // about as many steps as the lines of both, and the parts after it
  // together cost no more than it did.
  const rounds = Math.max(1, Math.floor(budget / (a.length + b.length + 1)));
  return diff(a, 0, a.length, b, 0, b.length, rounds, emit, n)
    ? out
    : undefined;
}

/** Diffs `a[aLo..aHi]` with `b[bLo..bHi]`, `n` the length of `a`, so that
 * `b`'s lines are numbered after `a`'s; false when the first search takes
 * more than `rounds` rounds. */
function diff(
  a: Int32Array,
  aLo: number,
  aHi: number,
  b: Int32Array,
  bLo: number,
  bHi: number,
  rounds: number,
  emit: (kind: DiffLine["kind"], from: number, to: number) => void,
  n: number,
): boolean {
  // The common head and tail.
  let head = 0;
  while (
    aLo + head < aHi &&
    bLo + head < bHi &&
    a[aLo + head] === b[bLo + head]
  )
    head++;
  let tail = 0;
  while (
    aHi - tail > aLo + head &&
    bHi - tail > bLo + head &&
    a[aHi - tail - 1] === b[bHi - tail - 1]
  )
    tail++;
  emit("same", aLo, aLo + head);
  const x0 = aLo + head;
  const y0 = bLo + head;
  const x1 = aHi - tail;
  const y1 = bHi - tail;
  if (x0 === x1) {
    emit("added", n + y0, n + y1);
  } else if (y0 === y1) {
    emit("gone", x0, x1);
  } else {
    const at = middle(a, x0, x1, b, y0, y1, rounds);
    // Without a meeting point the parts share no line at all, unless the
    // search stopped early.
    if (!at && rounds < Math.ceil((x1 - x0 + y1 - y0) / 2)) return false;
    // A split that leaves the whole on one side cannot happen once the
    // head and tail are gone; if it did, both parts are kept whole.
    if (
      !at ||
      (at[0] === x0 && at[1] === y0) ||
      (at[0] === x1 && at[1] === y1)
    ) {
      emit("gone", x0, x1);
      emit("added", n + y0, n + y1);
    } else {
      diff(a, x0, at[0], b, y0, at[1], Infinity, emit, n);
      diff(a, at[0], x1, b, at[1], y1, Infinity, emit, n);
    }
  }
  emit("same", aHi - tail, aHi);
  return true;
}

/** A point on a shortest edit path from the start of `a[aLo..aHi]` and
 * `b[bLo..bHi]` to their end, about halfway along it, where the searches
 * from either end meet; none past `rounds` rounds, or when they share no
 * line. Both start and end lines differ. */
function middle(
  a: Int32Array,
  aLo: number,
  aHi: number,
  b: Int32Array,
  bLo: number,
  bHi: number,
  rounds: number,
): [number, number] | undefined {
  const w = aHi - aLo;
  const h = bHi - bLo;
  const most = Math.min(Math.ceil((w + h) / 2), rounds);
  const offset = most + 1;
  // For each diagonal, how far along `a` each search has come: the
  // forward from the start, the backward from the end.
  const forward = new Int32Array(2 * offset + 1).fill(-1);
  const backward = new Int32Array(2 * offset + 1).fill(-1);
  forward[offset + 1] = 0;
  backward[offset + 1] = 0;
  const delta = w - h;
  const odd = delta % 2 !== 0;
  // Diagonals that have run off the grid, on either side.
  let fStart = 0;
  let fEnd = 0;
  let bStart = 0;
  let bEnd = 0;
  for (let d = 0; d < most; d++) {
    for (let k = -d + fStart; k <= d - fEnd; k += 2) {
      const i = offset + k;
      let x =
        k === -d || (k !== d && forward[i - 1] < forward[i + 1])
          ? forward[i + 1]
          : forward[i - 1] + 1;
      let y = x - k;
      while (x < w && y < h && a[aLo + x] === b[bLo + y]) {
        x++;
        y++;
      }
      forward[i] = x;
      if (x > w) fEnd += 2;
      else if (y > h) fStart += 2;
      else if (odd) {
        const j = offset + delta - k;
        if (j >= 0 && j < backward.length && backward[j] !== -1) {
          if (x >= w - backward[j]) return [aLo + x, bLo + y];
        }
      }
    }
    for (let k = -d + bStart; k <= d - bEnd; k += 2) {
      const i = offset + k;
      let x =
        k === -d || (k !== d && backward[i - 1] < backward[i + 1])
          ? backward[i + 1]
          : backward[i - 1] + 1;
      let y = x - k;
      while (x < w && y < h && a[aHi - x - 1] === b[bHi - y - 1]) {
        x++;
        y++;
      }
      backward[i] = x;
      if (x > w) bEnd += 2;
      else if (y > h) bStart += 2;
      else if (!odd) {
        const j = offset + delta - k;
        if (j >= 0 && j < forward.length && forward[j] !== -1) {
          const fx = forward[j];
          const fy = fx - (j - offset);
          if (fx >= w - x) return [aLo + fx, bLo + fy];
        }
      }
    }
  }
  return undefined;
}
