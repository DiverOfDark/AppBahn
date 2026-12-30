// One ESLint setup for frontend/ and site/. Every rule is an error: `pnpm lint`
// runs with --max-warnings 0. Disable a rule only here, with the reason.
import js from "@eslint/js";
import prettier from "eslint-config-prettier";
import astro from "eslint-plugin-astro";
import svelte from "eslint-plugin-svelte";
import globals from "globals";
import ts from "typescript-eslint";

export default ts.config(
  {
    ignores: [
      "**/dist/",
      "**/.astro/",
      "**/node_modules/",
      "**/test-results/",
      "**/playwright-report/",
      // Generated from the backend's OpenAPI document before every check
      // and build.
      "frontend/src/lib/api/schema.d.ts",
    ],
  },
  js.configs.recommended,
  ...ts.configs.recommended,
  ...svelte.configs.recommended,
  ...astro.configs.recommended,
  prettier,
  ...svelte.configs.prettier,
  {
    languageOptions: { globals: { ...globals.browser, ...globals.node } },
  },
  {
    files: ["**/*.svelte", "**/*.svelte.ts"],
    languageOptions: { parserOptions: { parser: ts.parser } },
  },
  {
    // The API client's types are the ones generated from the backend's
    // OpenAPI document, so a backend change the UI does not follow fails the
    // type check: a type of its own would hide it.
    files: ["frontend/src/lib/api.ts"],
    rules: {
      "no-restricted-syntax": [
        "error",
        ...[
          "TSInterfaceDeclaration",
          "TSEnumDeclaration",
          "TSTypeAliasDeclaration[typeAnnotation.type!='TSIndexedAccessType']",
        ].map((selector) => ({
          selector,
          message:
            'The API client declares no type of its own: alias a generated one, components["schemas"][…] from ./api/schema.',
        })),
      ],
    },
  },
  {
    // Draws the markup Lucide's own component made for an icon, never text
    // from a person or the backend.
    files: ["packages/design/src/Glyph.svelte"],
    rules: { "svelte/no-at-html-tags": "off" },
  },
);
