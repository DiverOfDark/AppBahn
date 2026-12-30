// The projects the person may read, as the last answer or websocket
// message gave them, and where a namespace sits among them: an
// environment of a project, an orphaned one, or neither. For each project
// the browser remembers the environment opened last, so picking the
// project again opens it.
import type { Environment, OrphanedEnvironment, Project } from "./api";

/** The projects the person may read, by name. */
export const projects: { list: Project[] } = $state({ list: [] });

/** Where a namespace sits: its project, and the environment it is, or was
 * when orphaned. */
export interface Place {
  project: Project;
  environment?: Environment;
  orphaned?: OrphanedEnvironment;
}

/** The project `namespace` is an environment of, or an orphaned one of,
 * among those the person may read. */
export function placeOf(namespace: string): Place | undefined {
  for (const project of projects.list) {
    const environment = project.environments.find(
      (e) => e.namespace === namespace,
    );
    if (environment) return { project, environment };
    const orphaned = project.orphaned.find((o) => o.namespace === namespace);
    if (orphaned) return { project, orphaned };
  }
  return undefined;
}

/** Whether `namespace` belongs to a project the person may read. */
export function inProject(namespace: string): boolean {
  return placeOf(namespace) !== undefined;
}

const KEY = "appbahn-environments";

/** The namespace of the environment last opened, by project. */
function remembered(): Record<string, string> {
  try {
    const value: unknown = JSON.parse(localStorage.getItem(KEY) ?? "{}");
    return value && typeof value === "object"
      ? (value as Record<string, string>)
      : {};
  } catch {
    return {};
  }
}

/** Records `namespace` as the environment of `project` last opened. */
export function rememberEnvironment(project: string, namespace: string): void {
  try {
    localStorage.setItem(
      KEY,
      JSON.stringify({ ...remembered(), [project]: namespace }),
    );
  } catch {
    // Storage may be unavailable; picking the project opens its first
    // environment then.
  }
}

/** The namespace picking `project` opens: the environment last opened of
 * it, while the project still has it, else its first. A project with no
 * environment left opens its orphaned one last opened, else its first;
 * none when it has neither. */
export function environmentToOpen(project: Project): string | undefined {
  const last = remembered()[project.name];
  const open =
    project.environments.length > 0 ? project.environments : project.orphaned;
  if (last && open.some((e) => e.namespace === last)) return last;
  return open[0]?.namespace;
}

/** The address of the diff of the environment of `namespace` with the one
 * of `other`, or, without it, with the next of its project. */
export function compareAddress(namespace: string, other?: string): string {
  const compared = other ? `&with=${encodeURIComponent(other)}` : "";
  return `/diff?namespace=${encodeURIComponent(namespace)}${compared}`;
}
