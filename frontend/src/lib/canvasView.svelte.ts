// How the canvas shows its map: at 100% in its scroll box, or, in the
// overview, all of it at once, scaled to fit. The page's toolbar, the
// command palette and the nodes reach the canvas through this.

/** Whether a canvas shows, and its overview; the node in its move mode,
 * if any; and what Undo would put back, when there is a step to undo. */
export const canvasView: {
  shown: boolean;
  overview: boolean;
  moving: string | undefined;
  undo: string | undefined;
} = $state({
  shown: false,
  overview: false,
  moving: undefined,
  undo: undefined,
});

/** What the canvas does when asked; the canvas sets these. */
export const canvasActions: {
  /** Leaves the overview, scrolls the node `id` into the middle of the
   * view and gives its link the focus. */
  show?: (id: string) => void;
  /** Asks to lay every node out again, and does once the person
   * confirms. */
  tidy?: () => void;
  /** Puts back the last move made on the page. */
  undo?: () => void;
  /** Set while the canvas gives a node's link the focus itself: the node
   * then leaves where it shows to the canvas. */
  quiet?: boolean;
} = {};
