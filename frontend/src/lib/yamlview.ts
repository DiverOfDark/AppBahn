// The YAML the UI writes (`yaml` of `form.ts`: block style, one key or
// list item a line, strings quoted as JSON where they need it), read back
// line by line for a view that colours it and folds its blocks. Plain
// functions, so their tests run in Node.

/** A piece of a line, by what it is. */
type YamlToken = {
  kind: "space" | "mark" | "key" | "string" | "number" | "keyword";
  text: string;
};

/** One line of a YAML text. */
export type YamlLine = {
  tokens: YamlToken[];
  /** How far it is indented, in characters. */
  indent: number;
  /** The key it sets, or `-` for an item of a list without one. */
  label: string;
  /** For a line that opens a block, the lines below it indented deeper:
   * how many there are. 0 for a line that opens none. */
  block: number;
  /** For a line that opens a block, what names it among all the lines:
   * the labels from the top down to it, each list item by its place. */
  path: string;
};

const QUOTED = /^"(?:[^"\\]|\\.)*"/;
const KEYWORD = /^(true|false|null|~)$/;
const NUMBER = /^[-+]?(\d[\d_]*)?(\.\d+)?([eE][-+]?\d+)?$/;

/** What a scalar is: a string, quoted or plain, a number, or one of
 * YAML's words; `[]` and `{}` are marks. */
function scalar(text: string): YamlToken {
  if (text === "[]" || text === "{}") return { kind: "mark", text };
  if (KEYWORD.test(text)) return { kind: "keyword", text };
  if (/\d/.test(text) && NUMBER.test(text)) return { kind: "number", text };
  return { kind: "string", text };
}

/** The key a line's text starts with, before `: ` or a `:` that ends it:
 * a quoted string or a run of anything else. */
function keyOf(text: string): string | undefined {
  const quoted = QUOTED.exec(text)?.[0];
  if (quoted) {
    const after = text.slice(quoted.length);
    return after === ":" || after.startsWith(": ") ? quoted : undefined;
  }
  if (text.endsWith(":") && !text.slice(0, -1).includes(": ")) {
    return text.slice(0, -1);
  }
  const at = text.indexOf(": ");
  return at > 0 ? text.slice(0, at) : undefined;
}

/** The lines of `text`, each with its pieces, and for each that opens a
 * block how long the block is. */
export function yamlLines(text: string): YamlLine[] {
  if (text === "") return [];
  const lines = text.split("\n").map((raw): YamlLine => {
    const indent = raw.length - raw.trimStart().length;
    const tokens: YamlToken[] = [];
    if (indent > 0) tokens.push({ kind: "space", text: raw.slice(0, indent) });
    let rest = raw.slice(indent);
    let label = "";
    while (rest === "-" || rest.startsWith("- ")) {
      tokens.push({ kind: "mark", text: rest.slice(0, 2) });
      rest = rest.slice(2);
      label = "-";
    }
    const key = keyOf(rest);
    if (key !== undefined) {
      label = key;
      tokens.push({ kind: "key", text: key }, { kind: "mark", text: ":" });
      rest = rest.slice(key.length + 1);
      if (rest.startsWith(" ")) {
        tokens.push({ kind: "space", text: " " });
        rest = rest.slice(1);
      }
    }
    if (rest !== "") tokens.push(scalar(rest));
    return { tokens, indent, label, block: 0, path: "" };
  });
  // Each block: the lines below its first that are indented deeper. And
  // each line's path, from the lines that hold it.
  const open: { indent: number; name: string; items: number }[] = [];
  lines.forEach((line, i) => {
    if (line.tokens.length === 0) return;
    while (open.length > 0 && open[open.length - 1].indent >= line.indent) {
      open.pop();
    }
    const owner = open.at(-1);
    const item = line.tokens.some((t) => t.kind === "mark" && t.text === "- ");
    const name = item
      ? `${owner ? owner.items++ : i}${line.label === "-" ? "" : `.${line.label}`}`
      : line.label;
    let end = i;
    while (
      end + 1 < lines.length &&
      (lines[end + 1].tokens.length === 0 ||
        lines[end + 1].indent > line.indent)
    ) {
      end += 1;
    }
    // Empty lines at its end are not the block's.
    while (end > i && lines[end].tokens.length === 0) end -= 1;
    line.block = end - i;
    line.path = [...open.map((o) => o.name), name].join("/");
    open.push({ indent: line.indent, name, items: 0 });
  });
  return lines;
}

/** Which lines show while the blocks `folded` names, by their paths, are
 * folded: every line but those inside one of them. */
export function shownLines(
  lines: YamlLine[],
  folded: ReadonlySet<string>,
): boolean[] {
  const shown = lines.map(() => true);
  lines.forEach((line, i) => {
    if (line.block === 0 || !shown[i] || !folded.has(line.path)) return;
    for (let j = i + 1; j <= i + line.block; j++) shown[j] = false;
  });
  return shown;
}
