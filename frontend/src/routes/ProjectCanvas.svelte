<!--
  The project canvas: a namespace's resources as nodes, each filled slot an
  edge labelled with the slot, laid out from left to right by what uses
  what, apps first, on a 16-pixel grid. It follows the namespace live, and
  nothing moves when it does: a node stands where it was saved, or where
  it first showed, and only a node new to it is placed, in its column of
  the dependency graph at the nearest free cell. The person's pending
  changes show on it: a slot a change fills as a dashed edge, one it
  empties struck, and a tag on each node with changes waiting, each
  opening the review at its change.

  It fills the page below its toolbar, always at 100%: its map scrolls in
  a box of its own, by the wheel, a trackpad, the scrollbars, a finger, or
  the mouse dragging empty space; nothing zooms it. The box holds the map
  with room around it, anchored at its top left, so the scrollbars say how
  large it is; a dot grid fills the whole box, its dots on the steps nodes
  snap to; a minimap shows while the map is larger than the view; and
  each node that is not ready and outside the view has a badge at the
  view's edge that scrolls to it. The overview shows the whole map at once, scaled to fit, to look
  at only: a click on a node, or on a point of the map, goes back to 100%
  there. The command palette shows any node.

  Dragging a node, or the arrow keys in its move mode, moves it on the
  grid, with guides along what it lines up with: where it stands is saved
  at once, as the person, in the namespace's layout, which everyone's
  canvas follows, moved as a whole so it starts at (0,0). ⌘Z or Ctrl+Z, or
  the toolbar's Undo, puts back the last move; Tidy layout lays every node
  out again, once the person confirms. A person who may not save the
  layout moves nodes in this view alone, and the canvas says so, in a note
  over its bottom left corner, where it also says for a few seconds what
  it last did.

  The node selected, whose view the sidebar shows, unfolds to its right
  the tree of what its instance runs in Kubernetes, from its panel, in a
  box with the selected node's own Amber Ink edge that scrolls past
  twelve rows, and the nodes to its right slide over to make room while
  it shows: in this
  view only, never saved. A click on a row of the tree shows that object
  in the sidebar. A click on empty space of the map deselects the node.

  On a canvas with a slot the person may fill, a hint in the view's top
  right corner says how to wire one, until the person dismisses it, which
  this browser remembers.
-->
<script lang="ts">
  import { Button, IconButton, Status } from "@appbahn/design";
  import Cable from "@lucide/svelte/icons/cable";
  import X from "@lucide/svelte/icons/x";
  import ArrowDown from "@lucide/svelte/icons/arrow-down";
  import ArrowLeft from "@lucide/svelte/icons/arrow-left";
  import ArrowRight from "@lucide/svelte/icons/arrow-right";
  import ArrowUp from "@lucide/svelte/icons/arrow-up";
  import {
    ConnectionLineType,
    MarkerType,
    SvelteFlow,
    type EdgeTypes,
    type Node as FlowNode,
    type NodeTypes,
    type Viewport,
  } from "@xyflow/svelte";
  import "@xyflow/svelte/dist/style.css";
  import { tick, untrack } from "svelte";
  import CanvasEdge from "../components/CanvasEdge.svelte";
  import CanvasMinimap from "../components/CanvasMinimap.svelte";
  import CanvasNode from "../components/CanvasNode.svelte";
  import CanvasTree, { type TreeData } from "../components/CanvasTree.svelte";
  import WireDialog from "../components/WireDialog.svelte";
  import { saveLayout, type Instances, type Panel } from "../lib/api";
  import {
    autoLayout,
    BOX,
    instanceOf,
    layout,
    nodeMoves,
    nodeStatus,
    NODE_HEIGHT,
    NODE_WIDTH,
    type CanvasEdge as Edge,
    type CanvasNode as Node,
  } from "../lib/canvas";
  import { canvasActions, canvasView } from "../lib/canvasView.svelte";
  import {
    bounds,
    edgeBadges,
    fit,
    gridShift,
    GRID,
    MARGIN,
    overflows,
    scrolled,
    type Side,
  } from "../lib/extent";
  import { marks } from "../lib/marks";
  import { registerCommands } from "../lib/palette.svelte";
  import { pending, reviewChange } from "../lib/pending.svelte";
  import {
    displaced,
    guides,
    moved as move,
    remember,
    settled,
    snap,
    spot,
    stepOf,
    withMoves,
    type Move,
    type Step,
    type XY,
  } from "../lib/placement";
  import { navigate } from "../lib/router.svelte";
  import { selectOf, sidebarAddress } from "../lib/selection.svelte";
  import {
    objectRef,
    pushAside,
    slideBack,
    TREE,
    treeHeight,
    treeRows,
    type TreeRow,
  } from "../lib/tree";
  import { accepts, needsName, ports, relaid, reused } from "../lib/wire";
  import { addWiring, canvasEdit, openInstance } from "../lib/wiring.svelte";

  let {
    data,
    selected,
    panel,
    shown = "",
    onempty,
  }: {
    data: Instances;
    /** The id of the node selected, whose view the sidebar shows. */
    selected?: string;
    /** The panel of the instance selected, whose tree it unfolds. */
    panel?: Panel;
    /** The object of the tree the sidebar shows, as its address names
     * it. */
    shown?: string;
    /** A click on empty space of the map, which selects nothing. */
    onempty?: () => void;
  } = $props();

  const nodeTypes: NodeTypes = { resource: CanvasNode, tree: CanvasTree };

  /** How long the canvas shows what it last did, in milliseconds. */
  const SAID_FOR = 8000;

  /** Where this browser remembers that the person dismissed the hint. */
  const HINT = "appbahn.canvas.hint";
  /** Whether this browser remembers the hint dismissed; a browser whose
   * storage its policy blocks shows it again on each page. */
  function hintKept(): boolean {
    try {
      return localStorage.getItem(HINT) === "dismissed";
    } catch {
      return false;
    }
  }
  let hintDismissed = $state(hintKept());
  /** The hint shows on a canvas with a slot the person may fill. */
  const hinting = $derived(
    !hintDismissed &&
      !canvasView.overview &&
      data.canvas.nodes.some(
        (n) =>
          ports(n).length > 0 &&
          !!data.instances.find((i) => i.crd === n.crd && i.name === n.name)
            ?.edit?.allowed,
      ),
  );

  function dismissHint() {
    hintDismissed = true;
    try {
      localStorage.setItem(HINT, "dismissed");
    } catch {
      // Storage may be unavailable; the hint stays dismissed on this page.
    }
  }
  const edgeTypes: EdgeTypes = { slot: CanvasEdge };

  /** The tree of the node selected, on the map. */
  type Tree = FlowNode<TreeData, "tree">;

  let nodes: (Node | Tree)[] = $state.raw([]);
  /** The nodes of resources, without the tree. */
  const resources = $derived(
    nodes.filter((n): n is Node => n.type === "resource"),
  );
  let edges: Edge[] = $state.raw([]);

  /** The nodes the person moved in this view, in its namespace. */
  let moves: { of: string; by: Record<string, Move> } = $state({
    of: "",
    by: {},
  });
  const mine = $derived(moves.of === data.namespace ? moves.by : {});
  /** The node a pointer drags now: a new layout leaves it under the
   * pointer. */
  let held: string | undefined;
  /** Why where the person put nodes is not saved, when it is not. */
  let unsaved = $state("");

  // A move is done once the saved layout shows it, or someone else's
  // later one: from then on the saved layout stands for that node.
  $effect(() => {
    const positions = data.layout.positions;
    const by = untrack(() => mine);
    const waiting = settled(by, positions);
    if (waiting !== by) moves = { of: data.namespace, by: waiting };
  });

  /** The folds of the tree open now: they close with another node
   * selected. */
  let folds: string[] = $state([]);
  let foldsOf: string | undefined;
  $effect.pre(() => {
    const now = selected;
    untrack(() => {
      if (now !== foldsOf) folds = [];
      foldsOf = now;
    });
  });

  /** How far right each node stands of where the layout puts it, to make
   * room for the tree, in whole steps of the grid: in this view only,
   * never saved. */
  let shift: Record<string, number> = {};

  /** Where each node stood in this view, in its namespace, without the
   * room made for the tree: it stands there through every update, until
   * a saved position or the person moves it. */
  let stood: { of: string; at: Record<string, XY> } = { of: "", at: {} };
  /** Where the nodes stand now, without the room made for the tree. */
  let base: Record<string, XY> = {};

  /** The room between the selected node's slots and its tree. */
  const TREE_GAP = 32;

  $effect(() => {
    const laid = layout(
      data,
      withMoves(data.layout.positions, mine),
      marks(pending.list, data.canvas, data.namespace),
      stood.of === data.namespace ? stood.at : {},
    );
    base = Object.fromEntries(laid.nodes.map((n) => [n.id, n.position]));
    stood = { of: data.namespace, at: base };
    const previous = untrack(() => resources);
    const keep = held ? previous.find((n) => n.id === held) : undefined;
    // The tree of the node selected, of an instance of this namespace,
    // once its panel came.
    const owner = selected
      ? laid.nodes.find((n) => n.id === selected && n.data.instance)
      : undefined;
    const rows =
      owner && panel ? treeRows(panel.objects, new Set(folds)) : undefined;
    const room = (n: Node) =>
      (n.width ?? NODE_WIDTH) + (ports(n.data.node).length > 0 ? SLOT_ROOM : 0);
    const pushed =
      owner && rows && rows.length > 0
        ? pushAside(
            laid.nodes.map((n) => ({
              id: n.id,
              rect: {
                ...n.position,
                width: room(n),
                height: n.height ?? NODE_HEIGHT,
              },
            })),
            owner.id,
            { width: TREE.width, height: treeHeight(rows.length) },
            TREE_GAP,
          )
        : undefined;
    // In whole steps, so a node dragged there snaps to the grid.
    shift = Object.fromEntries(
      Object.entries(pushed?.shift ?? {}).map(([id, by]) => [
        id,
        Math.ceil(by / GRID) * GRID,
      ]),
    );
    const placed = laid.nodes.map((n) => ({
      ...n,
      position:
        keep && n.id === keep.id
          ? keep.position
          : { x: n.position.x + (shift[n.id] ?? 0), y: n.position.y },
      data: { ...n.data, selected: n.id === selected },
    }));
    // Each node keeps the size Svelte Flow measured, so its slots can be
    // dragged from right after an update too.
    const drawn: (Node | Tree)[] = relaid(previous, placed);
    if (owner && rows && pushed) {
      const tree: Tree = {
        id: `tree:${owner.id}`,
        type: "tree",
        position: { x: pushed.tree.x, y: pushed.tree.y },
        width: pushed.tree.width,
        height: pushed.tree.height,
        draggable: false,
        selectable: false,
        connectable: false,
        deletable: false,
        focusable: false,
        data: {
          rows,
          owner: owner.data.node.name,
          objects: panel?.objects.length ?? 0,
          lead:
            pushed.tree.x - (owner.position.x + (owner.width ?? NODE_WIDTH)),
          shown,
          onrow: treeRow,
        },
      };
      // Right after its node, so the rows come next in the Tab order.
      drawn.splice(drawn.findIndex((n) => n.id === owner.id) + 1, 0, tree);
    }
    // Each node and edge the update did not change stays the one drawn.
    nodes = reused(previous, drawn);
    edges = reused(
      untrack(() => edges),
      laid.edges,
    );
  });

  /** A row of the tree clicked: an object shows in the sidebar, and a
   * fold opens or closes. */
  function treeRow(row: TreeRow) {
    if (!selected) return;
    const select = selectOf(selected, data.namespace);
    if (row.type === "fold") {
      folds = folds.includes(row.key)
        ? folds.filter((k) => k !== row.key)
        : [...folds, row.key];
    } else {
      navigate(
        sidebarAddress(data.namespace, { select, object: objectRef(row.item) }),
      );
    }
  }

  // The nodes slide aside for the tree while a node is selected, and back
  // once it is not, unless motion is reduced; the node dragged moves with
  // the pointer. Nothing slides as the canvas first shows: a node moved
  // then stands where it is put at once.
  let settling = $state(false);
  const slidesBack = slideBack();
  $effect(() => {
    if (!slidesBack(!!selected)) return;
    settling = true;
    const timer = setTimeout(() => (settling = false), 400);
    return () => clearTimeout(timer);
  });
  const sliding = $derived(!!selected || settling);

  /** Puts the node `id` at `at` in this view. */
  function put(id: string, at: XY) {
    moves = {
      of: data.namespace,
      by: move(mine, data.layout.positions, id, at),
    };
  }

  /** The saves sent, one after the other: two in flight at once could
   * reach the API server in the other order, and an earlier position win
   * over the person's last. */
  let saving: Promise<void> = Promise.resolve();

  /** Saves the nodes `at` names where it puts them, when the person may,
   * once the saves before have gone. */
  function save(at: Record<string, XY>) {
    if (Object.keys(at).length === 0) return;
    const may = data.layout.save;
    if (!may.allowed) {
      unsaved = `Your layout is not saved: you may not ${may.permission}. The nodes stay where you put them in this view only.`;
      return;
    }
    const { namespace } = data;
    saving = saving
      .then(async () => {
        if (namespace !== data.namespace) return;
        const refusal = await saveLayout(namespace, at);
        if (namespace !== data.namespace) return;
        unsaved = refusal ? `Your layout is not saved: ${refusal.message}` : "";
      })
      .catch((e: unknown) => {
        // The next save goes all the same.
        unsaved = `Your layout is not saved: ${e instanceof Error ? e.message : String(e)}`;
      });
  }

  /** The steps back of this page, in its namespace: the last is undone
   * first. */
  let history: { of: string; steps: Step[] } = $state({ of: "", steps: [] });
  const steps = $derived(history.of === data.namespace ? history.steps : []);

  /**
   * Moves the nodes `to` names there, on the layout as it stands, and any
   * node they leave no room for aside; the layout then moves as a whole
   * so it starts at (0,0); and saves every node that then stands
   * elsewhere than its saved position. With `label`, the move is a step
   * back, which puts every node it moves back where `from` and the layout
   * had it.
   */
  function commit(
    to: Record<string, XY>,
    label?: string,
    from: Record<string, XY> = {},
  ) {
    const saved = data.layout.positions;
    const { at, before } = stepOf(
      data.canvas.nodes.map((n) => n.id),
      autoLayout(data),
      withMoves(saved, mine),
      base,
      to,
      BOX,
      from,
    );
    if (label) {
      history = {
        of: data.namespace,
        steps: remember(steps, { label, before }),
      };
    }
    const changed = new Set([...Object.keys(before), ...Object.keys(to)]);
    let next = mine;
    for (const id of changed) {
      if (at[id]) next = move(next, saved, id, at[id]);
    }
    moves = { of: data.namespace, by: next };
    // The nodes it moves, and any other not saved where it stands; the
    // saved layout this page has may not show its own last save yet.
    save(
      Object.fromEntries(
        Object.entries(at).filter(
          ([id, p]) => changed.has(id) || spot(p) !== spot(saved[id]),
        ),
      ),
    );
  }

  /** Puts back the last step of this page, saving as a move does. */
  function undo() {
    const step = steps.at(-1);
    if (!step) return;
    history = { of: data.namespace, steps: steps.slice(0, -1) };
    commit(step.before);
    said = `${step.label}: undone.`;
  }

  /** The node in its move mode, and when the mode started, where every
   * node stood and the person's move of that node: a step may push
   * others aside, and Escape puts them all back. */
  let moveStart:
    { id: string; at: Record<string, XY>; move: Move | undefined } | undefined;

  $effect(() => {
    nodeMoves.start = (id) => {
      const at = base[id];
      if (!at || canvasView.overview) return;
      moveStart = { id, at: { ...base }, move: mine[id] };
      canvasView.moving = id;
      said = `Moving ${nameOf(id)}: the arrow keys move it, Shift four times as far; Enter puts it down, Escape puts it back.`;
    };
    nodeMoves.nudge = (id, dx, dy) => {
      const at = base[id];
      if (canvasView.moving !== id || !at) return;
      put(id, snap({ x: at.x + dx, y: at.y + dy }));
    };
    nodeMoves.end = (id, back) => {
      if (canvasView.moving !== id) return;
      canvasView.moving = undefined;
      const start = moveStart?.id === id ? moveStart : undefined;
      moveStart = undefined;
      if (!start) return;
      const pushed = displaced(start.at, base);
      if (back) {
        // Every node the mode moved stands where it stood, the node in it
        // as the person had it then.
        stood = { of: data.namespace, at: { ...base, ...pushed } };
        const by = { ...mine };
        if (start.move) by[id] = start.move;
        else delete by[id];
        moves = { of: data.namespace, by };
        said = `${nameOf(id)} is back where it stood.`;
      } else {
        commit({ [id]: base[id] }, `Move ${nameOf(id)}`, pushed);
        said = `${nameOf(id)} put down.`;
      }
    };
    return () => {
      nodeMoves.start = undefined;
      nodeMoves.nudge = undefined;
      nodeMoves.end = undefined;
      canvasView.moving = undefined;
    };
  });

  /** ⌘Z or Ctrl+Z, outside fields and dialogs, puts back the last
   * move. */
  function undoKey(event: KeyboardEvent) {
    if (
      event.key.toLowerCase() !== "z" ||
      !(event.metaKey || event.ctrlKey) ||
      event.shiftKey ||
      event.altKey ||
      event.defaultPrevented ||
      canvasView.moving ||
      document.querySelector("dialog[open]")
    ) {
      return;
    }
    const target = event.target;
    if (
      target instanceof HTMLElement &&
      (target.isContentEditable ||
        ["INPUT", "TEXTAREA", "SELECT"].includes(target.tagName))
    ) {
      return;
    }
    if (steps.length === 0) return;
    event.preventDefault();
    undo();
  }

  // ---- Tidy layout: every node where the automatic layout puts it.

  let tidyDialog: HTMLDialogElement | undefined = $state();

  function tidy() {
    tidyDialog?.close();
    commit(autoLayout(data), "Tidy layout");
    said = "The layout is tidied: Undo puts every node back.";
  }

  // The toolbar's Undo says what it puts back, and asks this canvas to.
  $effect(() => {
    canvasView.undo = steps.at(-1)?.label;
  });
  $effect(() => {
    canvasView.shown = true;
    canvasActions.undo = undo;
    return () => {
      canvasView.shown = false;
      canvasView.undo = undefined;
      canvasActions.undo = undefined;
    };
  });

  $effect(() => {
    canvasActions.tidy = () => tidyDialog?.showModal();
    return () => {
      canvasActions.tidy = undefined;
    };
  });

  /** Where the node being dragged stands now, for its guides. */
  let dragged: { id: string; at: XY } | undefined = $state();

  /** The guides of the node dragged, or in its move mode: along each
   * edge or centre it lines up with another node's. */
  const lines = $derived.by(() => {
    const id = dragged?.id ?? canvasView.moving;
    if (!id || canvasView.overview) return [];
    const box = (x: number, y: number) => ({
      x,
      y,
      width: NODE_WIDTH,
      height: NODE_HEIGHT,
    });
    const own = resources.find((n) => n.id === id);
    const at = dragged?.id === id ? dragged.at : own?.position;
    if (!at) return [];
    return guides(
      box(at.x, at.y),
      resources
        .filter((n) => n.id !== id)
        .map((n) => box(n.position.x, n.position.y)),
    );
  });

  const graphNode = (id: string) => data.canvas.nodes.find((n) => n.id === id);
  const nameOf = (id: string) => graphNode(id)?.name ?? id;

  /** A click on an edge: a change that waits opens in the review; any
   * other edge opens its variables in the sidebar. */
  function openEdge(edge: Edge) {
    if (canvasView.overview || !edge.data) return;
    const change = edge.data.pending ?? edge.data.removed;
    if (change) reviewChange(change);
    else navigate(sidebarAddress(data.namespace, { edge: edge.data.edge.id }));
  }

  /** What the last drop did, for assistive technology and the eye. */
  let said = $state("");
  /** Why something last failed, which stays until the canvas says
   * something else. */
  let failure = $state("");
  // What it last did stays for a few seconds, then gives the map back its
  // corner; how to move a node stays for as long as the node is moved.
  $effect(() => {
    if (!said || said === failure || canvasView.moving) return;
    const timer = setTimeout(() => (said = ""), SAID_FOR);
    return () => clearTimeout(timer);
  });

  /** A slot dropped on a node: the change that fills it, or the dialog
   * that asks the entry's name first. */
  async function dropped(source: string, slot: string, target: string) {
    const from = graphNode(source);
    const to = graphNode(target);
    if (!from || !to || !accepts(from, slot, to)) return;
    if (needsName(from, slot)) {
      canvasEdit.wire = { from, slot, to };
      return;
    }
    const template = data.instances.find(
      (i) => i.crd === from.crd && i.name === from.name,
    )?.template;
    if (!template) return;
    try {
      const o = await openInstance(from, data.namespace, template);
      said = addWiring(o, slot, to)
        ? `${from.name}'s ${slot} waits to use ${to.name}: review it in the pending changes.`
        : `${from.name}'s ${slot} already uses ${to.name}.`;
    } catch (e) {
      failure = e instanceof Error ? e.message : String(e);
      said = failure;
    }
  }

  // ---- The view: the map at 100% in its scroll box, or the overview.

  let scroller: HTMLDivElement | undefined = $state();
  /** What the scroll box shows: where it is scrolled to, and its size
   * without its scrollbars. */
  let view = $state({ left: 0, top: 0, width: 0, height: 0 });
  /** Where the scroll box stood before the overview, to go back to. */
  let before = { left: 0, top: 0 };

  function measure() {
    if (!scroller) return;
    view = {
      left: scroller.scrollLeft,
      top: scroller.scrollTop,
      width: scroller.clientWidth,
      height: scroller.clientHeight,
    };
  }

  $effect(() => {
    if (!scroller) return;
    const resized = new ResizeObserver(measure);
    resized.observe(scroller);
    measure();
    return () => resized.disconnect();
  });

  // The overview is this canvas's: it ends with it.
  $effect(() => () => {
    canvasView.overview = false;
  });

  /** How far a node's slots stand out on its right, labelled. */
  const SLOT_ROOM = 80;

  /** The box of each node on the map, its slots' labels included. */
  const rects = $derived(
    resources.map((n) => ({
      id: n.id,
      rect: {
        x: n.position.x,
        y: n.position.y,
        width:
          (n.width ?? NODE_WIDTH) +
          (ports(n.data.node).length > 0 ? SLOT_ROOM : 0),
        height: n.height ?? NODE_HEIGHT,
      },
      status: nodeStatus(n.data.node, n.data.instance),
    })),
  );
  /** The tree on the map, while one shows. */
  const treeBox = $derived.by(() => {
    const t = nodes.find((n) => n.type === "tree");
    return t
      ? {
          x: t.position.x,
          y: t.position.y,
          width: t.width ?? TREE.width,
          height: t.height ?? 0,
        }
      : undefined;
  });
  const map = $derived(
    bounds([...rects.map((r) => r.rect), ...(treeBox ? [treeBox] : [])]),
  );

  /** The map's point at the scroll box's top left corner while a node is
   * dragged: the map does not move under the pointer, and grows only to
   * the right and down until the drop. */
  let heldOrigin: XY | undefined = $state();
  // Numbers, so a scroll, which changes the view but not the map, moves
  // nothing that follows the origin.
  const originX = $derived(heldOrigin?.x ?? scrolled(map, view).origin.x);
  const originY = $derived(heldOrigin?.y ?? scrolled(map, view).origin.y);
  const origin = $derived({ x: originX, y: originY });
  /** The size of what the scroll box scrolls over at 100%. */
  const size = $derived({
    width: Math.max(
      view.width,
      (map ? map.x + map.width : 0) + MARGIN - origin.x,
    ),
    height: Math.max(
      view.height,
      (map ? map.y + map.height : 0) + MARGIN - origin.y,
    ),
  });

  // When the map's origin moves, the scroll box moves with it, so what
  // shows stays where it was.
  let shownOrigin: XY | undefined;
  $effect(() => {
    const o = origin;
    if (!scroller) return;
    untrack(() => {
      // Only when it moved: setting the scroll stops a smooth scroll.
      const dx = shownOrigin ? shownOrigin.x - o.x : 0;
      const dy = shownOrigin ? shownOrigin.y - o.y : 0;
      if ((dx || dy) && !canvasView.overview) scroller!.scrollBy(dx, dy);
    });
    shownOrigin = o;
  });

  /** Svelte Flow's view: the map moved by its origin, at 100%; in the
   * overview, all of it scaled to fit. Nothing else moves it: its own pan
   * and zoom are off. */
  let viewport: Viewport = $derived(
    canvasView.overview
      ? fit(map, view)
      : { x: -origin.x, y: -origin.y, zoom: 1 },
  );

  // The overview moves nothing: a node in its move mode is put down.
  $effect(() => {
    if (canvasView.overview && canvasView.moving) {
      untrack(() => nodeMoves.end?.(canvasView.moving ?? "", false));
    }
  });

  // Entering the overview keeps where the view was, before the overview
  // shrinks what it scrolls over.
  let enteredOverview = false;
  $effect.pre(() => {
    const now = canvasView.overview;
    untrack(() => {
      if (now && !enteredOverview && scroller) {
        before = { left: scroller.scrollLeft, top: scroller.scrollTop };
      }
      enteredOverview = now;
    });
  });

  // Leaving the overview goes back to where the view was, unless a click
  // in it said where to go.
  let jumping = false;
  let wasOverview = false;
  $effect(() => {
    const now = canvasView.overview;
    untrack(() => {
      if (wasOverview && !now && !jumping) {
        scroller?.scrollTo({
          left: before.left,
          top: before.top,
          behavior: "instant",
        });
      }
      wasOverview = now;
    });
  });

  /** How a scroll the person asked for moves: at once when they reduce
   * motion. */
  function behaviour(): "auto" | "smooth" {
    return matchMedia("(prefers-reduced-motion: reduce)").matches
      ? "auto"
      : "smooth";
  }

  /** Leaves the overview for 100%, with `then` to say where to. */
  async function leaveOverview(then: () => void) {
    if (canvasView.overview) {
      jumping = true;
      canvasView.overview = false;
      await tick();
      jumping = false;
    }
    then();
  }

  /** Scrolls the point `x`, `y` of the map into the middle of the view. */
  function centre(x: number, y: number, how: "auto" | "smooth" = behaviour()) {
    scroller?.scrollTo({
      left: x - origin.x - (scroller?.clientWidth ?? 0) / 2,
      top: y - origin.y - (scroller?.clientHeight ?? 0) / 2,
      behavior: how,
    });
  }

  /** Shows the node `id`: at 100%, in the middle of the view, its link
   * with the focus. */
  function show(id: string) {
    void leaveOverview(() => {
      const n = resources.find((n) => n.id === id);
      if (!n || !scroller) return;
      const link = scroller.querySelector<HTMLElement>(
        `[data-node="${CSS.escape(id)}"] a.name`,
      );
      // Its own scroll into view would stop the one to the middle.
      canvasActions.quiet = true;
      link?.focus({ preventScroll: true });
      canvasActions.quiet = false;
      centre(
        n.position.x + (n.width ?? NODE_WIDTH) / 2,
        n.position.y + (n.height ?? NODE_HEIGHT) / 2,
      );
    });
  }

  /** Scrolls the node selected, and its tree, into the view: as much of
   * both as fits, the node first. */
  function reveal(id: string) {
    const n = resources.find((n) => n.id === id);
    if (!n || !scroller) return;
    const node = {
      x: n.position.x - origin.x,
      y: n.position.y - origin.y,
      width: n.width ?? NODE_WIDTH,
      height: n.height ?? NODE_HEIGHT,
    };
    const t = treeBox;
    const right = t ? t.x - origin.x + t.width : node.x + node.width;
    const bottom = Math.max(
      node.y + node.height,
      t ? t.y - origin.y + t.height : 0,
    );
    const margin = GRID;
    const {
      scrollLeft: left,
      scrollTop: top,
      clientWidth: w,
      clientHeight: h,
    } = scroller;
    let x = left;
    if (node.x - margin < left) x = node.x - margin;
    else if (right + margin > left + w)
      x = Math.min(node.x - margin, right + margin - w);
    let y = top;
    if (node.y - margin < top) y = node.y - margin;
    else if (bottom + margin > top + h)
      y = Math.min(node.y - margin, bottom + margin - h);
    if (x !== left || y !== top) {
      scroller.scrollTo({ left: x, top: y, behavior: behaviour() });
    }
  }

  // A node selected, and its tree once it shows, scroll into the view,
  // once the canvas has narrowed beside the sidebar.
  const revealing = $derived(selected ? `${selected}:${!!treeBox}` : "");
  $effect(() => {
    const key = revealing;
    if (!key || !selected) return;
    const id = selected;
    const frame = requestAnimationFrame(() => {
      if (!canvasView.overview) reveal(id);
    });
    return () => cancelAnimationFrame(frame);
  });

  $effect(() => {
    canvasActions.show = show;
    return () => {
      canvasActions.show = undefined;
    };
  });

  /** A click in the overview goes back to 100% where it is: on a node,
   * that node; elsewhere, that point of the map. Nothing in the overview
   * opens or moves. */
  function overviewClick(event: MouseEvent) {
    if (!canvasView.overview || !scroller) return;
    event.preventDefault();
    event.stopPropagation();
    // The click that ends a drag goes nowhere.
    if (
      pressed &&
      Math.hypot(event.clientX - pressed.x, event.clientY - pressed.y) > 4
    ) {
      return;
    }
    const id = (event.target as Element)
      .closest("[data-node]")
      ?.getAttribute("data-node");
    if (id) {
      show(id);
      return;
    }
    const box = scroller.getBoundingClientRect();
    const v = viewport;
    const x = (event.clientX - box.left - v.x) / v.zoom;
    const y = (event.clientY - box.top - v.y) / v.zoom;
    void leaveOverview(() => centre(x, y, "auto"));
  }

  /** The mouse dragging empty space scrolls the map; a finger scrolls it
   * natively. */
  let panning: { x: number; y: number; left: number; top: number } | undefined =
    $state();

  /** Where the last press was, to tell a click from a drag. */
  let pressed: { x: number; y: number } | undefined;
  /** Where the map was scrolled to when empty space was last pressed,
   * until that press ends. */
  let pressedEmpty: { left: number; top: number } | undefined;

  function panStart(event: PointerEvent) {
    pressed = { x: event.clientX, y: event.clientY };
    pressedEmpty = undefined;
    // Empty space is the pane itself: the nodes and edges are inside it.
    if (
      !scroller ||
      event.button !== 0 ||
      canvasView.overview ||
      !(event.target as Element).classList.contains("svelte-flow__pane")
    ) {
      return;
    }
    pressedEmpty = { left: scroller.scrollLeft, top: scroller.scrollTop };
    if (event.pointerType !== "mouse") return;
    panning = {
      x: event.clientX,
      y: event.clientY,
      left: scroller.scrollLeft,
      top: scroller.scrollTop,
    };
    scroller.setPointerCapture(event.pointerId);
  }

  function panMove(event: PointerEvent) {
    if (!panning || !scroller) return;
    scroller.scrollLeft = panning.left - (event.clientX - panning.x);
    scroller.scrollTop = panning.top - (event.clientY - panning.y);
  }

  /** A press on empty space that ends where it began, the map not
   * scrolled meanwhile, is a click there. */
  function panEnd(event: PointerEvent) {
    panning = undefined;
    const from = pressedEmpty;
    pressedEmpty = undefined;
    if (
      event.type === "pointerup" &&
      from &&
      pressed &&
      scroller &&
      Math.hypot(event.clientX - pressed.x, event.clientY - pressed.y) <= 4 &&
      scroller.scrollLeft === from.left &&
      scroller.scrollTop === from.top
    ) {
      onempty?.();
    }
  }

  $effect(() => {
    const box = scroller;
    if (!box) return;
    box.addEventListener("pointerdown", panStart);
    box.addEventListener("pointermove", panMove);
    box.addEventListener("pointerup", panEnd);
    box.addEventListener("pointercancel", panEnd);
    return () => {
      box.removeEventListener("pointerdown", panStart);
      box.removeEventListener("pointermove", panMove);
      box.removeEventListener("pointerup", panEnd);
      box.removeEventListener("pointercancel", panEnd);
    };
  });

  /** A node dragged to the view's edge scrolls the map on. */
  function dragNear(event: MouseEvent | TouchEvent) {
    if (!scroller) return;
    const at = "touches" in event ? event.touches[0] : event;
    if (!at) return;
    const box = scroller.getBoundingClientRect();
    const by = (p: number, low: number, high: number) =>
      p < low + EDGE ? -GRID : p > high - EDGE ? GRID : 0;
    scroller.scrollBy(
      by(at.clientX, box.left, box.left + scroller.clientWidth),
      by(at.clientY, box.top, box.top + scroller.clientHeight),
    );
  }

  /** How near the view's edge a dragged node scrolls the map. */
  const EDGE = 32;

  // ---- What the view does not show.

  /** A badge's size at the view's edge. */
  const BADGE = { across: 192, down: 32, gap: 8, inset: 8 };
  const arrows: Record<Side, typeof ArrowUp> = {
    top: ArrowUp,
    right: ArrowRight,
    bottom: ArrowDown,
    left: ArrowLeft,
  };
  const beyond: Record<Side, string> = {
    top: "above the view",
    right: "right of the view",
    bottom: "below the view",
    left: "left of the view",
  };

  /** The nodes on the scrolled map, in its pixels. */
  const placed = $derived(
    rects.map((r) => ({
      ...r,
      rect: { ...r.rect, x: r.rect.x - origin.x, y: r.rect.y - origin.y },
    })),
  );

  const badges = $derived(
    canvasView.overview || view.width === 0
      ? []
      : edgeBadges(
          placed.filter((r) => r.status !== "ready"),
          { x: view.left, y: view.top, width: view.width, height: view.height },
          BADGE,
        ).map((b) => {
          const n = resources.find((n) => n.id === b.id);
          return {
            ...b,
            name: b.more
              ? `${b.more.length} more`
              : (n?.data.node.name ?? b.id),
            status: n ? nodeStatus(n.data.node, n.data.instance) : "pending",
          };
        }),
  );

  /** Where a badge stands in the view. */
  function badgeAt(side: Side, at: number): string {
    const { across, down, inset } = BADGE;
    const [left, top] =
      side === "top"
        ? [at - across / 2, inset]
        : side === "bottom"
          ? [at - across / 2, view.height - inset - down]
          : side === "left"
            ? [inset, at - down / 2]
            : [view.width - inset - across, at - down / 2];
    return `left: ${left}px; top: ${top}px`;
  }

  const minimap = $derived(!canvasView.overview && overflows(map, view));

  // "Show … on canvas" in the command palette, for each node.
  $effect(() =>
    registerCommands(() =>
      data.canvas.nodes.map((n) => ({
        id: `canvas/${n.id}`,
        group: "Canvas",
        label: `Show ${n.name} on canvas`,
        detail: n.namespace ? `${n.kind} in ${n.namespace}` : n.kind,
        keywords: ["find", "canvas", "locate", "show"],
        status: nodeStatus(n, instanceOf(data, n)),
        // Once the palette gave the focus back to where it was.
        run: () => void tick().then(() => show(n.id)),
      })),
    ),
  );
</script>

<svelte:window onkeydown={undoKey} />

<div
  class="canvas"
  data-canvas
  data-nodes={nodes.length}
  data-moves-waiting={Object.keys(mine).length || undefined}
  data-moving={canvasView.moving}
  data-edges={edges.length}
  data-overview={canvasView.overview ? "" : undefined}
  class:wiring={!!canvasEdit.dragging}
  class:overview={canvasView.overview}
  class:panning={!!panning}
  class:sliding
  role="region"
  aria-label="Canvas of {data.namespace}"
>
  <div
    class="scroller"
    bind:this={scroller}
    data-canvas-scroller
    onscroll={measure}
    onclickcapture={overviewClick}
  >
    <div
      class="map"
      style:width="{canvasView.overview ? view.width : size.width}px"
      style:height="{canvasView.overview ? view.height : size.height}px"
    >
      {#if !canvasView.overview}
        <svg
          class="grid"
          aria-hidden="true"
          data-canvas-grid
          width={size.width}
          height={size.height}
        >
          <defs>
            <pattern
              id="canvas-grid"
              x={gridShift(origin.x)}
              y={gridShift(origin.y)}
              width={GRID}
              height={GRID}
              patternUnits="userSpaceOnUse"
            >
              <rect width="2" height="2" rx="1" />
            </pattern>
          </defs>
          <rect width="100%" height="100%" fill="url(#canvas-grid)" />
        </svg>
      {/if}
      <SvelteFlow
        bind:nodes
        bind:edges
        bind:viewport
        {nodeTypes}
        {edgeTypes}
        minZoom={0.01}
        maxZoom={1}
        panOnDrag={false}
        panOnScroll={false}
        zoomOnScroll={false}
        zoomOnPinch={false}
        zoomOnDoubleClick={false}
        preventScrolling={false}
        autoPanOnNodeDrag={false}
        autoPanOnConnect={false}
        nodesDraggable={!canvasView.overview}
        nodeDragThreshold={4}
        snapGrid={[GRID, GRID]}
        onnodedragstart={({ targetNode }) => {
          held = targetNode?.id;
          heldOrigin = origin;
          if (canvasView.moving) nodeMoves.end?.(canvasView.moving, false);
        }}
        onnodedrag={({ event, targetNode }) => {
          dragNear(event);
          if (targetNode) {
            dragged = { id: targetNode.id, at: { ...targetNode.position } };
          }
        }}
        onnodedragstop={({ targetNode }) => {
          held = undefined;
          heldOrigin = undefined;
          dragged = undefined;
          if (!targetNode) return;
          // Where it stands without the room made for the tree, on the
          // grid.
          const at = snap({
            x: targetNode.position.x - (shift[targetNode.id] ?? 0),
            y: targetNode.position.y,
          });
          if (spot(at) === spot(base[targetNode.id])) return;
          commit({ [targetNode.id]: at }, `Move ${nameOf(targetNode.id)}`);
        }}
        nodesConnectable={!canvasView.overview}
        connectionRadius={0}
        connectionLineType={ConnectionLineType.SmoothStep}
        isValidConnection={(c) => {
          const from = graphNode(c.source);
          const to = graphNode(c.target);
          return (
            !!from &&
            !!to &&
            c.targetHandle === "drop" &&
            accepts(from, c.sourceHandle ?? "", to)
          );
        }}
        onconnectstart={(_, { nodeId, handleId, handleType }) => {
          const from = nodeId ? graphNode(nodeId) : undefined;
          if (from && handleId && handleType === "source") {
            canvasEdit.dragging = { from, slot: handleId };
          }
        }}
        onconnectend={(event, state) => {
          canvasEdit.dragging = undefined;
          // The node under the pointer where the drag ends takes the drop,
          // however fast the pointer got there.
          const at =
            "changedTouches" in event ? event.changedTouches[0] : event;
          const under = at
            ? document
                .elementFromPoint(at.clientX, at.clientY)
                ?.closest(".svelte-flow__node")
                ?.getAttribute("data-id")
            : undefined;
          const from = state.fromNode?.id;
          const slot = state.fromHandle?.id;
          if (from && slot && under) void dropped(from, slot, under);
        }}
        onbeforeconnect={() => false}
        onedgeclick={({ edge }) => openEdge(edge)}
        elementsSelectable={false}
        nodesFocusable={false}
        edgesFocusable={false}
        disableKeyboardA11y
        proOptions={{ hideAttribution: true }}
        defaultEdgeOptions={{
          markerEnd: { type: MarkerType.ArrowClosed, width: 16, height: 16 },
        }}
      />
      {#if lines.length > 0}
        <svg
          class="guides"
          aria-hidden="true"
          data-guides={lines.length}
          width={size.width}
          height={size.height}
        >
          {#each lines as g (`${g.axis}:${g.at}`)}
            {#if g.axis === "x"}
              <line
                data-guide="x"
                data-at={g.at}
                x1={g.at - origin.x + 0.5}
                x2={g.at - origin.x + 0.5}
                y1={g.from - origin.y - GRID}
                y2={g.to - origin.y + GRID}
              />
            {:else}
              <line
                data-guide="y"
                data-at={g.at}
                y1={g.at - origin.y + 0.5}
                y2={g.at - origin.y + 0.5}
                x1={g.from - origin.x - GRID}
                x2={g.to - origin.x + GRID}
              />
            {/if}
          {/each}
        </svg>
      {/if}
    </div>
  </div>
  {#each badges as b (b.id)}
    {@const Arrow = arrows[b.side]}
    <button
      type="button"
      class="badge {b.side}"
      style={badgeAt(b.side, b.at)}
      data-badge={b.id}
      data-side={b.side}
      onclick={() => show(b.more ? b.more[0] : b.id)}
    >
      <Arrow size={16} strokeWidth={1.5} aria-hidden="true" />
      <span class="badge-name">{b.name}</span>
      {#if b.more}
        <span class="visually-hidden">not ready</span>
      {:else}
        <Status status={b.status} />
      {/if}
      <span class="visually-hidden">, {beyond[b.side]}</span>
    </button>
  {/each}
  {#if hinting}
    <div class="hint" role="note" data-canvas-hint>
      <Cable size={16} strokeWidth={1.5} aria-hidden="true" />
      <p>Drag a slot onto what it should use</p>
      <IconButton label="Dismiss the hint" icon={X} onclick={dismissHint} />
    </div>
  {/if}
  {#if minimap}
    <CanvasMinimap
      nodes={placed}
      width={size.width}
      height={size.height}
      view={{
        x: view.left,
        y: view.top,
        width: view.width,
        height: view.height,
      }}
      onjump={(x, y) => centre(x + origin.x, y + origin.y, "auto")}
    />
  {/if}
  <div class="notes">
    <p
      class="note unsaved"
      role="status"
      data-layout-unsaved={unsaved ? "" : undefined}
    >
      {unsaved}
    </p>
    <p class="note said" aria-live="polite" data-canvas-said>
      {said}
    </p>
  </div>
</div>
<WireDialog {data} />
<dialog
  bind:this={tidyDialog}
  class="tidy"
  aria-labelledby="tidy-title"
  aria-describedby="tidy-says"
  data-tidy-dialog
>
  <h2 id="tidy-title">Tidy the layout?</h2>
  <p id="tidy-says">
    Every node moves to where the automatic layout puts it, by what uses what.
    The layout is shared: everyone who opens <span class="mono">
      {data.namespace}
    </span> sees it. Undo puts every node back.
  </p>
  <div class="buttons">
    <Button onclick={() => tidyDialog?.close()} data-tidy-cancel>Cancel</Button>
    <Button variant="primary" onclick={tidy} data-tidy-confirm>
      Tidy layout
    </Button>
  </div>
</dialog>

<style>
  .canvas {
    --xy-background-color: transparent;
    --xy-edge-stroke: var(--border-control);
    --xy-edge-stroke-width: 1;
    /* The line a slot dragged draws: what will be a pending edge. */
    --xy-connectionline-stroke: var(--accent-text);
    --xy-connectionline-stroke-width: 1;
    --xy-edge-label-background-color: var(--bg-raised);
    --xy-edge-label-color: var(--text-primary);
    --xy-node-background-color: transparent;
    --xy-node-border: none;
    --xy-node-color: var(--text-primary);
    --xy-node-border-radius: var(--radius-card);

    position: relative;
    flex: 1;
    min-height: 0;
    background: var(--bg-base);
  }

  /* The map scrolls in its own box, which a finger scrolls too. */
  .scroller {
    position: absolute;
    inset: 0;
    overflow: auto;
    overscroll-behavior: contain;
  }

  .overview .scroller {
    overflow: hidden;
  }

  /* The nodes slide aside for the tree, and back. */
  .sliding :global(.svelte-flow__node:not(.dragging)) {
    transition: transform 320ms cubic-bezier(0.16, 1, 0.3, 1);
  }

  @media (prefers-reduced-motion: reduce) {
    .sliding :global(.svelte-flow__node:not(.dragging)) {
      transition: none;
    }
  }

  .canvas :global(.svelte-flow__node-tree) {
    padding: 0;
    border: none;
    background: transparent;
  }

  .map {
    position: relative;
  }

  .grid {
    position: absolute;
    top: 0;
    left: 0;
    pointer-events: none;
  }

  .grid :global(pattern rect) {
    fill: var(--border-strong);
  }

  /* Svelte Flow's pane would take every touch for its own pan: the
     browser scrolls the box instead. */
  .canvas :global(.svelte-flow__pane) {
    touch-action: pan-x pan-y;
    cursor: grab;
  }

  .canvas.panning :global(.svelte-flow__pane) {
    cursor: grabbing;
  }

  .overview :global(.svelte-flow__pane),
  .overview :global(.svelte-flow__node) {
    cursor: zoom-in;
  }

  /* In the overview nothing on the map acts but the jump back. */
  .overview :global(.svelte-flow__handle),
  .overview :global(.nodrag) {
    pointer-events: none;
  }

  .canvas :global(.svelte-flow__node-resource) {
    padding: 0;
    border: none;
    background: transparent;
  }

  .canvas :global(.svelte-flow__handle) {
    width: 6px;
    min-width: 6px;
    height: 6px;
    min-height: 6px;
    border: none;
    background: var(--border-control);
    opacity: 0;
  }

  /* Each node takes a drop as a whole, while a slot is dragged. */
  .canvas :global(.svelte-flow__handle.drop) {
    inset: 0;
    width: 100%;
    height: 100%;
    border-radius: var(--radius-card);
    background: transparent;
    transform: none;
    pointer-events: none;
  }

  .canvas.wiring :global(.svelte-flow__handle.drop) {
    z-index: 2;
    pointer-events: all;
  }

  .canvas :global(.svelte-flow__connection-path) {
    stroke-dasharray: 6 4;
  }

  /* An instance's slots, labelled, on its right: a neutral edge, Amber
     Ink only under the pointer or while dragged. */
  .canvas :global(.svelte-flow__handle.port) {
    display: flex;
    align-items: center;
    width: auto;
    min-width: 20px;
    height: 20px;
    padding: 0 var(--space-1);
    border: 1px solid var(--border-control);
    border-radius: var(--radius-input);
    background: var(--bg-raised);
    color: var(--text-primary);
    font: 500 var(--text-xs) / 1 var(--font-mono);
    opacity: 1;
    cursor: crosshair;
    /* Outside the node, clear of what it shows. */
    transform: translate(calc(100% + 2px), -50%);
  }

  .canvas :global(.svelte-flow__handle.port:not(.fixed):hover),
  .canvas :global(.svelte-flow__handle.port.connectingfrom) {
    border-color: var(--accent-text);
  }

  .canvas :global(.svelte-flow__handle.port.fixed) {
    border-color: var(--border-strong);
    cursor: default;
  }

  /* An edge under the pointer, which a click opens. */
  .canvas
    :global(.svelte-flow__edge:hover .svelte-flow__edge-path:not(.pending)) {
    stroke: var(--text-secondary);
  }

  .canvas :global(.svelte-flow__edge-path.shared) {
    stroke-dasharray: 6 4;
  }

  .canvas :global(.svelte-flow__edge-label.slot) {
    padding: 0 var(--space-1);
    border: 1px solid var(--border-strong);
    border-radius: var(--radius-input);
    font: 500 var(--text-xs) / 1.5 var(--font-mono);
  }

  /* Where a click on an edge without a label lands: nothing drawn. */
  .canvas :global(.svelte-flow__edge-label.hit) {
    width: var(--space-2);
    height: var(--space-2);
    padding: 0;
    border: none;
    background: transparent;
  }

  .canvas :global(.svelte-flow__edge-label.hit button) {
    width: 100%;
    height: 100%;
  }

  .canvas :global(.svelte-flow__edge-label.slot.shared) {
    border-style: dashed;
  }

  /* A slot a pending change fills: dashed, in Amber Ink. */
  .canvas :global(.svelte-flow__edge-path.pending) {
    stroke: var(--accent-text);
    stroke-dasharray: 6 4;
  }

  /* A label of a pending change stays above the nodes, to be opened
     wherever the edge runs: over the z-index Svelte Flow sets on the
     label from its edge's. */
  .canvas :global(.svelte-flow__edge-label.slot.pending),
  .canvas :global(.svelte-flow__edge-label.slot.removed) {
    z-index: 4 !important;
  }

  .canvas :global(.svelte-flow__edge-label.slot.pending) {
    border-style: dashed;
    border-color: var(--accent-text);
    color: var(--accent-text);
    font-family: var(--font-body);
  }

  /* A slot a pending change empties: struck, in a tertiary colour. */
  .canvas :global(.svelte-flow__edge-path.removed) {
    stroke: var(--text-tertiary);
  }

  .canvas :global(.svelte-flow__edge-label.slot.removed) {
    color: var(--text-secondary);
    text-decoration: line-through;
  }

  /* How to wire, until dismissed: in the view's top right corner. */
  .hint {
    position: absolute;
    top: var(--space-2);
    right: var(--space-2);
    z-index: 6;
    display: flex;
    align-items: center;
    gap: var(--space-1);
    max-width: calc(100% - 2 * var(--space-2));
    box-sizing: border-box;
    padding: 0 0 0 var(--space-2);
    border: 1px solid var(--border-strong);
    border-radius: var(--radius-card);
    background: var(--bg-surface);
    color: var(--text-primary);
    font-size: var(--text-sm);
  }

  .hint p {
    margin: 0;
  }

  .hint > :global(svg) {
    flex: none;
    color: var(--text-secondary);
  }

  /* A node outside the view that is not ready, at the view's edge. */
  .badge {
    position: absolute;
    z-index: 5;
    display: flex;
    align-items: center;
    gap: var(--space-1);
    box-sizing: border-box;
    width: 192px;
    height: var(--space-4);
    padding: 0 var(--space-1);
    border: 1px solid var(--border-strong);
    border-radius: var(--radius-card);
    background: var(--bg-surface);
    color: var(--text-primary);
    font: inherit;
    font-size: var(--text-sm);
    cursor: pointer;
  }

  .badge:hover {
    border-color: var(--border-control);
    background: var(--bg-raised);
  }

  .badge:focus-visible {
    outline: 2px solid var(--accent-text);
    outline-offset: 2px;
  }

  .badge :global(svg) {
    flex: none;
    color: var(--text-secondary);
  }

  .badge-name {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    font-weight: 500;
    text-align: left;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  /* Where the node moving lines up with another, in Amber Ink. */
  .guides {
    position: absolute;
    top: 0;
    left: 0;
    z-index: 4;
    pointer-events: none;
  }

  .guides line {
    stroke: var(--accent-text);
    stroke-width: 1;
    shape-rendering: crispEdges;
  }

  /* The node in its move mode. */
  .canvas :global(.svelte-flow__node:has([data-moving])) {
    z-index: 3 !important;
  }

  /* The confirmation of Tidy layout, as the canvas's other dialogs. */
  .tidy {
    width: min(32rem, calc(100vw - 2 * var(--space-2)));
    max-height: calc(100dvh - 2 * var(--space-2));
  }

  .tidy h2 {
    margin: 0 0 var(--space-2);
    font-size: var(--text-xl);
  }

  .tidy p {
    margin: 0;
    color: var(--text-secondary);
  }

  .tidy .mono {
    font-family: var(--font-mono);
    color: var(--text-primary);
  }

  .tidy .buttons {
    display: flex;
    justify-content: flex-end;
    gap: var(--space-1);
    margin-top: var(--space-3);
  }

  /* What the canvas says, over its bottom left corner: that the layout
     is not saved, for as long as it is not, and what it last did, for a
     few seconds. */
  .notes {
    position: absolute;
    bottom: var(--space-2);
    left: var(--space-2);
    z-index: 6;
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: var(--space-1);
    max-width: min(36rem, calc(100% - 2 * var(--space-2)));
    pointer-events: none;
  }

  .note {
    margin: 0;
    padding: var(--space-1) var(--space-2);
    border: 1px solid var(--border-strong);
    border-radius: var(--radius-card);
    background: var(--bg-surface);
    color: var(--text-secondary);
    font-size: var(--text-sm);
    pointer-events: auto;
  }

  .note:empty {
    display: none;
  }

  .unsaved {
    color: var(--text-primary);
  }

  @media (max-width: 640px) {
    .notes {
      bottom: var(--space-1);
      left: var(--space-1);
      max-width: calc(100% - 2 * var(--space-1));
    }
  }
</style>
