// The width of the project page's sidebar, which this browser keeps. A
// browser that keeps nothing, whose storage its policy blocks, still opens
// the sidebar, at its first width, and resizes it for the page's life.

/** Where this browser keeps the width. */
const KEY = "appbahn-sidebar-width";

/** The width kept, or `start` when there is none or it cannot be read. */
export function keptWidth(start: number): number {
  try {
    const kept = Number(localStorage.getItem(KEY));
    return Number.isFinite(kept) && kept > 0 ? kept : start;
  } catch {
    return start;
  }
}

/** Keeps `width` for the next visit, if this browser keeps anything. */
export function keepWidth(width: number): void {
  try {
    localStorage.setItem(KEY, String(Math.round(width)));
  } catch {
    // Storage may be unavailable; the width still holds for this page.
  }
}
