// The generator reads the spec into the table of operations. Each shape of
// the spec that the client does not handle has a small spec here, and the
// generator must stop on it with an error that names it.

import { type JsonObject, operationTable } from "../scripts/operations";

const ok = { "200": { description: "ok", content: { "application/json": { schema: {} } } } };

/** A spec with one operation, GET /things/{id}, changed by `operation` and `item`. */
function spec(operation: JsonObject = {}, item: JsonObject = {}, top: JsonObject = {}): JsonObject {
  return {
    openapi: "3.1.0",
    paths: { "/things/{id}": { get: { responses: ok, ...operation }, ...item } },
    ...top,
  };
}

describe("the operation table", () => {
  test("a supported operation", () => {
    const table = operationTable(
      spec({
        parameters: [
          { name: "id", in: "path", required: true },
          { name: "q", in: "query" },
        ],
        requestBody: { content: { "application/json": { schema: {} } } },
        security: [{ whitespace_signature: [] }],
        responses: {
          ...ok,
          "204": { description: "empty" },
          "400": { description: "bad" },
          "4XX": { description: "error" },
          "5XX": { description: "error" },
        },
      }),
    );

    expect(table).toEqual({
      "/things/{id}": { get: { signed: true, success: { "200": "json", "204": "none" } } },
    });
  });

  test("a sealed export", () => {
    const table = operationTable(
      spec({
        responses: {
          "200": {
            description: "sealed",
            content: { "application/vnd.whitespace.sealed-export": {} },
          },
        },
      }),
    );

    expect(table).toEqual({
      "/things/{id}": { get: { signed: false, success: { "200": "sealed" } } },
    });
  });

  test("JSON Lines are not a body the client reads", () => {
    expect(() =>
      operationTable(
        spec({
          responses: { "200": { description: "lines", content: { "application/x-ndjson": {} } } },
        }),
      ),
    ).toThrow(/application\/x-ndjson/);
  });

  test("no security, and an empty requirement, are unsigned", () => {
    const signed = (input: JsonObject) => {
      const { get } = operationTable(input)["/things/{id}"] ?? {};
      return get?.signed;
    };

    expect(signed(spec())).toBe(false);
    expect(signed(spec({ security: [{}] }))).toBe(false);
    expect(signed(spec({}, {}, { security: [{ whitespace_signature: [] }] }))).toBe(true);
  });

  test.each<[string, JsonObject, string]>([
    ["no paths", { openapi: "3.1.0" }, "paths: missing"],
    ["a path item that is not an object", { paths: { "/x": [] } }, "path item is not an object"],
    ["a HEAD operation", spec({}, { head: { responses: ok } }), "an unsupported method"],
    ["an OPTIONS operation", spec({}, { options: { responses: ok } }), "an unsupported method"],
    ["a TRACE operation", spec({}, { trace: { responses: ok } }), "an unsupported method"],
    ["path-level parameters", spec({}, { parameters: [] }), "path-level parameters"],
    ["an operation that is not an object", spec({}, { get: "x" }), "operation is not an object"],
    ["parameters that are not a list", spec({ parameters: {} }), "parameters is not a list"],
    [
      "a parameter that is not an object",
      spec({ parameters: [1] }),
      "a parameter is not an object",
    ],
    [
      "a header parameter",
      spec({ parameters: [{ name: "h", in: "header" }] }),
      "a header parameter",
    ],
    [
      "a cookie parameter",
      spec({ parameters: [{ name: "c", in: "cookie" }] }),
      "a cookie parameter",
    ],
    [
      "a parameter with a style",
      spec({ parameters: [{ name: "q", in: "query", style: "form" }] }),
      "a parameter with its own style",
    ],
    [
      "a parameter that does not explode",
      spec({ parameters: [{ name: "q", in: "query", explode: false }] }),
      "a parameter with its own style",
    ],
    ["a request body without content", spec({ requestBody: {} }), "a request body without content"],
    [
      "a request body that is not JSON",
      spec({ requestBody: { content: { "text/plain": {} } } }),
      "a request body of type text/plain",
    ],
    [
      "a request body with two media types",
      spec({ requestBody: { content: { "application/json": {}, "text/plain": {} } } }),
      "a request body of type application/json, text/plain",
    ],
    ["no responses", spec({ responses: undefined as never }), "no responses"],
    [
      "a success response that is not an object",
      spec({ responses: { "200": 1 } }),
      "response 200 is not an object",
    ],
    [
      "a success response with bad content",
      spec({ responses: { "200": { content: [] } } }),
      "response 200 has bad content",
    ],
    [
      "a success response that is not JSON",
      spec({ responses: { "200": { content: { "text/plain": {} } } } }),
      "response 200 of type text/plain",
    ],
    ["the success range 2XX", spec({ responses: { "2XX": ok["200"] } }), "the response key 2XX"],
    [
      "the success range in lower case",
      spec({ responses: { "2xx": ok["200"] } }),
      "the response key 2xx",
    ],
    ["a default response", spec({ responses: { ...ok, default: {} } }), "the response key default"],
    ["a 1xx status", spec({ responses: { ...ok, "101": {} } }), "the response key 101"],
    ["a 3xx status", spec({ responses: { ...ok, "302": {} } }), "the response key 302"],
    ["the range 3XX", spec({ responses: { ...ok, "3XX": {} } }), "the response key 3XX"],
    ["a key that is not a status", spec({ responses: { ...ok, "20": {} } }), "the response key 20"],
    ["security that is not a list", spec({ security: {} }), "security is not a list"],
    [
      "two security alternatives",
      spec({ security: [{ whitespace_signature: [] }, {}] }),
      "more than one security alternative",
    ],
    [
      "a security requirement that is not an object",
      spec({ security: ["whitespace_signature"] }),
      "a security requirement is not an object",
    ],
    [
      "another security scheme",
      spec({ security: [{ bearer: [] }] }),
      "security other than whitespace_signature: bearer",
    ],
    [
      "two schemes in one requirement",
      spec({ security: [{ whitespace_signature: [], bearer: [] }] }),
      "security other than whitespace_signature: whitespace_signature, bearer",
    ],
  ])("stops on %s", (_, input, message) => {
    expect(() => operationTable(input)).toThrow(message);
  });
});
