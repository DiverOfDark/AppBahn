// The canvas's edits, as plain data: filling a slot by dragging it onto a
// node, emptying one, and changing the variables that read what fills it.
// Each is the change the instance's form would make for the same edit: the
// form's own functions build it from the instance as its form opens it,
// with the person's pending changes to it laid over, so the bar sends the
// same merge patch Save would. Nothing here touches the network or the
// page, so its tests run in Node.
import type { GraphEdge, GraphNode, InstanceChange, Output } from "./api";
import type { components } from "./api/schema";
import {
  ANY,
  changes,
  initial,
  withUses,
  yaml,
  type Entries,
  type Filled,
  type Schema,
} from "./form.ts";
import { earlier, merged, type Change, type NewChange } from "./queue.ts";

type Form = components["schemas"]["Form"];
type Editing = components["schemas"]["Editing"];

/** The slots of a node a drag starts from, by the handle it starts at: a
 * template with the slot `*` takes everything there, under names its
 * instance gives, as its form does; another, each named slot. */
export function handles(node: GraphNode): string[] {
  const slots = node.slots ?? {};
  if (ANY in slots) return [ANY];
  return Object.keys(slots);
}

/** The handles a node of the canvas draws for its slots: those of one of
 * the namespace's instances, none for a resource it only uses. */
export function ports(node: GraphNode): string[] {
  return node.listed ? handles(node) : [];
}

/** A node of the canvas as Svelte Flow keeps it: its size once drawn. */
type Drawn = {
  id: string;
  measured?: { width?: number; height?: number };
  data: { node: GraphNode };
};

/** The canvas's nodes laid out again, `next`, each keeping the size Svelte
 * Flow measured for it in `previous` while it draws the same handles. A
 * node without a size loses where its handles are until the browser draws
 * it again, and a drag that starts from a slot in that moment starts
 * nothing: each update of the namespace lays the canvas out anew. */
export function relaid<N extends Drawn>(previous: N[], next: N[]): N[] {
  const before = new Map(previous.map((n) => [n.id, n]));
  return next.map((n) => {
    const was = before.get(n.id);
    if (!was?.measured || n.measured) return n;
    const same =
      ports(was.data.node).join("\n") === ports(n.data.node).join("\n");
    return same ? { ...n, measured: was.measured } : n;
  });
}

/** The canvas's nodes or edges laid out again, `next`, each that is the
 * same, field for field, as the one of its id in `previous` being that
 * one: Svelte Flow draws again only what an update changed, not every
 * node and edge of the namespace. */
export function reused<T extends { id: string }>(
  previous: T[],
  next: T[],
): T[] {
  const before = new Map(previous.map((n) => [n.id, n]));
  return next.map((n) => {
    const was = before.get(n.id);
    return was && JSON.stringify(was) === JSON.stringify(n) ? was : n;
  });
}

/** Whether the slot `slot` of `from` may be filled with `to`: its template
 * provides the slot's contract, or, for a slot of any contract, provides
 * one. A node never fills its own slot. */
export function accepts(from: GraphNode, slot: string, to: GraphNode): boolean {
  const s = from.slots?.[slot];
  if (!s || to.id === from.id) return false;
  const provides = to.provides ?? [];
  return s.contract ? provides.includes(s.contract) : provides.length > 0;
}

/** Whether filling `slot` takes a name of the person's: an entry of the
 * slot `*`, or of a slot that takes several. */
export function needsName(node: GraphNode, slot: string): boolean {
  return slot === ANY || !!node.slots?.[slot]?.multiple;
}

/** The handle an edge starts from on its instance's node: its slot's, the
 * slot `*` for an entry of it, or none, the node's own. */
export function handleOf(
  node: GraphNode | undefined,
  edge: GraphEdge,
): string | undefined {
  const at = node ? handles(node) : [];
  if (at.includes(ANY)) return ANY;
  return at.includes(edge.slot) ? edge.slot : undefined;
}

/** The name the variables of `node` read what fills `edge` under,
 * `deps.<name>`: the entry's name for the slot `*`, the slot's for a slot
 * of one resource; none for an entry of a slot that takes several, which
 * only its template reads. */
export function readAs(
  node: GraphNode | undefined,
  edge: GraphEdge,
): string | undefined {
  const slots = node?.slots ?? {};
  if (ANY in slots) return edge.entry ?? edge.slot;
  if (slots[edge.slot]?.multiple) return undefined;
  return edge.slot;
}

/** An instance as its form opens it to edit, with the person's pending
 * changes to it laid over, in order. */
export interface Opened {
  form: Form & { instance: Editing };
  /** The parameters, and what the instance uses. */
  schema: Schema;
  /** Its spec as it will be when the new change applies. */
  base: Record<string, unknown>;
  /** What the form holds for it. */
  start: Record<string, unknown>;
}

/** `form`, of an instance, opened as its Edit form opens: over the changes
 * of `list` to it that wait. */
export function opened(
  form: Form & { instance: Editing },
  list: Change[],
): Opened {
  const schema = withUses(form.parameters as Schema, form.slots);
  let spec = form.instance.spec;
  for (const c of earlier(list, {
    namespace: form.namespace,
    crd: form.crd,
    name: form.instance.name,
  })) {
    spec = merged(spec, (c.body as InstanceChange).spec) as Record<
      string,
      unknown
    >;
  }
  return {
    form,
    schema,
    base: spec,
    start: initial(schema, spec) as Record<string, unknown>,
  };
}

/** A copy of what the form holds, to change. */
function copy(held: Record<string, unknown>): Record<string, unknown> {
  return JSON.parse(JSON.stringify(held)) as Record<string, unknown>;
}

/** What fills a slot, as the form holds it. */
export interface Target {
  kind: string;
  name: string;
  /** Of a resource another namespace grants. */
  namespace?: string;
}

function filled(target: Target, mount = ""): Filled {
  return {
    kind: target.kind,
    name: target.name,
    namespace: target.namespace ?? "",
    mount,
  };
}

/** `entries` with `key` holding `value`, in its place when it has one,
 * keeping its mount; else last. */
function put(entries: Entries, key: string, target: Target): Entries {
  const at = entries.findIndex((e) => e.key === key);
  if (at < 0) return [...entries, { key, value: filled(target) }];
  const was = entries[at].value as Filled;
  return entries.map((e, i) =>
    i === at ? { key, value: filled(target, was.mount) } : e,
  );
}

/** The `dependencies` the form holds, as a map's entries or the named
 * slots' fields. */
function uses(held: Record<string, unknown>): unknown {
  return held.dependencies;
}

/**
 * The merge patch that fills the slot `slot` of the instance `o` with
 * `target`, under `name` for an entry: what its form's Save sends once the
 * person picks `target` for that slot. Empty when the slot already holds
 * it.
 */
export function wiring(
  o: Opened,
  slot: string,
  target: Target,
  name = "",
): Record<string, unknown> {
  const held = copy(o.start);
  const now = uses(held);
  if (slot === ANY) {
    held.dependencies = put(
      Array.isArray(now) ? (now as Entries) : [],
      name,
      target,
    );
  } else {
    const named = (now ?? {}) as Record<string, unknown>;
    if (o.form.slots?.[slot]?.multiple) {
      const entries = named[slot];
      named[slot] = put(
        Array.isArray(entries) ? (entries as Entries) : [],
        name,
        target,
      );
    } else {
      const was = named[slot] as Filled | undefined;
      named[slot] = filled(target, was?.mount);
    }
    held.dependencies = named;
  }
  return changes(o.schema, held, o.start, o.base);
}

/**
 * The merge patch that empties the slot `slot`, or its entry `entry`, of
 * the instance `o`: what its form's Save sends once the person removes
 * it.
 */
export function unwiring(
  o: Opened,
  slot: string,
  entry?: string,
): Record<string, unknown> {
  const held = copy(o.start);
  const now = uses(held);
  if (o.form.slots?.[ANY]) {
    const key = entry ?? slot;
    held.dependencies = (Array.isArray(now) ? (now as Entries) : []).filter(
      (e) => e.key !== key,
    );
  } else {
    const named = (now ?? {}) as Record<string, unknown>;
    if (o.form.slots?.[slot]?.multiple) {
      const entries = named[slot];
      named[slot] = (Array.isArray(entries) ? (entries as Entries) : []).filter(
        (e) => e.key !== entry,
      );
    } else {
      named[slot] = filled({ kind: "", name: "" });
    }
    held.dependencies = named;
  }
  return changes(o.schema, held, o.start, o.base);
}

/** A variable, as the env mapping editor holds it. */
export interface Variable {
  name: string;
  value: string;
}

/** The variables of the parameter `param` of `o`, a map of texts, in
 * order. */
export function variables(o: Opened, param: string): Variable[] {
  const held = o.start[param];
  return (Array.isArray(held) ? (held as Entries) : []).map((e) => ({
    name: e.key,
    value: typeof e.value === "string" ? e.value : "",
  }));
}

/** The merge patch that makes the variables of `param` of `o` be `now`:
 * what its form's Save sends for the same variables. */
export function remapping(
  o: Opened,
  param: string,
  now: Variable[],
): Record<string, unknown> {
  const held = copy(o.start);
  held[param] = now.map((v) => ({ key: v.name.trim(), value: v.value }));
  return changes(o.schema, held, o.start, o.base);
}

/** The variables of `now` that share their trimmed name with another, by
 * index: a map holds one value for each name, so saving them would drop
 * all but one. */
export function clashes(now: Variable[]): Set<number> {
  const count = new Map<string, number>();
  for (const v of now) {
    const name = v.name.trim();
    if (name !== "") count.set(name, (count.get(name) ?? 0) + 1);
  }
  return new Set(
    now.flatMap((v, i) => ((count.get(v.name.trim()) ?? 0) > 1 ? [i] : [])),
  );
}

/** The outputs of an instance that revealing its outputs shows: each
 * masked one whose value its status holds, which anyone who reads the
 * instance may see, and each secret one when the person may read its
 * Secret. */
export function revealable(outputs: Output[], secrets: boolean): Output[] {
  return outputs.filter((o) =>
    o.secret ? secrets : o.masked && o.value != null,
  );
}

/** The parameters of `form` the env mapping editor edits: each one its
 * template expands, a map of texts at the top of its parameters. */
export function mapped(form: Form): string[] {
  const properties = (form.parameters as Schema).properties ?? {};
  return (form.expressions ?? []).filter((p) => {
    const s = properties[p];
    const values = s?.additionalProperties;
    return (
      s?.type === "object" &&
      typeof values === "object" &&
      values.type === "string"
    );
  });
}

/** Whether `text` reads what the instance uses under `name`, in one of its
 * `${{ }}` expressions: `deps.<name>` or `deps['<name>']`. An escaped
 * `$${{` opens no expression. */
export function reads(text: string, name: string): boolean {
  const quoted = name.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const read = new RegExp(
    `\\bdeps\\s*(?:\\.\\s*${quoted}(?![A-Za-z0-9_])|\\[\\s*(['"])${quoted}\\1\\s*\\])`,
  );
  for (
    let at = text.indexOf("${{");
    at >= 0;
    at = text.indexOf("${{", at + 3)
  ) {
    if (at > 0 && text[at - 1] === "$") continue;
    const end = text.indexOf("}}", at + 3);
    if (read.test(text.slice(at + 3, end < 0 ? undefined : end))) return true;
  }
  return false;
}

/** The `kubectl patch` command that makes the same change as the merge
 * patch `spec`, named against `resourceVersion`. */
export function patchCommand(
  crd: string,
  name: string,
  namespace: string,
  resourceVersion: string,
  spec: Record<string, unknown>,
): string {
  const patch = JSON.stringify({
    metadata: { resourceVersion },
    spec,
  }).replaceAll("'", "'\\''");
  return `kubectl patch ${crd} ${name} -n ${namespace} --type merge -p '${patch}'`;
}

/** The pending change that sends the merge patch `spec` to the instance
 * `form` edits, as its form's Save adds it. */
export function patchChange(
  form: Form & { instance: Editing },
  spec: Record<string, unknown>,
  title: string,
): NewChange<InstanceChange> {
  return {
    kind: "patch",
    namespace: form.namespace,
    crd: form.crd,
    name: form.instance.name,
    template: form.template,
    title,
    diff: yaml({ spec }),
    command: patchCommand(
      form.crd,
      form.instance.name,
      form.namespace,
      form.instance.resourceVersion,
      spec,
    ),
    body: {
      apiVersion: form.apiVersion,
      kind: form.kind,
      metadata: {
        name: form.instance.name,
        namespace: form.namespace,
        generation: form.instance.generation,
      },
      spec,
    },
    generation: form.instance.generation,
  };
}
