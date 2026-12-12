import { ApiProblem, type ApiResult, createApiClient } from "../src/index";
import { account, baseUrl, fakeFetch, json, problem } from "./helpers";

async function reserve(response: () => Response | Promise<Response>) {
  const { fetch } = fakeFetch(response);
  const client = createApiClient({ baseUrl, fetch });
  return client.post("/identity/reservations", { body: { root_key: "AAAA" } });
}

function errorOf<T>(result: ApiResult<T>) {
  if (result.ok) throw new Error("expected a failure");
  return result.error;
}

/** The status of a problem and what `read` returns for it. */
function problemOf<T>(result: ApiResult<T>) {
  const error = errorOf(result);
  if (!(error instanceof ApiProblem)) throw new Error(`expected a problem, got ${error.kind}`);
  return { status: error.status, ...error.read() };
}

describe("responses", () => {
  test("a success is typed by status", async () => {
    const result = await reserve(() => json(201, { account, expires_at: 1700000000 }));

    expect(result).toMatchObject({ ok: true, status: 201 });
    if (result.ok) {
      // Compiles only because data is typed as a Reservation.
      const id: string = result.data.account;
      expect(id).toBe(account);
    }
  });

  test("a problem becomes an ApiProblem, unknown members kept apart", async () => {
    const result = await reserve(() =>
      problem(400, {
        type: "https://hub.example/problems/malformed",
        title: "Bad Request",
        status: 400,
        detail: "The root key does not parse.",
        instance: "/identity/reservations",
        code: "malformed",
        pointer: "/root_key",
        block: 2,
        objects: ["01aa", "01bb"],
        retry_after: 5,
        field: { name: "root_key" },
      }),
    );

    const error = errorOf(result);
    expect(error).toBeInstanceOf(ApiProblem);
    expect(error).toMatchObject({ kind: "problem", name: "ApiProblem", status: 400 });
    expect(problemOf(result)).toMatchObject({
      status: 400,
      type: "https://hub.example/problems/malformed",
      title: "Bad Request",
      detail: "The root key does not parse.",
      instance: "/identity/reservations",
      code: "malformed",
      pointer: "/root_key",
      block: 2,
      objects: ["01aa", "01bb"],
      // A declared member such as `pointer` is not an extension.
      extensions: { retry_after: 5, field: { name: "root_key" } },
    });
  });

  test("callers branch on the code", async () => {
    const result = await reserve(() =>
      problem(401, { type: "about:blank", title: "Unauthorized", status: 401, code: "expired" }),
    );

    const error = errorOf(result);
    const expired = error.kind === "problem" && error.is("expired");
    expect(expired).toBe(true);
    expect(error.kind === "problem" && error.is("malformed")).toBe(false);
  });

  test("a problem without a code matches no code", async () => {
    const result = await reserve(() => problem(401, { title: "Unauthorized", status: 401 }));

    const error = errorOf(result);
    if (error.kind !== "problem") throw new Error("expected a problem");
    expect(error.is("")).toBe(false);
    expect(error.is("null")).toBe(false);
    expect(error.read().code).toBeNull();
  });

  test("read returns a new copy each time", async () => {
    const result = await reserve(() =>
      problem(400, { code: "malformed", objects: ["01aa"], hint: { field: "root_key" } }),
    );

    const error = errorOf(result);
    if (error.kind !== "problem") throw new Error("expected a problem");
    const first = error.read();
    (first.extensions as { hint: { field: string } }).hint.field = "changed";
    first.headers.set("X-Changed", "1");
    (first.objects as string[]).push("01bb");
    const second = error.read();
    expect(second).not.toBe(first);
    expect(second.extensions).toEqual({ hint: { field: "root_key" } });
    expect(second.headers.has("X-Changed")).toBe(false);
    expect(second.objects).toEqual(["01aa"]);
  });

  test("a problem with only the required members, media type parameters and no type", async () => {
    const result = await reserve(
      () =>
        new Response(JSON.stringify({ title: "Service Unavailable", status: 503 }), {
          status: 503,
          headers: { "Content-Type": "Application/Problem+JSON; charset=utf-8" },
        }),
    );

    expect(problemOf(result)).toMatchObject({
      status: 503,
      type: "about:blank",
      title: "Service Unavailable",
      detail: null,
      instance: null,
      code: null,
      extensions: {},
    });
  });

  test("the HTTP status wins over the status member", async () => {
    const result = await reserve(() => problem(409, { title: "Conflict", status: 400 }));

    expect(problemOf(result)).toMatchObject({ status: 409 });
  });

  test("a member named __proto__ stays a plain member", async () => {
    const result = await reserve(
      () =>
        new Response('{"title":"Bad Request","status":400,"__proto__":{"polluted":true}}', {
          status: 400,
          headers: { "Content-Type": "application/problem+json" },
        }),
    );

    const { extensions } = problemOf(result);
    expect(Object.getPrototypeOf(extensions)).toBe(Object.prototype);
    expect(Object.hasOwn(extensions, "__proto__")).toBe(true);
    expect((extensions as { polluted?: unknown }).polluted).toBeUndefined();
  });

  test("a problem with a status member of the wrong type keeps its code", async () => {
    const result = await reserve(
      () =>
        new Response('{"title":"Bad Request","status":"400","code":"expired"}', {
          status: 400,
          headers: { "Content-Type": "application/problem+json" },
        }),
    );

    expect(problemOf(result)).toMatchObject({ status: 400, code: "expired" });
  });

  test("a problem without a title is still a problem", async () => {
    const result = await reserve(() => problem(401, { status: 401, code: "expired" }));

    expect(problemOf(result)).toMatchObject({
      status: 401,
      title: null,
      code: "expired",
    });
  });

  test("each member of the wrong type is ignored on its own", async () => {
    const result = await reserve(() =>
      problem(422, {
        type: 7,
        title: ["Unprocessable"],
        status: { value: 422 },
        detail: false,
        instance: 1,
        pointer: ["/handle"],
        block: "2",
        objects: ["01aa", 7],
        code: 7,
        hint: "kept",
      }),
    );

    expect(problemOf(result)).toMatchObject({
      status: 422,
      type: "about:blank",
      title: null,
      detail: null,
      instance: null,
      pointer: null,
      block: null,
      objects: null,
      code: null,
      extensions: { hint: "kept" },
    });
  });

  test("each member of the right type is read although another one is wrong", async () => {
    const result = await reserve(() =>
      problem(409, {
        type: "https://hub.example/problems/taken",
        title: 7,
        detail: "taken",
        instance: "/identity/reservations",
        code: "taken",
      }),
    );

    expect(problemOf(result)).toMatchObject({
      type: "https://hub.example/problems/taken",
      title: null,
      detail: "taken",
      instance: "/identity/reservations",
      code: "taken",
    });
  });

  test.each([
    ["an array", [{ title: "Bad Request" }]],
    ["an empty array", []],
    ["null", null],
    ["a string", "Bad Request"],
    ["a number", 400],
  ])("a problem body that is %s is an invalid problem", async (_, body) => {
    const result = await reserve(() => problem(400, body));

    expect(errorOf(result)).toMatchObject({
      kind: "response",
      status: 400,
      reason: "invalid_problem",
    });
  });

  test("a problem body that is not JSON", async () => {
    const result = await reserve(
      () =>
        new Response("{not json", {
          status: 500,
          headers: { "Content-Type": "application/problem+json" },
        }),
    );

    expect(errorOf(result)).toMatchObject({
      kind: "response",
      status: 500,
      reason: "invalid_json",
    });
  });

  test("an error status without a problem body", async () => {
    const result = await reserve(
      () =>
        new Response("<html>Bad gateway</html>", {
          status: 502,
          headers: { "Content-Type": "text/html" },
        }),
    );

    expect(errorOf(result)).toMatchObject({
      kind: "response",
      status: 502,
      reason: "not_a_problem",
    });
  });

  test("a success body that is not JSON", async () => {
    const result = await reserve(
      () => new Response("{", { status: 201, headers: { "Content-Type": "application/json" } }),
    );

    expect(errorOf(result)).toMatchObject({
      kind: "response",
      status: 201,
      reason: "invalid_json",
    });
  });

  test("a success body of another media type", async () => {
    const result = await reserve(
      () => new Response("ok", { status: 201, headers: { "Content-Type": "text/plain" } }),
    );

    expect(errorOf(result)).toMatchObject({
      kind: "response",
      status: 201,
      reason: "unexpected_content_type",
    });
  });

  test("a 204 where the spec lists only a JSON 200 is an unexpected status", async () => {
    const { fetch } = fakeFetch(() => new Response(null, { status: 204 }));
    const client = createApiClient({ baseUrl, fetch });

    const result = await client.get("/healthz");

    expect(errorOf(result)).toMatchObject({
      kind: "response",
      status: 204,
      reason: "unexpected_status",
    });
  });

  test("a network failure keeps no cause", async () => {
    const result = await reserve(() => Promise.reject(new TypeError("fetch failed")));

    const error = errorOf(result);
    expect(error).toMatchObject({ kind: "network", aborted: false, name: "ApiNetworkError" });
    expect(error.cause).toBeUndefined();
    expect("cause" in error).toBe(false);
  });

  test("an aborted call", async () => {
    const controller = new AbortController();
    controller.abort();
    const client = createApiClient({ baseUrl, fetch: (url, init) => fetch(url, init) });

    const result = await client.get("/healthz", { signal: controller.signal });

    expect(errorOf(result)).toMatchObject({ kind: "network", aborted: true });
  });

  test("an unknown path is refused before anything is sent", async () => {
    const { fetch } = fakeFetch(() => json(200, {}));
    const client = createApiClient({ baseUrl, fetch });

    const results = await Promise.all([
      (client.get as unknown as (path: string) => Promise<ApiResult<never>>)("/nowhere"),
      (client.get as unknown as (path: string) => Promise<ApiResult<never>>)("constructor"),
    ]);

    for (const result of results) {
      expect(errorOf(result)).toMatchObject({ kind: "request", reason: "unknown_operation" });
    }
    expect(fetch).not.toHaveBeenCalled();
  });

  test("a path that names a property of Object.prototype is not an operation", async () => {
    const { fetch } = fakeFetch(() => json(200, {}));
    const client = createApiClient({ baseUrl, fetch });
    const polluted = { signed: false, success: { "200": "json" } };
    Object.defineProperty(Object.prototype, "get", { value: polluted, configurable: true });
    try {
      const result = await (client.get as unknown as (path: string) => Promise<ApiResult<never>>)(
        "constructor",
      );
      expect(errorOf(result)).toMatchObject({ kind: "request", reason: "unknown_operation" });
      expect(fetch).not.toHaveBeenCalled();
    } finally {
      delete (Object.prototype as { get?: unknown }).get;
    }
  });

  test("error messages hold no body, signature or header value", async () => {
    const secret = "SECRETBODYMARKER";
    const signature = "U0lHTkFUVVJFTUFSS0VS";
    const answers: (() => Response | Promise<Response>)[] = [
      () => Promise.reject(new TypeError("fetch failed")),
      () =>
        new Response(`{"${secret}`, {
          status: 500,
          headers: { "Content-Type": "application/problem+json" },
        }),
      () =>
        new Response(secret, {
          status: 502,
          headers: { "Content-Type": "text/plain", "X-Value": secret },
        }),
      () => problem(400, { title: "Bad Request", status: 400, detail: secret, code: "malformed" }),
      () =>
        new Response(null, { status: 307, headers: { Location: `https://${secret}.example/` } }),
    ];
    for (const answer of answers) {
      const { fetch } = fakeFetch(answer);
      const client = createApiClient({ baseUrl, fetch, signer: () => signature });
      const result = await client.post("/identity/accounts", {
        body: { account, certificate: secret },
      });
      const error = errorOf(result);
      expect(error.message).not.toContain(secret);
      expect(error.message).not.toContain(signature);
      expect(String(error)).not.toContain(secret);
    }
  });
});

describe("configuration", () => {
  test.each([
    ["not a URL", "hub.example"],
    ["another scheme", "ftp://hub.example"],
    ["a query", "https://hub.example/?a=1"],
    ["a fragment", "https://hub.example/#a"],
    // These parse to an empty query and an empty fragment.
    ["an empty query", "https://hub.example/api?"],
    ["an empty fragment", "https://hub.example/api#"],
    ["an empty query and fragment", "https://hub.example/api?#"],
    // Built from parts, so that the secret scan does not read a URL with
    // a password in this file.
    ["user info", `https://${["user", "pass"].join(":")}@hub.example/`],
  ])("a base URL with %s is refused", (_, baseUrl) => {
    expect(() => createApiClient({ baseUrl })).toThrow(TypeError);
  });

  test("the global fetch is looked up at each call", async () => {
    const original = globalThis.fetch;
    const client = createApiClient({ baseUrl });
    const { fetch } = fakeFetch(() => json(200, { status: "ok" }));
    globalThis.fetch = fetch as unknown as typeof globalThis.fetch;
    try {
      const result = await client.get("/healthz");
      expect(result.ok).toBe(true);
      expect(fetch).toHaveBeenCalledTimes(1);
    } finally {
      globalThis.fetch = original;
    }
  });
});
