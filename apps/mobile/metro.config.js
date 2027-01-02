// Metro, as Expo configures it, plus two things. A `.wasm` file is an asset: the
// web build serves the client core, the messenger and the encoder of photos under
// names with their hash, and only the web build imports them. And for development on the web: with WS_HUB_PROXY
// set, the dev server forwards the hub's routes to that hub, and the page calls
// its own origin, as it does where one origin
// serves the app and the hub. The path stays as it is, because each
// request's signature covers it. Exported web builds do not include this:
// they call the hub on their own origin or on another one, which the hub's
// CORS answers allow. The rules live in hubProxy.js; the browser tests in
// e2e/ serve the export with the same forwarding.
//
// The routes come from the hub's API document, so a new module is
// forwarded without a change here. Only requests from this machine are
// forwarded: `expo start` can listen on the network, and the hub must not
// be reachable from it through the dev server. They must also name this
// machine in their `Host` header, so a page of another site whose name
// resolves to 127.0.0.1 (DNS rebinding) cannot use the hub through it.

const { getDefaultConfig } = require("expo/metro-config");
const { forwardToHub, hubTarget } = require("./hubProxy");

const config = getDefaultConfig(__dirname);
config.resolver.assetExts.push("wasm");

const target = hubTarget(process.env.WS_HUB_PROXY);

if (target !== null) {
  const forward = forwardToHub(target);
  const enhance = config.server.enhanceMiddleware;
  config.server.enhanceMiddleware = (middleware, server) => {
    const inner = enhance === undefined ? middleware : enhance(middleware, server);
    return (request, response, next) =>
      forward(request, response, () => inner(request, response, next));
  };
}

module.exports = config;
