// An error of the client may end up in a log, a crash report or an error
// tracker. These tests put a marker in every place a secret could come from
// and check that no way of printing or walking an error shows one: the
// string, JSON, the console, Node's inspect in several option sets, and a
// walker that reads every property of the error and its prototype chain and
// calls every getter, as an error tracker might.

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
  code: "CODEMARKER",
  status: "STATUSMARKER",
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

/**
 * Every string a tracker could find by walking a value: for the value and each
 * object on its prototype chain, it reads every own property descriptor, takes
 * data values and calls every getter with the value as receiver, iterates
 * iterables such as Headers, and recurses into what it finds to a fixed depth.
 */
function walk(root: unknown): string[] {
  const found: string[] = [];
  const seen = new Set<unknown>();
  const visit = (value: unknown, depth: number): void => {
    if (typeof value === "string") {
      found.push(value);
      return;
    }
    if (typeof value === "symbol") {
      found.push(String(value.description));
      return;
    }
    if (value === null || (typeof value !== "object" && typeof value !== "function")) return;
    if (depth > 6 || seen.has(value)) return;
    seen.add(value);
    for (
      let holder: object | null = value;
      holder !== null;
      holder = Object.getPrototypeOf(holder)
    ) {
      for (const key of Reflect.ownKeys(holder)) {
        if (typeof key === "string") found.push(key);
        const descriptor = Object.getOwnPropertyDescriptor(holder, key);
        if (descriptor === undefined) continue;
        if ("value" in descriptor) visit(descriptor.value, depth + 1);
        if (descriptor.get !== undefined) {
          try {
            visit(descriptor.get.call(value), depth + 1);
          } catch {
            // Some getters, such as Function.prototype.caller, throw.
          }
        }
      }
    }
    if (typeof value === "object" && Symbol.iterator in value) {
      try {
        let count = 0;
        for (const item of value as Iterable<unknown>) {
          if (count++ > 100) break;
          visit(item, depth + 1);
        }
      } catch {
        // Iterating an iterator prototype without an instance throws.
      }
    }
  };
  visit(root, 0);
  return found;
}

function views(value: unknown): Record<string, string> {
  return {
    string: String(value),
    json: JSON.stringify(value),
    inspect: inspect(value),
    inspectHidden: inspect(value, { depth: null, showHidden: true, getters: true }),
    inspectRaw: inspect(value, {
      customInspect: false,
      showHidden: true,
      getters: true,
      depth: null,
    }),
    console: consoleOutput(value),
    walk: walk(value).join("\n"),
    entries: JSON.stringify([Object.entries(value as object), { ...(value as object) }]),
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
              code: marker.code,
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
    "a transport that gives a status that is not a number",
    () =>
      failWith(async () => {
        const response = new Response(marker.responseBody, {
          status: 502,
          headers: { "Content-Type": "text/plain", "X-Debug": marker.header },
        });
        Object.defineProperty(response, "status", { value: marker.status });
        return response;
      }),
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

  test("the walker finds what a getter returns", () => {
    // Guards the walker itself: a getter on the prototype, as the errors had
    // before, would be found.
    class Leaky extends Error {
      get detail(): string {
        return marker.detail;
      }
    }
    expect(walk(new Leaky("x"))).toContain(marker.detail);
    expect(walk({ headers: new Headers({ "X-Debug": marker.header }) })).toContain(marker.header);
  });

  test("an error shows its class, kind, fixed message and status", async () => {
    const { error } = await run(4);

    expect(JSON.parse(JSON.stringify(error))).toEqual({
      name: "ApiProblem",
      message: "The hub answered 400 with a problem.",
      kind: "problem",
      status: 400,
    });
    const text = inspect(error);
    expect(text).toContain("ApiProblem: The hub answered 400 with a problem.");
    expect(text).toContain('kind: "problem"');
    expect(String(error)).toBe("ApiProblem: The hub answered 400 with a problem.");
    expect(Object.keys(error).sort()).toEqual(["kind", "status"]);
  });

  test("a status that is not a number becomes 0", async () => {
    const { error } = await run(6);

    expect(error).toMatchObject({ kind: "response", status: 0, reason: "not_a_problem" });
    expect(error.message).toBe("The hub answered 0 with an unusable response: not_a_problem.");
  });

  test("a problem's members come out through read and is", async () => {
    const { error } = await run(4);
    if (error.kind !== "problem") throw new Error("expected a problem");

    expect(error.is(marker.code)).toBe(true);
    const data = error.read();
    expect(data).toMatchObject({
      code: marker.code,
      detail: marker.detail,
      title: marker.title,
      type: `https://hub.example/${marker.type}`,
      instance: `/${marker.instance}`,
      pointer: `/${marker.pointer}`,
      extensions: { hint: { nested: { deeper: marker.extension } } },
    });
    expect(data.headers.get("X-Debug")).toBe(marker.header);
  });

  test("a response error's headers come out through read", async () => {
    const { error } = await run(5);
    if (error.kind !== "response") throw new Error("expected a response error");

    expect(error.read().headers.get("X-Debug")).toBe(marker.header);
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
