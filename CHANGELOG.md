Every release of AppBahn, newest first, with its new features and fixes.

## 0.0.4 (2026-12-10)

### Features

- **release:** Ship one image for the controller and the UI

### Fixes

- **ci:** Give Renovate's PRs no cache key; finish M1-13
- **pipeline:** Stop piping checks into grep -q under pipefail

## 0.0.3 (2026-12-09)

### Features

- **cel:** Choose cel-core and write the engine crate
- **ci:** Fold build logs and report tests and coverage
- **status:** Read released criteria from the specs
- **controller:** Generate a CRD per template
- **ui:** Sign in with OIDC and show the template catalog
- **controller:** Render instances and apply their objects
- **template:** Render one object per list item with forEach
- **controller:** Write outputs to a binding Secret
- **cli:** Add the render and lint commands
- **controller:** Report missing operators, keep orphaned kinds
- **release:** Ship signed images and Helm charts
- **catalog:** Add the postgres template on CloudNativePG
- **ui:** Generate the API client from an OpenAPI document
- **release:** Build the CA certificates into the binary
- **ci:** Reuse test results while their inputs are unchanged
- **ci:** Faster, plainer pipeline with readable output
- **ci:** Release each done milestone, fold M0 slices

## 0.0.2 (2026-11-29)

No new features or fixes.

## 0.0.1 (2026-11-29)

The first public release of AppBahn. It lays the groundwork; there is nothing to deploy with it yet.

- The `appbahn` binary, which reports its version.
- The web app's shell in Svelte 5, dark by default, with a light theme.
- `@appbahn/design`: the design tokens, the self-hosted fonts and the first components, `Button`, `IconButton`, `Logo` and `EmptyState`.

From the next release on, the notes list the new features and fixes.
