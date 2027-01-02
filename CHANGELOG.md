Every release of AppBahn, newest first, with its new features and fixes.

## 0.0.8 (2027-01-02)

### Features

- **ci:** Make the site's media in every e2e run
- **site:** Add the bucket of the site's media
- **site:** Deploy the site with the media of its commit
- **site:** Serve the last release, and master as a preview
- **site:** Split the docs into developer and admin trees

### Fixes

- **deploy:** Lower the homelab build's CPU request so it schedules next to CI
- **ui:** Ask again soon after a refusal about a new kind
- **site:** Keep docs readers in their own tree

## 0.0.7 (2026-12-30)

### Features

- **controller:** Give projects labelled environment namespaces
- **ui:** Switch between a project's environments
- **ui:** Show a project on its canvas
- **ui:** Collect edits in a pending-changes bar
- **ui:** Wire slots on the canvas and map an edge's variables
- **ui:** Save where the canvas's nodes stand
- **ui:** Compare two environments of a project
- **ui:** Make the canvas the page, at 100% and scrolled
- **ui:** Open details in a sidebar and unfold the node's tree
- **ui:** Stable canvas layout and pending changes on the map
- **ui:** Say why a node is not ready, and teach the canvas
- **ui:** Draw the canvas as track, one lamp, read aloud
- **ui:** Load the deployment's own scripts before the app
- **ci:** Fail on unused dependencies and copied code
- **ci:** Say which crate may depend on which
- **ci:** Fail on unused code of the web workspace
- **projects:** Quota and limits for each environment
- **ui:** An account menu in the top bar
- **ui:** Count what runs by category in the canvas's toolbar
- **ui:** Show the version in a footer on every page
- **ui:** List every row of a node's tree, in its own box
- **ui:** Show YAML in colour, with blocks that fold
- **ui:** Summaries of built-in Kubernetes objects

### Fixes

- **e2e:** Give each demo command its own kubectl cache
- **e2e:** Delete the data services of finished tests
- **deps:** Update all dependencies
- **e2e:** Take turns at the guest agent's socket
- **e2e:** Count the access reviews of a user no other test uses
- **e2e:** Wait for the diff tests' grants before their instances
- **e2e:** Measure the node once the overview's scroll has ended
- **ui:** Draw the canvas sooner, and slide nothing as it shows
- **e2e:** Wait until a template is accepted, not its first check
- **e2e:** Discover the cluster's kinds in one request
- **e2e:** Wait for the canvas nodes' links before using Tab
- **e2e:** Time the 50-node canvas alone, after every other test
- **ui:** Keep a node's link when the sidebar opens or closes
- **e2e:** Wait for a binding on a rule read anew each time
- **e2e:** A cluster snapshot restores on a machine without PCID
- **ui:** Keep the diff the page follows when its first answer is late
- **controller:** Keep listed objects while a CRD is deleted
- **e2e:** Wait out a catalog template refused before its contract
- **ui:** Open the next environment after deleting a namespace
- **e2e:** Press no Escape after a closed expression
- **e2e:** Open the built app once its held pod is gone
- **homelab:** Install the Garage and SeaweedFS bucket templates
- **e2e:** Open the delete dialog before the edit's report lands
- **ui:** Keep an app's address clear of its Move button
- **ui:** Deselect a node by a click on empty space of the canvas
- **ui:** Fill the whole canvas with the dot grid
- **ui:** Move Undo into the canvas's toolbar
- **ui:** Name each quota's kind and show its resources whole
- **cli:** Render as the controller would, refusals included

## 0.0.6 (2026-12-24)

### Features

- **ui:** Create an instance from its template's form
- **ui:** Shape the form with the template's UI hints
- **deploy:** Run every master commit on the homelab
- **deploy:** Serve the web UI on the homelab
- **catalog:** Take webapp and bucket-ceph names from values
- **ui:** Edit and delete an instance from its view
- **ui:** Output hints and list columns
- **ui:** Show an instance's tree and events
- **ui:** Stream a pod's logs in the instance view
- **ui:** Add the command palette
- **catalog:** Read secrets from an external store
- **site:** Add the Impressum and the privacy policy
- **catalog:** Set the CPU and memory of a webapp's builds
- **ui:** Open on the project page and create from anywhere
- **catalog:** Let a webapp annotate its own Ingress
- **ui:** Pick what an instance uses in its form
- **ui:** Complete and check expressions in an app's variables
- **ui:** Insert outputs and preview values in variables

### Fixes

- **deploy:** Let the homelab namespace run GitImage's builds
- **ci:** Never show a skipped check on a pull request
- **e2e:** Wait until the controller checked the catalog's templates
- **deps:** Update all dependencies
- **deploy:** Rebuild the repository's crates in the homelab image
- **logs:** Log watch drops and lost write races without warnings
- **deploy:** Let the homelab's controller read secrets from OpenBao
- **catalog:** Let non-root webapps write their volumes
- **deps:** Update all dependencies
- **ui:** Act on the design critique of the web UI
- **catalog:** Name a built webapp's image in its pod template
- **site:** Square Starlight's corners and drop its shadows
- **homelab:** Let the controller handle Certificates
- **ui:** Wrap a long permission in an empty state at a phone's width
- **e2e:** Open the edit form once its instance is ready
- **ui:** Simplify the instance view, forms, logs and templates
- **ui:** Show coloured log lines in their colours
- **ui:** Keep a name typed the moment the project switcher opens
- **e2e:** Give each demo's terminal its own kubectl cache
- **e2e:** Delete a tutorial's namespace without a stall
- **e2e:** Look for an edited mount once its form shows
- **ui:** Line the logo up with the top bar
- **e2e:** Wait until a role a test gives works
- **e2e:** Keep k3s alive when the machine is busy
- **e2e:** Walk the docs as a user no other test uses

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
