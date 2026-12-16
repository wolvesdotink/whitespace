// Serves an exported web build. With a hub address it also forwards the
// hub's routes there, on one origin, as the dev server does and as a
// deployment that serves both may. Without one it forwards nothing, and the
// app calls the hub on the hub's own origin.

import { createReadStream, statSync } from "node:fs";
import { createServer, type IncomingMessage, type ServerResponse } from "node:http";
import type { Socket } from "node:net";
import { extname, join, normalize, sep } from "node:path";
import { forwardToHub, hubTarget } from "../../hubProxy";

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
 * Serves `dir` on a free port of 127.0.0.1. A path with no file extension
 * that names no file gets `index.html`, as the build's single-page output
 * expects; a missing path with an extension, such as a script, gets 404.
 * With `hubUrl`, the hub's routes go there.
 */
export async function serveApp(dir: string, hubUrl: string | null): Promise<AppServer> {
  const target = hubUrl === null ? null : hubTarget(hubUrl);
  const forward = target === null ? null : forwardToHub(target);
  const sockets = new Set<Socket>();
  const server = createServer((request, response) => {
    if (forward === null) serveFile(dir, request, response);
    else forward(request, response, () => serveFile(dir, request, response));
  });
  server.on("connection", (socket) => {
    sockets.add(socket);
    socket.once("close", () => sockets.delete(socket));
  });
  await new Promise<void>((resolve, reject) => {
    server.once("error", reject);
    server.listen(0, "127.0.0.1", resolve);
  });
  const address = server.address();
  if (address === null || typeof address === "string") {
    throw new Error(`The app's server listens on ${address}, not on a TCP port.`);
  }
  return {
    url: `http://127.0.0.1:${address.port}`,
    close: () =>
      new Promise((resolve) => {
        for (const socket of sockets) socket.destroy();
        server.close(() => resolve());
      }),
  };
}

function serveFile(dir: string, request: IncomingMessage, response: ServerResponse): void {
  let path: string;
  try {
    path = decodeURIComponent(new URL(request.url ?? "/", "http://app").pathname);
  } catch {
    answer(response, 400, "The path is not valid percent-encoding.\n");
    return;
  }
  let file = normalize(join(dir, path));
  if (!file.startsWith(dir + sep) || !isFile(file)) {
    if (extname(path) !== "") {
      answer(response, 404, "No such file.\n");
      return;
    }
    file = join(dir, "index.html");
  }
  const stream = createReadStream(file);
  stream.once("error", () => {
    if (response.headersSent) response.destroy();
    else answer(response, 500, "The file could not be read.\n");
  });
  stream.once("open", () => {
    response.writeHead(200, {
      "Content-Type": TYPES[extname(file)] ?? "application/octet-stream",
      "Cache-Control": "no-store",
    });
    if (request.method === "HEAD") {
      stream.destroy();
      response.end();
      return;
    }
    stream.pipe(response);
  });
}

function answer(response: ServerResponse, status: number, body: string): void {
  response.writeHead(status, { "Content-Type": "text/plain; charset=utf-8" });
  response.end(body);
}

function isFile(path: string): boolean {
  try {
    return statSync(path).isFile();
  } catch {
    return false;
  }
}
