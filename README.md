# AppBahn

A Kubernetes operator that turns a reusable template into a running backing service.

Write one small object, such as "Postgres, small, 10 Gi", and get a working database plus a Secret with its connection details. Templates wrap the operators you already run, live in Git, and come with a form in the web UI.

Website: [appbahn.cloud](https://appbahn.cloud)

## State

AppBahn is at the start: templates generate their own kinds and render their instances, and the web UI shows them, but the catalog of ready-made templates is still to come. It installs with Helm: the chart `appbahn` in `deploy/charts/` holds the controller and, off by default, the web UI, with its plain manifests in `deploy/manifests/`. [appbahn.cloud](https://appbahn.cloud/docs/admins/how-to/install/) has the install guide, and [CHANGELOG.md](CHANGELOG.md) lists what each release adds.

## Building from source

You need:

- Rust, through [rustup](https://rustup.rs), which installs the version in `backend/rust-toolchain.toml` on first use;
- Node and pnpm, at the versions in `package.json` (`engines.node` and `packageManager`).

Then, from the repository's root:

```sh
pnpm install --frozen-lockfile
./check.sh
```

`check.sh` runs every check a change passes: formatting, lints with no warnings, type checks, builds and tests. CI runs the same script.

`release/image.sh` puts an image of the controller or the UI together from a static `appbahn` binary with [crane](https://github.com/google/go-containerregistry/tree/main/cmd/crane), with no Docker or Dockerfile, as each release does; `release/scan.sh` scans it with Trivy.

Each release also has static `appbahn` binaries for Linux on amd64 and arm64, with their `SHA256SUMS`, and its images on GitHub's container registry, signed with cosign, with an SBOM and build provenance attached.

## Licence

AppBahn is source-available under the [Elastic License 2.0](LICENSE). You may read, run, modify and self-host it, commercially too, but you may not offer it to others as a hosted or managed service.

## Issues

Report bugs and ask questions in [GitHub issues](https://github.com/DiverOfDark/AppBahn/issues). This repository is published from the maintainers' own repository at each release, so it does not take code contributions: pull requests here are not merged. A fix you describe in an issue is made by the maintainers and ships in a release.
