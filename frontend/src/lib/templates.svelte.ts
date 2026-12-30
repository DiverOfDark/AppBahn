// The catalog as the last websocket message gave it, for every screen that
// names a template's instances the way people read them: its title, icon
// and category from the template's UI hints, with plain defaults for a
// template without them.
import type { Catalog, CatalogEntry, Instance } from "./api";

export type Category = NonNullable<CatalogEntry["category"]>;
export type Icon = NonNullable<CatalogEntry["icon"]>;

/** The catalog, once a websocket sent it. */
export const templates: { catalog: Catalog | undefined } = $state({
  catalog: undefined,
});

/** The template of this name, if the person may see it. */
export function template(name: string): CatalogEntry | undefined {
  return templates.catalog?.templates.find((t) => t.name === name);
}

/** A kind's name as words: `KafkaTopic` as `Kafka topic`. */
export function words(kind: string): string {
  const spaced = kind.replace(/([a-z0-9])([A-Z])/g, "$1 $2");
  return spaced.charAt(0).toUpperCase() + spaced.slice(1).toLowerCase();
}

/** What people call a template's instances. */
export function titleOf(t: CatalogEntry | undefined, kind = ""): string {
  return t?.title || words(t?.kind ?? kind);
}

/** The headings of the categories, in the order they show. */
export const categories: { id: Category | "other"; title: string }[] = [
  { id: "app", title: "Apps" },
  { id: "data", title: "Data" },
  { id: "messaging", title: "Messaging" },
  { id: "config", title: "Config" },
  { id: "other", title: "Other" },
];

/** Whether an instance is an app: its template says so, or, without a
 * category, it uses other resources. */
function isApp(i: Instance): boolean {
  const category = template(i.template)?.category;
  return category ? category === "app" : i.dependencies.length > 0;
}

/** The category an instance counts in: its template's, or, without one,
 * the apps for an instance that uses other resources and Other for the
 * rest. */
function categoryOf(i: Instance): Category | "other" {
  return template(i.template)?.category ?? (isApp(i) ? "app" : "other");
}

/** How many of `instances` each category holds, in the categories' order,
 * the empty ones left out, each with its count by template, by title. */
export function counts(instances: Instance[]): {
  id: Category | "other";
  title: string;
  count: number;
  templates: { title: string; count: number }[];
}[] {
  return categories
    .map((c) => {
      const mine = instances.filter((i) => categoryOf(i) === c.id);
      // Without a prototype: a title may be any text, `constructor` too.
      const byTitle = Object.create(null) as Record<string, number>;
      for (const i of mine) {
        const title = titleOf(template(i.template), i.kind);
        byTitle[title] = (byTitle[title] ?? 0) + 1;
      }
      return {
        ...c,
        count: mine.length,
        templates: Object.entries(byTitle)
          .map(([title, count]) => ({ title, count }))
          .sort((a, b) => a.title.localeCompare(b.title)),
      };
    })
    .filter((c) => c.count > 0);
}

/** Whether people can create instances of a template: the controller
 * accepted it and every operator it needs is installed. */
export function usable(t: CatalogEntry): boolean {
  return t.status === "accepted" && t.requirements !== "missing";
}

/** The template that generates a kind, by its name and, when known, its
 * CRD's name (`<plural>.<group>`). */
export function templateOfKind(
  kind: string,
  crd?: string | null,
): CatalogEntry | undefined {
  return templates.catalog?.templates.find(
    (t) => t.kind === kind && (!crd || crd.endsWith(`.${t.group}`)),
  );
}
