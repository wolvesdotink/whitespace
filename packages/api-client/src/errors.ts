// The failures a call can end in. Each has a `kind`, so callers branch on it
// and, for a problem, on `code`, never on a message. Messages are fixed text:
// they never hold a request body, a signature or a header value.

import type { components } from "./generated/openapi.ts";

type ProblemSchema = components["schemas"]["Problem"];

/** The members of the spec's `Problem` schema that are not `status`. */
type ProblemMembers = {
  readonly [K in Exclude<keyof ProblemSchema, "status">]-?: Exclude<ProblemSchema[K], undefined>;
};

/** Every member name the spec's `Problem` schema declares. */
const problemMembers = ["type", "title", "status", "detail", "instance", "code"] as const;

// If the spec adds a member to `Problem`, this fails to compile until the list
// above and `parseProblem` know it.
type Missing = Exclude<keyof ProblemSchema, (typeof problemMembers)[number]>;
const allMembersListed: [Missing] extends [never] ? true : Missing = true;
void allMembersListed;

/**
 * The hub answered with `application/problem+json` (RFC 9457).
 *
 * `status` is the HTTP status of the response, which RFC 9457 makes the
 * authoritative one. `code` is the stable error code, such as
 * `bad_signature`, or null if the hub sent none. Members the spec does not
 * declare are kept in `extensions`.
 */
export class ApiProblem extends Error implements ProblemMembers {
  readonly kind = "problem";
  readonly status: number;
  readonly type: string;
  readonly title: string;
  readonly detail: string | null;
  readonly instance: string | null;
  readonly code: string | null;
  readonly extensions: Readonly<Record<string, unknown>>;
  readonly headers: Headers;

  constructor(
    status: number,
    members: ProblemMembers,
    extensions: Record<string, unknown>,
    headers: Headers,
  ) {
    super(`The hub answered ${status} with a problem.`);
    this.name = "ApiProblem";
    this.status = status;
    this.type = members.type;
    this.title = members.title;
    this.detail = members.detail;
    this.instance = members.instance;
    this.code = members.code;
    this.extensions = extensions;
    this.headers = headers;
  }
}

/** Why a response could not be used. */
export type ResponseErrorReason =
  /** An error status without an `application/problem+json` body. */
  | "not_a_problem"
  /** A problem body that is not a valid problem object. */
  | "invalid_problem"
  /** A body that should be JSON but does not parse. */
  | "invalid_json"
  /** A success status that the spec does not list for this operation. */
  | "unexpected_status"
  /** A success body that the spec types as JSON but that is not. */
  | "unexpected_content_type";

/** The hub answered, but not with anything the spec allows. */
export class ApiResponseError extends Error {
  readonly kind = "response";
  readonly status: number;
  readonly reason: ResponseErrorReason;
  readonly headers: Headers;

  constructor(status: number, reason: ResponseErrorReason, headers: Headers, cause?: unknown) {
    super(`The hub answered ${status} with an unusable response: ${reason}.`, { cause });
    this.name = "ApiResponseError";
    this.status = status;
    this.reason = reason;
    this.headers = headers;
  }
}

/** `fetch` rejected: no connection, a TLS failure, or the call was aborted. */
export class ApiNetworkError extends Error {
  readonly kind = "network";
  /** True if the caller's `AbortSignal` ended the call. */
  readonly aborted: boolean;

  constructor(aborted: boolean, cause: unknown) {
    super(aborted ? "The request was aborted." : "The request did not reach the hub.", { cause });
    this.name = "ApiNetworkError";
    this.aborted = aborted;
  }
}

/**
 * A signed request was answered with a redirect. The client does not follow
 * redirects of signed requests, so the signature never travels to another
 * place than the one it was made for. `status` is 0 where the platform hides
 * the redirect (a browser's opaque redirect).
 */
export class ApiRedirectError extends Error {
  readonly kind = "redirect";
  readonly status: number;

  constructor(status: number) {
    super("The hub answered a signed request with a redirect, which the client does not follow.");
    this.name = "ApiRedirectError";
    this.status = status;
  }
}

/** Why a signed request was not sent. */
export type SignatureErrorReason =
  /** The operation needs a signature and the client has no signer. */
  | "missing_signer"
  /** The signer threw or rejected. Its error is the `cause`. */
  | "signer_failed"
  /** The signer returned something that is not a base64url header value. */
  | "invalid_signature_value";

/** A signed request could not be signed. Nothing was sent. */
export class ApiSignatureError extends Error {
  readonly kind = "signature";
  readonly reason: SignatureErrorReason;

  constructor(reason: SignatureErrorReason, cause?: unknown) {
    super(`The request was not signed, so it was not sent: ${reason}.`, { cause });
    this.name = "ApiSignatureError";
    this.reason = reason;
  }
}

/** Why a request could not be built. */
export type RequestErrorReason =
  /** The path and method are not an operation of the spec. */
  | "unknown_operation"
  /** The body cannot be serialised as JSON. */
  | "invalid_body"
  /** A path parameter is missing, empty, `.` or `..`. */
  | "invalid_path_parameter"
  /** The URL parser changed the path, so the path sent would not be the path built. */
  | "path_changed";

/** The client could not build the request. Nothing was sent. */
export class ApiRequestError extends Error {
  readonly kind = "request";
  readonly reason: RequestErrorReason;

  constructor(reason: RequestErrorReason) {
    super(`The request could not be built, so it was not sent: ${reason}.`);
    this.name = "ApiRequestError";
    this.reason = reason;
  }
}

/** Every way a call can fail. Switch on `kind`. */
export type ApiError =
  | ApiProblem
  | ApiResponseError
  | ApiNetworkError
  | ApiRedirectError
  | ApiSignatureError
  | ApiRequestError;

function optionalString(value: unknown): string | null | undefined {
  if (value === undefined || value === null) return null;
  return typeof value === "string" ? value : undefined;
}

/**
 * Reads a problem object. Returns undefined if `body` is not one: not an
 * object, or a declared member of the wrong type. An array fails because it
 * has no `title`. A missing `type` means
 * `about:blank`, as RFC 9457 says.
 */
export function parseProblem(
  status: number,
  body: unknown,
  headers: Headers,
): ApiProblem | undefined {
  if (typeof body !== "object" || body === null) return undefined;
  const record = body as { readonly [K in (typeof problemMembers)[number]]?: unknown };
  const { title, status: statusMember } = record;
  const type = record.type ?? "about:blank";
  const detail = optionalString(record.detail);
  const instance = optionalString(record.instance);
  const code = optionalString(record.code);
  if (typeof type !== "string" || typeof title !== "string") return undefined;
  if (detail === undefined || instance === undefined || code === undefined) return undefined;
  if (statusMember !== undefined && !Number.isInteger(statusMember)) return undefined;
  // Object.fromEntries defines own properties, so a member named __proto__
  // stays a plain member and does not change the object's prototype.
  const extensions = Object.fromEntries(
    Object.entries(body).filter(([key]) => !(problemMembers as readonly string[]).includes(key)),
  );
  return new ApiProblem(status, { type, title, detail, instance, code }, extensions, headers);
}
