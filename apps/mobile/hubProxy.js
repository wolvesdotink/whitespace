// What the dev server forwards to a hub on this machine, and to whom. Kept
// apart from metro.config.js so the tests can check it against the API
// document.

const { readFileSync } = require("node:fs");
const { join } = require("node:path");

/** The first path segment of every route in the hub's API document. */
function hubSegments(document) {
  return [...new Set(Object.keys(document.paths).map((path) => path.split("/")[1]))]
    .filter((segment) => segment !== undefined && segment !== "")
    .sort();
}

/** A pattern for request paths that belong to the hub, from its API document. */
function hubRoutes(document = readApiDocument()) {
  const segments = hubSegments(document).map((segment) =>
    segment.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"),
  );
  return new RegExp(`^/(${segments.join("|")})(/|\\?|$)`);
}

function readApiDocument() {
  return JSON.parse(readFileSync(join(__dirname, "../../api/openapi.json"), "utf8"));
}

const LOOPBACK = new Set(["127.0.0.1", "::1", "::ffff:127.0.0.1"]);

/**
 * Whether a request came from this machine. `expo start` can listen on the
 * network, and the proxy must not open the local hub to it.
 */
function fromThisMachine(remoteAddress) {
  return remoteAddress !== undefined && LOOPBACK.has(remoteAddress);
}

const LOCAL_NAMES = new Set(["localhost", "127.0.0.1", "[::1]"]);

/**
 * Whether a request's `Host` header names this machine: `localhost`,
 * `127.0.0.1` or `[::1]`, with or without a port. A page on another site
 * whose name resolves to 127.0.0.1 (DNS rebinding) reaches the dev server
 * from this machine, but its requests carry that site's name.
 */
function forThisMachine(host) {
  if (typeof host !== "string") return false;
  const match = /^(\[[^\]]*\]|[^:]*)(:\d+)?$/.exec(host.toLowerCase());
  return match !== null && LOCAL_NAMES.has(match[1]);
}

module.exports = { forThisMachine, fromThisMachine, hubRoutes, hubSegments };
