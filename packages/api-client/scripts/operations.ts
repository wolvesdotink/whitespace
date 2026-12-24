// Reads api/openapi.json into the table of operations that src/client.ts
// uses at run time, and stops on anything in the spec that the client does
// not handle. It imports nothing, so the tests can load it. Node runs this
// file directly by stripping the types, so it uses only syntax that can be
// erased.

const methods = ["get", "put", "post", "delete", "patch"] as const;
const otherMethods = ["options", "head", "trace"];
const signatureScheme = "whitespace_signature";
const passScheme = "whitespace_reading_pass";

type Json = null | boolean | number | string | Json[] | { [key: string]: Json };
export type JsonObject = { [key: string]: Json };

function isObject(value: Json | undefined): value is JsonObject {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

/** Reads a member. The spec's member names are data here, not known properties. */
function member(object: JsonObject, name: string): Json | undefined {
  return object[name];
}

function fail(where: string, what: string): never {
  throw new Error(
    `${where}: ${what}. Teach scripts/operations.ts and src/client.ts about it first.`,
  );
}

/**
 * The spec without the routes under `/storage/`. A storage provider calls
 * those, never an app, and their answers are in formats of the storage
 * protocol that this client does not read.
 */
export function forApps(spec: JsonObject): JsonObject {
  const paths = member(spec, "paths");
  if (!isObject(paths)) fail("paths", "missing");
  const kept = Object.entries(paths).filter(([path]) => !path.startsWith("/storage/"));
  return { ...spec, paths: Object.fromEntries(kept) };
}

/**
 * Whether an operation needs a `Whitespace-Signature` header. The operation's
 * own `security` wins over the top-level one, as OpenAPI says. Only "no
 * security", "exactly the signature scheme" and an optional reading pass
 * (`takesPass`) are understood. Anything else, such as an optional signature
 * or another scheme, stops the generator, so the client never guesses.
 */
export function needsSignature(spec: JsonObject, operation: JsonObject, where: string): boolean {
  const security = member(operation, "security") ?? member(spec, "security") ?? [];
  if (!Array.isArray(security)) fail(where, "security is not a list");
  if (security.length === 0 || takesPass(operation)) return false;
  if (security.length !== 1) fail(where, "more than one security alternative");
  const requirement = security[0];
  if (!isObject(requirement)) fail(where, "a security requirement is not an object");
  const names = Object.keys(requirement);
  if (names.length === 0) return false;
  if (names.length !== 1 || names[0] !== signatureScheme) {
    fail(where, `security other than ${signatureScheme}: ${names.join(", ")}`);
  }
  return true;
}

/** Whether an operation is unsigned and takes a `Whitespace-Reading-Pass` header if there is one. */
export function takesPass(operation: JsonObject): boolean {
  return JSON.stringify(member(operation, "security")) === `[{},{"${passScheme}":[]}]`;
}

/**
 * How the client reads a success: JSON, a sealed export whose framing the
 * client checks (the account export), bytes it hands on unread, or no body.
 */
export type SuccessBody = "json" | "sealed" | "bytes" | "none";

export interface OperationEntry {
  signed: boolean;
  /** Present where the operation takes a reading pass. */
  pass?: true;
  /** Present where the request body is bytes, sent as they are, and not JSON. */
  sends?: "bytes";
  success: Record<string, SuccessBody>;
}

/** The table of operations that src/client.ts reads at run time. */
export function operationTable(spec: JsonObject): Record<string, Record<string, OperationEntry>> {
  const paths = member(spec, "paths");
  if (!isObject(paths)) fail("paths", "missing");
  const table: Record<string, Record<string, OperationEntry>> = {};
  for (const [path, item] of Object.entries(paths)) {
    if (!isObject(item)) fail(path, "path item is not an object");
    for (const key of Object.keys(item)) {
      if (otherMethods.includes(key)) fail(`${key} ${path}`, "an unsupported method");
    }
    if (member(item, "parameters") !== undefined) fail(path, "path-level parameters");
    for (const method of methods) {
      const operation = item[method];
      if (operation === undefined) continue;
      const where = `${method.toUpperCase()} ${path}`;
      if (!isObject(operation)) fail(where, "operation is not an object");
      checkParameters(operation, where);
      const entry: OperationEntry = {
        signed: needsSignature(spec, operation, where),
        ...(takesPass(operation) && { pass: true }),
        ...(sendsBytes(operation, where) && { sends: "bytes" }),
        success: successBodies(operation, where),
      };
      table[path] ??= {};
      table[path][method] = entry;
    }
  }
  return table;
}

function checkParameters(operation: JsonObject, where: string): void {
  const parameters = member(operation, "parameters") ?? [];
  if (!Array.isArray(parameters)) fail(where, "parameters is not a list");
  for (const parameter of parameters) {
    if (!isObject(parameter)) fail(where, "a parameter is not an object");
    const place = member(parameter, "in");
    if (place !== "path" && place !== "query") fail(where, `a ${String(place)} parameter`);
    if (member(parameter, "style") !== undefined || member(parameter, "explode") === false) {
      fail(where, "a parameter with its own style");
    }
  }
}

/** Whether the request body is bytes. Stops on a body that is neither those nor JSON. */
function sendsBytes(operation: JsonObject, where: string): boolean {
  const body = member(operation, "requestBody");
  if (body === undefined) return false;
  const content = isObject(body) ? member(body, "content") : undefined;
  if (!isObject(content)) fail(where, "a request body without content");
  const types = Object.keys(content);
  if (types.length === 1 && types[0] === "application/octet-stream") return true;
  if (types.length === 1 && types[0] === "application/json") return false;
  return fail(where, `a request body of type ${types.join(", ")}`);
}

// Response keys the client understands. An exact 2xx status is a success the
// client reads. An exact 4xx or 5xx status, or the range 4XX or 5XX, is an
// error, which the client reads as a problem whatever the spec says about it.
const successStatus = /^2\d\d$/;
const errorStatus = /^[45](\d\d|XX)$/;

function successBodies(operation: JsonObject, where: string): Record<string, SuccessBody> {
  const responses = member(operation, "responses");
  if (!isObject(responses)) fail(where, "no responses");
  const success: Record<string, SuccessBody> = {};
  for (const [status, response] of Object.entries(responses)) {
    // The hub answers 304 only to `If-None-Match`, which the client never sends.
    if (errorStatus.test(status) || status === "304") continue;
    // A range such as 2XX, `default`, or a 1xx or 3xx status would let a
    // status through that the client and its result types do not know.
    if (!successStatus.test(status)) fail(where, `the response key ${status}`);
    if (!isObject(response)) fail(where, `response ${status} is not an object`);
    const content = member(response, "content");
    if (content === undefined) {
      success[status] = "none";
      continue;
    }
    if (!isObject(content)) fail(where, `response ${status} has bad content`);
    const types = Object.keys(content);
    if (types.length === 1 && types[0] === "application/json") {
      success[status] = "json";
    } else if (types.length === 1 && types[0] === "application/vnd.whitespace.sealed-export") {
      success[status] = "sealed";
    } else if (types.length === 1 && types[0] === "application/octet-stream") {
      success[status] = "bytes";
    } else {
      fail(where, `response ${status} of type ${types.join(", ")}`);
    }
  }
  return success;
}
