# AppBahn templates

The curated templates of AppBahn, each wrapping a mature open-source operator, and the contracts they provide. AppBahn's controller turns each `ResourceTemplate` here into a kind of its own, such as `Postgres`.

They are reference templates: opinionated starting points that ship with each AppBahn release and are tested with it. Install them as they are, or copy them into your own repository and make them yours.

## Install

Install the operators the templates wrap, then every template and contract of a release, at AppBahn's version:

```sh
helm install appbahn-templates oci://ghcr.io/diverofdark/charts/appbahn-templates \
  --version <version> --namespace appbahn-templates --create-namespace
```

Its values leave out any template or contract set to `false` (`templates.kafka: false`, `contracts.kafka-v1: false`), set up the tiers of the `volume` template and their StorageClass for each access mode (`volumeTiers`; `""` for the cluster's default), the domain, issuers and ingress class of the `webapp` template (`webapp`) and the object stores of the bucket templates (`bucketCeph`, `bucketGarage`, `bucketSeaweedfs`) and install your own objects from `additionalObjects`; see `values.yaml`. Or point your GitOps tool at your own copy of this directory, installed as a Helm chart, with your internal templates added next to these. Install it only as a chart, or apply what `helm template` renders: the curated templates are templates of the chart, one file each in `templates/`, which read the values. A template of your own goes there as a chart template, where a literal `{{` is written `{{ "{{" }}`, or in a directory of its own as `<name>/template.yaml`, which the chart installs as it is.

## Your own templates

Each template has a directory of its own with `examples/<name>/`, holding an `instance.yaml`, in a namespace of its own; a `prerequisites.yaml`, when the instance needs something there first, such as the database its slot names; and `rendered.yaml`, what `appbahn render` prints for the instance in a cluster that runs AppBahn with this chart installed and the template's operator, before the instance runs: the objects it renders, without its binding Secret or what it reads from their status. The uids the cluster makes up anew on each run show as `<uid>`, and secret values as `<masked>`. `helm template appbahn-templates . > catalog.yaml && appbahn lint catalog.yaml` lints every template and contract the chart renders. Ask for a template you miss in the issues of the AppBahn repository.

## Licence

Apache-2.0, see [LICENSE](LICENSE), while the rest of AppBahn is under the Elastic License 2.0.
