// Caller input can throw or change while the client reads it. A call still
// returns a result, signs nothing and sends nothing when reading it throws,
// and it reads each piece of input once, so what it signs is what it sends.

import { type ApiResult, createApiClient } from "../src/index";
import { account, baseUrl, fakeFetch, json, recordingSigner } from "./helpers";

jest.mock("../src/generated/operations", () => {
  const actual = jest.requireActual("../src/generated/operations");
  return {
    operationTable: {
      ...actual.operationTable,
      "/test/search": { get: { signed: true, success: { "200": "json" } } },
    },
  };
});

type Untyped = (path: unknown, options?: unknown) => Promise<ApiResult<unknown>>;

const keys = "/identity/accounts/{account}/keys";
const keysBody = { account, root_key: "x", devices: [], revocations: [] };

function throwing(): never {
  throw new Error("caller input threw");
}

function setup() {
  const { fetch, sent, sentBodies } = fakeFetch(() => json(200, keysBody));
  const { signer, inputs } = recordingSigner();
  const client = createApiClient({ baseUrl, fetch, signer });
  return { client, fetch, sent, sentBodies, signer, inputs };
}

const throwingInputs: [string, string, () => unknown][] = [
  [
    "options whose path getter throws",
    keys,
    () => ({
      get path() {
        return throwing();
      },
    }),
  ],
  [
    "a path parameter whose getter throws",
    keys,
    () => ({
      path: {
        get account() {
          return throwing();
        },
      },
    }),
  ],
  ["path parameters that are null", keys, () => ({ path: null })],
  [
    "options whose query getter throws",
    "/test/search",
    () => ({
      get query() {
        return throwing();
      },
    }),
  ],
  [
    "a query whose enumeration throws",
    "/test/search",
    () => ({ query: new Proxy({}, { ownKeys: throwing }) }),
  ],
  [
    "a query member whose getter throws",
    "/test/search",
    () => ({
      query: {
        get q() {
          return throwing();
        },
      },
    }),
  ],
  [
    "a query value whose toString throws",
    "/test/search",
    () => ({ query: { q: { toString: throwing } } }),
  ],
  [
    "a query value that cannot become a string",
    "/test/search",
    () => ({ query: { q: Object.create(null) } }),
  ],
  [
    "options whose body getter throws",
    keys,
    () => ({
      path: { account },
      get body() {
        return throwing();
      },
    }),
  ],
  [
    "options whose signal getter throws",
    keys,
    () => ({
      path: { account },
      get signal() {
        return throwing();
      },
    }),
  ],
];

describe("caller input", () => {
  test.each(throwingInputs)(
    "%s ends the call with a request error before signing or sending",
    async (_, path, options) => {
      const { client, fetch, signer } = setup();

      const result = await (client.get as unknown as Untyped)(path, options());

      expect(!result.ok && result.error).toMatchObject({
        kind: "request",
        reason: "invalid_options",
      });
      expect(signer).not.toHaveBeenCalled();
      expect(fetch).not.toHaveBeenCalled();
    },
  );

  // The body is read when it is serialised, after the options. So a getter on
  // the options that returns the body gives `invalid_options` (above), while
  // anything that throws inside the body gives `invalid_body`.
  test.each<[string, () => unknown]>([
    [
      "a member whose getter throws",
      () => ({
        get certificate() {
          return throwing();
        },
      }),
    ],
    ["a toJSON that throws", () => ({ toJSON: throwing })],
    [
      "a nested member whose getter throws",
      () => ({
        a: [
          {
            get b() {
              return throwing();
            },
          },
        ],
      }),
    ],
    [
      "a cycle",
      () => {
        const body: Record<string, unknown> = {};
        body["self"] = body;
        return body;
      },
    ],
    ["a BigInt", () => ({ count: BigInt(1) })],
    ["a function, which serialises to nothing", () => () => undefined],
  ])(
    "a body with %s ends the call with invalid_body before signing or sending",
    async (_, body) => {
      const { client, fetch, signer } = setup();

      const result = await (client.get as unknown as Untyped)(keys, {
        path: { account },
        body: body(),
      });

      expect(!result.ok && result.error).toMatchObject({ kind: "request", reason: "invalid_body" });
      expect(signer).not.toHaveBeenCalled();
      expect(fetch).not.toHaveBeenCalled();
    },
  );

  test("a path that is not a string is not an operation", async () => {
    const { client, fetch } = setup();
    const path = { toString: throwing };

    const result = await (client.get as unknown as Untyped)(path);

    expect(!result.ok && result.error).toMatchObject({
      kind: "request",
      reason: "unknown_operation",
    });
    expect(fetch).not.toHaveBeenCalled();
  });

  test("a path parameter is read once, so the path signed is the path sent", async () => {
    const { client, sent, inputs } = setup();
    const values = ["first", "second"];
    let reads = 0;
    const path = {
      get account() {
        reads += 1;
        return values[reads - 1] ?? "later";
      },
    };

    const result = await (client.get as unknown as Untyped)(keys, { path });

    expect(result.ok).toBe(true);
    expect(reads).toBe(1);
    expect(inputs[0]?.path).toBe("/identity/accounts/first/keys");
    expect(new URL(sent[0]?.url ?? "").pathname).toBe(inputs[0]?.path);
  });

  test("a query value is read once, so the query signed is the query sent", async () => {
    const { client, sent, inputs } = setup();
    let reads = 0;
    const query = {
      get q() {
        reads += 1;
        return reads === 1 ? "first" : "second";
      },
    };

    await (client.get as unknown as Untyped)("/test/search", { query });

    expect(reads).toBe(1);
    expect(inputs[0]?.rawQuery).toBe("q=first");
    expect(new URL(sent[0]?.url ?? "").search).toBe("?q=first");
  });

  test("the body and the options are read once, so the body signed is the body sent", async () => {
    const { client, sentBodies, inputs } = setup();
    const reads: Record<string, number> = {};
    const count = (name: string) => {
      reads[name] = (reads[name] ?? 0) + 1;
      return reads[name];
    };
    const options = {
      get path() {
        count("path");
        return { account };
      },
      get body() {
        return count("body") === 1 ? { certificate: "first" } : { certificate: "second" };
      },
      get signal() {
        count("signal");
        return undefined;
      },
    };

    await (client.get as unknown as Untyped)(keys, options);

    expect(reads).toEqual({ path: 1, body: 1, signal: 1 });
    const decoded = new TextDecoder().decode(inputs[0]?.body);
    expect(decoded).toBe('{"certificate":"first"}');
    expect(new TextDecoder().decode(sentBodies[0])).toBe(decoded);
  });
});
