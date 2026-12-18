import type { StatusKind } from "@appbahn/design";
import type { Health } from "./api";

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
