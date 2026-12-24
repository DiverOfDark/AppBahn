// Terminal output as styled text: the colours and attributes of a line's
// SGR escape sequences (16 colours, 256 colours and 24-bit colour, bold,
// dim, italic, underline, strikethrough, inverse) become inline styles,
// and every other escape sequence and control character is dropped, so
// coloured logs read as they do in a terminal.

/** A run of a line's text in one style. */
export interface Segment {
  text: string;
  /** Inline CSS for the run; empty for the default style. */
  style: string;
}

/** A run of a line's text, and whether a search matches it. */
export interface Part extends Segment {
  match: boolean;
}

interface Pen {
  fg?: string;
  bg?: string;
  bold: boolean;
  dim: boolean;
  italic: boolean;
  underline: boolean;
  strike: boolean;
  inverse: boolean;
}

const RESET: Pen = {
  bold: false,
  dim: false,
  italic: false,
  underline: false,
  strike: false,
  inverse: false,
};

const ESC = "\x1b";

/** The colour of a 256-colour index: the 16 named colours come from the
 * theme, the rest are the xterm cube and grey ramp. */
function indexed(n: number): string | undefined {
  if (!Number.isInteger(n) || n < 0 || n > 255) return undefined;
  if (n < 16) return `var(--ansi-${n})`;
  if (n >= 232) {
    const v = 8 + (n - 232) * 10;
    return `rgb(${v} ${v} ${v})`;
  }
  const c = n - 16;
  const level = (x: number): number => (x === 0 ? 0 : 55 + x * 40);
  return `rgb(${level(Math.floor(c / 36))} ${level(Math.floor(c / 6) % 6)} ${level(c % 6)})`;
}

function rgb(r: number, g: number, b: number): string | undefined {
  return [r, g, b].every((v) => Number.isInteger(v) && v >= 0 && v <= 255)
    ? `rgb(${r} ${g} ${b})`
    : undefined;
}

/** The colour an extended colour sequence (38, 48) names, from its
 * arguments after the code: `5;n` or `2;r;g;b`, and how many it used.
 * In the colon form, `2:id:r:g:b` may carry a colour space id; the
 * semicolon form never does, as the next argument is another attribute. */
function extended(
  args: number[],
  colon: boolean,
): [string | undefined, number] {
  if (args[0] === 5) return [indexed(args[1] ?? -1), 2];
  if (args[0] === 2) {
    const rest =
      colon && args.length >= 5 ? args.slice(2, 5) : args.slice(1, 4);
    return [rgb(rest[0] ?? -1, rest[1] ?? -1, rest[2] ?? -1), 4];
  }
  return [undefined, 1];
}

/** The pen after the SGR sequence with parameters `params`. */
function sgr(pen: Pen, params: string): Pen {
  const next = { ...pen };
  const codes = params === "" ? ["0"] : params.split(";");
  for (let i = 0; i < codes.length; i++) {
    const code = codes[i] ?? "";
    if (code.includes(":")) {
      // ISO 8613-6 form: `38:2::r:g:b`, `38:5:n`, `4:3`.
      const sub = code.split(":").map((s) => (s === "" ? 0 : Number(s)));
      const head = sub[0];
      if (head === 38 || head === 48) {
        const [colour] = extended(sub.slice(1), true);
        if (head === 38) next.fg = colour;
        else next.bg = colour;
      } else if (head === 4) next.underline = (sub[1] ?? 1) !== 0;
      continue;
    }
    const n = code === "" ? 0 : Number(code);
    if (n === 0) Object.assign(next, RESET, { fg: undefined, bg: undefined });
    else if (n === 1) next.bold = true;
    else if (n === 2) next.dim = true;
    else if (n === 3) next.italic = true;
    else if (n === 4 || n === 21) next.underline = true;
    else if (n === 7) next.inverse = true;
    else if (n === 9) next.strike = true;
    else if (n === 22) next.bold = next.dim = false;
    else if (n === 23) next.italic = false;
    else if (n === 24) next.underline = false;
    else if (n === 27) next.inverse = false;
    else if (n === 29) next.strike = false;
    else if (n >= 30 && n <= 37) next.fg = indexed(n - 30);
    else if (n === 39) next.fg = undefined;
    else if (n >= 40 && n <= 47) next.bg = indexed(n - 40);
    else if (n === 49) next.bg = undefined;
    else if (n >= 90 && n <= 97) next.fg = indexed(n - 90 + 8);
    else if (n >= 100 && n <= 107) next.bg = indexed(n - 100 + 8);
    else if (n === 38 || n === 48) {
      const [colour, used] = extended(
        codes.slice(i + 1, i + 5).map(Number),
        false,
      );
      if (n === 38) next.fg = colour;
      else next.bg = colour;
      i += used;
    }
  }
  return next;
}

function css(pen: Pen): string {
  let fg = pen.fg;
  let bg = pen.bg;
  if (pen.inverse) {
    [fg, bg] = [bg ?? "var(--bg-surface)", fg ?? "var(--text-primary)"];
  }
  // Dim text in the default colour takes the theme's faint text colour,
  // which keeps its contrast; a dim colour is faded.
  if (pen.dim && !fg) fg = "var(--text-tertiary)";
  const out: string[] = [];
  if (fg) out.push(`color:${fg}`);
  if (bg) out.push(`background-color:${bg}`);
  if (pen.bold) out.push("font-weight:700");
  if (pen.dim && fg !== "var(--text-tertiary)") out.push("opacity:0.75");
  if (pen.italic) out.push("font-style:italic");
  const lines = [
    pen.underline && "underline",
    pen.strike && "line-through",
  ].filter(Boolean);
  if (lines.length > 0) out.push(`text-decoration:${lines.join(" ")}`);
  return out.join(";");
}

/** Whether `c` is a control character a log line should not show. */
function control(c: number): boolean {
  return (c < 0x20 && c !== 0x09) || c === 0x7f || (c >= 0x80 && c < 0xa0);
}

/** The line's runs of text in their styles, its escape sequences and
 * control characters gone. A carriage return starts the line over, as a
 * terminal's progress bar does. */
export function segments(line: string): Segment[] {
  const trimmed = line.endsWith("\r") ? line.slice(0, -1) : line;
  const text = trimmed.slice(trimmed.lastIndexOf("\r") + 1);
  if (!Array.from(text, (c) => c.charCodeAt(0)).some(control)) {
    return text === "" ? [] : [{ text, style: "" }];
  }
  const out: Segment[] = [];
  let pen: Pen = { ...RESET };
  let style = "";
  let run = "";
  const flush = (): void => {
    if (run === "") return;
    const last = out.at(-1);
    if (last && last.style === style) last.text += run;
    else out.push({ text: run, style });
    run = "";
  };
  let i = 0;
  while (i < text.length) {
    const c = text.charCodeAt(i);
    if (text[i] === ESC) {
      const kind = text[i + 1];
      if (kind === "[") {
        // CSI: parameters, intermediates, then a final byte.
        let j = i + 2;
        while (j < text.length && /[\x30-\x3f]/.test(text[j] ?? "")) j++;
        const params = text.slice(i + 2, j);
        while (j < text.length && /[\x20-\x2f]/.test(text[j] ?? "")) j++;
        const final = text[j];
        if (final === "m" && /^[\d;:]*$/.test(params)) {
          flush();
          pen = sgr(pen, params);
          style = css(pen);
        }
        i = j + 1;
      } else if (
        kind === "]" ||
        kind === "P" ||
        kind === "X" ||
        kind === "^" ||
        kind === "_"
      ) {
        // OSC and the other strings: up to BEL or ST. Their text, a
        // hyperlink's address or a window title, is not shown.
        let j = i + 2;
        while (
          j < text.length &&
          text[j] !== "\x07" &&
          !(text[j] === ESC && text[j + 1] === "\\")
        )
          j++;
        i = text[j] === "\x07" ? j + 1 : j + 2;
      } else {
        // Two- and three-byte sequences: charset designations and the like.
        let j = i + 1;
        while (j < text.length && /[\x20-\x2f]/.test(text[j] ?? "")) j++;
        i = j + 1;
      }
      continue;
    }
    if (!control(c)) run += text[i];
    i++;
  }
  flush();
  return out;
}

/** The line's text as shown: its escape sequences and control characters
 * gone. */
export function plain(line: string): string {
  return segments(line)
    .map((s) => s.text)
    .join("");
}

/** The runs cut further at each match of `needle`, in lower case, so the
 * matches can be marked. */
export function marked(runs: Segment[], needle: string): Part[] {
  if (needle === "") return runs.map((s) => ({ ...s, match: false }));
  const whole = runs.map((s) => s.text).join("");
  const lower = whole.toLowerCase();
  // The matches' ranges, in the line's text.
  const ranges: [number, number][] = [];
  for (
    let at = lower.indexOf(needle);
    at >= 0;
    at = lower.indexOf(needle, at + needle.length)
  ) {
    ranges.push([at, at + needle.length]);
  }
  const out: Part[] = [];
  let start = 0;
  for (const run of runs) {
    const end = start + run.text.length;
    let at = start;
    for (const [from, to] of ranges) {
      if (to <= at || from >= end) continue;
      if (from > at)
        out.push({
          text: whole.slice(at, from),
          style: run.style,
          match: false,
        });
      const stop = Math.min(to, end);
      out.push({
        text: whole.slice(Math.max(from, at), stop),
        style: run.style,
        match: true,
      });
      at = stop;
    }
    if (at < end)
      out.push({ text: whole.slice(at, end), style: run.style, match: false });
    start = end;
  }
  return out;
}
