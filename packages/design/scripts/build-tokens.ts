// Generates dist/tokens.css from tokens.json: every token becomes a CSS
// custom property. The first theme sits on :root, so a page without
// data-theme is dark; other themes override only what they set.
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";

type Themed = string | Record<string, string>;
interface Token {
  name: string;
  value: Themed;
}
interface Tokens {
  name: string;
  color: { themes: { id: string }[]; tokens: Token[] };
  type: { families: Record<string, string> };
  [family: string]: unknown;
}

const root = new URL("../", import.meta.url);
const tokens = JSON.parse(
  readFileSync(new URL("tokens.json", root), "utf8"),
) as Tokens;
const [first, ...others] = tokens.color.themes.map((t) => t.id);

// "{other}" refers to another token.
const css = (value: string) => value.replace(/^\{(.+)\}$/, "var(--$1)");

function valueIn(token: Token, theme: string): string | undefined {
  return typeof token.value === "string"
    ? theme === first
      ? token.value
      : undefined
    : token.value[theme];
}

// Every family shaped {"tokens": [...]}, colour included.
const families = Object.entries(tokens)
  .filter(
    ([key, v]) =>
      key !== "type" && Array.isArray((v as { tokens?: unknown })?.tokens),
  )
  .map(([, v]) => (v as { tokens: Token[] }).tokens);

function block(theme: string): string[] {
  return families.flatMap((list) =>
    list.flatMap((token) => {
      const value = valueIn(token, theme);
      return value === undefined ? [] : [`  --${token.name}: ${css(value)};`];
    }),
  );
}

const lines = [
  `/* ${tokens.name} — generated from tokens.json by scripts/build-tokens.ts; do not edit. */`,
  `:root,\n:root[data-theme="${first}"] {`,
  `  color-scheme: ${first};`,
  ...block(first),
  ...Object.entries(tokens.type.families).map(
    ([name, stack]) => `  --font-${name}: ${stack};`,
  ),
  "}",
  ...others.flatMap((theme) => [
    `:root[data-theme="${theme}"] {`,
    `  color-scheme: ${theme};`,
    ...block(theme),
    "}",
  ]),
];

mkdirSync(new URL("dist/", root), { recursive: true });
writeFileSync(new URL("dist/tokens.css", root), lines.join("\n") + "\n");
