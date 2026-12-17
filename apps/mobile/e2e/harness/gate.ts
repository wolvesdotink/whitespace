// The browser's only way out: an HTTP proxy that every browser profile of a
// test uses for every address, loopback included. It forwards requests to
// the app's and the hub's origins and refuses everything else, from any
// page, worker or part of Chromium that uses the network stack.

import { Agent, createServer, request as forward, type IncomingHttpHeaders } from "node:http";
import { type AddressInfo, connect, type Socket } from "node:net";

export interface Gate {
  /** The proxy's address, `http://127.0.0.1:PORT`, for Playwright's `proxy` option. */
  readonly url: string;
  /**
   * What the gate refused since the last call, and forgets it: the URL of a
   * request, or `CONNECT host:port` for a tunnel, which a WebSocket or HTTPS
   * asks for.
   */
  takeRefused(): string[];
  /** Whether the gate refused `url` since the last `takeRefused`. */
  refused(url: string): boolean;
  close(): Promise<void>;
}

/** Headers that describe one connection and are not forwarded. */
const HOP_BY_HOP = new Set([
  "connection",
  "keep-alive",
  "proxy-authorization",
  "proxy-connection",
  "te",
  "trailer",
  "upgrade",
]);

function endToEnd(headers: IncomingHttpHeaders): IncomingHttpHeaders {
  return Object.fromEntries(Object.entries(headers).filter(([name]) => !HOP_BY_HOP.has(name)));
}

/** `host` and `port` of `host:port`, or `[null, 0]`. IPv6 is not used here. */
function splitHost(value: string): [string, number] | [null, 0] {
  const match = /^([^:[\]]+):(\d+)$/.exec(value);
  if (match === null || match[1] === undefined) return [null, 0];
  return [match[1], Number(match[2])];
}

/**
 * Opens a gate on a free port of 127.0.0.1 that lets through only requests
 * to `origins`. A refused request has its connection closed without an
 * answer, so the page sees a failed request; a refused tunnel gets 403.
 */
export async function openGate(origins: readonly string[]): Promise<Gate> {
  const allowed = new Set(origins);
  const refused = new Set<string>();
  // One connection per forwarded request. An origin closes a connection
  // that stays idle (Node's server 6 seconds after its last answer: a
  // keepAliveTimeout of 5 seconds, which it announces, plus a
  // keepAliveTimeoutBuffer of 1; the hub after its header read limit, 30
  // seconds by default), and a request the gate sent on such a connection
  // at that moment would be lost: the page would see a failed request that
  // no browser without the gate sees.
  const agent = new Agent({ keepAlive: false });
  const sockets = new Set<Socket>();
  const server = createServer((request, response) => {
    let target: URL;
    try {
      target = new URL(request.url ?? "");
    } catch {
      response.writeHead(400).end();
      return;
    }
    if (!allowed.has(target.origin)) {
      refused.add(target.href);
      request.socket.destroy();
      return;
    }
    const out = forward(
      target,
      { method: request.method, headers: endToEnd(request.headers), agent },
      (answer) => {
        response.writeHead(
          answer.statusCode ?? 502,
          answer.statusMessage,
          endToEnd(answer.headers),
        );
        answer.pipe(response);
      },
    );
    out.once("error", () => response.destroy());
    request.pipe(out);
  });
  // A tunnel carries a WebSocket, or a request of Playwright's own
  // `page.request`, to its `host:port`, which stands for the plain-HTTP
  // origin there: the suite uses no TLS.
  server.on("connect", (request, socket: Socket, head: Buffer) => {
    const [host, port] = splitHost(request.url ?? "");
    if (host === null || !allowed.has(`http://${request.url}`)) {
      refused.add(`CONNECT ${request.url ?? ""}`);
      socket.end("HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n");
      return;
    }
    const tunnel = connect(port, host, () => {
      socket.write("HTTP/1.1 200 Connection Established\r\n\r\n");
      tunnel.write(head);
      tunnel.pipe(socket);
      socket.pipe(tunnel);
    });
    tunnel.once("error", () => socket.destroy());
    socket.once("error", () => tunnel.destroy());
    sockets.add(tunnel);
    tunnel.once("close", () => sockets.delete(tunnel));
  });
  // Chromium tunnels a WebSocket with CONNECT. The app opens none, so an
  // upgrade sent as a plain request is refused, whatever its origin.
  server.on("upgrade", (request, socket: Socket) => {
    refused.add(request.url ?? "");
    socket.destroy();
  });
  server.on("connection", (socket) => {
    sockets.add(socket);
    socket.once("close", () => sockets.delete(socket));
  });
  await new Promise<void>((resolve, reject) => {
    server.once("error", reject);
    server.listen(0, "127.0.0.1", resolve);
  });
  const address: AddressInfo | string | null = server.address();
  if (address === null || typeof address === "string") {
    throw new Error(`The gate listens on ${address}, not on a TCP port.`);
  }
  return {
    url: `http://127.0.0.1:${address.port}`,
    takeRefused() {
      const taken = [...refused];
      refused.clear();
      return taken;
    },
    refused: (url) => refused.has(url),
    close: () =>
      new Promise((resolve) => {
        for (const socket of sockets) socket.destroy();
        agent.destroy();
        server.close(() => resolve());
      }),
  };
}
