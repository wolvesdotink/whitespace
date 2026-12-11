// An error of the client may end up in a log, a crash report or an error
// tracker. These tests put a marker in every place a secret could come from
// and check that no way of printing an error shows one.

import { Console } from "node:console";
import { Writable } from "node:stream";
import { inspect } from "node:util";
import { type ApiError, type ApiResult, createApiClient, type FetchFunction } from "../src/index";
import { account, baseUrl } from "./helpers";

const marker = {
  signature: "U0lHTkFUVVJFTUFSS0VS",
  body: "BODYMARKER",
  responseBody: "RESPONSEBODYMARKER",
  detail: "DETAILMARKER",
  title: "TITLEMARKER",
  type: "TYPEMARKER",
  instance: "INSTANCEMARKER",
  pointer: "POINTERMARKER",
  extension: "EXTENSIONMARKER",
  header: "HEADERMARKER",
  fetchError: "FETCHERRORMARKER",
  signerError: "SIGNERERRORMARKER",
};

/** Everything that `console.error` and `console.log` write for a value. */
function consoleOutput(value: unknown): string {
  let output = "";
  const stream = new Writable({
    write(chunk, _encoding, done) {
      output += String(chunk);
      done();
    },
  });
  const console = new Console({ stdout: stream, stderr: stream, colorMode: false });
  console.error(value);
  console.log(value);
  console.error("failed:", value);
  return output;
}

function views(value: unknown): Record<string, string> {
  return {
    string: String(value),
    json: JSON.stringify(value),
    inspect: inspect(value, { depth: 5, showHidden: false }),
    console: consoleOutput(value),
  };
}

async function failWith(
  fetch: FetchFunction,
  signer: () => string = () => marker.signature,
): Promise<{ result: ApiResult<unknown>; error: ApiError }> {
  const client = createApiClient({ baseUrl, fetch, signer });
  const result = await client.post("/identity/accounts", {
    body: { account, certificate: marker.body },
  });
  if (result.ok) throw new Error("expected a failure");
  return { result, error: result.error };
}

const problemHeaders = {
  "Content-Type": "application/problem+json",
  "X-Debug": marker.header,
};

const cases: [string, () => Promise<{ result: ApiResult<unknown>; error: ApiError }>][] = [
  [
    "a fetch that rejects with the signature and the body in its message",
    () =>
      failWith(async (_url, init) => {
        const headers = init.headers as Record<string, string>;
        const body = new TextDecoder().decode(init.body as Uint8Array);
        const error = new Error(`${headers["Whitespace-Signature"]} ${body} ${marker.fetchError}`);
        (error as { request?: unknown }).request = { headers, body };
        throw error;
      }),
  ],
  [
    "a signer that throws",
    () =>
      failWith(
        async () => new Response(null, { status: 201 }),
        () => {
          throw new Error(marker.signerError);
        },
      ),
  ],
  [
    "a success body that is not JSON",
    () =>
      failWith(
        async () =>
          new Response(`${marker.responseBody} {`, {
            status: 201,
            headers: { "Content-Type": "application/json", "X-Debug": marker.header },
          }),
      ),
  ],
  [
    "a problem body that is not JSON",
    () =>
      failWith(
        async () =>
          new Response(`{"${marker.responseBody}`, { status: 400, headers: problemHeaders }),
      ),
  ],
  [
    "a problem with secrets in its members, an extension and a header",
    () =>
      failWith(
        async () =>
          new Response(
            JSON.stringify({
              type: `https://hub.example/${marker.type}`,
              title: marker.title,
              status: 400,
              detail: marker.detail,
              instance: `/${marker.instance}`,
              pointer: `/${marker.pointer}`,
              code: "malformed",
              hint: { nested: { deeper: marker.extension } },
            }),
            { status: 400, headers: problemHeaders },
          ),
      ),
  ],
  [
    "an error without a problem body",
    () =>
      failWith(
        async () =>
          new Response(marker.responseBody, {
            status: 502,
            headers: { "Content-Type": "text/plain", "X-Debug": marker.header },
          }),
      ),
  ],
  [
    "a redirect",
    () =>
      failWith(
        async () =>
          new Response(null, {
            status: 307,
            headers: { Location: `https://hub.example/${marker.header}` },
          }),
      ),
  ],
];

function run(index: number) {
  const make = cases[index]?.[1];
  if (make === undefined) throw new Error("no such case");
  return make();
}

describe("what an error shows of itself", () => {
  test.each(cases)("%s shows no secret", async (_, make) => {
    const { result, error } = await make();

    expect("cause" in error).toBe(false);
    for (const value of [error, result]) {
      for (const [view, text] of Object.entries(views(value))) {
        for (const secret of Object.values(marker)) {
          if (text.includes(secret)) throw new Error(`${view} shows ${secret}:\n${text}`);
        }
      }
    }
  });

  test("an error shows its class, kind, fixed message, status and code", async () => {
    const { error } = await run(4);

    expect(JSON.parse(JSON.stringify(error))).toEqual({
      name: "ApiProblem",
      message: "The hub answered 400 with a problem.",
      kind: "problem",
      status: 400,
      code: "malformed",
    });
    const text = inspect(error);
    expect(text).toContain("ApiProblem: The hub answered 400 with a problem.");
    expect(text).toContain('kind: "problem"');
    expect(text).toContain('code: "malformed"');
    expect(String(error)).toBe("ApiProblem: The hub answered 400 with a problem.");
  });

  test("a problem's hidden members stay readable by name", async () => {
    const { error } = await run(4);
    if (error.kind !== "problem") throw new Error("expected a problem");

    expect(error.detail).toBe(marker.detail);
    expect(error.title).toBe(marker.title);
    expect(error.type).toBe(`https://hub.example/${marker.type}`);
    expect(error.instance).toBe(`/${marker.instance}`);
    expect(error.pointer).toBe(`/${marker.pointer}`);
    expect(error.extensions).toEqual({ hint: { nested: { deeper: marker.extension } } });
    expect(error.headers.get("X-Debug")).toBe(marker.header);
    expect(Object.keys(error).sort()).toEqual(["code", "kind", "status"]);
  });

  test("a response error's headers stay readable by name", async () => {
    const { error } = await run(5);
    if (error.kind !== "response") throw new Error("expected a response error");

    expect(error.headers.get("X-Debug")).toBe(marker.header);
    expect(Object.keys(error).sort()).toEqual(["kind", "reason", "status"]);
  });

  test("an aborted call says so without keeping the platform's error", async () => {
    const controller = new AbortController();
    controller.abort();
    const client = createApiClient({ baseUrl, fetch: (url, init) => fetch(url, init) });
    const aborted = await client.get("/healthz", { signal: controller.signal });

    expect(!aborted.ok && aborted.error).toMatchObject({ kind: "network", aborted: true });
    expect(!aborted.ok && JSON.parse(JSON.stringify(aborted.error))).toMatchObject({
      aborted: true,
    });
  });
});
