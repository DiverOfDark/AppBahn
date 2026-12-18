Every release of AppBahn, newest first, with its new features and fixes.

## 0.0.5 (2026-12-18)

### Features

- **catalog:** Ship the curated templates with each release
- **controller:** Fill template slots from other resources
- **controller:** Storage parameters and the deletion policy
- **catalog:** Add the cache template on the Valkey operator
- **catalog:** Add the rabbitmq template on its cluster operator
- **catalog:** Add kafka and kafka-topic on Strimzi
- **catalog:** Add the bucket flavours of s3/v1
- **catalog:** Back up postgres to a bucket and restore it
- **controller:** Share resources across namespaces by grants
- **catalog:** Add the webapp template with env mapping
- **catalog:** Give apps URLs and custom domains
- **catalog:** Build webapp apps from Git with GitImage
- **chart:** Choose catalog contents and install it with AppBahn
- **cli:** Render instances against the cluster
- **controller:** Name resources in reference parameters
- **catalog:** Add the volume template and its tiers
- **catalog:** Let webapp apps mount volumes
- **ui:** Show an instance's dependencies, grants and workloads
- **ci:** An Allure report of each run, with browser test videos
- **ci:** Report tests by requirement, with e2e test steps
- **ci:** Show the tests that ran on the report timeline
- **catalog:** Buckets honour deletion policies, unique names
- **e2e:** Restore the cluster from a VM snapshot
- **controller:** Secret parameters and Git credentials
- **catalog:** Trust a Git host's private CA in webapp

### Fixes

- **e2e:** Join a demo's clip with one ffmpeg thread
- **deps:** Update dependency @lucide/svelte to v1.83.0
- **controller:** Reconcile only templates a served kind concerns
- **e2e:** Keep podinfo's own name for the tests' app
- **controller:** Release a claim deleted while its resource goes
- **controller:** Write a deleted binding Secret again at once
- **controller:** Wake templates for a contract once it is stored
- **e2e:** Start k3s and the sites from images the flake fetched
- **e2e:** Wait for the Deployment controller before the pods of a rollout
- **catalog:** Let a SeaweedFS bucket adopt the bucket it made itself
- **e2e:** Note each attribute change, log a role left undropped
- **ci:** Run four e2e tests at once, as before the runner grew
- **e2e:** Give up on a request that gets no answer
- **e2e:** A container another run is removing counts as removed
- **e2e:** Wait until the cache takes the app's write
- **controller:** Renew a marker so a dropped role is reported gone
- **e2e:** Leave stills shorter than a frame out of a demo's clip
- **controller:** Log a template's deletion when its kind stops
- **e2e:** Delete the shared Postgres's pods before its namespace
- **controller:** Resolve references from one template snapshot
- **e2e:** Leave out k3s's Gateway API chart, whose install restarts forever
- **e2e:** Start GitImage and the Garage operator once their secrets exist
- **e2e:** Keep the five snapshots used last, not a week's
- **e2e:** Remove a container a slow daemon made after a timeout
- **deps:** Update all dependencies
- **ci:** Keep one blank line where the export drops the tag import
- **e2e:** Run CloudNativePG's operator without its CPU limit
- **cli:** Read parameter Secrets as the controller does
- **nix:** Let Cargo write the exported lockfile, and give check.sh helm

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
