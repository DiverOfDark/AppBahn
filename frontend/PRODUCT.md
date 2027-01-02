# Product

<!-- impeccable:product-schema 1 -->

## Platform

web

## Users

- **Primary: the app developer.** Works on a team whose Kubernetes cluster runs AppBahn. Signs in with the cluster's OIDC provider and wants a database, a cache or an app deployed from Git without writing or copying operator YAML. The job is done when the instance is Ready and its connection string is copied into the app.
- Secondary: the platform engineer, who gets the Platform pages (linked for those who may create templates) to publish templates and see which ones are unusable because their operator is missing; the provider team that shares a database or topic with other namespaces; the homelab operator who plays every role on one small cluster.

## Product Purpose

The AppBahn web UI is where a developer works with AppBahn without YAML: open their project, see its apps and the resources each uses, create anything from "New" with a form generated from the template, watch it go from Rendered to Ready, and read its outputs, workloads, logs, activity and, when something breaks, its Kubernetes objects. The catalog is the platform team's, on pages of its own. Success: a developer creates a Postgres from the form and copies its connection string without writing YAML.

## Positioning

- AppBahn builds a development platform out of your cluster and the operators you already run.
- Changes can be staged, reviewed together and applied at once, as in Railway. What gets applied is plain Kubernetes objects someone could apply with `kubectl` or commit to Git; the UI has no hidden behaviour and no database of its own. The cluster is the only source of truth.
- Kubernetes RBAC decides what each person sees and does. Changes run as the signed-in user, and an action they may not take is shown disabled with the missing permission named.
- Forms and resource pages come from each template's UI hints, so the platform team designs a template's form without touching UI code.
- The direction combines a Railway-style project canvas (apps and resources as nodes wired by dependencies) with an Argo CD-style resource tree (every object an instance produced, with live health).

## Operating Context

- Used beside `kubectl`, a Git repository and a GitOps tool (Argo CD or Flux). The Create form shows a live YAML preview the developer can copy into Git instead of creating directly; namespaces marked GitOps-managed turn changes into change sets.
- Live: watches stream status changes, so a new instance shows its progress without a refresh.
- Metrics history lives in Grafana; the UI links to it.
- Used mostly on a desktop or laptop screen. Every page, the canvas included, works at phone width (390px) without horizontal scrolling: the canvas scrolls under a finger, and the sidebar becomes a sheet over the screen.

## Capabilities and Constraints

- Shipped screens: sign-in; the project page (one namespace as a canvas that fills the page at 100% and scrolls, apps first, each wired to the resources it uses by edges drawn as track, with drag-to-wire, pending changes drawn on the map, a shared layout on a 16px grid with undo, an overview, and why each node is not ready in words; a click opens a node's view in a docked sidebar and unfolds its Kubernetes tree on the canvas, each object of which opens there with its manifest, what AppBahn applied, events and logs; recent activity opens in the sidebar too), with project and environment switchers in the top bar, the environment diff and the pending-changes bar; New (what can be created there, by category) and the form in a panel over the page; the instance view with Overview (notes, what needs attention, outputs, what runs, what it uses and what uses it), Logs, Activity (its changes and Kubernetes' events) and Kubernetes (workloads, objects, volumes, conditions) tabs, with Edit and More actions; Platform (the catalog: templates grouped by the contract they provide, with version, instance count, one state that says whether each can be used, and a filter); and the command palette.
- Planned, not built: template detail with rollout progress, sharing pages, access and audit views.
- The UI keeps no durable state; in-memory caches are rebuilt from the Kubernetes API.
- Secrets are revealed only on an explicit click, and only to someone who can read that Secret.
- The UI is an optional deployment; the controller never depends on it.
- Stack: Svelte 5 in `frontend/`, primitives and tokens from the shared `@appbahn/design` package (`packages/design/`). The client for the UI backend is generated from the backend's OpenAPI document.
- Terms: **project** (a namespace, as the UI shows it), **app** (an instance of a template whose category is `app`), **resource** (any other instance), **template** (a `ResourceTemplate`, which generates a kind such as `Postgres`), **instance** (one object of that kind), **outputs** (host, port, user, password, URL, published into one Secret), **catalog**, **operator** (installed or missing). Developer screens say app and resource; kinds, conditions and owner trees stay on the Kubernetes tab and in YAML.
- The API is `v1alpha1` and may still change; screens follow it.

## Brand Commitments

- Name: AppBahn. The mark is never recoloured. The app shares one design language with appbahn.cloud, defined in `packages/design/` (see its README).
- Voice: state, not narration ("3 pods ready"). Errors are specific ("readiness probe failed: timeout 5s"). No exclamation marks, no emoji.
- Casing: Title Case for navigation and page titles, sentence case for buttons, UPPERCASE for status tags and labels, lowercase for ids and hostnames.
- Status is a signal dot with an uppercase word: `READY`, `DEGRADED`, `ERROR`, `PENDING`, `STOPPED`, `BUILDING`, never colour alone.
- Opens in the dark theme whatever the operating system prefers; the person can switch to light and the browser remembers it.
- Fonts and icons are served by the app itself; a page requests nothing from another host.

## Evidence on Hand

- Real templates and examples in `catalog/`, with rendered snapshots.
- Demo recordings of the UI, shown in the posts and docs on appbahn.cloud.
- AppBahn runs its own homelab from `master`.
- None yet: adopters, testimonials, usage numbers, benchmarks. Do not invent them.

## Product Principles

1. **The cluster is the truth.** Show what the Kubernetes API says, live, and nothing the UI made up.
2. **Nothing hidden.** Whatever the UI applies, alone or as a staged set, is plain Kubernetes objects someone could apply with `kubectl` or commit to Git.
3. **Permissions are visible.** Show disabled actions with the reason instead of hiding them.
4. **Templates own their forms.** The platform team shapes each template's form and page through UI hints, not UI code.
5. **No YAML required, YAML always available.** A developer can finish without YAML, and can always see and copy the YAML behind a change.

## Accessibility & Inclusion

- Text reaches 4.5:1 contrast against its background in both themes; text of 24px and larger, control borders, focus rings, icons and status colours reach 3:1.
- Status never relies on colour alone.
- Keyboard use throughout, with a command palette (Cmd-K) for search, jumping to a resource and actions. On the canvas, Tab reaches each node in reading order, its link describing what it uses and what uses it, and the node's view reaches each edge's env mapping.
