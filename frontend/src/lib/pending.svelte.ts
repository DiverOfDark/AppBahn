// The person's pending changes: every edit collects here before anything
// is written, in the order it was made, until the person applies it.
// Applying sends each one, as the person, in that order (`queue.ts`).
//
// They live in this tab's session storage, under the signed-in person's
// name: a reload keeps them, another tab, another browser or another
// person never sees them, and closing the tab drops them, so the browser
// asks first while any wait. Nothing of them reaches the UI's backend
// before they are applied.
//
// A change of a new kind adds its applier with `registerApplier`, then
// `addChange` with that kind.
import { changeInstance, type InstanceChange } from "./api";
import {
  add,
  apply,
  clearApplied,
  discard,
  replace,
  restored,
  waiting,
  type Change,
  type NewChange,
  type Outcome,
} from "./queue";

export type { Change, NewChange } from "./queue";

const KEY = "appbahn-changes";

type Applier = (change: Change) => Promise<Outcome>;

/** Sends an instance's merge patch, made against the change's generation. */
async function sendPatch(change: Change): Promise<Outcome> {
  const body = change.body as InstanceChange;
  const { changed, refusal } = await changeInstance({
    ...body,
    metadata: { ...body.metadata, generation: change.generation },
  });
  if (changed) return { applied: true, generation: changed.generation };
  return {
    applied: false,
    reason: refusal?.message ?? "The change failed.",
    causes: refusal?.causes ?? undefined,
  };
}

/** How each kind of change is sent, by its kind. */
const appliers: Record<string, Applier> = { patch: sendPatch };

/** The pending changes, and whether they are being applied. The review
 * opens when `open` is set, at the change `focus` names, if any. */
export const pending: {
  list: Change[];
  user: string;
  applying: boolean;
  open: boolean;
  focus: string | undefined;
} = $state({
  list: [],
  user: "",
  applying: false,
  open: false,
  focus: undefined,
});

/** Opens the review at the change `id`. */
export function reviewChange(id: string): void {
  pending.focus = id;
  pending.open = true;
}

// Leaving the page, or closing the tab, while changes wait asks first:
// closing the tab drops them.
if (typeof window !== "undefined") {
  window.addEventListener("beforeunload", (event) => {
    if (!pending.list.some(waiting)) return;
    event.preventDefault();
    // What older browsers need to ask.
    event.returnValue = "";
  });
}

function key(user: string): string {
  return `${KEY}:${user}`;
}

function store(): void {
  if (!pending.user) return;
  try {
    sessionStorage.setItem(key(pending.user), JSON.stringify(pending.list));
  } catch {
    // Without storage they last until the page closes.
  }
}

function set(list: Change[]): void {
  pending.list = list;
  store();
}

/** Reads the pending changes of `user`, the person signed in, in this
 * tab. */
export function loadPending(user: string): void {
  pending.user = user;
  let list: Change[] = [];
  try {
    const text = sessionStorage.getItem(key(user));
    if (text) list = restored(JSON.parse(text) as Change[]);
  } catch {
    list = [];
  }
  set(list);
}

let made = 0;

function newId(): string {
  made += 1;
  return `${Date.now().toString(36)}-${made}`;
}

/** Adds `change` last; returns its id. */
export function addChange(change: NewChange): string {
  const id = newId();
  set(add(pending.list, change, id));
  return id;
}

/** Makes the change `id` anew from `change`, in its place. */
export function replaceChange(id: string, change: NewChange): void {
  set(replace(pending.list, id, change));
}

/** Drops the change `id`; nothing is written. */
export function discardChange(id: string): void {
  set(discard(pending.list, id));
}

/** Drops the changes applied, once the person has seen them. */
export function dismissApplied(): void {
  set(clearApplied(pending.list));
}

/** The changes not applied yet. */
export function waitingCount(): number {
  return pending.list.filter(waiting).length;
}

/** The change `id`, if it is still there. */
export function changeOf(id: string): Change | undefined {
  return pending.list.find((c) => c.id === id);
}

/** Applies the changes not applied yet, in order, or only those `ids`
 * names. */
export async function applyChanges(ids?: string[]): Promise<void> {
  if (pending.applying) return;
  pending.applying = true;
  try {
    await apply(
      () => pending.list,
      ids,
      (change) => {
        const applier = appliers[change.kind];
        if (!applier) {
          return Promise.resolve({
            applied: false,
            reason: `This page cannot apply a change of kind ${change.kind}.`,
          });
        }
        return applier(change);
      },
      set,
    );
  } finally {
    pending.applying = false;
  }
}
