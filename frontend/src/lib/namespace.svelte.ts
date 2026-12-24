// The namespace the person works in, the project the app opens on: the
// last one they chose or viewed, kept in this browser, so moving between
// screens, tabs and visits keeps it. Screens
// that show or pick a namespace call `rememberNamespace`; links between
// screens carry it with `withNamespace`.

/** The namespace when the person chose none. */
export const DEFAULT_NAMESPACE = "default";

const KEY = "appbahn-namespace";

function stored(): string {
  try {
    return localStorage.getItem(KEY) || "";
  } catch {
    return DEFAULT_NAMESPACE;
  }
}

const current = $state({ name: stored() });

/** The last namespace the person chose or viewed, `default` before any. */
export function currentNamespace(): string {
  return current.name || DEFAULT_NAMESPACE;
}

/** Whether the person has chosen or viewed a namespace in this browser. */
export function namespaceKnown(): boolean {
  return current.name !== "";
}

/** Records `namespace` as the one the person works in; an empty name is
 * ignored. */
export function rememberNamespace(namespace: string): void {
  const name = namespace.trim();
  if (name === "") return;
  current.name = name;
  try {
    localStorage.setItem(KEY, name);
  } catch {
    // Storage may be unavailable; the namespace still holds for this page.
  }
}

/** `path`, an address of this app without a query, with `namespace` (the
 * remembered one by default) as its `namespace` parameter. The default
 * namespace is named too, so a link keeps its target whatever the person
 * picks later or in another tab. */
export function withNamespace(
  path: string,
  namespace: string = currentNamespace(),
): string {
  const name = namespace.trim() || DEFAULT_NAMESPACE;
  return `${path}?namespace=${encodeURIComponent(name)}`;
}

/** The namespaces the switcher offers, as far as the app has learnt them:
 * every namespace when the person may list them, and those that hold
 * instances they may read. */
export const known: { names: string[] } = $state({ names: [] });

/** Adds `names` to the namespaces the switcher offers. */
export function learnNamespaces(names: Iterable<string>): void {
  const all = [...known.names, ...names].filter(
    (n, i, every) => every.indexOf(n) === i,
  );
  if (all.length === known.names.length) return;
  known.names = all.sort((a, b) => a.localeCompare(b));
}

/** The address of a namespace's project page. */
export function projectAddress(namespace: string): string {
  return withNamespace("/", namespace);
}
