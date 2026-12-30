// The project canvas: the graph the backend builds from a namespace's
// instances, laid out from left to right by its dependencies, apps first,
// on a 16-pixel grid, as Svelte Flow draws it; a node with a saved or
// shown position stands there, and a new one at the nearest free cell of
// its column. The person's pending changes show on it too.
import dagre from "@dagrejs/dagre";
import type { StatusKind } from "@appbahn/design";
import { Position, type Edge, type Node } from "@xyflow/svelte";
import type { GraphEdge, GraphNode, Instance, Instances } from "./api";
import { stateSignal } from "./health";
import type { Marks } from "./marks.ts";
import { place, snap, type XY } from "./placement.ts";
import { relations } from "./track.ts";
import { handleOf } from "./wire";

/** What a node of the canvas shows: the graph's node and, for one of the
 * namespace's instances, that instance. */
type NodeData = {
  node: GraphNode;
  instance?: Instance;
  namespace: string;
  /** Whether it is the node selected, whose view the sidebar shows. */
  selected?: boolean;
  /** The person's changes to it that wait: how many, and the first. */
  pending?: { count: number; change: string };
  /** What it uses and what uses it, in words, for assistive technology. */
  relations: string;
};

/** What an edge of the canvas shows. */
type EdgeData = {
  edge: GraphEdge;
  /** Whether it ends at a resource of another namespace. */
  shared: boolean;
  /** What it says, in words: "shop uses orders-db as db". */
  says: string;
  /** The pending change that fills the slot so, for a wire not applied
   * yet. */
  pending?: string;
  /** The pending change that empties the slot, or fills it anew. */
  removed?: string;
};

export type CanvasNode = Node<NodeData, "resource">;
export type CanvasEdge = Edge<EdgeData, "slot">;

/** The instance a node of the canvas stands for, when it is one of the
 * namespace's listed. */
export function instanceOf(
  data: Instances,
  n: GraphNode,
): Instance | undefined {
  return n.listed
    ? data.instances.find((i) => i.crd === n.crd && i.name === n.name)
    : undefined;
}

/** The status a node shows: `error` when why its instance is not ready
 * says something failed, else its instance's state, or, for a node of
 * none listed here, whether what uses it reports it ready. */
export function nodeStatus(
  node: GraphNode,
  instance: Instance | undefined,
): StatusKind {
  if (instance?.why?.failed) return "error";
  return instance
    ? stateSignal[instance.state]
    : node.ready
      ? "ready"
      : "pending";
}

/** The nodes of a namespace's canvas that are not ready, in reading
 * order. */
export function notReady(data: Instances): GraphNode[] {
  return data.canvas.nodes.filter(
    (n) => nodeStatus(n, instanceOf(data, n)) !== "ready",
  );
}

/** A node's size: every node has the same, so the layout knows it before
 * the browser draws it; both are whole steps of the grid. */
export const NODE_WIDTH = 248;
export const NODE_HEIGHT = 80;

/** An edge's label: its slot, and the entry of a list slot. */
export function slotLabel(e: GraphEdge): string {
  return e.entry ? `${e.slot} · ${e.entry}` : e.slot;
}

/** The label an edge of the namespace shows: none when it leaves a handle
 * that names its slot already, its slot's for an entry of the slot `*`,
 * whose handle reads "+ uses", or for an edge from a node without
 * handles. */
function edgeLabel(
  node: GraphNode | undefined,
  e: GraphEdge,
): string | undefined {
  const handle = handleOf(node, e);
  return handle && handle !== "*" ? undefined : slotLabel(e);
}

/** The room the layout keeps between two nodes of a rank. */
const GAP = 32;

/** The room between two columns: a column every 400 pixels. */
const RANKS = 152;

/** Every node's box on the layout, and the room it keeps clear. */
export const BOX = { width: NODE_WIDTH, height: NODE_HEIGHT, gap: GAP };

/** A node moved by hand, from the keyboard in its move mode: how the
 * canvas hears of it. The canvas sets the handlers. */
export const nodeMoves: {
  /** The node's move mode starts. */
  start?: (id: string) => void;
  /** Moves the node by `dx`, `dy` pixels, in this view. */
  nudge?: (id: string, dx: number, dy: number) => void;
  /** The move mode ends: where the node stands is saved, or, `back`, it
   * goes back to where it stood when the mode started. */
  end?: (id: string, back: boolean) => void;
} = {};

/** The last automatic layout, and the shape of the graph it laid out: its
 * nodes, in order, and its edges. */
let lastLayout: { shape: string; at: Record<string, XY> } | undefined;

/** Where the automatic layout puts each node of a namespace's canvas, on
 * the grid: left to right by what uses what. It depends on the graph's
 * shape alone, so an update that changes no node and no edge, such as a
 * status, lays nothing out again. */
export function autoLayout(data: Instances): Record<string, XY> {
  const shape = JSON.stringify([
    data.canvas.nodes.map((n) => n.id),
    data.canvas.edges.map((e) => [e.source, e.target]),
  ]);
  if (lastLayout?.shape !== shape) {
    lastLayout = { shape, at: laidOut(data) };
  }
  return Object.fromEntries(
    Object.entries(lastLayout.at).map(([id, p]) => [id, { ...p }]),
  );
}

/** The automatic layout of a namespace's canvas, worked out. */
function laidOut(data: Instances): Record<string, XY> {
  const graph = new dagre.graphlib.Graph();
  graph.setGraph({ rankdir: "LR", nodesep: GAP, ranksep: RANKS });
  graph.setDefaultEdgeLabel(() => ({}));
  for (const n of data.canvas.nodes) {
    graph.setNode(n.id, { width: NODE_WIDTH, height: NODE_HEIGHT });
  }
  for (const e of data.canvas.edges) graph.setEdge(e.source, e.target);
  dagre.layout(graph);
  const auto: Record<string, XY> = {};
  for (const n of data.canvas.nodes) {
    const placed = graph.node(n.id);
    // Dagre gives the centre; Svelte Flow places by the top left corner.
    auto[n.id] = snap({
      x: placed.x - NODE_WIDTH / 2,
      y: placed.y - NODE_HEIGHT / 2,
    });
  }
  // Snapped, two nodes of a rank may come nearer than the gap: placing
  // them keeps it.
  return place(
    data.canvas.nodes.map((n) => n.id),
    auto,
    {},
    BOX,
  );
}

/** The nodes and edges of a namespace's canvas, each node at its position
 * in `positions`, else where it stood, in `stood`, while that is clear of
 * them, else at the nearest free cell of its column; the person's pending
 * changes, `pending`, drawn over them. */
export function layout(
  data: Instances,
  positions: Record<string, XY> = {},
  pending?: Marks,
  stood: Record<string, XY> = {},
): {
  nodes: CanvasNode[];
  edges: CanvasEdge[];
} {
  const at = place(
    data.canvas.nodes.map((n) => n.id),
    autoLayout(data),
    positions,
    BOX,
    stood,
  );

  const byId = new Map(data.canvas.nodes.map((n) => [n.id, n]));
  const names = (id: string) => byId.get(id)?.name ?? id;
  const nodes: CanvasNode[] = data.canvas.nodes.map((n) => {
    return {
      id: n.id,
      type: "resource",
      position: at[n.id],
      width: NODE_WIDTH,
      height: NODE_HEIGHT,
      sourcePosition: Position.Right,
      targetPosition: Position.Left,
      // Anyone moves it, outside the overview; the layout saves where
      // for those who may.
      // Its handles say which of them a drag may start or end at.
      connectable: true,
      selectable: false,
      deletable: false,
      // Its link takes the focus, not the node.
      focusable: false,
      data: {
        node: n,
        namespace: data.namespace,
        pending: pending?.tags[n.id],
        relations: relations(n.id, data.canvas.edges, names),
        instance: instanceOf(data, n),
      },
    };
  });
  const says = (e: GraphEdge) =>
    `${names(e.source)} uses ${names(e.target)} as ${slotLabel(e)}`;
  const edges: CanvasEdge[] = data.canvas.edges.map((e) => {
    const removed = pending?.removed[e.id];
    return {
      id: e.id,
      source: e.source,
      target: e.target,
      sourceHandle: handleOf(byId.get(e.source), e),
      targetHandle: "drop",
      type: "slot",
      // A slot a change empties keeps its label, struck through.
      label: removed ? slotLabel(e) : edgeLabel(byId.get(e.source), e),
      ariaLabel: says(e),
      selectable: false,
      deletable: false,
      focusable: false,
      data: {
        edge: e,
        shared: !!byId.get(e.target)?.namespace,
        says: says(e),
        removed,
      },
    };
  });
  for (const w of pending?.wires ?? []) {
    const e: GraphEdge = {
      id: w.id,
      source: w.source,
      target: w.target,
      slot: w.slot,
      entry: w.entry,
      ready: false,
    };
    const will = `${names(e.source)} will use ${names(e.target)} as ${slotLabel(e)}`;
    edges.push({
      id: `pending:${w.id}`,
      source: w.source,
      target: w.target,
      sourceHandle: handleOf(byId.get(w.source), e),
      targetHandle: "drop",
      type: "slot",
      label: "pending",
      ariaLabel: will,
      selectable: false,
      deletable: false,
      focusable: false,
      data: {
        edge: e,
        shared: !!byId.get(e.target)?.namespace,
        says: will,
        pending: w.change,
      },
    });
  }
  return { nodes, edges };
}
