// The failures a call can end in. Each has a `kind`, so callers branch on it
// and, for a problem, on `code`, never on a message.
//
// An error may be logged, shown in a crash report or sent to an error
// tracker, so what it shows of itself is limited to safe fields: its class,
// `kind`, a fixed message, the HTTP status, fixed words such as `reason` and
// `code`, and booleans. It keeps no underlying error (`cause`), because a
// platform error can quote a request body, a header or a response body.
// Problem members other than `code`, the problem's extension members and the
// response headers are kept out of sight: code reads them by name through
// accessors, but `String`, `JSON.stringify`, `console.error` and Node's
// `util.inspect` do not show them. The data lives in a WeakMap rather than in
// private fields, which every target platform supports.

import type { components } from "./generated/openapi.ts";

type ProblemSchema = components["schemas"]["Problem"];

/** Every member name the spec's `Problem` schema declares. */
const problemMembers = [
  "type",
  "title",
  "status",
  "detail",
  "instance",
  "code",
  "pointer",
] as const;

// If the spec adds a member to `Problem`, this fails to compile until the list
// above and `parseProblem` know it.
type Missing = Exclude<keyof ProblemSchema, (typeof problemMembers)[number]>;
const allMembersListed: [Missing] extends [never] ? true : Missing = true;
void allMembersListed;

// Node calls a method under this key to inspect an object. Symbol.for needs no
// Node import, and other platforms ignore the method.
const inspectKey: unique symbol = Symbol.for("nodejs.util.inspect.custom");

/** The own fields an error may show when it is logged or serialised. */
const safeFields = ["kind", "status", "code", "reason", "aborted", "followed"] as const;

function shown(error: Error): Record<string, unknown> {
  const fields: Record<string, unknown> = { name: error.name, message: error.message };
  for (const field of safeFields) {
    if (Object.hasOwn(error, field))
      fields[field] = (error as unknown as Record<string, unknown>)[field];
  }
  return fields;
}

/** The common base of the client's errors. It controls how an error shows itself. */
abstract class ApiErrorBase extends Error {
  /** What `JSON.stringify` writes: the safe fields only. */
  toJSON(): Record<string, unknown> {
    return shown(this);
  }

  /** What Node's `util.inspect` and `console.error` write: the stack and the safe fields. */
  [inspectKey](): string {
    const { name, message, ...fields } = shown(this);
    const head =
      typeof this.stack === "string" ? this.stack : `${String(name)}: ${String(message)}`;
    const lines = Object.entries(fields).map(
      ([key, value]) => `  ${key}: ${JSON.stringify(value)}`,
    );
    return lines.length === 0 ? head : `${head} {\n${lines.join(",\n")}\n}`;
  }
}

/** Sets the class name on the prototype, so instances carry no own `name`. */
function named(errorClass: { prototype: Error }, name: string): void {
  Object.defineProperty(errorClass.prototype, "name", {
    value: name,
    writable: true,
    configurable: true,
  });
}

/** The members of a problem besides `status` and `code`, kept out of sight. */
interface HiddenProblem {
  readonly type: string;
  readonly title: string | null;
  readonly detail: string | null;
  readonly instance: string | null;
  readonly pointer: string | null;
  readonly extensions: Readonly<Record<string, unknown>>;
  readonly headers: Headers;
}

const hiddenProblems = new WeakMap<object, HiddenProblem>();
const hiddenHeaders = new WeakMap<object, Headers>();

function hiddenProblem(problem: object): HiddenProblem {
  const hidden = hiddenProblems.get(problem);
  if (hidden === undefined) throw new TypeError("Not an ApiProblem made by the client.");
  return hidden;
}

function hiddenHeadersOf(error: object): Headers {
  const headers = hiddenHeaders.get(error);
  if (headers === undefined) throw new TypeError("Not an error made by the client.");
  return headers;
}

/** The members of a problem as `parseProblem` read them. */
export interface ProblemMembers {
  readonly type: string;
  readonly title: string | null;
  readonly detail: string | null;
  readonly instance: string | null;
  readonly pointer: string | null;
  readonly code: string | null;
}

/**
 * The hub answered with `application/problem+json` (RFC 9457).
 *
 * `status` is the HTTP status of the response, which RFC 9457 makes the
 * authoritative one. `code` is the stable error code, such as
 * `bad_signature`, or null if the hub sent none. Members the spec does not
 * declare are kept in `extensions`.
 *
 * `type`, `title`, `detail`, `instance`, `pointer`, `extensions` and
 * `headers` are accessors: they can hold text from the hub that does not belong in a log,
 * so the error does not show them when it is logged or serialised.
 */
export class ApiProblem extends ApiErrorBase implements ProblemMembers {
  readonly kind = "problem";
  readonly status: number;
  readonly code: string | null;

  constructor(
    status: number,
    members: ProblemMembers,
    extensions: Record<string, unknown>,
    headers: Headers,
  ) {
    super(`The hub answered ${status} with a problem.`);
    this.status = status;
    this.code = members.code;
    hiddenProblems.set(this, {
      type: members.type,
      title: members.title,
      detail: members.detail,
      instance: members.instance,
      pointer: members.pointer,
      extensions,
      headers,
    });
  }

  /** The problem type URI, `about:blank` if the hub sent none. */
  get type(): string {
    return hiddenProblem(this).type;
  }

  /** The short summary of the problem type, or null if the hub sent none. */
  get title(): string | null {
    return hiddenProblem(this).title;
  }

  /** The explanation of this occurrence, meant for a human, or null. */
  get detail(): string | null {
    return hiddenProblem(this).detail;
  }

  /** The URI of this occurrence, or null. */
  get instance(): string | null {
    return hiddenProblem(this).instance;
  }

  /**
   * The JSON Pointer to the member of the request body the problem is about,
   * such as `/handle`, or null if the problem is about no single member.
   */
  get pointer(): string | null {
    return hiddenProblem(this).pointer;
  }

  /** The members of the problem object that the spec does not declare. */
  get extensions(): Readonly<Record<string, unknown>> {
    return hiddenProblem(this).extensions;
  }

  /** The response headers, for example `Date` to compare clocks. */
  get headers(): Headers {
    return hiddenProblem(this).headers;
  }
}
named(ApiProblem, "ApiProblem");

/** Why a response could not be used. */
export type ResponseErrorReason =
  /** An error status without an `application/problem+json` body. */
  | "not_a_problem"
  /** A problem body that is not a JSON object. */
  | "invalid_problem"
  /** A body that should be JSON but does not parse. */
  | "invalid_json"
  /** A success status that the spec does not list for this operation. */
  | "unexpected_status"
  /** A success body that the spec types as JSON but that is not. */
  | "unexpected_content_type";

/**
 * The hub answered, but not with anything the spec allows. `headers` is an
 * accessor that the error does not show when it is logged or serialised.
 */
export class ApiResponseError extends ApiErrorBase {
  readonly kind = "response";
  readonly status: number;
  readonly reason: ResponseErrorReason;

  constructor(status: number, reason: ResponseErrorReason, headers: Headers) {
    super(`The hub answered ${status} with an unusable response: ${reason}.`);
    this.status = status;
    this.reason = reason;
    hiddenHeaders.set(this, headers);
  }

  /** The response headers. */
  get headers(): Headers {
    return hiddenHeadersOf(this);
  }
}
named(ApiResponseError, "ApiResponseError");

/**
 * `fetch` rejected: no connection, a TLS failure, or the call was aborted.
 * The platform's error is not kept, as it can quote the request.
 */
export class ApiNetworkError extends ApiErrorBase {
  readonly kind = "network";
  /** True if the caller's `AbortSignal` ended the call. */
  readonly aborted: boolean;

  constructor(aborted: boolean) {
    super(aborted ? "The request was aborted." : "The request did not reach the hub.");
    this.aborted = aborted;
  }
}
named(ApiNetworkError, "ApiNetworkError");

/**
 * A signed request was answered with a redirect. The client asks `fetch` not
 * to follow redirects of signed requests, so the signature never travels to
 * another place than the one it was made for.
 *
 * `followed` is false when the redirect came back unfollowed: `status` is
 * then the 3xx status, or 0 where the platform hides the redirect (a
 * browser's opaque redirect). `followed` is true when the transport followed
 * the redirect although the client asked it not to: the signed request has
 * then already reached the other place, and `status` is the status of the
 * last response.
 */
export class ApiRedirectError extends ApiErrorBase {
  readonly kind = "redirect";
  readonly status: number;
  readonly followed: boolean;

  constructor(status: number, followed: boolean) {
    super(
      followed
        ? "The transport followed a redirect of a signed request, which the client asked it not to do."
        : "The hub answered a signed request with a redirect, which the client does not follow.",
    );
    this.status = status;
    this.followed = followed;
  }
}
named(ApiRedirectError, "ApiRedirectError");

/** Why a signed request was not sent. */
export type SignatureErrorReason =
  /** The operation needs a signature and the client has no signer. */
  | "missing_signer"
  /** The signer threw or rejected. Its error is not kept. */
  | "signer_failed"
  /** The signer returned something that is not a base64url header value. */
  | "invalid_signature_value";

/** A signed request could not be signed. Nothing was sent. */
export class ApiSignatureError extends ApiErrorBase {
  readonly kind = "signature";
  readonly reason: SignatureErrorReason;

  constructor(reason: SignatureErrorReason) {
    super(`The request was not signed, so it was not sent: ${reason}.`);
    this.reason = reason;
  }
}
named(ApiSignatureError, "ApiSignatureError");

/** Why a request could not be built. */
export type RequestErrorReason =
  /** The path and method are not an operation of the spec. */
  | "unknown_operation"
  /** Reading the options threw, for example a getter or a `toString`. */
  | "invalid_options"
  /** The body cannot be serialised as JSON. */
  | "invalid_body"
  /** A path parameter is missing, empty, `.` or `..`. */
  | "invalid_path_parameter"
  /** The URL parser changed the path, so the path sent would not be the path built. */
  | "path_changed";

/** The client could not build the request. Nothing was signed or sent. */
export class ApiRequestError extends ApiErrorBase {
  readonly kind = "request";
  readonly reason: RequestErrorReason;

  constructor(reason: RequestErrorReason) {
    super(`The request could not be built, so it was not sent: ${reason}.`);
    this.reason = reason;
  }
}
named(ApiRequestError, "ApiRequestError");

/** Every way a call can fail. Switch on `kind`. */
export type ApiError =
  | ApiProblem
  | ApiResponseError
  | ApiNetworkError
  | ApiRedirectError
  | ApiSignatureError
  | ApiRequestError;

function stringOrNull(value: unknown): string | null {
  return typeof value === "string" ? value : null;
}

/**
 * Reads a problem object. Returns undefined if `body` is not a JSON object.
 *
 * Each member is read on its own. A member of the wrong type is ignored, as
 * RFC 9457 section 3.1 says: a `type` that is not a string becomes
 * `about:blank`, and `title`, `detail`, `instance`, `pointer` and `code`
 * become null.
 * The `status` member is not read at all: the HTTP status is the status.
 */
export function parseProblem(
  status: number,
  body: unknown,
  headers: Headers,
): ApiProblem | undefined {
  if (typeof body !== "object" || body === null || Array.isArray(body)) return undefined;
  const record = body as { readonly [K in (typeof problemMembers)[number]]?: unknown };
  const type = typeof record.type === "string" ? record.type : "about:blank";
  const members: ProblemMembers = {
    type,
    title: stringOrNull(record.title),
    detail: stringOrNull(record.detail),
    instance: stringOrNull(record.instance),
    pointer: stringOrNull(record.pointer),
    code: stringOrNull(record.code),
  };
  // Object.fromEntries defines own properties, so a member named __proto__
  // stays a plain member and does not change the object's prototype.
  const extensions = Object.fromEntries(
    Object.entries(body).filter(([key]) => !(problemMembers as readonly string[]).includes(key)),
  );
  return new ApiProblem(status, members, extensions, headers);
}
