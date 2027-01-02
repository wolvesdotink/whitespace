#!/bin/bash
# Builds one release for one hub: whitespace-<version>.tar.gz, beside it the
# sources of the ffmpeg in it, as its licence asks, and the checksums of both.
# Whoever passes the archive on passes the sources on too. The web apps carry
# the hub's address and root key, and the app its own address, whose host its
# passkeys belong to. So a release belongs to the hub it was built for.
#
#   deploy/release.sh <hub-origin> <app-origin> <root.public> <out-dir>
#
# Needs the toolchain of rust-toolchain.toml, Node 24, `pnpm install`, and
# gcc, make, git and curl for deploy/ffmpeg.sh.
# EXPO_PUBLIC_OPS_URL, if set, is where the admin app finds ws-ops, such as
# https://ops.example.org.
# CARGO wraps cargo and pnpm if set, such as in a queue for a shared machine.
# EXPO_PUBLIC_PROJECTS, EXPO_PUBLIC_VOICES and EXPO_PUBLIC_COLLABORATIONS, if
# `on`, show parts of the app that the hub has to open first: see "Open the
# closed parts" in docs/deploy.md.
# EXPO_PUBLIC_SOURCE_URL, if set, is where the apps say the source is: set it
# if you changed Whitespace.
# EXPO_PUBLIC_OWN_COMPUTER=open shows the way to connect a computer for photos,
# once the hub it is for runs with WS_API_STORAGE_NODES=on.
set -euo pipefail
hub=${1:?hub origin, such as https://hub.example.org} app_origin=${2:?origin of the web app, such as https://app.example.org}
root=$(realpath "${3:?root.public}") out=$(realpath "${4:?output folder}")
[[ $app_origin =~ ^https://[a-z0-9.-]+$ ]] || { echo "the origin of the web app has to be https:// and a host, not $app_origin" >&2; exit 1; }
cd "$(dirname "$0")/.."
version=$(git show -s --format=%cd --date=format:%Y%m%d HEAD)-$(git rev-parse --short=12 HEAD)
[ -z "$(git status --porcelain)" ] || version=$version-modified
name=whitespace-$version
stage=$(mktemp -d "$out/.stage.XXXXXX")
trap 'rm -rf "$stage"' EXIT
to=$stage/$name
mkdir -p "$to/bin"

# A panic names the source path of a dependency. The remap keeps the
# builder's home folder out of the binaries.
export RUSTFLAGS="--remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo"
# What the hub, the worker and ws-ops say they are.
export WHITESPACE_VERSION=$version
${CARGO:-} cargo build --release --locked ${CARGO_JOBS:+-j "$CARGO_JOBS"} -p ws-api -p ws-worker -p ws-ops -p ws-rootkey -p ws-fetch -p ws-transcode
for bin in ws-api ws-worker ws-ops ws-rootkey ws-fetch ws-transcode; do
  install -m 755 "${CARGO_TARGET_DIR:-target}/release/$bin" "$to/bin/$bin"
done

ffmpeg=${CARGO_TARGET_DIR:-target}/ffmpeg
${CARGO:-} deploy/ffmpeg.sh build "$ffmpeg"
install -m 755 "$ffmpeg/ffmpeg" "$to/bin/ffmpeg"
cp "$ffmpeg/ffmpeg-licence.txt" "$to/"

EXPO_PUBLIC_HUB_ROOT_KEY=$(basenc --base64url -w0 "$root" | tr -d =)
export EXPO_PUBLIC_HUB_ROOT_KEY EXPO_PUBLIC_HUB_URL=$hub EXPO_PUBLIC_WEB_APP_URL=$app_origin EXPO_PUBLIC_VERSION=$version EXPO_NO_TELEMETRY=1 CI=1
# --clear: Metro's cache does not know that an EXPO_PUBLIC_ value changed.
# When CARGO is unset, export both web apps in parallel with isolated TMPDIRs
# so Metro caches do not collide.
if [ -n "${CARGO:-}" ]; then
  ${CARGO} pnpm --filter @whitespace/mobile exec expo export --platform web --clear --output-dir "$to/app"
  ${CARGO} pnpm --filter @whitespace/admin exec expo export --platform web --clear --output-dir "$to/admin"
else
  mkdir -p "$stage/tmp-app" "$stage/tmp-admin"
  TMPDIR="$stage/tmp-app" pnpm --filter @whitespace/mobile exec expo export --platform web --clear --output-dir "$to/app" &
  mobile_export=$!
  TMPDIR="$stage/tmp-admin" pnpm --filter @whitespace/admin exec expo export --platform web --clear --output-dir "$to/admin" &
  admin_export=$!
  wait "$mobile_export"
  wait "$admin_export"
fi
node apps/admin/scripts/policy.js "$to/admin"
for app in app admin; do
  grep -rqF "$EXPO_PUBLIC_HUB_ROOT_KEY" "$to/$app/_expo" || { echo "the $app export does not hold the hub's root key" >&2; exit 1; }
done
node deploy/compress.mjs "$to/app" "$to/admin"

cp "$root" "$to/root.public"
cp LICENSE "$to/"
# It reads the licence of every crate the lock file names, also those that this
# machine did not need for the build.
${CARGO:-} cargo fetch --quiet --locked
node scripts/notices.mjs --hub "$to"
cp -r deploy "$to/deploy"
rm -r "$to/deploy/prove"
echo "$version" >"$to/VERSION"
# A checkout or a stage may be private to its owner; Caddy and the services
# read the release as other users.
chmod -R u=rwX,go=rX "$to"
(cd "$to" && find . -type f ! -name SHA256SUMS -print0 | sort -z | xargs -0 sha256sum >SHA256SUMS && chmod 644 SHA256SUMS)
cp "$ffmpeg/ffmpeg-source.tar" "$out/$name-ffmpeg-source.tar"
tar -C "$stage" --owner=0 --group=0 -czf "$out/$name.tar.gz" "$name"
(cd "$out" && sha256sum "$name.tar.gz" "$name-ffmpeg-source.tar" | tee "$name.sha256")
