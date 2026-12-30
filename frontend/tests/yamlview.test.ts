// The YAML view: a text's lines with their pieces, the blocks they open,
// and which lines show while blocks are folded. Run with
// `node --test frontend/tests/`.
import assert from "node:assert/strict";
import { test } from "node:test";
import { yaml } from "../src/lib/form.ts";
import { shownLines, yamlLines } from "../src/lib/yamlview.ts";

const pod = yaml({
  apiVersion: "v1",
  kind: "Pod",
  metadata: {
    name: "web-1",
    labels: { "app.kubernetes.io/name": "web", tier: "1" },
    finalizers: ["a.example.com/clean", "b"],
  },
  spec: {
    replicas: 3,
    paused: false,
    nodeName: null,
    containers: [
      { name: "app", image: "ghcr.io/acme/web:1.2", ports: [{ port: 80 }] },
      { name: "side", args: [] },
    ],
  },
});

const pieces = (text: string) =>
  yamlLines(text).map((l) =>
    l.tokens
      .filter((t) => t.kind !== "space")
      .map((t) => `${t.kind}:${t.text}`)
      .join(" "),
  );

test("the pieces of every line give the text back", () => {
  const lines = yamlLines(pod);
  assert.equal(
    lines.map((l) => l.tokens.map((t) => t.text).join("")).join("\n"),
    pod,
  );
  assert.deepEqual(yamlLines(""), []);
});

test("a line's pieces are its key, marks and a scalar by what it is", () => {
  assert.deepEqual(
    pieces(
      [
        "kind: Pod",
        'tier: "1"',
        "replicas: 3",
        "ratio: -1.5e3",
        "paused: false",
        "nodeName: null",
        "args: []",
        "labels: {}",
        "metadata:",
        "  - name: app",
        "  - b",
        '"a: b": c',
        "url: http://x:80/y",
      ].join("\n"),
    ),
    [
      "key:kind mark:: string:Pod",
      'key:tier mark:: string:"1"',
      "key:replicas mark:: number:3",
      "key:ratio mark:: number:-1.5e3",
      "key:paused mark:: keyword:false",
      "key:nodeName mark:: keyword:null",
      "key:args mark:: mark:[]",
      "key:labels mark:: mark:{}",
      "key:metadata mark::",
      "mark:-  key:name mark:: string:app",
      "mark:-  string:b",
      'key:"a: b" mark:: string:c',
      "key:url mark:: string:http://x:80/y",
    ],
  );
});

test("a line opens the block of the lines indented deeper below it", () => {
  const lines = yamlLines(pod);
  const blocks = Object.fromEntries(
    lines.filter((l) => l.block > 0).map((l) => [l.path, l.block]),
  );
  assert.deepEqual(blocks, {
    metadata: 7,
    "metadata/labels": 2,
    "metadata/finalizers": 2,
    spec: 10,
    "spec/containers": 6,
    // An item of a list opens the rest of it.
    "spec/containers/0.name": 3,
    "spec/containers/0.name/ports": 1,
    "spec/containers/1.name": 1,
  });
  // A line that opens nothing has no block.
  assert.equal(lines[0].block, 0);
});

test("a folded block hides its lines, and what is folded inside it stays so", () => {
  const lines = yamlLines(pod);
  const text = (folded: string[]) => {
    const shown = shownLines(lines, new Set(folded));
    return lines
      .filter((_, i) => shown[i])
      .map((l) => l.tokens.map((t) => t.text).join(""));
  };
  assert.equal(text([]).length, lines.length);
  assert.deepEqual(text(["metadata", "spec"]), [
    "apiVersion: v1",
    "kind: Pod",
    "metadata:",
    "spec:",
  ]);
  assert.deepEqual(text(["metadata", "spec/containers"]).slice(2), [
    "metadata:",
    "spec:",
    "  replicas: 3",
    "  paused: false",
    "  nodeName: null",
    "  containers:",
  ]);
  // A fold inside a folded block changes nothing that shows.
  assert.deepEqual(text(["spec", "spec/containers"]), text(["spec"]));
});
