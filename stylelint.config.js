// Colour only through the design tokens: a colour literal in the app's
// or the site's styles fails the lint. The tokens themselves live in
// packages/design/, which this config does not check.
export default {
  ignoreFiles: ["**/dist/**", "**/.astro/**", "**/node_modules/**"],
  overrides: [
    {
      files: ["**/*.svelte", "**/*.astro", "**/*.html"],
      customSyntax: "postcss-html",
    },
  ],
  rules: {
    "color-no-hex": true,
    "color-named": "never",
    "function-disallowed-list": [
      "rgb",
      "rgba",
      "hsl",
      "hsla",
      "hwb",
      "lab",
      "lch",
      "oklab",
      "oklch",
      "color",
      "color-mix",
    ],
  },
};
