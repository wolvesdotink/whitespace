// The client signs and sends only request targets in one wire-safe form:
// path segments, query names and query values of RFC 3986 unreserved
// characters and `%XX` escapes with upper-case hex. The JavaScript URL parser
// keeps such a target as it is, and OkHttp, which Expo's fetch uses on
// Android, does not re-encode it. A character such as `|` is kept by the URL
// parser but encoded by OkHttp, so a target with one would be signed in one
// form and sent in another.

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

type Untyped = (path: string, options?: unknown) => Promise<ApiResult<unknown>>;

const keys = "/identity/accounts/{account}/keys";
const keysBody = { account, root_key: "x", devices: [], revocations: [] };
const wirePath = /^(?:\/(?:[A-Za-z0-9._~-]|%[0-9A-F]{2})+)+$/;
const wireComponent = "(?:[A-Za-z0-9._~-]|%[0-9A-F]{2})*";
const wireQuery = new RegExp(
  `^${wireComponent}=${wireComponent}(?:&${wireComponent}=${wireComponent})*$`,
);

function setup(base = baseUrl) {
  const { fetch, sent } = fakeFetch(() => json(200, keysBody));
  const { signer, inputs } = recordingSigner();
  const client = createApiClient({ baseUrl: base, fetch, signer });
  return { client, fetch, sent, signer, inputs };
}

const characters: [string, string][] = [
  ["a vertical bar", "a|b"],
  ["a caret", "a^b"],
  ["a back quote", "a`b"],
  ["an opening brace", "a{b"],
  ["a closing brace", "a}b"],
  ["a space", "a b"],
  ["an apostrophe", "a'b"],
  ["an opening parenthesis", "a(b"],
  ["a closing parenthesis", "a)b"],
  ["an exclamation mark", "a!b"],
  ["an asterisk", "a*b"],
  ["a plus sign", "a+b"],
  ["a percent sign", "a%b"],
  ["an escape that is already there", "a%7cb"],
  ["a non-ASCII letter", "aüb"],
  ["an emoji", "a😀b"],
];

describe("the wire-safe form", () => {
  test.each(characters)(
    "%s in a path parameter is signed as it is sent, in the strict form",
    async (_, value) => {
      const { client, sent, inputs } = setup();

      const result = await client.get(keys, { path: { account: value } });

      expect(result.ok).toBe(true);
      const signedPath = inputs[0]?.path ?? "";
      expect(signedPath).toMatch(wirePath);
      expect(sent[0]?.url).toBe(`https://hub.example${signedPath}`);
      expect(new URL(sent[0]?.url ?? "").pathname).toBe(signedPath);
      const segment = signedPath.split("/")[3] ?? "";
      expect(decodeURIComponent(segment)).toBe(value);
    },
  );

  test.each(characters)(
    "%s in a query name and value is signed as it is sent, in the strict form",
    async (_, value) => {
      const { client, sent, inputs } = setup();

      const result = await (client.get as unknown as Untyped)("/test/search", {
        query: { [value]: value, q: [value, "x"] },
      });

      expect(result.ok).toBe(true);
      const rawQuery = inputs[0]?.rawQuery ?? "";
      expect(rawQuery).toMatch(wireQuery);
      expect(sent[0]?.url).toBe(`https://hub.example/test/search?${rawQuery}`);
      expect(new URL(sent[0]?.url ?? "").search).toBe(`?${rawQuery}`);
      const pairs = rawQuery.split("&").map((pair) => pair.split("=").map(decodeURIComponent));
      expect(pairs).toEqual([
        [value, value],
        ["q", value],
        ["q", "x"],
      ]);
    },
  );

  test("a space in a query value is %20, never +", async () => {
    const { client, inputs } = setup();

    await (client.get as unknown as Untyped)("/test/search", { query: { q: "a b" } });

    expect(inputs[0]?.rawQuery).toBe("q=a%20b");
  });

  test("the characters encodeURIComponent leaves alone are encoded", async () => {
    const { client, inputs } = setup();

    await client.get(keys, { path: { account: "!'()*" } });

    expect(inputs[0]?.path).toBe("/identity/accounts/%21%27%28%29%2A/keys");
  });

  test("a query value with no UTF-8 form is refused before signing or sending", async () => {
    const { client, fetch, signer } = setup();

    const result = await (client.get as unknown as Untyped)("/test/search", {
      query: { q: "\ud800" },
    });

    expect(!result.ok && result.error).toMatchObject({
      kind: "request",
      reason: "invalid_query_parameter",
    });
    expect(signer).not.toHaveBeenCalled();
    expect(fetch).not.toHaveBeenCalled();
  });

  test.each([
    ["a vertical bar", "https://hub.example/api|v1"],
    ["an apostrophe", "https://hub.example/api'v1"],
    ["lower-case hex", "https://hub.example/api%7cv1"],
    ["an empty segment", "https://hub.example/api//v1"],
    ["two trailing slashes", "https://hub.example/api//"],
  ])("a base URL with %s in its path is refused", (_, base) => {
    expect(() => createApiClient({ baseUrl: base })).toThrow(TypeError);
  });

  test.each([
    ["no path", "https://hub.example", "/identity/accounts/x/keys"],
    ["a slash", "https://hub.example/", "/identity/accounts/x/keys"],
    ["a path", "https://hub.example/api/v1", "/api/v1/identity/accounts/x/keys"],
    ["a trailing slash", "https://hub.example/api/", "/api/identity/accounts/x/keys"],
    ["an upper-case escape", "https://hub.example/a%7Cb", "/a%7Cb/identity/accounts/x/keys"],
    [
      "a space the URL parser escapes",
      "https://hub.example/a b",
      "/a%20b/identity/accounts/x/keys",
    ],
    [
      "a caret the URL parser escapes",
      "https://hub.example/a^b",
      "/a%5Eb/identity/accounts/x/keys",
    ],
  ])("a base URL with %s is accepted", async (_, base, path) => {
    const { client, sent, inputs } = setup(base);

    await client.get(keys, { path: { account: "x" } });

    expect(inputs[0]?.path).toBe(path);
    expect(new URL(sent[0]?.url ?? "").pathname).toBe(path);
  });
});
