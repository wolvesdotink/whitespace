// A fetch over Node's own HTTP client, for the flow test against the test
// hub. Under jest-expo the global fetch is Expo's, which needs the native
// module that a test does not have.

import { request } from "node:http";
import type { FetchFunction } from "@whitespace/api-client";

export const nodeFetch: FetchFunction = async (input, init) => {
  // A video or a sound goes as a file.
  const sent = init.body instanceof Blob ? await init.body.arrayBuffer() : init.body;
  return new Promise<Response>((resolve, reject) => {
    const url = new URL(input);
    if (url.protocol !== "http:") {
      reject(new TypeError("the test fetch speaks only http"));
      return;
    }
    const headers: Record<string, string> = {};
    new Headers(init.headers).forEach((value, key) => {
      headers[key] = value;
    });
    const body =
      sent === undefined || sent === null
        ? undefined
        : typeof sent === "string"
          ? Buffer.from(sent)
          : Buffer.from(sent as Uint8Array);
    if (body !== undefined) headers["content-length"] = String(body.length);
    const outgoing = request(
      url,
      { method: init.method ?? "GET", headers, signal: init.signal ?? undefined },
      (incoming) => {
        const chunks: Buffer[] = [];
        incoming.on("data", (chunk: Buffer) => chunks.push(chunk));
        incoming.on("error", reject);
        incoming.on("end", () => {
          const answer = new Headers();
          for (const [key, value] of Object.entries(incoming.headers)) {
            if (typeof value === "string") answer.set(key, value);
            else if (Array.isArray(value)) for (const item of value) answer.append(key, item);
          }
          const status = incoming.statusCode ?? 0;
          const empty = status === 204 || status === 304;
          resolve(
            new Response(empty ? null : Buffer.concat(chunks), {
              status,
              statusText: incoming.statusMessage ?? "",
              headers: answer,
            }),
          );
        });
      },
    );
    outgoing.on("error", reject);
    outgoing.end(body);
  });
};
