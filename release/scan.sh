#!/usr/bin/env bash
# scan.sh IMAGE [EXCEPTIONS]
#
# Fails when IMAGE, a Docker archive, has a critical vulnerability with a
# fixed version. EXCEPTIONS, a Trivy ignore file (default .trivyignore.yaml
# when it exists), may list one, but only with an expiry date (expired_at),
# and only until that date. Needs trivy and yq.
set -euo pipefail

image=$1
exceptions=${2:-.trivyignore.yaml}
ignore=()
if [ -f "$exceptions" ]; then
  undated=$(yq '.vulnerabilities[] | select(.expired_at == null) | .id' "$exceptions")
  if [ -n "$undated" ]; then
    echo "$exceptions: an exception needs an expiry date (expired_at): $undated" >&2
    exit 1
  fi
  ignore=(--ignorefile "$exceptions")
fi
trivy image --input "$image" --scanners vuln --severity CRITICAL --ignore-unfixed \
  --exit-code 1 "${ignore[@]}"
