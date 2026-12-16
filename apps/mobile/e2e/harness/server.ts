// Serves an exported web build and forwards the hub's routes to the hub, on
// one origin, as the dev server does and as a deployment that serves both may.

import { createReadStream, statSync } from "node:fs";
import { createServer, type IncomingMessage, type ServerResponse } from "node:http";
import type { AddressInfo, Socket } from "node:net";
import { extname, join, normalize, sep } from "node:path";

const { forwardToHub, hubTarget } = require("../../hubProxy") as {
  forwardToHub: (
    target: URL,
  ) => (request: IncomingMessage, response: ServerResponse, next: () => void) => void;
  hubTarget: (value: string) => URL;
};

const TYPES: Record<string, string> = {
  ".html": "text/html; charset=utf-8",
  ".js": "text/javascript; charset=utf-8",
  ".json": "application/json",
  ".css": "text/css",
  ".png": "image/png",
  ".jpg": "image/jpeg",
  ".svg": "image/svg+xml",
  ".ttf": "font/ttf",
  ".otf": "font/otf",
  ".woff": "font/woff",
  ".woff2": "font/woff2",
  ".ico": "image/x-icon",
  ".wasm": "application/wasm",
};

export interface AppServer {
  /** `http://127.0.0.1:PORT`. */
  readonly url: string;
  close(): Promise<void>;
}

/**
 * Serves `dir` on a free port of 127.0.0.1. A path that names no file gets
 * `index.html`, as the build's single-page output expects. The hub's routes
 * go to `hubUrl`.
 */
export async function serveApp(dir: string, hubUrl: string): Promise<AppServer> {
  const forward = forwardToHub(hubTarget(hubUrl));
  const sockets = new Set<Socket>();
  const server = createServer((request, response) =>
    forward(request, response, () => serveFile(dir, request, response)),
  );
  server.on("connection", (socket) => {
    sockets.add(socket);
    socket.once("close", () => sockets.delete(socket));
  });
  await new Promise<void>((resolve, reject) => {
    server.once("error", reject);
    server.listen(0, "127.0.0.1", resolve);
  });
  const { port } = server.address() as AddressInfo;
  return {
    url: `http://127.0.0.1:${port}`,
    close: () =>
      new Promise((resolve) => {
        for (const socket of sockets) socket.destroy();
        server.close(() => resolve());
      }),
  };
}

function serveFile(dir: string, request: IncomingMessage, response: ServerResponse): void {
  const path = decodeURIComponent(new URL(request.url ?? "/", "http://app").pathname);
  let file = normalize(join(dir, path));
  if (!file.startsWith(dir + sep) || !isFile(file)) file = join(dir, "index.html");
  response.writeHead(200, {
    "Content-Type": TYPES[extname(file)] ?? "application/octet-stream",
    "Cache-Control": "no-store",
  });
  if (request.method === "HEAD") {
    response.end();
    return;
  }
  createReadStream(file).pipe(response);
}

function isFile(path: string): boolean {
  try {
    return statSync(path).isFile();
  } catch {
    return false;
  }
}
