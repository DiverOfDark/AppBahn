// The pending changes, as plain data: the edits a person made and has not
// applied yet, in the order they made them. Each is one write the
// person's browser sends when they apply it; applying sends them one by
// one, in order, and a failed one stays for the person to fix, retry or
// discard. Nothing here touches the network or the page, so its tests run
// in Node; `pending.svelte.ts` keeps the list and sends the writes.
import { isObject } from "./form.ts";

/** Where a change is in its life. */
type State = "pending" | "applying" | "applied" | "failed";

/** A field the API server refused, as it named it. */
export interface Cause {
  field?: string | null;
  message: string;
}

/** One change: what it is to, how it shows, and what applying sends. */
export interface Change<Body = unknown> {
  id: string;
  /** What sends it: the name of its applier, such as `patch`. */
  kind: string;
  /** The instance it changes. */
  namespace: string;
  crd: string;
  name: string;
  /** The instance's template, whose form edits it. */
  template: string;
  /** What it does, in a few words, such as "Change shop". */
  title: string;
  /** What it sends, as YAML. */
  diff: string;
  /** The `kubectl` command that makes the same change. */
  command: string;
  /** What its applier sends. */
  body: Body;
  /** The instance's `metadata.generation` it is made against: a change to
   * the instance by anyone else since refuses it. */
  generation: number;
  state: State;
  /** Why it failed, as the API server said. */
  reason?: string;
  causes?: Cause[];
}

/** What a change's applier reports. */
export type Outcome =
  | { applied: true; generation?: number | null }
  | { applied: false; reason: string; causes?: Cause[] };

/** A change as it is added: its id and state come with it. */
export type NewChange<Body = unknown> = Omit<
  Change<Body>,
  "id" | "state" | "reason" | "causes"
>;

/** Whether two changes are to the same instance. */
export function sameInstance(
  a: Pick<Change, "namespace" | "crd" | "name">,
  b: Pick<Change, "namespace" | "crd" | "name">,
): boolean {
  return a.namespace === b.namespace && a.crd === b.crd && a.name === b.name;
}

/** Whether a change still waits to be applied. */
export function waiting(change: Change): boolean {
  return change.state !== "applied";
}

/** `list` with `change` added last, under `id`. */
export function add<B>(
  list: Change<B>[],
  change: NewChange<B>,
  id: string,
): Change<B>[] {
  return [...list, { ...change, id, state: "pending" }];
}

/** `list` with the change `id` made anew from `change`, in its place: a
 * fixed change waits again. */
export function replace<B>(
  list: Change<B>[],
  id: string,
  change: NewChange<B>,
): Change<B>[] {
  return list.map((c) =>
    c.id === id ? { ...change, id, state: "pending" } : c,
  );
}

/** `list` without the change `id`, unless it is being applied. */
export function discard<B>(list: Change<B>[], id: string): Change<B>[] {
  return list.filter((c) => c.id !== id || c.state === "applying");
}

/** `list` without the changes applied. */
export function clearApplied<B>(list: Change<B>[]): Change<B>[] {
  return list.filter(waiting);
}

/** `list` as it is read back after a reload: a change that was being
 * applied may or may not have reached the API server, so it shows as
 * failed; retrying it is safe, since a write that went through moved the
 * instance's generation and refuses it. */
export function restored<B>(list: Change<B>[]): Change<B>[] {
  return list.map((c) =>
    c.state === "applying"
      ? {
          ...c,
          state: "failed",
          reason:
            "The page closed while it was being applied: open the instance to see whether it was.",
        }
      : c,
  );
}

/** The changes of `list` placed before `id`, or all of them without one,
 * to the same instance as `of`, not yet applied: what the instance will be
 * like just before that change applies is the instance with these laid
 * over it, in order. */
export function earlier<B>(
  list: Change<B>[],
  of: Pick<Change, "namespace" | "crd" | "name">,
  id?: string,
): Change<B>[] {
  const at =
    id === undefined ? list.length : list.findIndex((c) => c.id === id);
  return list
    .slice(0, at < 0 ? list.length : at)
    .filter((c) => waiting(c) && sameInstance(c, of));
}

/**
 * Applies the changes `ids` names, of those not applied yet, in the order
 * of the list, one at a time: each is sent with `send` once the one before
 * it is done, whether that one was applied or failed, since each is a
 * write of its own. `current` reads the list as it is now, so a change
 * discarded or added meanwhile stays so, and `update` gets it as each
 * change starts and ends. When a change is applied, the other changes to
 * its instance that were made against the generation it was made against
 * are made against the one it left: the person's own write does not refuse
 * them, as anyone else's would.
 */
export async function apply<B>(
  current: () => Change<B>[],
  ids: readonly string[] | undefined,
  send: (change: Change<B>) => Promise<Outcome>,
  update: (list: Change<B>[]) => void,
): Promise<void> {
  const set = (id: string, to: (c: Change<B>) => Change<B>) =>
    update(current().map((c) => (c.id === id ? to(c) : c)));
  const order = current()
    .filter((c) => waiting(c) && c.state !== "applying")
    .filter((c) => ids === undefined || ids.includes(c.id))
    .map((c) => c.id);
  for (const id of order) {
    const change = current().find((c) => c.id === id);
    // Discarded, or applied, meanwhile.
    if (!change || !waiting(change) || change.state === "applying") continue;
    set(id, (c) => ({
      ...c,
      state: "applying",
      reason: undefined,
      causes: undefined,
    }));
    let outcome: Outcome;
    try {
      outcome = await send({ ...change, state: "applying" });
    } catch (e) {
      outcome = {
        applied: false,
        reason: e instanceof Error ? e.message : String(e),
      };
    }
    if (outcome.applied) {
      const left = outcome.generation;
      update(
        current().map((c) => {
          if (c.id === id) return { ...c, state: "applied" };
          if (
            typeof left === "number" &&
            waiting(c) &&
            c.state !== "applying" &&
            sameInstance(c, change) &&
            c.generation === change.generation
          ) {
            return { ...c, generation: left };
          }
          return c;
        }),
      );
    } else {
      const { reason, causes } = outcome;
      set(id, (c) => ({ ...c, state: "failed", reason, causes }));
    }
  }
}

/** `target` with the JSON merge patch `patch` applied, as the API server
 * applies it: an object's fields are merged, `null` removes one, and
 * anything else, lists included, replaces what was there. */
export function merged(target: unknown, patch: unknown): unknown {
  if (!isObject(patch)) return patch;
  const out: Record<string, unknown> = isObject(target) ? { ...target } : {};
  for (const [key, value] of Object.entries(patch)) {
    if (value === null) delete out[key];
    else out[key] = merged(out[key], value);
  }
  return out;
}
