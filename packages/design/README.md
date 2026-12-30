# @appbahn/design

AppBahn's design language in one package: Bauhaus engineering, functional and precise, dark by default.

- `tokens.json`: the only source of colours, type families, spacing, radii and the shadow. `pnpm --filter @appbahn/design build` generates `dist/tokens.css`; the app's and the site's builds run it first.
- `src/fonts.css`: Geist, Inter and JetBrains Mono, self-hosted; pages load nothing from another host.
- `src/base.css`: the app's element and type rules. The site keeps Starlight's and maps the tokens onto Starlight's variables instead.
- `src/assets/`: the mark (`favicon-192.png` doubles as the header mark) and the favicon set. Never recolour the mark.
- `src/theme.ts`: the dark/light switch the app and the site share.
- `src/*.svelte`: primitives, added when a screen needs one: `Button`, `IconButton`, `Glyph` (a Lucide icon drawn from markup made once, for screens that draw many), `Logo`, `EmptyState`, `Status`.

## Rules in short

- Colour only through tokens; a colour literal outside this package fails the lint. Text 4.5:1, status colours, control borders and focus rings 3:1, in both themes.
- One accent, signal amber: `accent` as a fill, `accent-text` as text or a thin line. Everything else coloured is a status.
- Hierarchy through weight, not colour: secondary text is weight 300 in `text-secondary`.
- 8px grid (`space-*`), radii of 4px at most, borders instead of shadows; `shadow-float` only on floating surfaces.
- Status is a dot and an uppercase word, never colour alone.
- Voice: state, not narration ("3 pods ready"); specific errors ("readiness probe failed: timeout 5s"); no exclamation marks, no emoji. Title Case for navigation and page titles, sentence case for buttons, UPPERCASE for status tags and labels, lowercase for ids and hostnames.
- Icons: Lucide (`@lucide/svelte`), line only, 1.5px stroke.
