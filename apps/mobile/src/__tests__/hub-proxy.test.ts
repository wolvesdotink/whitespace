// The dev server's forwarding to a local hub: every route of the hub's API
// document is forwarded, no route of the app is, and only requests from this
// machine get through.

import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";

const { forThisMachine, fromThisMachine, hubRoutes, hubSegments } = require("../../hubProxy") as {
  forThisMachine: (host: string | undefined) => boolean;
  fromThisMachine: (address: string | undefined) => boolean;
  hubRoutes: (document?: { paths: Record<string, unknown> }) => RegExp;
  hubSegments: (document: { paths: Record<string, unknown> }) => string[];
};

const document = JSON.parse(
  readFileSync(join(__dirname, "../../../../api/openapi.json"), "utf8"),
) as { paths: Record<string, unknown> };

describe("the hub proxy", () => {
  it("forwards every path of the hub's API document", () => {
    const routes = hubRoutes(document);
    const missed = Object.keys(document.paths)
      .map((path) => path.replace(/\{[^}]+\}/g, "x"))
      .filter((path) => !routes.test(path) || !routes.test(`${path}?a=1`));
    expect(missed).toEqual([]);
    expect(hubSegments(document)).toContain("media");
  });

  it("reads the document on its own", () => {
    expect(hubRoutes().source).toBe(hubRoutes(document).source);
  });

  it("forwards no route of the app", () => {
    const routes = hubRoutes(document);
    for (const path of ["/", "/explore", "/profile", "/account", "/edit-profile", "/welcome"]) {
      expect({ path, forwarded: routes.test(path) }).toEqual({ path, forwarded: false });
    }
    // A segment that only starts like a hub route stays with the app.
    expect(routes.test("/postsx")).toBe(false);
  });

  // Where the app and the hub share an origin, a route of the app whose
  // first segment is the hub's would load the hub's answer instead.
  it("forwards no route file of the app", () => {
    const app = join(__dirname, "../app");
    const segments = readdirSync(app, { recursive: true, encoding: "utf8" })
      .map((file) =>
        file
          .replace(/\.tsx$/, "")
          .split(/[\\/]/)
          .filter((part) => !/^\(.*\)$/.test(part)),
      )
      .map(([first]) => first)
      .filter((first): first is string => first !== undefined && !/^[_+[]/.test(first));
    expect(segments).toContain("welcome");
    const routes = hubRoutes(document);
    expect(segments.filter((segment) => routes.test(`/${segment}`))).toEqual([]);
  });

  it("forwards only requests from this machine", () => {
    for (const address of ["127.0.0.1", "::1", "::ffff:127.0.0.1"]) {
      expect(fromThisMachine(address)).toBe(true);
    }
    for (const address of [
      "192.168.1.20",
      "::ffff:192.168.1.20",
      "10.0.0.2",
      "fe80::1",
      undefined,
    ]) {
      expect(fromThisMachine(address)).toBe(false);
    }
  });

  it("forwards only requests that name this machine, against DNS rebinding", () => {
    for (const host of [
      "localhost",
      "localhost:8081",
      "LOCALHOST:8081",
      "127.0.0.1",
      "127.0.0.1:8081",
      "[::1]",
      "[::1]:8081",
    ]) {
      expect({ host, forwarded: forThisMachine(host) }).toEqual({ host, forwarded: true });
    }
    for (const host of [
      "evil.example:8081",
      "evil.example",
      "localhost.evil.example:8081",
      "127.0.0.1.nip.io:8081",
      "[::2]:8081",
      "localhost:8081:1",
      "",
      undefined,
    ]) {
      expect({ host, forwarded: forThisMachine(host) }).toEqual({ host, forwarded: false });
    }
  });

  it("answers 403 in the dev server to a page of another site that resolves to this machine", () => {
    type Handler = (request: unknown, response: unknown, next: () => void) => void;
    type Config = {
      server: { enhanceMiddleware: (middleware: Handler, server: unknown) => Handler };
    };
    // The setting is read when the config loads, so the test sets it first.
    const env = process.env as { WS_HUB_PROXY?: string };
    const before = env.WS_HUB_PROXY;
    env.WS_HUB_PROXY = "http://127.0.0.1:9";
    try {
      const configs: Config[] = [];
      jest.isolateModules(() => {
        configs.push(require("../../metro.config.js") as Config);
      });
      const [config] = configs;
      if (config === undefined) throw new Error("no config");
      const inner = jest.fn();
      const handle = config.server.enhanceMiddleware(inner, {});
      const answered: { status?: number } = {};
      const response = {
        writeHead: (status: number) => {
          answered.status = status;
        },
        end: () => {},
      };
      handle(
        {
          url: "/identity/accounts",
          method: "POST",
          headers: { host: "evil.example:8081" },
          socket: { remoteAddress: "127.0.0.1" },
        },
        response,
        () => {},
      );
      expect(answered.status).toBe(403);
      expect(inner).not.toHaveBeenCalled();
    } finally {
      if (before === undefined) delete env.WS_HUB_PROXY;
      else env.WS_HUB_PROXY = before;
    }
  });
});
