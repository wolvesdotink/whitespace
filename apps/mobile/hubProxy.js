// What the dev server forwards to a hub on this machine, to whom, and how.
// Kept apart from metro.config.js so the tests can check it against the API
// document, and so the browser tests' server forwards by the same rules.

const http = require("node:http");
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

/** The hub to forward to, if `value` is a cleartext address on this machine. */
function hubTarget(value) {
  if (value === undefined || value === "") return null;
  const url = new URL(value);
  if (url.protocol !== "http:" || !["127.0.0.1", "localhost", "[::1]"].includes(url.hostname)) {
    throw new Error(
      "WS_HUB_PROXY must be an http address on this machine, such as http://127.0.0.1:8080",
    );
  }
  return url;
}

/**
 * A Connect-style middleware that forwards the hub's routes to `target`,
 * a URL from `hubTarget`, keeping the path, which each signature covers.
 * Other requests go to `next`. A hub request from another machine, or one
 * that does not name this machine in its `Host` header, gets 403. A hub
 * that does not answer gets 502.
 */
function forwardToHub(target, routes = hubRoutes()) {
  return (request, response, next) => {
    if (!routes.test(request.url ?? "")) return next();
    if (!fromThisMachine(request.socket.remoteAddress) || !forThisMachine(request.headers.host)) {
      response.writeHead(403, { "Content-Type": "text/plain" });
      response.end("The dev server forwards hub requests only from this machine, to localhost.\n");
      return;
    }
    const headers = { ...request.headers, host: target.host };
    const forwarded = http.request(
      {
        protocol: target.protocol,
        hostname: target.hostname.replace(/^\[|\]$/g, ""),
        port: target.port,
        method: request.method,
        path: request.url,
        headers,
      },
      (answer) => {
        response.writeHead(answer.statusCode ?? 502, answer.headers);
        answer.pipe(response);
      },
    );
    forwarded.on("error", () => {
      if (!response.headersSent) response.writeHead(502);
      response.end();
    });
    request.pipe(forwarded);
  };
}

module.exports = {
  forThisMachine,
  forwardToHub,
  fromThisMachine,
  hubRoutes,
  hubSegments,
  hubTarget,
};
