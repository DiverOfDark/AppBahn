#!/usr/bin/env bash
# image.sh NAME ARCH VERSION BINARY OUT
#
# Writes OUT, a Docker archive of the image ghcr.io/diverofdark/NAME:VERSION
# for linux/ARCH, without Docker or a Dockerfile: one layer holding only the
# static BINARY, with the web app and Mozilla's CA certificates built in, as
# /usr/bin/appbahn. It runs `appbahn controller` (NAME appbahn) or
# `appbahn ui` (NAME appbahn-ui) as a user that is not root.
#
# crane assembles the image in a registry of its own on a free port of
# localhost, which exits with the script, so several builds can run at once.
set -euo pipefail

name=$1 arch=$2 version=$3 binary=$4 out=$5
case "$name" in
  appbahn) command=controller ;;
  appbahn-ui) command=ui ;;
  *) echo "image.sh: unknown image $name" >&2; exit 2 ;;
esac

work=$(mktemp -d)
registry_pid=
cleanup() {
  if [ -n "$registry_pid" ]; then kill "$registry_pid" 2>/dev/null || true; fi
  rm -rf "$work"
}
trap cleanup EXIT

root=$work/root
install -Dm755 "$binary" "$root/usr/bin/appbahn"
# The same bytes on every machine: sorted, owned by root, dated 1970.
tar --sort=name --owner=0 --group=0 --numeric-owner --mtime=@0 \
  -C "$root" -cf "$work/layer.tar" .

# The log exists before the registry starts writing to it, so the loop
# below never reads a missing file.
: > "$work/registry.log"
crane registry serve --address localhost:0 > "$work/registry.log" 2>&1 &
registry_pid=$!
port=
for _ in $(seq 100); do
  port=$(sed -n 's/.*serving on port \([0-9]*\).*/\1/p' "$work/registry.log")
  [ -n "$port" ] && break
  sleep 0.1
done
if [ -z "$port" ]; then
  echo "image.sh: the registry did not start:" >&2
  cat "$work/registry.log" >&2
  exit 1
fi

staged=localhost:$port/$name:$arch
crane append --insecure -f "$work/layer.tar" -t "$staged" > /dev/null
crane mutate --insecure "$staged" \
  --set-platform "linux/$arch" \
  --entrypoint "/usr/bin/appbahn,$command" \
  --user 65532:65532 \
  --label org.opencontainers.image.source=https://github.com/DiverOfDark/AppBahn \
  --label "org.opencontainers.image.version=$version" \
  --label org.opencontainers.image.licenses=Elastic-2.0 \
  -t "ghcr.io/diverofdark/$name:$version" \
  -o "$out" > /dev/null
