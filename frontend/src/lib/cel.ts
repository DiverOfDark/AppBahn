// The CEL engine, as its WebAssembly module (backend/crates/cel/wasm):
// the form evaluates `visibleWhen` and `enabledWhen`, and checks and
// completes text with `${{ }}` expressions, with the engine the controller
// renders with, in the browser, as the person types. The
// module carries no time zone database: it asks for a named zone's offsets,
// which the browser's `Intl` knows.

import url from "virtual:cel-wasm";

interface Exports {
  memory: WebAssembly.Memory;
  alloc(len: number): number;
  run(ptr: number, len: number): number;
  free(ptr: number, len: number): void;
}

/** What the module takes for a name that is not a zone. */
const NO_ZONE = -(2 ** 31);

/** A formatter of each zone asked for, or null for a name that is none. */
const zones = new Map<string, Intl.DateTimeFormat | null>();

/**
 * The offset, in seconds east of UTC, of the zone `name` at the instant
 * `seconds` (Unix seconds), or `NO_ZONE`: the local time `Intl` gives,
 * less the instant.
 */
function zoneOffset(name: string, seconds: number): number {
  let format = zones.get(name);
  if (format === undefined) {
    try {
      format = new Intl.DateTimeFormat("en-US", {
        timeZone: name,
        hourCycle: "h23",
        era: "short",
        year: "numeric",
        month: "numeric",
        day: "numeric",
        hour: "numeric",
        minute: "numeric",
        second: "numeric",
      });
    } catch {
      format = null;
    }
    zones.set(name, format);
  }
  if (!format) return NO_ZONE;
  const at = seconds * 1000;
  let parts: Map<string, string>;
  try {
    parts = new Map(format.formatToParts(at).map((p) => [p.type, p.value]));
  } catch {
    // An instant outside the range of Date.
    return NO_ZONE;
  }
  const part = (type: string) => Number(parts.get(type) ?? 0);
  // The year 1 BC, where the first instant CEL takes falls west of UTC,
  // is the year 0.
  const year = parts.get("era") === "BC" ? 1 - part("year") : part("year");
  const local = new Date(0);
  // setUTCFullYear, unlike Date.UTC, takes the years 0 to 99 as they are.
  local.setUTCFullYear(year, part("month") - 1, part("day"));
  local.setUTCHours(part("hour"), part("minute"), part("second"));
  return (local.getTime() - at) / 1000;
}

let engine: Promise<Exports> | undefined;

function load(): Promise<Exports> {
  engine ??= (async () => {
    if (!url) throw new Error("this build has no CEL engine");
    // The module's memory, once it is instantiated.
    const guest: { memory?: WebAssembly.Memory } = {};
    const env = {
      zone_offset(name: number, len: number, seconds: bigint): number {
        if (!guest.memory) return NO_ZONE;
        const text = new TextDecoder().decode(
          new Uint8Array(guest.memory.buffer, name, len),
        );
        return zoneOffset(text, Number(seconds));
      },
    };
    const { instance } = await WebAssembly.instantiateStreaming(fetch(url), {
      env,
    });
    const exports = instance.exports as unknown as Exports;
    guest.memory = exports.memory;
    return exports;
  })();
  return engine;
}

/** The module's answer to a request, both as its documentation has them. */
function ask(cel: Exports, request: unknown): unknown {
  const bytes = new TextEncoder().encode(JSON.stringify(request));
  const at = cel.alloc(bytes.length);
  new Uint8Array(cel.memory.buffer, at, bytes.length).set(bytes);
  const out = cel.run(at, bytes.length);
  cel.free(at, bytes.length);
  const len = new DataView(cel.memory.buffer).getUint32(out, true);
  const text = new TextDecoder().decode(
    new Uint8Array(cel.memory.buffer, out + 4, len),
  );
  cel.free(out, len + 4);
  return JSON.parse(text);
}

/**
 * Each expression's value with `params` bound to `value`, typed by
 * `schema`: true or false, or undefined for one that fails or is not a
 * bool, and for all of them when the engine cannot load.
 */
export async function evaluate(
  schema: unknown,
  value: unknown,
  expressions: string[],
): Promise<(boolean | undefined)[]> {
  if (expressions.length === 0) return [];
  let cel: Exports;
  try {
    cel = await load();
  } catch {
    return expressions.map(() => undefined);
  }
  const response = ask(cel, {
    variables: { params: { schema } },
    bindings: { params: value },
    expressions,
  }) as { results?: { value?: string }[] };
  return expressions.map((_, i) => {
    const r = response.results?.[i];
    if (r?.value === "true") return true;
    return r?.value === "false" ? false : undefined;
  });
}

/** The first and the last UTF-16 unit, exclusive, of a part of a text. */
export type Span = [number, number];

/** A part of a text to show in a style of its own. */
export interface Mark {
  kind: "bracket" | "name" | "function" | "text" | "constant";
  span: Span;
}

/** What is wrong with an expression in a text. */
export type Fault = { span: Span } & (
  | { kind: "unclosed" | "empty" | "notText" | "failed" }
  | { kind: "name"; name: string }
  | { kind: "resource" | "unknown"; resource: string }
  | { kind: "output"; resource: string; key: string }
  | { kind: "invalid"; message: string }
);

/** What a name in an expression is: the outputs, a resource, an output of
 * one, or a function. */
export type Named =
  | { kind: "root" }
  | { kind: "resource"; resource: string }
  | { kind: "output"; resource: string; key: string }
  | { kind: "function"; signature: string; help: string };

/** What may come next at a place in a text. */
export type Suggestion = {
  label: string;
  /** What goes in place of `span`, and where in it the cursor goes. */
  insert: string;
  span: Span;
  cursor: number;
} & Named;

export interface Suggestions {
  /** What was typed of it so far. */
  typed: Span;
  /** Whether they show unasked, as the person types. */
  eager: boolean;
  options: Suggestion[];
}

/** The output keys of each resource an instance uses, by the name it has
 * there; null for one whose outputs are not known. */
export type Resources = Record<string, string[] | null>;

/** What the person may see of each resource's outputs: each key with its
 * value, null for one kept from them; null for a resource whose outputs are
 * not known. */
export type Visible = Record<string, Record<string, string | null> | null>;

/** A part of a text's value, as far as the person may see it. */
export type Shown =
  { kind: "text"; text: string } | { kind: "hidden" | "unknown" };

/** The engine's help with text that holds `${{ }}` expressions. */
export interface Expressions {
  marks(text: string): Mark[];
  faults(text: string, resources: Resources): Fault[];
  suggest(text: string, cursor: number, resources: Resources): Suggestions;
  /** What the name at a place is, if it is one. */
  meaning(text: string, at: number): ({ span: Span } & Named) | null;
  preview(text: string, visible: Visible): Shown[];
}

/** The engine's help with expressions, once it is loaded. */
export async function expressions(): Promise<Expressions> {
  const cel = await load();
  interface Answer {
    marks?: Mark[];
    faults?: Fault[];
    suggestions?: Suggestions;
    meaning?: ({ span: Span } & Named) | null;
    preview?: Shown[];
  }
  const describe = (
    text: string,
    more: {
      resources?: Resources;
      cursor?: number;
      at?: number;
      visible?: Visible;
    } = {},
  ): Answer => ask(cel, { text, ...more }) as Answer;
  return {
    marks: (text) => describe(text).marks ?? [],
    faults: (text, resources) => describe(text, { resources }).faults ?? [],
    suggest: (text, cursor, resources) =>
      describe(text, { resources, cursor }).suggestions ?? {
        typed: [cursor, cursor],
        eager: false,
        options: [],
      },
    meaning: (text, at) => describe(text, { at }).meaning ?? null,
    preview: (text, visible) => describe(text, { visible }).preview ?? [],
  };
}
