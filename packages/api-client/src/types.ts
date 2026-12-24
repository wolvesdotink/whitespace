// Types that turn the generated `paths` into the arguments and results of
// the client's calls.

import type { ApiError } from "./errors.ts";
import type { paths } from "./generated/openapi.ts";
import type { SealedExport } from "./sealed.ts";

export type { components, paths } from "./generated/openapi.ts";
export type {
  components as opsComponents,
  paths as opsPaths,
} from "./generated/ops.ts";

export type HttpMethod = "get" | "put" | "post" | "delete" | "patch";

/** The paths of `S`, the hub's by default, that have an operation for `M`. */
export type PathsWith<M extends HttpMethod, S = paths> = {
  [P in keyof S]: S[P] extends { [K in M]: unknown } ? P : never;
}[keyof S];

/** The generated operation for a path and method of `S`, the hub's by default. */
export type Operation<P extends keyof S, M extends HttpMethod, S = paths> = S[P] extends {
  [K in M]: infer O;
}
  ? O
  : never;

type Parameters<O> = O extends { parameters: infer X } ? X : never;

type PathOption<O> = Parameters<O> extends { path: infer X } ? { path: X } : { path?: never };

type QueryOption<O> =
  Parameters<O> extends { query: infer X }
    ? { query: X }
    : Parameters<O> extends { query?: never }
      ? { query?: never }
      : Parameters<O> extends { query?: infer X }
        ? { query?: X }
        : { query?: never };

type BodyOption<O> = O extends { requestBody: { content: { "application/json": infer B } } }
  ? { body: B }
  : O extends { requestBody: { content: { "application/octet-stream": unknown } } }
    ? { body: Uint8Array }
    : O extends { requestBody?: never }
      ? { body?: never }
      : O extends { requestBody?: { content: { "application/json": infer B } } }
        ? { body?: B }
        : { body?: never };

/** What a call takes besides the path: parameters, body, an abort signal and the cache. */
export type RequestOptions<O> = PathOption<O> &
  QueryOption<O> &
  BodyOption<O> &
  SealedOption<O> & {
    /** Aborts the call. The client never aborts or retries on its own. */
    signal?: AbortSignal;
    /** Reads past the browser's HTTP cache, and puts the answer into it. */
    cache?: "reload";
  };

type AnswersSealed<O> = true extends {
  [S in keyof Responses<O>]: Responses<O>[S] extends {
    content: { "application/vnd.whitespace.sealed-export": unknown };
  }
    ? true
    : false;
}[keyof Responses<O>]
  ? true
  : false;

type SealedOption<O> =
  AnswersSealed<O> extends true
    ? {
        /**
         * Receives the bytes of a sealed export as they arrive, after the
         * client checked their framing so far, so a large export need not
         * be held in memory. The result's `bytes` is then `undefined`.
         *
         * The bytes are ciphertext. They are not a complete export until the
         * call returns `ok: true`: if it returns a failure, the caller must
         * discard everything this callback received. Even after `ok: true`,
         * the caller must open the export with the device's decapsulation key
         * before using any of it (identity protocol section 10.9). A callback
         * that throws ends the call with a failure.
         */
        onSealedBytes?: (bytes: Uint8Array) => void;
      }
    : { onSealedBytes?: never };

/** The options argument, optional when every option is. */
export type RequestArgs<O> =
  Record<string, never> extends RequestOptions<O>
    ? [options?: RequestOptions<O>]
    : [options: RequestOptions<O>];

type SuccessStatus = 200 | 201 | 202 | 203 | 204 | 205 | 206 | 207 | 208 | 226;

type Responses<O> = O extends { responses: infer R } ? R : never;

type BodyOf<R> = R extends { content: { "application/json": infer D } }
  ? D
  : R extends { content: { "application/vnd.whitespace.sealed-export": unknown } }
    ? SealedExport
    : R extends { content: { "application/octet-stream": unknown } }
      ? Response
      : undefined;

/** A success response the spec lists, one member per status. */
export type ApiSuccess<O> = {
  [S in keyof Responses<O> & SuccessStatus]: {
    readonly ok: true;
    readonly status: S;
    readonly data: BodyOf<Responses<O>[S]>;
    /** The response headers, for example `Date` to compare clocks (identity protocol section 13). */
    readonly headers: Headers;
  };
}[keyof Responses<O> & SuccessStatus];

/** A failed call. Nothing is thrown: every failure ends here. */
export interface ApiFailure {
  readonly ok: false;
  readonly error: ApiError;
}

export type ApiResult<O> = ApiSuccess<O> | ApiFailure;

/** What a signer gets: the parts of the request that the signature covers. */
export interface SignatureInput {
  /** The method token as sent, upper case, such as `POST`. */
  readonly method: string;
  /**
   * The path as sent: the request target up to the first `?`, with the base
   * URL's path in front and path parameters percent-encoded. It has only RFC
   * 3986 unreserved characters, `/` and `%XX` escapes with upper-case hex.
   * Not decoded and not normalised.
   */
  readonly path: string;
  /**
   * The request target after the first `?`, without the `?`, as sent. Empty if
   * there is none. Names and values are encoded as path parameters are, so a
   * space is `%20`.
   */
  readonly rawQuery: string;
  /**
   * The body bytes as sent. Empty for a request without a body. This is a
   * copy: changing it does not change what is sent.
   */
  readonly body: Uint8Array;
}

/**
 * Signs a request (identity protocol section 10). It picks the account and
 * key id, reads its clock, draws a new nonce, puts its own audience in the
 * canonical form, canonicalises the query, hashes the body and returns the
 * value of the `Whitespace-Signature` header: base64url without padding.
 *
 * The client calls it once per call of a signed operation, right before it
 * sends the request, and never for an unsigned operation.
 */
export type Signer = (input: SignatureInput) => string | Promise<string>;
