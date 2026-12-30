// What the project page's sidebar shows, as its address says, so Back
// closes it and a link opens it again: `select` names the selected node
// (`<kind>/<name>`, its kind's CRD name, or for a node of another
// namespace `<namespace>/<kind>/<name>`), and with it `tab` the tab of
// its view, `object` an object of its tree (`<Kind>[.<group>]/<name>`)
// and `edit` its form, with `change` the pending change the form fixes;
// `edge` names an edge whose env mapping shows.
import { withNamespace } from "./namespace.svelte";
import { navigate, param } from "./router.svelte";

/** The parameters of the address the sidebar reads. */
const SIDEBAR = ["select", "tab", "object", "edge", "edit", "change", "pod"];

/** The id of the node `select` names on the canvas of `namespace`. */
function nodeIdOf(select: string, namespace: string): string {
  return select.split("/").length === 2 ? `${namespace}/${select}` : select;
}

/** What `select` says for the node `id` on the canvas of `namespace`. */
export function selectOf(id: string, namespace: string): string {
  return id.startsWith(`${namespace}/`) ? id.slice(namespace.length + 1) : id;
}

/** The project page of `namespace` with the sidebar showing `what`. */
export function sidebarAddress(
  namespace: string,
  what: Partial<Record<(typeof SIDEBAR)[number], string>> = {},
): string {
  const parts = SIDEBAR.filter((key) => what[key]).map(
    (key) => `${key}=${encodeURIComponent(what[key] ?? "")}`,
  );
  return [withNamespace("/", namespace), ...parts].join("&");
}

/** The address of the node `id` selected, on the tab `tab`. */
function selectAddress(namespace: string, id: string, tab?: string): string {
  return sidebarAddress(namespace, { select: selectOf(id, namespace), tab });
}

/** The id of the selected node, if one is. */
export function selectedId(namespace: string): string | undefined {
  const s = param("select");
  return s ? nodeIdOf(s, namespace) : undefined;
}

/** Selects the node `id`: the sidebar opens on its view. */
export function select(namespace: string, id: string): void {
  navigate(selectAddress(namespace, id));
}

/** Closes the sidebar, and gives the node that was selected its focus
 * back. */
export function closeSidebar(namespace: string): void {
  const was = param("select") || param("edge") ? selectedOrEdge(namespace) : "";
  navigate(sidebarAddress(namespace));
  if (was) {
    queueMicrotask(() =>
      document
        .querySelector<HTMLElement>(`[data-node="${CSS.escape(was)}"] a.name`)
        ?.focus({ preventScroll: true }),
    );
  }
}

/** The node the sidebar is about: the one selected, or the instance whose
 * slot the open edge is. */
function selectedOrEdge(namespace: string): string {
  const s = param("select");
  if (s) return nodeIdOf(s, namespace);
  const edge = param("edge");
  return (
    document.querySelector<HTMLElement>(`[data-edge="${CSS.escape(edge)}"]`)
      ?.dataset.source ?? ""
  );
}
