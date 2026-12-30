---
name: AppBahn
description: The web UI of AppBahn, a development platform built out of your cluster and the operators you already run.
colors:
  bg-base: "oklch(13% 0.01 260)"
  bg-surface: "oklch(17% 0.008 260)"
  bg-raised: "oklch(22% 0.008 80)"
  bg-overlay: "oklch(25% 0.01 260)"
  text-primary: "oklch(93% 0.005 80)"
  text-secondary: "oklch(74% 0.01 260)"
  text-tertiary: "oklch(65% 0.01 260)"
  accent: "oklch(80% 0.16 80)"
  accent-hover: "oklch(85% 0.18 80)"
  accent-muted: "oklch(45% 0.08 80)"
  accent-fg: "oklch(15% 0.01 80)"
  accent-text: "oklch(80% 0.16 80)"
  status-ready: "oklch(70% 0.14 145)"
  status-degraded: "oklch(75% 0.14 80)"
  status-error: "oklch(65% 0.18 25)"
  status-pending: "oklch(65% 0.10 260)"
  status-stopped: "oklch(54% 0.01 260)"
  status-building: "oklch(70% 0.12 260)"
  border: "oklch(25% 0.005 260)"
  border-strong: "oklch(35% 0.005 260)"
  border-control: "oklch(54% 0.005 260)"
typography:
  h1:
    fontFamily: "Geist, 'Geist Sans', -apple-system, BlinkMacSystemFont, sans-serif"
    fontSize: "36px"
    fontWeight: 700
    lineHeight: 1.2
    letterSpacing: "-0.02em"
  h2:
    fontFamily: "Geist, 'Geist Sans', -apple-system, BlinkMacSystemFont, sans-serif"
    fontSize: "28px"
    fontWeight: 600
    lineHeight: 1.2
    letterSpacing: "-0.015em"
  h3:
    fontFamily: "Geist, 'Geist Sans', -apple-system, BlinkMacSystemFont, sans-serif"
    fontSize: "22px"
    fontWeight: 600
    lineHeight: 1.2
    letterSpacing: "-0.01em"
  h4:
    fontFamily: "Geist, 'Geist Sans', -apple-system, BlinkMacSystemFont, sans-serif"
    fontSize: "18px"
    fontWeight: 600
    lineHeight: 1.2
  h5:
    fontFamily: "Geist, 'Geist Sans', -apple-system, BlinkMacSystemFont, sans-serif"
    fontSize: "16px"
    fontWeight: 600
    lineHeight: 1.2
  body:
    fontFamily: "Inter, -apple-system, BlinkMacSystemFont, sans-serif"
    fontSize: "14px"
    fontWeight: 400
    lineHeight: 1.5
  body-secondary:
    fontFamily: "Inter, -apple-system, BlinkMacSystemFont, sans-serif"
    fontSize: "14px"
    fontWeight: 300
    lineHeight: 1.5
  label:
    fontFamily: "Inter, -apple-system, BlinkMacSystemFont, sans-serif"
    fontSize: "12px"
    fontWeight: 500
    lineHeight: 1.5
    letterSpacing: "0.08em"
  mono:
    fontFamily: "'JetBrains Mono', ui-monospace, 'SF Mono', Menlo, monospace"
    fontSize: "13px"
    fontWeight: 400
    lineHeight: 1.5
  log-line:
    fontFamily: "'JetBrains Mono', ui-monospace, 'SF Mono', Menlo, monospace"
    fontSize: "13px"
    fontWeight: 400
    lineHeight: 1.45
  status-tag:
    fontFamily: "Inter, -apple-system, BlinkMacSystemFont, sans-serif"
    fontSize: "11px"
    fontWeight: 500
    lineHeight: 1.2
    letterSpacing: "0.06em"
rounded:
  radius-input: "2px"
  radius-card: "4px"
  radius-btn: "4px"
spacing:
  space-1: "8px"
  space-2: "16px"
  space-3: "24px"
  space-4: "32px"
  space-6: "48px"
  space-8: "64px"
components:
  button-primary:
    backgroundColor: "{colors.accent}"
    textColor: "{colors.accent-fg}"
    rounded: "{rounded.radius-btn}"
    padding: "0 16px"
    height: "32px"
  button-primary-hover:
    backgroundColor: "{colors.accent-hover}"
    textColor: "{colors.accent-fg}"
  button-secondary:
    backgroundColor: "transparent"
    textColor: "{colors.text-primary}"
    rounded: "{rounded.radius-btn}"
    padding: "0 16px"
    height: "32px"
  button-secondary-hover:
    textColor: "{colors.accent-text}"
  button-danger:
    backgroundColor: "transparent"
    textColor: "{colors.status-error}"
    rounded: "{rounded.radius-btn}"
    padding: "0 16px"
    height: "32px"
  button-danger-hover:
    backgroundColor: "{colors.bg-raised}"
    textColor: "{colors.status-error}"
  button-ghost:
    backgroundColor: "transparent"
    textColor: "{colors.text-secondary}"
    rounded: "{rounded.radius-btn}"
    padding: "0 16px"
    height: "32px"
  button-ghost-hover:
    backgroundColor: "{colors.bg-raised}"
    textColor: "{colors.text-primary}"
  icon-button:
    backgroundColor: "transparent"
    textColor: "{colors.text-secondary}"
    rounded: "{rounded.radius-btn}"
    size: "32px"
  input:
    backgroundColor: "{colors.bg-base}"
    textColor: "{colors.text-primary}"
    typography: "{typography.mono}"
    rounded: "{rounded.radius-input}"
    padding: "0 8px"
    height: "32px"
  status:
    textColor: "{colors.text-primary}"
    typography: "{typography.label}"
  nav-item-active:
    backgroundColor: "{colors.bg-raised}"
    textColor: "{colors.text-primary}"
    padding: "8px"
  tab-active:
    textColor: "{colors.text-primary}"
    padding: "8px 0"
  panel:
    backgroundColor: "{colors.bg-surface}"
    rounded: "{rounded.radius-card}"
    padding: "16px"
  command-palette:
    backgroundColor: "{colors.bg-overlay}"
    textColor: "{colors.text-primary}"
    rounded: "{rounded.radius-card}"
    width: "640px"
  empty-state:
    backgroundColor: "{colors.bg-surface}"
    rounded: "{rounded.radius-card}"
    padding: "48px 24px"
  canvas-node:
    backgroundColor: "{colors.bg-surface}"
    textColor: "{colors.text-primary}"
    rounded: "{rounded.radius-card}"
    padding: "8px"
    width: "248px"
    height: "80px"
  canvas-handle:
    backgroundColor: "{colors.bg-raised}"
    textColor: "{colors.text-primary}"
    typography: "{typography.mono}"
    rounded: "{rounded.radius-input}"
    padding: "0 8px"
    height: "20px"
  canvas-edge:
    textColor: "{colors.border-control}"
  canvas-edge-pending:
    textColor: "{colors.accent-text}"
  canvas-edge-struck:
    textColor: "{colors.text-tertiary}"
  canvas-tree-row:
    backgroundColor: "{colors.bg-surface}"
    typography: "{typography.mono}"
    padding: "0 8px"
    height: "32px"
---

# Design System: AppBahn

The source of every value below is `packages/design/tokens.json`; this file explains how the web UI uses them. Frontmatter colours are the dark theme, which the UI opens in. Each token has a light value in `tokens.json`, and both themes meet the same contrast rules. When this file and `tokens.json` disagree, `tokens.json` wins and this file is out of date.

## Overview

**Creative North Star: "The Signal Box"**

A railway signal box runs a whole line from one quiet room. The panel is dark and plain; the layout of the track is drawn in thin lines; one amber lamp marks the lever to pull, and coloured lamps light up only to say what state a section is in. Nothing is lit for decoration, because a lit lamp means something. The AppBahn UI works the same way: a calm dark surface, structure drawn with 1px rules instead of boxes and shadows, one amber accent for the action that matters, and colour otherwise reserved for status.

The panel is read under pressure, so hierarchy comes from weight and position, not from colour or size jumps. Labels are small, uppercase and tracked like engraved plates; values that a person copies (ids, hostnames, connection strings) are set in mono. Lists and the catalog breathe on the 8px grid; the places where a developer reads detail (logs, the resource tree, YAML) are dense and ordered like an instrument.

This is not a generic SaaS dashboard (no gradients, pill buttons, KPI tiles, rounded cards with drop shadows), not a Kubernetes console (no grey walls of every field, no health shown by colour alone), not a neon dev tool (no purple glow, glassmorphism or glowing borders), and not terminal cosplay (mono is for data, not for the whole interface).

**Key Characteristics:**

- Dark by default, with a warm off-white light theme of equal standing.
- One accent, signal amber; every other colour is a status.
- Flat: four tonal background layers and 1px borders; one shadow, for floating surfaces only.
- Corners of 4px at most; nothing pill-shaped.
- Hierarchy through weight: secondary text is weight 300, not a paler colour alone.
- Status is always a dot and an uppercase word.

## Colors

A near-black blue-grey panel, warm off-white text, one amber lamp and five signal colours.

### Primary

- **Signal Amber** (`accent`, oklch(80% 0.16 80); light oklch(65% 0.16 80)): the one accent. Primary button fill, active navigation marker, the active tab rule, range and checkbox accents. Hover deepens to **Lit Amber** (`accent-hover`).
- **Amber Ink** (`accent-text`; dark equals `accent`, light oklch(51% 0.12 70)): amber used as text or a thin line: links, focus ring, the active nav item's text, the selected row's inset rule, a secondary button on hover. Reaches 4.5:1 on every background layer.
- **Amber Shade** (`accent-muted`): search-match highlight in logs, accent badge borders. Never a text colour.
- **Lamp Black** (`accent-fg`, oklch(15% 0.01 80) in both themes): text on an amber fill.

### Status

- **Green Signal** (`status-ready`): `READY`.
- **Caution Amber** (`status-degraded`): `DEGRADED`; the left rule of a warning.
- **Stop Red** (`status-error`): `ERROR`; error text under a field; destructive text.
- **Queue Blue** (`status-pending`): `PENDING`; the dot pulses.
- **Work Blue** (`status-building`): `BUILDING`; info rules; the dot pulses.
- **Dark Lamp** (`status-stopped`): `STOPPED`, drawn as a hollow 1.5px ring, never a fill.

### Terminal

- **Terminal colours** (`ansi-0` to `ansi-15`): the 16 colours of a terminal, for coloured log output only. Each reaches 4.5:1 on every background layer in both themes, so black and white turn grey where they would vanish, and in light the bright colours are the darker ones. 256-colour and 24-bit colours a log asks for are drawn as asked. Dim text without a colour of its own is Stencil.

### Neutral

- **Panel** (`bg-base`): page background, the bottom layer; also the inside of inputs.
- **Bench** (`bg-surface`): cards, panels, the form panel, empty states, log and YAML blocks.
- **Lever** (`bg-raised`): hover on a surface or a nav item, the active nav item, the selected row or option, icon tiles.
- **Overlay** (`bg-overlay`): every floating surface (the command palette, New, the project switcher, action dialogs), with the shadow.
- **Plate White** (`text-primary`), **Engraving** (`text-secondary`, set at weight 300), **Stencil** (`text-tertiary`, labels, column headers, masked secrets).
- **Track Line** (`border`, quiet 1px), **Rail** (`border-strong`, sectioning 1px), **Control Edge** (`border-control`, the 1px edge that marks an input, a secondary button or a key cap; 3:1 on every layer).

### Named Rules

**The One Lamp Rule.** Signal Amber marks the one action that matters on a screen, and Amber Ink marks where you are. If two things on a screen are amber fills, one of them is wrong; repeated row actions are secondary buttons or quiet links, never amber.

**The Lamps Mean State Rule.** Green, red, blue and caution amber appear only as status. They are never decoration, never a category colour, and never the only carrier of meaning: every status dot sits beside its uppercase word.

**Expressions.** In a value that holds `${{ }}` expressions, only ink tells the parts apart, never a lamp: names in Amber Ink, brackets in `text-tertiary`, text and numbers in `text-secondary`, functions in weight 600. A fault is a wavy Stop Red underline with its message under the field; what could not be checked is a dotted `text-tertiary` one. The value the text has now stands under the field in mono, `text-secondary`, hidden parts as `••••`. The braces button beside the field opens the insert helper in the page's flow, a bordered panel, never over the field.

**The No Literal Rule.** Styles use `var(--token)` for every colour. A colour literal outside `packages/design/` fails the lint.

## Typography

**Heading Font:** Geist (fallbacks: Geist Sans, system sans), for page, section and panel titles.
**Body Font:** Inter (fallback: system sans), for everything a person reads or clicks.
**Mono Font:** JetBrains Mono (fallbacks: ui-monospace, SF Mono, Menlo), for data: names of instances, ids, hostnames, values in inputs, logs and YAML. Logs fall back to the platform's colour emoji font for emoji.

All three are self-hosted; a page requests no font from another host.

### Hierarchy

- **h1** (700, 36px, 1.2, -0.02em): page titles; the project page and an instance page set theirs at 28px.
- **h2** (600, 28px, 1.2, -0.015em): section titles.
- **h3** (600, 22px, 1.2, -0.01em): sub-sections and dialog titles.
- **h4** (600, 18px, 1.2): panel groups, secondary section titles.
- **h5** (600, 16px, 1.2): panel titles, empty-state titles.
- **body** (400, 14px, 1.5): the base size of the app.
- **body-secondary** (300, 14px, 1.5, in `text-secondary`): supporting lines under titles, help text.
- **label** (500, 12px, 1.5, 0.08em, uppercase, `text-tertiary`): column headers, field captions, fact labels. 12px is the floor for any text.
- **mono** (400, 13px, 1.5): ids, hostnames, inputs, inline code.
- **log-line** (400, 13px, 1.45, pre-wrap): log output.
- **status-tag** (500, 11px, 1.2, 0.06em, uppercase): tags and badges inside dense rows.

**The Weight Not Colour Rule.** A secondary line is weight 300 in `text-secondary`; a name is weight 500. Do not make hierarchy out of extra sizes or extra colours.

**The Casing Rule.** Title Case for navigation and page titles, sentence case for buttons, UPPERCASE for status words and labels, lowercase for ids and hostnames.

## Layout

- **Shell:** a sticky 48px top bar over one main column, separated by a 1px `border` line. No sidebar. On the left, the logo (which opens the project page), a slash in `border-strong`, and the project switcher on every page, then "Platform" on the platform's pages; on the right, Search, the Platform link (only for those who may create templates), the theme switch, the user's name and Sign out. Main is at most 1440px wide, centred, with 32px (`space-4`) padding, and the bar's content is held to the same width and padding, so its edges line up with the page's; on the project page both run edge to edge.
- **Grid:** a strict 8px grid (`space-1` 8px, `space-2` 16px, `space-3` 24px, `space-4` 32px, `space-6` 48px, `space-8` 64px). No 12px, no 20px. Controls (buttons, icon buttons, inputs, selects) share one height, 32px (`space-4`), with horizontal padding only, so they line up in any row; a key stacked over its label has no gap, the line height spaces it.
- **Rhythm:** a page head (title and one secondary line) then `space-3` before content; sections end with `space-4`.
- **Density:** lists, the catalog and the instance overview use 16px cell padding and breathe. Logs, the resource tree, events and YAML are dense: mono at 13px, tight line height, inside a bordered `bg-surface` block that scrolls on its own (logs fill the screen below the controls, at least 20rem).
- **Scrollbars:** thin, in `border-strong` on a transparent track, set once in `base.css` for every element; never the platform's grey bars with arrows.
- **Project page:** the canvas fills the window below the top bar, edge to edge, under a 48px toolbar with a 1px `border` rule; a 32px footer below it holds the canvas's messages and Svelte Flow's credit. Details open in a sidebar docked at the canvas's right, as tall as the canvas: `bg-surface`, a 1px `border-strong` left edge, no shadow, 560px wide at first and resizable from 480px to half the window by its edge, which shows a 1px Amber Ink line on hover; the canvas narrows beside it. Below 640px it is a sheet over the whole screen. It holds a node's view, an object of its tree, an instance's form, an edge's env mapping, or Activity.
- **Instance page:** Overview in two columns, the main one and a 22rem one for what it uses and what uses it; one column below 1100px.
- **Create:** the form in one column in a panel at the right of the screen, up to 720px wide, with the YAML preview folded under it; the panel's head and its actions stick to its top and bottom while the form scrolls.
- **Facts:** key/value summaries use an auto-fit grid of columns at least 10em wide.
- **Screen size:** the UI is designed for desktop and laptop screens, and every page shows without horizontal scrolling at 390px: below 640px the top bar's buttons keep their icons only, tables become stacked rows, and the palette, New and the form panel go full width.

## Elevation & Depth

Flat by doctrine. Depth comes from four tonal layers (`bg-base`, `bg-surface`, `bg-raised`, `bg-overlay`) and from 1px borders. Panels, cards and code blocks get a border, never a shadow.

**Shadow Vocabulary:**

- **shadow-float** (dark: `0 8px 24px -4px oklch(0% 0 0 / 0.45), 0 2px 6px -2px oklch(0% 0 0 / 0.35)`; light: the same at 0.12 and 0.08): modals, dropdowns and the command palette, together with a `border-strong` edge.

**The One Shadow Rule.** Only a surface that floats above the page casts a shadow. If it sits in the page flow, it gets a border instead.

## Shapes

- **Radii:** 2px (`radius-input`) for inputs, chips, badges and key caps; 4px (`radius-card`, `radius-btn`) for panels, dialogs and buttons. The mark takes 2px. Nothing above 4px, nothing pill-shaped; the status dot is an 8px square with 4px corners.
- **Lines:** 1px borders everywhere; 2px for a marker, never down one side of a box: "you are here" in Amber Ink is the active tab's underline and a focused field's bottom rule; a selected row or option is a `bg-raised` tint; a warning keeps its Caution Amber left rule; 1.5px for icon strokes and the hollow `STOPPED` ring.
- **Dashed:** the 1px dashed `border-strong` outline of the empty state, which reads as "nothing placed here yet"; on the canvas, what is not yet or not here: a granted node and its edge, a pending edge, its label and tag, a node in its move mode, and the line a dragged slot draws.

## Components

### Buttons

Plain, rectangular levers; sentence-case labels in Inter 500 at 13px.

All share the 32px control height, 16px horizontal padding and 4px corners. A link that acts as a button takes the same global classes (`button secondary`).

- **Primary:** Signal Amber fill, Lamp Black text. Hover lifts to Lit Amber. One per screen.
- **Secondary (default):** transparent with a 1px `border-control` edge and `text-primary`. Hover turns edge and text to Amber Ink. Repeated row actions (Create in the catalog, Edit and Open on an instance) use it.
- **Ghost:** transparent, `text-secondary`, for toolbars. Hover fills `bg-raised` and brightens to `text-primary`.
- **Danger:** transparent with a Stop Red edge and text, for the confirmation of an action that destroys something. Hover fills `bg-raised`. Never amber. The action itself waits in a menu, not beside the everyday ones.
- **More actions:** a 32px square secondary button with an ellipsis icon that opens a popover menu on `bg-overlay` with a `border-strong` edge and `shadow-float`, anchored under its right edge; items are full-width rows with 2px corners that fill `bg-raised` on hover, and a destroying item is in Stop Red. On an instance page it holds Delete.
- **Disabled:** stays readable rather than fading: `text-tertiary` and a not-allowed cursor; the outlined variants keep a quiet `border` edge on transparent, and a ghost stays edgeless. A disabled action names the permission it lacks in visible text next to it, tied to it with `aria-describedby`.
- **Icon button:** 32px square, one Lucide icon at 16px with a 1.5px stroke, `text-secondary`; hover fills `bg-raised`; disabled drops to `text-tertiary`. Its label is its accessible name and tooltip.

### Inputs

Data entry looks like data: mono 13px on `bg-base`, 1px `border-control`, 2px corners, 32px tall with 8px horizontal padding (textareas grow, with 8px padding all round). The styles are global in `base.css`, never copied into a screen. Selects use the body font. Checkboxes, radios and sliders take `accent-color: accent`. A field's label is the schema's title when it has one, with the key under it in mono, or else the parameter's name in words; required fields carry an uppercase `REQUIRED` label. A value that cannot change shows as text: the input drops its edge and fill. A map of names to values lists one row per entry in two columns, with "Name" and "Value" once above them in 12px `text-tertiary`, and an icon button to remove each. Help text is 13px `text-secondary` under the field; an error is 13px Stop Red text under the field, and the field's edge turns Stop Red. Help and errors are tied to the control with `aria-describedby`, an invalid control has `aria-invalid`, and after a refusal focus moves to the first invalid control. Grouped fields sit in a 1px `border` fieldset with 16px padding.

### Status

A signal dot and its uppercase word, never colour alone: 8px dot with 4px corners in the status colour, 8px gap, the word in Inter 500 12px at 0.08em, in `text-primary`. `PENDING` and `BUILDING` pulse (opacity to 0.35 over 1.4s) unless motion is reduced; `STOPPED` is a hollow ring. Every screen takes the word from the status, so the same state always reads the same.

### Navigation

- **Project switcher:** a ghost button with the namespace and an up-down chevron; it opens a popover on `bg-overlay` with a filter field and the namespaces in two groups under 12px `text-tertiary` headings, "With apps and resources" and "Other namespaces", whose names are `text-secondary`; the current one is checked. The browser remembers the namespace, so links, new tabs and visits open on it.
- **Breadcrumb:** on an instance page and the platform's templates, the project's name as a `text-secondary` link that turns Amber Ink and underlined on hover, a slash and the page's name, 13px `text-tertiary`.
- **Links in lists:** names that open a view (in Uses, Used by and the project page) are `text-primary` without an underline, Amber Ink and underlined on hover; only addresses outside the app are Amber Ink at rest.
- **Platform link:** a ghost button with the layers icon; on the platform's pages it is `bg-raised`.
- **Tabs (instance page):** Overview, Logs (only for an instance that runs pods), Activity, Kubernetes; text links in `text-secondary` over a 1px `border` baseline; hover brightens to `text-primary`; the current tab is `text-primary` weight 500 with a 2px Amber Ink underline.

### Tables

Full-width, collapsed borders. Headers are labels (12px uppercase `text-tertiary`) over a 1px `border-strong` rule; cells have 16px padding and a 1px `border` bottom rule. Rows do not highlight on hover, since only the links in them act; the selected row is `bg-raised`, its title in Amber Ink. On the platform's templates, one State column says whether a template can be used, as a status with a few words, and a column counts its instances in tabular figures; the kind's group shows only when it differs from most templates'. Unavailable rows (operator missing) drop to `text-secondary`, offer no Create, and their install hint wraps in its code block rather than scrolling. Rows that need attention sort first, and a message shows only when it says something the status does not. Stacked tables of one kind share fixed column widths so their columns line up. Long lists have a filter above them (`/` focuses it).

### Panels and code blocks

1px `border`, 4px corners, 16px padding, no shadow. Code, YAML, commands and logs use the global `.code-block`: `bg-surface`, 1px `border`, 4px corners, 8px × 16px padding, scrolling horizontally rather than wrapping. A log line a JSON logger wrote reads as its time and its other fields in `text-tertiary`, its level in uppercase (Caution Amber for warnings, Stop Red for errors) and its message in `text-primary`. The controls above the logs keep a pod picker only for several pods, and a ghost "Copy kubectl command" button with the command as its tooltip.

### Project page

The toolbar: the project's name (Geist 600, 18px), the environment and namespace in 13px `text-secondary`, the counts ("1 app · 4 resources"), and the "not ready" count as a 32px secondary-style button with the locate icon; on the right, Activity, Overview, Tidy layout and Legend as ghost buttons (`bg-raised` while open or pressed), Compare, "?" (a ghost icon link to the canvas's guide on appbahn.cloud, in a new tab) and New. Legend opens a popover under it, `bg-overlay`, `border-strong`, `shadow-float`, 384px wide, each row a mark drawn as the map draws it (a dashed node, a slot's handle, `+ uses`, a pending edge, a struck edge, each status) beside a 14px sentence. Below 640px the buttons keep their icons and the counts give way to the "not ready" button.

Activity, in the sidebar, is a list of 8px status dots (`STOPPED` a hollow ring), each with the instance's name in 600, what changed, cut to two lines with a 12px Amber Ink "More" after it, and a 12px line of template and time; ages read as people say them: "12m ago", "1h 42m ago", "3d ago".

### Project canvas

The canvas is a signal box's track diagram: dark bench, thin neutral track, and a lamp only where something is selected, moving, waiting or broken.

- **Map:** always at 100%, in a box that scrolls natively with the thin scrollbars of every scroll box, on `bg-base`; the map starts 64px from the top left.
- **Grid:** 2px `border-strong` dots on 16px steps over the nodes and two steps more, and no further, so the map's edge shows. Every node stands on it.
- **Node:** 248 × 80, `bg-surface`, a 1px `border-strong` edge, 4px corners, 8px padding; a 32px icon tile (as in rows), then three lines spaced by their line height: the name (an app's in Inter 600, a resource's in 500) and its status; its template's title, version and columns in 12px `text-secondary`, separated by `·` in `text-tertiary`, one line cut with one ellipsis where the node ends; and its address in 12px weight 500, cut with an ellipsis, or why it is not ready, a few words in 12px `text-secondary` at weight 300. Under the pointer or with the focus inside, its edge is `border-control`, never amber; the focus ring is the 2px ring of every control. A granted node is `bg-base` with a dashed `border-control` edge. One whose reason is a failure is `ERROR` with a Stop Red edge. Wire and Move are 32px icon buttons 8px inside its bottom right corner; Move shows on hover, on the focus and in the move mode, and the lines keep 40px clear of them.
- **Selection:** the selected node's edge is 1px Amber Ink. In its move mode a node's edge is dashed Amber Ink, with a 20px `bg-raised` line 8px above it saying how to move it.
- **Handle:** a slot's handle stands just outside the node's right edge: 20px tall, 8px padding, `bg-raised`, a 1px `border-control` edge, 2px corners, the slot in mono 12px weight 500 (`+ uses` for the slot `*`). It turns Amber Ink under the pointer and while dragged; one the person may not fill has a `border-strong` edge.
- **Edge:** track, 1px `border-control`, straight runs and 4px corners, leaving its handle to the right and entering the side of what it uses that faces the handle (its left, else its top or bottom), with a 16px lead at each end and a closed arrowhead; under the pointer, `text-secondary`. An edge to a granted node is dashed 6 4. The handle names the slot, so an edge has no label, except an entry of the slot `*`: a mono 12px label, 8px padding, `bg-raised`, a 1px `border-strong` edge, 2px corners.
- **Pending edge:** a slot a change fills is a dashed (6 4) Amber Ink edge with its own Amber Ink arrowhead and a dashed Amber Ink label `pending` in Inter; a node with changes waiting has a 20px tag on its top edge, `bg-surface` with a 1px dashed Amber Ink border and "1 pending" in 12px Amber Ink.
- **Struck edge:** a slot a change empties keeps its edge in `text-tertiary`, its label struck through in `text-secondary`.
- **Wiring:** the line a dragged slot draws is the same track, dashed Amber Ink, 1px. A node that takes the slot turns its edge Amber Ink on `bg-raised`; one that refuses it keeps its opacity, with a `border` edge and its text and icon in `text-tertiary`, still at 4.5:1.
- **Guides:** while a node is dragged, or in its move mode, a 1px Amber Ink line runs along each edge or centre line it shares with another node, one grid step past them.
- **Tree:** the selected node's tree unfolds 32px right of its slots: a `bg-surface` box with a 1px `border-strong` edge and 4px corners, 320px wide. Each row is 32px tall, indented 16px a level: a 16px Lucide kind icon in `text-secondary`, the name in mono 13px and the status; a fold row ("Pod ×3", Inter 500) has a chevron; the selected row is `bg-raised`, its name in Amber Ink. Owner lines are 1px `text-tertiary` elbows, never the edges' colour. The nodes to its right slide over by a 320ms ease-out and back, and jump under reduced motion.
- **Sidebar:** docked at the canvas's right, as tall as it: `bg-surface`, a 1px `border-strong` left edge, no shadow, 560px at first, 480px to half the window by its 9px splitter, which shows a 1px Amber Ink line on hover; below 640px a sheet over the screen. A node's view lists what it uses, each with a quiet 12px "Env mapping" link in `text-secondary`.
- **Minimap:** while the map is larger than the view, at most 192 × 128, 16px inside the bottom right corner: `bg-surface`, 1px `border-strong`, 4px corners, each node a square in its status colour (`STOPPED` a hollow ring), the view outlined in 1px Amber Ink.
- **Badges:** a node not ready outside the view has a badge 8px inside that edge: 192 × 32, `bg-surface`, 1px `border-strong`, 4px corners, an arrow pointing to it, its name in 500 and its status.
- **Hint:** until dismissed, 16px inside the view's top right corner on a canvas with a slot the person may fill: `bg-surface`, 1px `border-strong`, 4px corners, the cable icon, "Drag a slot onto what it should use" in 13px and a Dismiss icon button.
- **Overview:** the whole map scaled to fit, with a zoom-in cursor; nothing in it moves or wires.
- **Footer:** 32px under the canvas, a 1px `border` rule: the canvas's messages, Undo (a ghost button with the undo icon) while there is a move to undo, and Svelte Flow's credit in 12px `text-secondary`.
- **Lamp:** New is the page's primary button; while changes wait, the pending changes' Review takes the one amber fill and New turns secondary. The bar's dot is Queue Blue, Stop Red once a change failed.
- **Screen readers:** each node's link is described by why it is not ready and what it uses and what uses it ("uses orders-db as db; used by admin"), in visually hidden text; edges stay out of the Tab order, reached from the node's view.

### Icon tiles

A template's instances show its icon from a fixed set (app, cron, database, cache, queue, stream, bucket, volume, secret, generic), a Lucide line icon in a `bg-raised` square with 4px corners: 32px in rows and on the canvas's nodes, which are as dense as rows, 40px in card and page heads.

### New

A dialog like the palette, 560px wide, with a borderless query field ("What do you need?"), the namespace it creates in, and the usable templates by category (Apps, Data, Messaging, Config, Other), each an icon tile, its title in 500, and its description in 13px `text-secondary`; versions are the platform team's and stay on the platform's pages. The selected option is `bg-raised`. Templates that cannot be used fold under a `<details>` with the reason. N opens it on a project's pages.

### Form panel

The Create and Edit form opens in a modal panel at the right, full height, up to 720px wide, `bg-surface` with a 1px `border-strong` left edge and `shadow-float`, over the same backdrop as the palette; a close icon button sits top right. Its head is the template's icon tile, "New <title>" or "Edit <name>" at 22px, and a secondary line with the namespace and the template. Labels are the schema's title, or the parameter's name in words. A group the template marks collapsed, and a nested object with nothing set, fold under their title with a chevron that turns a quarter when open; a folded group opens by itself when a field in it is refused. The YAML disclosure has the same chevron. The focus starts on the name of a new instance, and on the first field that can change when editing.

### Instance page

The page answers the developer's question first: the head (icon tile, name, status, why it is not ready, its few words in 500 and the rest in `text-secondary`, the address as an Amber Ink link, then a line of template title, columns and age, with Open, Edit and More actions), then the template's notes (an info icon and the message, `text-secondary`) and the conditions that need attention (their status and message), each a bordered `bg-surface` row, then Outputs (each by its label, or by its key without one; Reveal and Copy beside each value; an empty value reads `–` and has no Copy; a value longer than 60 characters shows on one line with an ellipsis and all of it in its tooltip; Copy is announced), then Running, one line of a status and the ready pods with a quiet "Details" link, then what it shares, with what it uses and what uses it in the side column. Sections are bordered `bg-surface` panels with 16px titles in the body font. The Kubernetes tab holds the CRD, template, generation and binding Secret, then the workload cards, the tree of objects, the volumes and the conditions, each in its panel. Activity holds a list of changes, each an 8px status dot, what changed and when, above the table of Kubernetes events. Conditions are a dense table (Type, Status, Reason, Message, Since); the ones that need attention come first with their status, and the healthy ones fold under a `<details>` such as "4 conditions OK". A message longer than 160 characters folds to its first line; one that holds a template's expression folds whole under "The template's expression" and opens in mono. No other screen shows a template's expression. The instance's state is a polite live region, so its change to `READY` is announced. Logs follow new lines only while the view is at the bottom; scrolled up, a ghost "Jump to newest" button brings it back.

### Command palette (signature)

The switchboard of the signal box: opened with ⌘K on a Mac, Ctrl+K elsewhere, or the Search button in the top bar (a ghost button with its key cap), it searches resources and runs actions: on an instance page it can copy each output, open logs, edit and delete, each disabled with the permission it takes when not allowed. 640px wide, `bg-overlay`, 1px `border-strong`, 4px corners, `shadow-float`, over a `bg-base` backdrop at 0.7 opacity. The query field is borderless body text at 16px whose bottom rule becomes a 2px Amber Ink rule on focus. Options are rows with 4px corners; the selected option is `bg-raised`; a disabled option dims its name and still shows why. A footer lists key caps (1px `border-control`, 2px corners, 12px).

### Dialogs

Action confirmations: up to 36rem wide, 24px padding, `bg-overlay`, 1px `border-strong`, 4px corners, `shadow-float`, over the same `bg-base` backdrop at 0.7 as the palette, so every floating surface looks alike. They state the impact as a list, mark warnings with a 2px Caution Amber left rule, show the exact change as YAML in a `.code-block`, and end with the buttons; a destroying action confirms with a danger button.

### Empty state

Nothing here yet, said plainly: a 16px h5-weight title and one secondary sentence, centred in a `bg-surface` block with a 1px dashed `border-strong` outline and 48px × 24px padding. No illustration, no emoji.

### Logo

The mark (never recoloured, 2px corners) and the word AppBahn in Geist 700 at 16px, `text-primary`, 8px apart.

## Do's and Don'ts

### Do:

- **Do** take every colour from a token (`var(--bg-surface)`, never `#1b1c20` or an `oklch()` literal in a component).
- **Do** keep Signal Amber for one primary action per screen, and Amber Ink for the "you are here" markers.
- **Do** show every status as a dot plus its uppercase word (`READY`, `DEGRADED`, `ERROR`, `PENDING`, `STOPPED`, `BUILDING`), with the reason beside it when it is not ready.
- **Do** set ids, hostnames, instance names and values in JetBrains Mono at 13px.
- **Do** make secondary text weight 300 in `text-secondary`.
- **Do** separate with 1px borders and tonal layers; use `shadow-float` only on surfaces that float.
- **Do** keep gaps on the 8px grid (8, 16, 24, 32, 48, 64).
- **Do** write state, not narration ("3 pods ready"), and specific errors ("readiness probe failed: timeout 5s").
- **Do** show an action the person may not take as disabled, with the missing permission named in visible text.
- **Do** reuse the global `.button`, input, `.error`, `.code-block`, `.page-head` and `.visually-hidden` styles of `base.css` instead of restyling them in a screen.
- **Do** use Lucide icons, line only, 1.5px stroke.

### Don't:

- **Don't** use gradients, pill shapes, glows, glass blur or radii above 4px.
- **Don't** put a shadow on a card or panel that sits in the page.
- **Don't** use green, red or blue for anything but status, or show status by colour alone.
- **Don't** use a second accent colour, or amber for a destructive action.
- **Don't** run a bar down one side of a rounded box.
- **Don't** fade disabled controls with opacity.
- **Don't** set whole screens, buttons or navigation in mono.
- **Don't** go below 12px for any text.
- **Don't** use 12px or 20px gaps.
- **Don't** use exclamation marks, emoji or illustrations.
- **Don't** recolour the mark.
- **Don't** load fonts, icons or images from another host.
