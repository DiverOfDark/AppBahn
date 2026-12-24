// The command palette's commands. Any part of the app adds its own with
// `registerCommands`: a provider turns what the palette's search found into
// commands, and its commands show while it is registered, so a component
// registers in an `$effect` and its commands leave with it.
import type { StatusKind } from "@appbahn/design";
import { untrack } from "svelte";
import type { Search } from "./api";

/** One entry of the palette. */
export interface Command {
  /** Unique among the palette's commands. */
  id: string;
  /** The heading it shows under, such as "Actions". */
  group: string;
  label: string;
  /** Secondary text beside the label, such as a namespace. */
  detail?: string;
  /** Words it is also found by. */
  keywords?: string[];
  /** A status to show with it, as a dot and its word. */
  status?: StatusKind;
  /** The permission the person lacks to run it: it shows, named, and does
   * not run. */
  disabled?: string;
  run: () => void;
}

/** Turns what the search found, once it is in, into commands. */
export type Provider = (found: Search | undefined) => Command[];

/** The groups that always come first and last; the others come between,
 * in the order they were registered. */
export const FIRST_GROUPS = ["Actions"];
export const LAST_GROUPS = ["Instances", "Templates"];

const providers: Provider[] = $state([]);

/** Adds the commands of `provider` to the palette; returns the function
 * that removes them. */
export function registerCommands(provider: Provider): () => void {
  // Called from effects: registering must not make them depend on the
  // list they change.
  untrack(() => providers.push(provider));
  return () =>
    untrack(() => {
      const at = providers.indexOf(provider);
      if (at >= 0) providers.splice(at, 1);
    });
}

/** Every registered command, for what the search found. */
export function commands(found: Search | undefined): Command[] {
  return providers.flatMap((p) => p(found));
}

/** Whether the palette is open, and the way to open or close it. */
export const palette = $state({ open: false });

/** A group of matches, with how many more matched than it shows. */
export interface Group {
  name: string;
  commands: Command[];
  more: number;
}

/** How many matches a group shows. */
export const SHOWN = 50;

/**
 * The commands that hold every word of `query`, case ignored, in their
 * label, detail or keywords, grouped: within a group, those whose label
 * starts with the query first, then those whose label holds it, then the
 * rest, each in their own order.
 */
export function filter(all: Command[], query: string): Group[] {
  const q = query.trim().toLowerCase();
  const words = q.split(/\s+/).filter((w) => w !== "");
  const rank = (c: Command) => {
    const label = c.label.toLowerCase();
    if (q === "" || label.startsWith(q)) return 0;
    return label.includes(q) ? 1 : 2;
  };
  const matching = all
    .filter((c) => {
      const text = [c.label, c.detail ?? "", ...(c.keywords ?? [])]
        .join(" ")
        .toLowerCase();
      return words.every((w) => text.includes(w));
    })
    .map((c, i) => ({ c, i, r: rank(c) }))
    .sort((a, b) => a.r - b.r || a.i - b.i)
    .map(({ c }) => c);
  const names = all
    .map((c) => c.group)
    .filter((g, i, every) => every.indexOf(g) === i);
  const order = (name: string) => {
    if (FIRST_GROUPS.includes(name)) return FIRST_GROUPS.indexOf(name);
    if (LAST_GROUPS.includes(name)) {
      return 2 * names.length + LAST_GROUPS.indexOf(name);
    }
    return FIRST_GROUPS.length + names.indexOf(name);
  };
  return [...names]
    .sort((a, b) => order(a) - order(b))
    .map((name) => {
      const inGroup = matching.filter((c) => c.group === name);
      return {
        name,
        commands: inGroup.slice(0, SHOWN),
        more: Math.max(0, inGroup.length - SHOWN),
      };
    })
    .filter((g) => g.commands.length > 0);
}

/** Whether the platform is macOS, where the shortcut is Cmd-K. */
export function onMac(): boolean {
  const data = (navigator as { userAgentData?: { platform?: string } })
    .userAgentData;
  return /mac/i.test(data?.platform || navigator.platform);
}
