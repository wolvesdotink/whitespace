// The spec has no operation with a query, none that answers 204 and no path
// that the URL parser would change. This file adds such operations to the
// operation table, so the client's handling of them is tested before the hub
// needs it. The calls go through the untyped side of the client, as the
// generated types do not know these paths.

import { createApiClient } from "../src/index";
import { baseUrl, fakeFetch, json, recordingSigner } from "./helpers";

jest.mock("../src/generated/operations", () => {
  const actual = jest.requireActual("../src/generated/operations");
  return {
    operationTable: {
      ...actual.operationTable,
      "/test/search": { get: { signed: true, success: { "200": "json" } } },
      "/test/empty": { delete: { signed: true, success: { "204": "none" } } },
      "/test/dots/../x": { get: { signed: true, success: { "200": "json" } } },
      "/test/dots/%2E%2E/x": { get: { signed: true, success: { "200": "json" } } },
      "/test/a|b": { get: { signed: true, success: { "200": "json" } } },
      "/test/lines": { get: { signed: true, success: { "200": "ndjson" } } },
    },
  };
});

type Untyped = (
  path: string,
  options?: { query?: Record<string, unknown> },
) => Promise<{ ok: boolean; status?: number; data?: unknown; error?: unknown }>;

describe("operations the spec does not have yet", () => {
  test("the signer gets the raw query exactly as sent", async () => {
    const { fetch, sent } = fakeFetch(() => json(200, []));
    const { signer, inputs } = recordingSigner();
    const client = createApiClient({ baseUrl, fetch, signer });

    await (client.get as unknown as Untyped)("/test/search", {
      query: { q: "a b+c", tag: ["x", "ü"], skip: undefined },
    });

    const sentUrl = new URL(sent[0]?.url ?? "");
    expect(inputs[0]?.rawQuery).toBe("q=a%20b%2Bc&tag=x&tag=%C3%BC");
    expect(sentUrl.search).toBe(`?${inputs[0]?.rawQuery}`);
    expect(inputs[0]?.path).toBe("/test/search");
  });

  test("a 204 gives undefined data and the body is not read", async () => {
    const response = new Response(null, { status: 204 });
    const text = jest.spyOn(response, "text");
    const { fetch } = fakeFetch(() => response);
    const client = createApiClient({ baseUrl, fetch, signer: () => "c2ln" });

    const result = await (client.delete as unknown as Untyped)("/test/empty");

    expect(result).toEqual({ ok: true, status: 204, data: undefined, headers: response.headers });
    expect(text).not.toHaveBeenCalled();
  });

  test("JSON Lines come back as the text received, and are asked for", async () => {
    const lines = '{"type":"header"}\n{"type":"end","records":0}\n';
    const response = new Response(lines, {
      status: 200,
      headers: { "Content-Type": "application/x-ndjson" },
    });
    const { fetch, sent } = fakeFetch(() => response);
    const client = createApiClient({ baseUrl, fetch, signer: () => "c2ln" });

    const result = await (client.get as unknown as Untyped)("/test/lines");

    expect(result).toEqual({ ok: true, status: 200, data: lines, headers: response.headers });
    expect(sent[0]?.init.headers).toMatchObject({
      Accept: "application/x-ndjson, application/problem+json",
    });
  });

  test("JSON Lines of another content type are refused", async () => {
    const { fetch } = fakeFetch(() => json(200, {}));
    const client = createApiClient({ baseUrl, fetch, signer: () => "c2ln" });

    const result = await (client.get as unknown as Untyped)("/test/lines");

    expect(result.error).toMatchObject({ kind: "response", reason: "unexpected_content_type" });
  });

  test.each([
    ["a dot segment", "/test/dots/../x", "path_not_wire_safe"],
    ["a character outside the wire-safe form", "/test/a|b", "path_not_wire_safe"],
    // `%2E%2E` is wire-safe, but the URL parser reads it as `..`.
    ["an escaped dot segment", "/test/dots/%2E%2E/x", "path_changed"],
  ])("a path of the spec with %s is not signed or sent", async (_, path, reason) => {
    const { fetch } = fakeFetch(() => json(200, {}));
    const { signer } = recordingSigner();
    const client = createApiClient({ baseUrl, fetch, signer });

    const result = await (client.get as unknown as Untyped)(path);

    expect(result.error).toMatchObject({ kind: "request", reason });
    expect(signer).not.toHaveBeenCalled();
    expect(fetch).not.toHaveBeenCalled();
  });
});
