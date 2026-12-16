// Metro, as Expo configures it, plus one thing for development on the web:
// with WS_HUB_PROXY set, the dev server forwards the hub's routes to that
// hub, and the page calls its own origin, as it does where one origin
// serves the app and the hub. The path stays as it is, because each
// request's signature covers it. Exported web builds do not include this:
// they call the hub on their own origin or on another one, which the hub's
// CORS answers allow.
//
// The routes come from the hub's API document, so a new module is
// forwarded without a change here. Only requests from this machine are
// forwarded: `expo start` can listen on the network, and the hub must not
// be reachable from it through the dev server. They must also name this
// machine in their `Host` header, so a page of another site whose name
// resolves to 127.0.0.1 (DNS rebinding) cannot use the hub through it.

const http = require("node:http");
const { getDefaultConfig } = require("expo/metro-config");
const { forThisMachine, fromThisMachine, hubRoutes } = require("./hubProxy");

const config = getDefaultConfig(__dirname);

/** The hub to forward to, if it is a cleartext address on this machine. */
function hubTarget() {
  const value = process.env.WS_HUB_PROXY;
  if (value === undefined || value === "") return null;
  const url = new URL(value);
  if (url.protocol !== "http:" || !["127.0.0.1", "localhost", "[::1]"].includes(url.hostname)) {
    throw new Error(
      "WS_HUB_PROXY must be an http address on this machine, such as http://127.0.0.1:8080",
    );
  }
  return url;
}

const target = hubTarget();

if (target !== null) {
  const routes = hubRoutes();
  const enhance = config.server.enhanceMiddleware;
  config.server.enhanceMiddleware = (middleware, server) => {
    const inner = enhance === undefined ? middleware : enhance(middleware, server);
    return (request, response, next) => {
      if (!routes.test(request.url ?? "")) return inner(request, response, next);
      if (!fromThisMachine(request.socket.remoteAddress) || !forThisMachine(request.headers.host)) {
        response.writeHead(403, { "Content-Type": "text/plain" });
        response.end(
          "The dev server forwards hub requests only from this machine, to localhost.\n",
        );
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
  };
}

module.exports = config;
