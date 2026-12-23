#!/bin/bash
# Runs test/storage.node.test.ts: the test hub, a real ws-node and the test in
# one container, on a network of Docker's that leads nowhere. The hub fetches
# from a node only over HTTPS, by a DNS name, at a global address: here
# Docker answers for the name, the network's addresses are global ones by the
# hub's rule and reach nothing but this network, and the hub trusts one more
# certificate. No rule of the hub is changed for it. Needs Docker, Rust,
# openssl and the installed workspace.
set -euo pipefail
cd "$(dirname "$0")/.."
repo=$(git rev-parse --show-toplevel) name=whitespace-node-run-$$ work=$(mktemp -d)
cargo build --locked -p ws-node
cargo build --locked -p ws-api --example test_hub
built=${CARGO_TARGET_DIR:-$repo/target}/debug
clean() { docker rm -fv "$name" "$name-database" >/dev/null 2>&1 || true; docker network rm "$name" >/dev/null 2>&1 || true; }
trap 'clean; rm -rf "$work"' EXIT
openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -days 2 -subj /CN=node.example.org \
  -addext subjectAltName=DNS:node.example.org -addext basicConstraints=critical,CA:FALSE \
  -keyout "$work/node.key" -out "$work/node.crt" 2>/dev/null
# A run of another checkout may hold a subnet: take the first one that is free.
for start in $(seq 0 8 248); do
  docker network create --internal --subnet "192.0.1.$start/29" "$name" >/dev/null 2>"$work/error" && break
done
docker network inspect "$name" >/dev/null || { cat "$work/error" >&2; exit 1; }
# Keep the image in step with compose.yaml.
docker run -d --name "$name-database" --network "$name" --network-alias database -e POSTGRES_HOST_AUTH_METHOD=trust \
  --tmpfs /var/lib/postgresql postgres:19.0-alpine@sha256:5ff02674c0b20dbb699e58729e56619dec69c9f3f691f303b629c0326f552c89 \
  -c fsync=off >/dev/null
for try in $(seq 150); do
  docker exec "$name-database" psql -qh 127.0.0.1 -U postgres -c 'CREATE DATABASE node' 2>"$work/error" && break
  [ "$try" -lt 150 ] || { cat "$work/error" >&2; docker logs "$name-database" >&2; exit 1; }
  sleep 0.2
done
# With this machine's /usr, whose libraries node and the built programs need.
docker run --rm --name "$name" --network "$name" --network-alias node.example.org \
  -v /usr:/usr:ro -v "$repo:$repo:ro" -v "$built:/built:ro" -v "$work:/work:ro" -v "$(node -p process.execPath):/node:ro" \
  -w "$PWD" -e DATABASE_URL=postgres://postgres@database/postgres \
  -e SSL_CERT_FILE=/work/node.crt -e NODE_EXTRA_CA_CERTS=/work/node.crt \
  ubuntu:26.04@sha256:a8417def3fc37c2d8cf513fe69ef871d415a45a27847779fae461c5047710edd \
  /node node_modules/jest/bin/jest.js --config jest.hub.config.cjs --testMatch '**/*.node.test.ts' --testTimeout 90000
