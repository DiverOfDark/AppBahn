// What the form says of the `${{ }}` expressions in a text.

import type { Fault, Mark, Named, Resources, Visible } from "./cel";
import type { Used } from "./form";

/** The outputs of what an instance uses, as the engine takes them. */
export function resourcesOf(uses: Record<string, Used>): Resources {
  return Object.fromEntries(
    Object.entries(uses).map(([name, used]) => [
      name,
      used.outputs?.map((o) => o.name) ?? null,
    ]),
  );
}

/** What the person may see of them: a value the instance's own view masks is
 * kept back here too. */
export function visibleOf(uses: Record<string, Used>): Visible {
  return Object.fromEntries(
    Object.entries(uses).map(([name, used]) => [
      name,
      used.outputs &&
        Object.fromEntries(
          used.outputs.map((o) => [
            o.name,
            o.secret || o.masked ? null : (o.value ?? null),
          ]),
        ),
    ]),
  );
}

/** Whether the place `at` in `text`, whose marks are `marks`, is in an
 * expression: the last bracket before it opens one. An escaped `$${{`, or
 * brackets in a quoted text, open and close none. */
export function within(text: string, marks: Mark[], at: number): boolean {
  const last = marks.findLast((m) => m.kind === "bracket" && m.span[1] <= at);
  return last !== undefined && text.slice(...last.span) === "${{";
}

/** What a name in an expression is, beside the name itself. */
export function detail(named: Named, uses: Record<string, Used>): string {
  switch (named.kind) {
    case "root":
      return "what this instance uses";
    case "resource": {
      const used = uses[named.resource];
      return [used?.kind, used?.name].filter(Boolean).join(" ");
    }
    case "output": {
      const output = uses[named.resource]?.outputs?.find(
        (o) => o.name === named.key,
      );
      return output?.secret ? "secret" : "";
    }
    case "function":
      return named.signature;
  }
}

/** The common things to do with an output, by what they are called: each
 * the expression that does it with the output at `path`. */
export const USES_OF_AN_OUTPUT: {
  title: string;
  expression: (path: string) => string;
}[] = [
  { title: "As it is", expression: (path) => path },
  {
    title: "The host name in its URL",
    expression: (path) => `url(${path}).getHostname()`,
  },
  {
    title: "The port in its URL",
    expression: (path) => `url(${path}).getPort()`,
  },
  {
    title: "The path in its URL",
    expression: (path) => `url(${path}).getEscapedPath()`,
  },
  {
    title: "Another text when it is empty",
    expression: (path) => `${path} == '' ? 'default' : ${path}`,
  },
];

/** Whether a fault only says that something could not be checked. */
export function isNote(fault: Fault): boolean {
  return fault.kind === "unknown";
}

/** What is wrong, in words for the person who writes the expression. */
export function says(fault: Fault, uses: Record<string, Used>): string {
  switch (fault.kind) {
    case "unclosed":
      return "An expression has no closing }}. For a literal ${{, write $${{.";
    case "empty":
      return "An expression is empty. For a literal ${{, write $${{.";
    case "notText":
      return "An expression gives a list or a map, not text. Pick one output, such as deps.<name>.<key>.";
    case "failed":
      return "An expression fails with these outputs.";
    case "name":
      return `${fault.name} cannot be read here: an expression reads only the outputs of what this instance uses, as deps.<name>.<key>.`;
    case "resource":
      return `Nothing under Uses is named ${fault.resource}.`;
    case "unknown":
      return `The outputs of ${called(fault.resource, uses)} are not known, so what reads them is not checked.`;
    case "output":
      return `${called(fault.resource, uses)} has no output ${fault.key}.`;
    case "invalid":
      return `An expression is not valid: ${fault.message}`;
  }
}

/** A resource by the name it is used under, with its own when it differs. */
function called(name: string, uses: Record<string, Used>): string {
  const own = uses[name]?.name;
  return own && own !== name ? `${name} (${own})` : name;
}
