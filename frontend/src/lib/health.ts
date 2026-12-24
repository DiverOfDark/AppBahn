import type { StatusKind } from "@appbahn/design";
import type { Health, InstanceState } from "./api";

/** The signal that shows a health. */
export const signal: Record<Health, StatusKind> = {
  healthy: "ready",
  progressing: "pending",
  degraded: "degraded",
  missing: "error",
};

/** The health in words, where the signal's word says less. */
export const words: Record<Health, string> = {
  healthy: "",
  progressing: "Progressing",
  degraded: "",
  missing: "Missing",
};

/** The signal that shows an instance's state. */
export const stateSignal: Record<InstanceState, StatusKind> = {
  ready: "ready",
  rendered: "pending",
  waiting: "pending",
  failed: "error",
  pending: "pending",
};

/** The conditions the controller writes on every instance, each good when
 * `True`. Any other condition is the template's own: `True`, with a
 * message, while what it describes holds, and `False` while it does not. */
const ownConditions = [
  "RequirementsMet",
  "DependenciesReady",
  "Rendered",
  "Ready",
  "DataProtected",
];

/** The reasons of a controller condition that is not `True` because it
 * waits for something, not because something failed. */
const waitingReasons = [
  "WaitingForValue",
  "WaitingForDependencies",
  "DependencyNotReady",
  "RequirementsNotMet",
  "NotReady",
  "NotRendered",
];

/**
 * The signal of an instance's condition: `ready` while it is as it should
 * be, `pending` while it waits, `degraded` when its data is not kept, and
 * `error` when something failed. A template's own condition that holds is
 * an error when its name says it failed, such as `BuildFailed`, and
 * otherwise work under way, such as `Building`.
 */
export function conditionSignal(c: {
  type: string;
  status: string;
  reason: string;
  message?: string;
}): StatusKind {
  if (ownConditions.includes(c.type)) {
    if (c.status === "True") return "ready";
    if (c.status !== "False") return "pending";
    if (c.type === "DataProtected") return "degraded";
    return waitingReasons.includes(c.reason) ? "pending" : "error";
  }
  if (c.status === "False") return "ready";
  if (c.status === "True") {
    if (/(Failed|Failure|Error)$/.test(c.type)) return "error";
    // A note, such as SingleWriter, holds as it should.
    return isNote(c) ? "ready" : "pending";
  }
  return c.reason === "WaitingForValue" ? "pending" : "error";
}

/** Whether a condition is one of the template's own notes: it holds,
 * with a message, and says neither that something failed nor that work
 * is under way, as `SingleWriter` says why an app runs one pod. */
export function isNote(c: {
  type: string;
  status: string;
  message?: string;
}): boolean {
  return (
    !ownConditions.includes(c.type) &&
    c.status === "True" &&
    !!c.message &&
    !/(Failed|Failure|Error)$/.test(c.type) &&
    !/ing$/.test(c.type)
  );
}
