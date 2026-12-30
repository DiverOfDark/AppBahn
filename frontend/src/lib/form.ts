// A template's form, built from its parameter schema and its UI hints. The
// schema alone validates, in the API server: the form refuses no parameter
// value, it only shows what the API server refuses next to the field it
// names. It checks only the instance's name before it sends. What the form
// holds becomes the instance's `spec`, with every value that equals its
// default left out, as the API server fills those in.

import type { components } from "./api/schema";

export type Widget = components["schemas"]["Widget"];
export type Hints = components["schemas"]["Ui"];
export type Slot = components["schemas"]["FormSlot"];
export type Offer = components["schemas"]["Offer"];
type Instance = components["schemas"]["Instance"];

/** The part of an OpenAPI v3 schema the form reads. */
export interface Schema {
  type?: string;
  /** A human name for the parameter, plain text. */
  title?: string;
  description?: string;
  default?: unknown;
  enum?: unknown[];
  minimum?: number;
  maximum?: number;
  properties?: Record<string, Schema>;
  required?: string[];
  items?: Schema;
  additionalProperties?: Schema | boolean;
  "x-appbahn-secret"?: boolean;
  /** For a string that names a resource: the contract it provides. */
  "x-appbahn-ref"?: string;
  /** For what fills a slot, which the form adds as `dependencies`: the
   * contract its resource provides, `*` for any. */
  "x-appbahn-slot"?: string;
  "x-kubernetes-validations"?: { rule?: string; message?: string }[];
}

/** The longest name of an instance: its name is also a label value. */
const NAME_MAX = 63;

/** What the rule for an instance's name says, as its help text. */
export const NAME_RULE = `Lowercase letters, digits, - and ., starting and ending with a letter or digit; at most ${NAME_MAX} characters.`;

const NAME_PART = /^[a-z0-9](?:[a-z0-9-]*[a-z0-9])?$/;

/**
 * Why the API server would refuse `name` as an instance's name, or "" when
 * it takes it: the name of a custom resource is a DNS subdomain, parts of
 * lowercase letters, digits and `-` joined by dots, and the generated kind
 * caps it at 63 characters.
 */
export function nameProblem(name: string): string {
  if (name === "") return "A name is required.";
  if (name.length > NAME_MAX) {
    return `${name.length} characters; at most ${NAME_MAX}.`;
  }
  if (/[A-Z]/.test(name)) return "Uppercase letters are not allowed.";
  const other = [...name].find((c) => !/[a-z0-9.-]/.test(c));
  if (other !== undefined) {
    return other === " "
      ? "Spaces are not allowed."
      : `The character ${other} is not allowed.`;
  }
  if (!name.split(".").every((part) => NAME_PART.test(part))) {
    return "It starts and ends with a letter or digit, as each part between dots does.";
  }
  return "";
}

/** The 64-bit FNV-1a hash of `text`'s UTF-8 bytes. */
function fnv1a(text: string): bigint {
  let hash = 0xcbf29ce484222325n;
  for (const byte of new TextEncoder().encode(text)) {
    hash = ((hash ^ BigInt(byte)) * 0x100000001b3n) & 0xffffffffffffffffn;
  }
  return hash;
}

/** `name` when it is at most `limit` characters long; otherwise its start
 * and end with the middle replaced by a short hash of the whole name, as
 * the controller shortens the names it generates. */
function shorten(name: string, limit: number): string {
  const chars = [...name];
  if (chars.length <= limit) return name;
  const hash = (fnv1a(name) & 0xffffffffn).toString(16).padStart(8, "0");
  const keep = Math.max(limit - (hash.length + 2), 0);
  const tail = Math.floor(keep / 2);
  const head = keep - tail;
  const start = chars
    .slice(0, head)
    .join("")
    .replace(/[-.]+$/, "");
  const end = chars
    .slice(chars.length - tail)
    .join("")
    .replace(/^[-.]+/, "");
  return `${start}-${hash}-${end}`;
}

/** The Secret the controller reads an instance's secret parameters from:
 * `<instance>-<kind>-parameters`, the kind in lowercase, one key per
 * parameter, named by its path in the spec. */
export function parametersSecret(instance: string, kind: string): string {
  return shorten(`${instance}-${kind.toLowerCase()}-parameters`, NAME_MAX);
}

/** The label the parameters Secret must carry for the controller to read
 * it. */
export const PARAMETERS_LABEL = "appbahn.cloud/parameters";

/** Why a parameter cannot change once its instance exists: the message
 * of its rule `self == oldSelf`, which the API server enforces; undefined
 * for a parameter without one. */
export function fixed(schema: Schema): string | undefined {
  const rule = (schema["x-kubernetes-validations"] ?? []).find((v) =>
    ["self==oldSelf", "oldSelf==self"].includes(
      (v.rule ?? "").replace(/\s+/g, ""),
    ),
  );
  if (!rule) return undefined;
  return rule.message || "It cannot change once the instance exists.";
}

/**
 * In edit, the JSON merge patch of what the person changed: `held` is what
 * the form holds and `start` what it held when it opened on the instance,
 * whose spec is `before`. A field held as it started is left out, however
 * it would send; a changed one is set as Create would send it, its default
 * kept, or null when emptied, so it goes back to its default. An object
 * the instance has is patched field by field; lists are replaced whole.
 */
export function changes(
  schema: Schema,
  held: Record<string, unknown>,
  start: Record<string, unknown>,
  before: Record<string, unknown>,
  path = "spec",
): Record<string, unknown> {
  const patch: Record<string, unknown> = {};
  for (const [name, s] of Object.entries(schema.properties ?? {})) {
    const now = held[name];
    const then = start[name];
    if (same(now, then)) continue;
    const at = `${path}.${name}`;
    const was = before[name];
    if (
      shape(s) === "object" &&
      isObject(was) &&
      isObject(now) &&
      isObject(then)
    ) {
      const inner = changes(s, now, then, was, at);
      if (Object.keys(inner).length > 0) patch[name] = inner;
    } else if (shape(s) === "map" && isObject(was)) {
      // A merge patch keeps the keys it leaves out: an entry removed is
      // sent as null.
      const sent = (value(s, now, at, true) ?? {}) as Record<string, unknown>;
      patch[name] = cleared(sent, was);
    } else if (shape(s) === "slot" && isObject(was)) {
      const sent = value(s, now, at, true);
      patch[name] = isObject(sent) ? cleared(sent, was) : null;
    } else {
      patch[name] = value(s, now, at, true) ?? null;
    }
  }
  return patch;
}

/** `sent` as a merge patch over `was`: a merge patch keeps the keys it
 * leaves out, so each key `was` has and `sent` lacks is sent as null, in
 * the objects both have too, such as a dependency's cleared mount. */
function cleared(
  sent: Record<string, unknown>,
  was: Record<string, unknown>,
): Record<string, unknown> {
  const out: Record<string, unknown> = { ...sent };
  for (const [key, old] of Object.entries(was)) {
    const now = sent[key];
    if (!(key in sent)) out[key] = null;
    else if (isObject(now) && isObject(old)) out[key] = cleared(now, old);
  }
  return out;
}

/** How the form shows a value of a schema. */
export type Shape =
  | "text"
  | "textarea"
  | "number"
  | "toggle"
  | "select"
  | "object"
  | "list"
  | "map"
  | "json"
  | "secret"
  | "radio"
  | "slider"
  | "picker"
  | "slot"
  | "reference";

/** The shape of a value of `schema`, which `widget` may choose among
 * those that fit it. */
export function shape(schema: Schema, widget?: Widget): Shape {
  if (schema["x-appbahn-secret"]) return "secret";
  if (schema["x-appbahn-slot"] !== undefined) return "slot";
  if (schema.type === "string" && schema["x-appbahn-ref"]) return "reference";
  if (schema.enum) return widget?.type === "radio" ? "radio" : "select";
  switch (schema.type) {
    case "string":
      if (widget?.type === "clusterPicker") return "picker";
      return widget?.type === "textarea" ? "textarea" : "text";
    case "integer":
    case "number":
      return widget?.type === "slider" &&
        schema.minimum !== undefined &&
        schema.maximum !== undefined
        ? "slider"
        : "number";
    case "boolean":
      return "toggle";
    case "object":
      if (schema.properties) return "object";
      if (isScalar(additional(schema)) || isSlot(additional(schema))) {
        return "map";
      }
      return "json";
    case "array": {
      const items = schema.items ?? {};
      if (items.type === "object" && items.properties) return "list";
      return isScalar(items) ? "list" : "json";
    }
    default:
      return "json";
  }
}

function additional(schema: Schema): Schema | undefined {
  const a = schema.additionalProperties;
  return typeof a === "object" ? a : undefined;
}

function isSlot(schema: Schema | undefined): boolean {
  return schema?.["x-appbahn-slot"] !== undefined;
}

/** What the form holds for what fills a slot. */
export interface Filled {
  kind: string;
  name: string;
  /** Of a resource another namespace shares; empty for this one's. */
  namespace: string;
  /** Where an app mounts its binding Secret; empty for the default. */
  mount: string;
}

/** The field `withUses` adds for what the instance uses. */
const USES = "dependencies";

/** The key of a slot that takes resources of any name and contract. */
export const ANY = "*";

/**
 * `parameters` with `dependencies`, the field the generated kind adds for
 * `slots`: a field per named slot, a map of entries for one that takes
 * several, or a map of resources of any name for the slot `*`.
 */
export function withUses(
  parameters: Schema,
  slots: Record<string, Slot> | undefined,
): Schema {
  const all = Object.entries(slots ?? {});
  if (all.length === 0) return parameters;
  const filled = (contract: string, description: string): Schema => ({
    type: "object",
    description,
    "x-appbahn-slot": contract,
  });
  const any = all.find(([name]) => name === ANY);
  const uses: Schema = any
    ? {
        type: "object",
        title: "Uses",
        description:
          "What this instance uses, each under a name of your choice: its outputs reach the instance as ${{ deps.<name>.<key> }}.",
        additionalProperties: filled(any[1].contract ?? ANY, ""),
      }
    : {
        type: "object",
        title: "Uses",
        description: "What this instance uses.",
        required: all.filter(([, s]) => !s.optional).map(([n]) => n),
        properties: Object.fromEntries(
          all.map(([name, slot]) => {
            const contract = slot.contract ?? ANY;
            const one = `A resource that provides ${contract}.`;
            return [
              name,
              slot.multiple
                ? {
                    type: "object",
                    description: `Resources that provide ${contract}, each under a name of its own.`,
                    additionalProperties: filled(contract, ""),
                  }
                : filled(contract, one),
            ];
          }),
        ),
      };
  return {
    ...parameters,
    properties: { ...(parameters.properties ?? {}), [USES]: uses },
  };
}

/** A resource the instance uses, as the expressions in its texts read it. */
export interface Used {
  /** The resource's own name and kind, as far as they are picked. */
  name: string;
  kind: string;
  /** Its outputs; null while they are not known: it does not exist yet, has
   * none yet, or is one the person may not read. */
  outputs: components["schemas"]["Output"][] | null;
}

/**
 * What the instance uses, by the name its expressions read each under:
 * every entry of the slot `*`, and each filled slot that takes one
 * resource. `held` is what the form holds, `instances` those of its
 * namespace, as far as the person may read them.
 */
export function used(
  slots: Record<string, Slot> | undefined,
  held: Record<string, unknown>,
  instances: Instance[],
): Record<string, Used> {
  const out: Record<string, Used> = {};
  const add = (name: string, filled: Filled) => {
    const own = filled.name.trim();
    const found =
      filled.namespace.trim() === ""
        ? instances.find((i) => i.name === own && i.kind === filled.kind)
        : undefined;
    out[name] = {
      name: own,
      kind: filled.kind,
      outputs: found?.outputs.length ? found.outputs : null,
    };
  };
  const uses = held[USES];
  if (slots?.[ANY]) {
    for (const entry of (Array.isArray(uses) ? uses : []) as Entries) {
      if (entry.key !== "") add(entry.key, entry.value as Filled);
    }
    return out;
  }
  for (const [name, slot] of Object.entries(slots ?? {})) {
    const filled = isObject(uses) ? (uses[name] as Filled) : undefined;
    if (!slot.multiple && filled?.name.trim()) add(name, filled);
  }
  return out;
}

function isScalar(schema: Schema | undefined): boolean {
  return (
    !!schema &&
    !schema.enum &&
    ["string", "integer", "number", "boolean"].includes(schema.type ?? "")
  );
}

/** The entries of a map as the form holds them, in order. */
export type Entries = { key: string; value: unknown }[];

/** What the form holds for a value of `schema`: its default, or empty. A
 * map holds its entries, a JSON field its text. */
export function initial(
  schema: Schema,
  value: unknown = schema.default,
): unknown {
  switch (shape(schema)) {
    case "object": {
      const given = isObject(value) ? value : {};
      const held: Record<string, unknown> = {};
      for (const [name, s] of Object.entries(schema.properties ?? {})) {
        held[name] = initial(s, given[name] ?? s.default);
      }
      return held;
    }
    case "list":
      return Array.isArray(value)
        ? value.map((v) => initial(schema.items ?? {}, v))
        : [];
    case "map":
      return isObject(value)
        ? Object.entries(value).map(([key, v]) => ({
            key,
            value: initial(additional(schema) ?? {}, v),
          }))
        : [];
    case "slot": {
      const given = isObject(value) ? value : {};
      const ref = isObject(given.ref) ? given.ref : {};
      const text = (v: unknown) => (typeof v === "string" ? v : "");
      return {
        kind: text(ref.kind),
        name: text(ref.name),
        namespace: text(ref.namespace),
        mount: text(given.mount),
      } satisfies Filled;
    }
    case "json":
      return value === undefined ? "" : JSON.stringify(value, null, 2);
    case "toggle":
      return value ?? false;
    case "secret":
      return undefined;
    default:
      return value;
  }
}

/** A new item of a list of `schema`. */
export function item(schema: Schema): unknown {
  return initial(schema.items ?? {});
}

/** Whether `value` is a JSON object: not null, not a list. */
export function isObject(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

/** A field whose JSON does not parse, by its path. */
export class Unparsed extends Error {
  readonly path: string;

  constructor(path: string, message: string) {
    super(message);
    this.path = path;
  }
}

/**
 * The value of `params` the conditions see: each field as the form shows
 * it, empty text and a switch left off included, or its default when it
 * is empty and has one. Throws `Unparsed` for a JSON field that does not
 * parse.
 */
export function current(schema: Schema, held: unknown, path = "spec"): unknown {
  switch (shape(schema)) {
    case "object": {
      const given = isObject(held) ? held : {};
      const out: Record<string, unknown> = {};
      for (const [name, s] of Object.entries(schema.properties ?? {})) {
        const v = current(s, given[name], `${path}.${name}`);
        if (v !== undefined) out[name] = v;
      }
      return out;
    }
    case "list":
      return (Array.isArray(held) ? held : []).map(
        (v, i) => current(schema.items ?? {}, v, `${path}[${i}]`) ?? null,
      );
    case "map": {
      const kind = additional(schema) ?? {};
      const out: Record<string, unknown> = {};
      for (const e of (Array.isArray(held) ? held : []) as Entries) {
        if (e.key === "") continue;
        out[e.key] = current(kind, e.value, `${path}.${e.key}`) ?? null;
      }
      return out;
    }
    case "secret":
      return undefined;
    default: {
      const v = build(schema, held, path);
      if (v !== undefined) return v;
      if (schema.default !== undefined) return schema.default;
      return schema.type === "string" ? "" : undefined;
    }
  }
}

/**
 * What `held`, the form's value of `schema`, sends: undefined when it
 * equals the default, so the API server fills it in, or when it is empty
 * and there is no default to clear. A text field left empty sends
 * nothing; a number is sent as a number.
 */
export function value(
  schema: Schema,
  held: unknown,
  path: string,
  defaults = false,
): unknown {
  const sent = build(schema, held, path, defaults);
  if (sent === undefined) return undefined;
  if (schema.default !== undefined) {
    return !defaults && same(sent, schema.default) ? undefined : sent;
  }
  return empty(sent) ? undefined : sent;
}

/** Whether `v` is an empty list or map. */
function empty(v: unknown): boolean {
  return Array.isArray(v)
    ? v.length === 0
    : isObject(v) && Object.keys(v).length === 0;
}

function build(
  schema: Schema,
  held: unknown,
  path: string,
  defaults = false,
): unknown {
  switch (shape(schema)) {
    case "object": {
      const out: Record<string, unknown> = {};
      const given = isObject(held) ? held : {};
      for (const [name, s] of Object.entries(schema.properties ?? {})) {
        const v = value(s, given[name], `${path}.${name}`, defaults);
        // A switch left off sends nothing, unless the parameter is required.
        const unset =
          v === false &&
          s.default === undefined &&
          !schema.required?.includes(name);
        if (v !== undefined && !unset) out[name] = v;
      }
      return Object.keys(out).length > 0 ? out : undefined;
    }
    case "list": {
      const items = Array.isArray(held) ? held : [];
      const out = items.map((v, i) => {
        const built = build(schema.items ?? {}, v, `${path}[${i}]`, defaults);
        return built ?? (schema.items?.type === "object" ? {} : "");
      });
      return out;
    }
    case "map": {
      const entries = (Array.isArray(held) ? held : []) as Entries;
      const kind = additional(schema) ?? {};
      const out: Record<string, unknown> = {};
      for (const e of entries) {
        if (e.key === "") continue;
        out[e.key] =
          build(kind, e.value, `${path}.${e.key}`, defaults) ??
          (isSlot(kind) ? {} : "");
      }
      return out;
    }
    case "json": {
      const text = typeof held === "string" ? held.trim() : "";
      if (text === "") return undefined;
      try {
        return JSON.parse(text) as unknown;
      } catch (e) {
        throw new Unparsed(path, `not JSON: ${(e as Error).message}`);
      }
    }
    case "number":
    case "slider": {
      if (held === "" || held === undefined || held === null) return undefined;
      const n = Number(held);
      return Number.isNaN(n) ? held : n;
    }
    case "text":
    case "textarea":
    case "picker":
    case "reference":
      return held === "" || held === undefined ? undefined : held;
    case "slot": {
      const f = (isObject(held) ? held : {}) as Partial<Filled>;
      const name = (f.name ?? "").trim();
      if (name === "") return undefined;
      const namespace = (f.namespace ?? "").trim();
      const mount = (f.mount ?? "").trim();
      return {
        ref: {
          kind: f.kind ?? "",
          name,
          ...(namespace ? { namespace } : {}),
        },
        ...(mount ? { mount } : {}),
      };
    }
    case "toggle":
      return typeof held === "boolean" ? held : undefined;
    case "secret":
      return undefined;
    default:
      return held;
  }
}

/** Whether two JSON values are the same. */
export function same(a: unknown, b: unknown): boolean {
  return JSON.stringify(sorted(a)) === JSON.stringify(sorted(b));
}

function sorted(v: unknown): unknown {
  if (Array.isArray(v)) return v.map(sorted);
  if (isObject(v)) {
    return Object.fromEntries(
      Object.keys(v)
        .sort()
        .map((k) => [k, sorted(v[k])]),
    );
  }
  return v;
}

/** The top-level parameters, in the order the schema lists them. */
function fields(parameters: Schema): [string, Schema][] {
  return Object.entries(parameters.properties ?? {});
}

/** A section of the form: a group of the hints, or the parameters no
 * group shows. */
export interface Section {
  /** Empty for the parameters no group shows, when there are groups. */
  title: string;
  /** The top-level parameters it shows, in order. */
  fields: string[];
  visibleWhen?: string;
  enabledWhen?: string;
  /** Whether it shows folded until a click. */
  collapsed?: boolean;
}

/** The form's sections: the hints' groups in order, then the parameters
 * none of them shows; one untitled section without groups. */
export function sections(parameters: Schema, hints?: Hints): Section[] {
  const all = fields(parameters).map(([name]) => name);
  const groups: Section[] = (hints?.groups ?? []).map((g) => ({
    title: g.title,
    fields: (g.fields ?? []).filter((f) => all.includes(f)),
    visibleWhen: g.visibleWhen ?? undefined,
    enabledWhen: g.enabledWhen ?? undefined,
    collapsed: g.collapsed ?? false,
  }));
  const grouped = new Set(groups.flatMap((g) => g.fields));
  // What the instance uses, which the template's parameters do not have,
  // is a section of its own after the template's groups.
  const uses =
    groups.length > 0 &&
    !grouped.has(USES) &&
    parameters.properties?.[USES]?.title === "Uses";
  const rest = all.filter((f) => !grouped.has(f) && !(uses && f === USES));
  if (rest.length > 0) groups.push({ title: "", fields: rest });
  if (uses) groups.push({ title: "Uses", fields: [USES] });
  return groups;
}

/** A condition as the engine takes it: the expression between `${` and
 * its closing `}`. */
export function expression(condition: string): string {
  const text = condition.trim();
  return text.startsWith("${") && text.endsWith("}") ? text.slice(2, -1) : text;
}

/**
 * The field each refused field belongs to: the longest of `paths` it
 * starts with, on a segment's boundary; "" for one that names none of
 * them, which the form shows above its fields.
 */
export function owner(field: string, paths: string[]): string {
  let best = "";
  for (const p of paths) {
    const inside =
      field === p || field.startsWith(`${p}.`) || field.startsWith(`${p}[`);
    if (inside && p.length > best.length) best = p;
  }
  return best;
}

/** The paths of every field the form shows for `held`, a value of
 * `schema` at `path`, itself included. */
export function paths(schema: Schema, held: unknown, path: string): string[] {
  const out = [path];
  switch (shape(schema)) {
    case "object":
      for (const [name, s] of Object.entries(schema.properties ?? {})) {
        const given = isObject(held) ? held[name] : undefined;
        out.push(...paths(s, given, `${path}.${name}`));
      }
      break;
    case "list":
      (Array.isArray(held) ? held : []).forEach((v, i) => {
        out.push(...paths(schema.items ?? {}, v, `${path}[${i}]`));
      });
      break;
  }
  return out;
}

// A plain scalar: no character YAML reads as syntax, and no colon at the
// end, where it would start a mapping.
const PLAIN = /^[A-Za-z_./](?:[A-Za-z0-9_./@:-]*[A-Za-z0-9_./@-])?$/;
const RESERVED =
  /^(true|false|yes|no|on|off|y|n|null|~|[-+]?(\d|\.\d)[\d._eExXoObB+-]*|\.inf|\.nan)$/i;

function scalar(v: unknown): string {
  if (typeof v === "string") {
    return PLAIN.test(v) && !RESERVED.test(v) ? v : JSON.stringify(v);
  }
  if (v === null || v === undefined) return "null";
  return String(v as number | boolean);
}

/** `value` as YAML, in block style; strings that need it are quoted as
 * JSON, which YAML reads the same. */
export function yaml(value: unknown, indent = ""): string {
  if (Array.isArray(value)) {
    if (value.length === 0) return "[]";
    return value
      .map((v) => {
        if (isObject(v) && Object.keys(v).length > 0) {
          const block = yaml(v, `${indent}  `);
          return `${indent}- ${block.slice(indent.length + 2)}`;
        }
        return `${indent}- ${inline(v, `${indent}  `)}`;
      })
      .join("\n");
  }
  if (isObject(value)) {
    const keys = Object.keys(value);
    if (keys.length === 0) return "{}";
    return keys
      .map((k) => `${indent}${scalar(k)}:${nested(value[k], indent)}`)
      .join("\n");
  }
  return scalar(value);
}

function nested(v: unknown, indent: string): string {
  const block =
    (Array.isArray(v) && v.length > 0) ||
    (isObject(v) && Object.keys(v).length > 0);
  return block ? `\n${yaml(v, `${indent}  `)}` : ` ${inline(v, indent)}`;
}

function inline(v: unknown, indent: string): string {
  const block =
    (Array.isArray(v) && v.length > 0) ||
    (isObject(v) && Object.keys(v).length > 0);
  return block ? `\n${yaml(v, indent)}` : yaml(v);
}
