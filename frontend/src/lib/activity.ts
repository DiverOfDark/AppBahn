// What changed about instances, newest first, for the project page and an
// instance's Activity tab: each one's Ready, the conditions that report a
// failure, and the template's notes, from the conditions' transition
// times. Kubernetes' events, which expire within the hour, come beside
// them on the Activity tab.
import type { StatusKind } from "@appbahn/design";
import type { Instance } from "./api";
import { conditionSignal, isNote } from "./health";

export interface Change {
  instance: Instance;
  condition: Instance["conditions"][number];
  signal: StatusKind;
  /** The change in words, after the instance's name. */
  said: string;
  /** Whether it is a note rather than a change of state. */
  note: boolean;
}

/** A kind of condition in words: `DependenciesReady` as
 * `dependencies ready`. */
function spaced(type: string): string {
  return type.replace(/([a-z0-9])([A-Z])/g, "$1 $2").toLowerCase();
}

function said(c: Instance["conditions"][number], note: boolean): string {
  if (c.type === "Ready") {
    return c.status === "True" ? "is ready" : "is not ready";
  }
  if (note) return c.message.charAt(0).toUpperCase() + c.message.slice(1);
  return spaced(c.type);
}

/** The changes of these instances, newest first. */
export function changes(instances: Instance[], limit = 20): Change[] {
  return instances
    .flatMap((instance) =>
      instance.conditions
        .filter((c) => c.lastTransitionTime)
        .map((condition) => {
          const note = isNote(condition);
          return {
            instance,
            condition,
            signal: note
              ? ("pending" as StatusKind)
              : conditionSignal(condition),
            said: said(condition, note),
            note,
          };
        })
        .filter(
          (e) =>
            e.condition.type === "Ready" ||
            e.note ||
            e.signal === "error" ||
            e.signal === "degraded",
        ),
    )
    .sort((a, b) =>
      b.condition.lastTransitionTime.localeCompare(
        a.condition.lastTransitionTime,
      ),
    )
    .slice(0, limit);
}
