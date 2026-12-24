// The typed client of the hub API. It uses only web platform APIs (fetch,
// URL, TextEncoder, Headers), so it runs in React Native, a
// browser and Node.

import {
  type ApiError,
  ApiNetworkError,
  ApiRedirectError,
  ApiRequestError,
  ApiResponseError,
  ApiSignatureError,
  parseProblem,
} from "./errors.ts";
import { operationTable } from "./generated/operations.ts";
import { opsOperationTable } from "./generated/ops.ts";
import type { ReadingPasses } from "./passes.ts";
import { type SealedExport, SealedExportFramer } from "./sealed.ts";
import type {
  ApiFailure,
  ApiResult,
  HttpMethod,
  Operation,
  opsPaths,
  PathsWith,
  paths,
  RequestArgs,
  Signer,
} from "./types.ts";

/** The part of `fetch` the client uses. */
export type FetchFunction = (input: string, init: RequestInit) => Promise<Response>;

export interface ApiClientConfig {
  /**
   * The hub's base URL, such as `https://hub.example` or
   * `https://hub.example/api`. Its path is put in front of every path of the
   * spec. It must be http or https and have no query, fragment or user info,
   * and its path must be in the wire-safe form: segments of RFC 3986
   * unreserved characters and `%XX` escapes with upper-case hex.
   */
  readonly baseUrl: string;
  /** Defaults to the global `fetch`, looked up at each call. */
  readonly fetch?: FetchFunction;
  /** Signs the operations that the spec marks with `whitespace_signature`. */
  readonly signer?: Signer;
  /**
   * Gives the reading pass to the operations that take one, so they also
   * answer what accounts show only to people who are signed in.
   */
  readonly readingPasses?: ReadingPasses;
  /**
   * Lets signed requests go to an `http:` base URL. Off by default: a signed
   * request must reach the hub with a request target in origin form, and over
   * cleartext HTTP a transport that uses a forward proxy sends the absolute
   * form, and the proxy sees the signature. By default, with a signer
   * configured and after request preparation succeeds, a signed operation
   * over `http:` is refused before the signer is called. Turn it on only for
   * development against a hub that no proxy stands in front of.
   */
  readonly allowCleartextSigning?: boolean;
}

type Call<M extends HttpMethod, S> = <P extends PathsWith<M, S> & keyof S>(
  path: P,
  ...args: RequestArgs<Operation<P, M, S>>
) => Promise<ApiResult<Operation<P, M, S>>>;

/**
 * One method per HTTP method. Each takes a path of the spec `S`, the hub's
 * by default, as written there with its `{parameters}`, and the operation's
 * options. It never throws: every failure comes back as `{ ok: false, error }`.
 * It retries nothing but a read whose reading pass the hub refused, once.
 */
export interface ApiClient<S = paths> {
  readonly get: Call<"get", S>;
  readonly put: Call<"put", S>;
  readonly post: Call<"post", S>;
  readonly delete: Call<"delete", S>;
  readonly patch: Call<"patch", S>;
}

/** A client of the operations service, typed by `api/ops.openapi.json`. */
export type OpsClient = ApiClient<opsPaths>;

interface UntypedOptions {
  path?: Record<string, unknown>;
  query?: Record<string, unknown>;
  body?: unknown;
  signal?: AbortSignal;
  cache?: "reload";
  onSealedBytes?: unknown;
}

interface OperationEntry {
  readonly signed: boolean;
  readonly pass?: true;
  readonly sends?: "bytes";
  readonly success: Readonly<Record<string, "json" | "sealed" | "bytes" | "none">>;
}

type OperationTable = Readonly<
  Record<string, Readonly<Partial<Record<HttpMethod, OperationEntry>>>>
>;

type Answer = { ok: true; status: number; data: unknown; headers: Headers } | ApiFailure;

const encoder = new TextEncoder();
const sealedExportType = "application/vnd.whitespace.sealed-export";
const base64url = /^[A-Za-z0-9_-]+$/;
// Identity protocol section 10.5: a server refuses a longer header value.
const maxSignatureLength = 8192;

function failure(error: ApiError): ApiFailure {
  return { ok: false, error };
}

// The wire-safe form of a request target. Every byte of a path segment, a
// query name and a query value is an RFC 3986 unreserved character or part of
// a `%XX` escape with upper-case hex. The JavaScript URL parser keeps such a
// target as it is, and no supported transport re-encodes it, so the bytes the
// signer signs are the bytes on the wire. Characters such as `|`, `^` or `'`
// are left alone by the URL parser but encoded by OkHttp, so they never
// appear unescaped.
const wireComponent = "(?:[A-Za-z0-9._~-]|%[0-9A-F]{2})";
const wirePathPattern = new RegExp(`^(?:/${wireComponent}+)+$`);
const wirePair = `${wireComponent}*=${wireComponent}*`;
const wireQueryPattern = new RegExp(`^(?:${wirePair}(?:&${wirePair})*)?$`);

/** Whether a path is in the wire-safe form, with no `.` or `..` segment. */
function isWirePath(path: string): boolean {
  return (
    wirePathPattern.test(path) &&
    path
      .split("/")
      .slice(1)
      .every((segment) => segment !== "." && segment !== "..")
  );
}

/**
 * Percent-encodes the UTF-8 bytes of a string, everything but the unreserved
 * characters, with upper-case hex. `encodeURIComponent` leaves `! ' ( ) *`
 * alone, so they are encoded here. Returns undefined for a lone surrogate,
 * which has no UTF-8 form.
 */
function wireEncode(text: string): string | undefined {
  let encoded: string;
  try {
    encoded = encodeURIComponent(text);
  } catch {
    return undefined;
  }
  return encoded.replace(
    /[!'()*]/g,
    (character) => `%${character.charCodeAt(0).toString(16).toUpperCase()}`,
  );
}

function parseBaseUrl(baseUrl: string): { origin: string; path: string; cleartext: boolean } {
  let url: URL;
  try {
    url = new URL(baseUrl);
  } catch {
    throw new TypeError("baseUrl is not an absolute URL.");
  }
  if (url.protocol !== "https:" && url.protocol !== "http:") {
    throw new TypeError("baseUrl must be an http or https URL.");
  }
  // A URL that ends in `?` or `#` parses to an empty query or fragment, so
  // the delimiters are looked for in the text itself.
  if (
    /[?#]/.test(baseUrl) ||
    url.search !== "" ||
    url.hash !== "" ||
    url.username !== "" ||
    url.password !== ""
  ) {
    throw new TypeError("baseUrl must not have a query, a fragment or user info.");
  }
  // One trailing slash is dropped, so `https://hub.example/` and
  // `https://hub.example/api/` work. What is left must be wire-safe.
  const path = url.pathname.endsWith("/") ? url.pathname.slice(0, -1) : url.pathname;
  if (path !== "" && !isWirePath(path)) {
    throw new TypeError(
      "baseUrl must have a path of unreserved characters and upper-case %XX escapes.",
    );
  }
  return { origin: url.origin, path, cleartext: url.protocol === "http:" };
}

/**
 * Fills the `{name}` segments of a spec path, or returns undefined if a value
 * is unusable. It reads each value once.
 */
function fillPath(
  template: string,
  values: Record<string, unknown> | undefined,
): string | undefined {
  let ok = true;
  const filled = template.replace(/\{([^}]+)\}/g, (_, name: string) => {
    const value = values === undefined ? undefined : values[name];
    const text =
      typeof value === "string" || (typeof value === "number" && Number.isFinite(value))
        ? String(value)
        : undefined;
    // An empty value would make "//", and "." or ".." would be a dot segment
    // that the URL parser removes, so the request would reach another route.
    if (text === undefined || text === "" || text === "." || text === "..") {
      ok = false;
      return "";
    }
    const encoded = wireEncode(text);
    if (encoded === undefined) {
      ok = false;
      return "";
    }
    return encoded;
  });
  return ok ? filled : undefined;
}

/**
 * Builds the query string in the wire-safe form: each name and value
 * percent-encoded as a path parameter is, a space as `%20`, pairs joined with
 * `=` and `&`. It reads each member and each value once. Returns undefined if
 * a name or value has no UTF-8 form.
 */
function buildQuery(query: Record<string, unknown> | undefined): string | undefined {
  const pairs: string[] = [];
  for (const [name, value] of Object.entries(query ?? {})) {
    const encodedName = wireEncode(name);
    if (encodedName === undefined) return undefined;
    for (const item of Array.isArray(value) ? value : [value]) {
      if (item === undefined || item === null) continue;
      const encodedValue = wireEncode(String(item));
      if (encodedValue === undefined) return undefined;
      pairs.push(`${encodedName}=${encodedValue}`);
    }
  }
  return pairs.join("&");
}

function mediaType(headers: Headers): string {
  return (headers.get("content-type") ?? "").split(";")[0]?.trim().toLowerCase() ?? "";
}

/** Whether the call was aborted. The signal is caller input, so reading it is guarded. */
function isAbort(error: unknown, signal: AbortSignal | undefined): boolean {
  try {
    return signal?.aborted === true || (error instanceof Error && error.name === "AbortError");
  } catch {
    return false;
  }
}

/**
 * Whether the transport followed a redirect: the response comes from another
 * URL than the one requested, or a flag that records redirect history says
 * so.
 *
 * The final URL is looked at first. React Native's legacy fetch sets no
 * `redirected`, but it gives the URL of the last response as `url`. A fake or
 * minimal response may leave `url` empty, which says nothing.
 *
 * `redirected` records history in the Fetch standard, and Node's fetch sets it
 * that way. Expo's fetch on Android sets it from the status of the response
 * it returns: true for an unfollowed 307. So for a 3xx that comes from the URL
 * requested, the flag says nothing, and the response is an unfollowed
 * redirect. In every other case a true flag counts as history.
 */
function wasRedirected(response: Response, requested: URL, status: number): boolean {
  const url: unknown = response.url;
  let fromRequestedUrl = false;
  if (typeof url === "string" && url !== "") {
    try {
      if (new URL(url).href !== requested.href) return true;
    } catch {
      return true;
    }
    fromRequestedUrl = true;
  }
  if (response.redirected !== true) return false;
  return !(fromRequestedUrl && status >= 300 && status < 400);
}

/** A request ready to sign and send. */
interface Prepared {
  readonly url: URL;
  readonly body: Uint8Array<ArrayBuffer> | undefined;
  readonly signal: AbortSignal | undefined;
  readonly reload: boolean;
  readonly onSealedBytes: ((bytes: Uint8Array) => void) | undefined;
}

/**
 * Reads the caller's options once and builds the request from what it read.
 * It may throw where caller input throws, for example in a getter; the
 * caller turns that into a failure.
 */
function prepare(
  base: { origin: string; path: string },
  template: string,
  options: UntypedOptions | undefined,
  sends: "bytes" | undefined,
): Prepared | ApiError {
  const input = options ?? {};
  const pathValues = input.path;
  const queryValues = input.query;
  const bodyValue = input.body;
  const signal = input.signal;
  const reload = input.cache === "reload";
  const sealedCallback = input.onSealedBytes;
  if (sealedCallback !== undefined && typeof sealedCallback !== "function") {
    return new ApiRequestError("invalid_options");
  }
  const onSealedBytes = sealedCallback as ((bytes: Uint8Array) => void) | undefined;

  const filled = fillPath(template, pathValues);
  if (filled === undefined) return new ApiRequestError("invalid_path_parameter");
  const path = base.path + filled;
  // The base path and the parameters are wire-safe, so only a path of the
  // spec with other characters fails here.
  if (!isWirePath(path)) return new ApiRequestError("path_not_wire_safe");
  const query = buildQuery(queryValues);
  if (query === undefined) return new ApiRequestError("invalid_query_parameter");
  const url = new URL(query === "" ? path : `${path}?${query}`, base.origin);
  // The signer signs what the URL parser made of the target, and fetch sends
  // exactly that. The parsed path and query must be wire-safe and equal what
  // was built: otherwise the parser changed them, the request would not go
  // where the caller asked, and it is not sent at all.
  const parsedQuery = url.search.slice(1);
  if (
    !isWirePath(url.pathname) ||
    !wireQueryPattern.test(parsedQuery) ||
    url.pathname !== path ||
    parsedQuery !== query ||
    url.hash !== ""
  ) {
    return new ApiRequestError("path_changed");
  }

  // The body is serialised or copied once. These bytes are what the signer gets a copy
  // of and what fetch sends.
  let body: Uint8Array<ArrayBuffer> | undefined;
  if (sends === "bytes") {
    if (!(bodyValue instanceof Uint8Array)) return new ApiRequestError("invalid_body");
    body = Uint8Array.from(bodyValue);
  } else if (bodyValue !== undefined) {
    let json: string | undefined;
    try {
      json = JSON.stringify(bodyValue);
    } catch {
      json = undefined;
    }
    if (json === undefined) return new ApiRequestError("invalid_body");
    body = encoder.encode(json);
  }
  return { url, body, signal, reload, onSealedBytes };
}

/**
 * Reads a sealed export and checks its framing as the bytes arrive. Returns
 * the export only if the stream ended exactly after the chunk marked last.
 * With `onSealedBytes`, each piece goes to the callback once the framing so
 * far is right, and nothing is kept.
 */
async function readSealed(
  response: Response,
  signal: AbortSignal | undefined,
  onSealedBytes: ((bytes: Uint8Array) => void) | undefined,
): Promise<
  | SealedExport
  | ApiNetworkError
  | "malformed_export"
  | "incomplete_export"
  | "export_callback_failed"
> {
  const framer = new SealedExportFramer();
  const kept: Uint8Array[] = [];
  const take = (piece: Uint8Array) => {
    const problem = framer.push(piece);
    if (problem !== undefined) return "malformed_export" as const;
    if (onSealedBytes === undefined) {
      kept.push(piece);
      return undefined;
    }
    try {
      onSealedBytes(piece.slice());
    } catch {
      return "export_callback_failed" as const;
    }
    return undefined;
  };
  try {
    const stream = response.body;
    if (stream === null) {
      const whole = new Uint8Array(await response.arrayBuffer());
      const problem = take(whole);
      if (problem !== undefined) return problem;
    } else {
      const reader = stream.getReader();
      for (;;) {
        const { done, value } = await reader.read();
        if (done) break;
        const problem = take(value);
        if (problem !== undefined) {
          await reader.cancel().catch(() => undefined);
          return problem;
        }
      }
    }
  } catch (error) {
    // A body that fails mid-stream is incomplete only if the framing so far
    // was right; the network error says why it stopped.
    return new ApiNetworkError(isAbort(error, signal));
  }
  const end = framer.finish();
  if (end === "incomplete") return "incomplete_export";
  if (end !== undefined) return "malformed_export";
  let bytes: Uint8Array | undefined;
  if (onSealedBytes === undefined) {
    bytes = new Uint8Array(framer.length);
    let at = 0;
    for (const piece of kept) {
      bytes.set(piece, at);
      at += piece.length;
    }
  }
  return { kind: "sealed_export", bytes, length: framer.length, chunks: framer.chunks };
}

export function createApiClient(config: ApiClientConfig): ApiClient {
  return clientOver(config, operationTable);
}

/**
 * A client of the operations service (`bins/ws-ops`) at `config.baseUrl`,
 * which works as the hub's client does over the operations of
 * `api/ops.openapi.json`.
 */
export function createOpsClient(config: ApiClientConfig): OpsClient {
  return clientOver(config, opsOperationTable);
}

function clientOver<S>(config: ApiClientConfig, operations: OperationTable): ApiClient<S> {
  const base = parseBaseUrl(config.baseUrl);
  const fetchFunction: FetchFunction = config.fetch ?? ((input, init) => fetch(input, init));
  const signer = config.signer;
  const allowCleartextSigning = config.allowCleartextSigning === true;
  const passes = config.readingPasses;

  async function call(
    method: HttpMethod,
    template: string,
    options: UntypedOptions | undefined,
  ): Promise<Answer> {
    const entry =
      typeof template === "string" && Object.hasOwn(operations, template)
        ? operations[template]?.[method]
        : undefined;
    if (entry === undefined) return failure(new ApiRequestError("unknown_operation"));
    // Everything from the first read of caller input up to the call of fetch
    // is guarded: a throwing getter or toString ends the call with a failure,
    // before anything is signed or sent, the fetch of a reading pass included.
    let prepared: Prepared | ApiError;
    try {
      prepared = prepare(base, template, options, entry.sends);
    } catch {
      return failure(new ApiRequestError("invalid_options"));
    }
    if (prepared instanceof Error) return failure(prepared);
    if (!entry.pass || passes === undefined) return send(entry, method, prepared);
    const pass = await passes.current();
    const answer = await send(entry, method, prepared, pass);
    if (pass === undefined || answer.ok || answer.error.kind !== "problem") return answer;
    if (!answer.error.is("reading_pass_refused")) return answer;
    return send(entry, method, prepared, await passes.current(pass));
  }

  async function send(
    { signed, sends, success }: OperationEntry,
    method: HttpMethod,
    { url, body, signal, reload, onSealedBytes }: Prepared,
    pass?: string,
  ): Promise<Answer> {
    // An operation that answers a sealed export, the account export, or bytes
    // asks for them. Every other operation answers JSON.
    const bodies = Object.values(success);
    const answers = bodies.includes("sealed")
      ? sealedExportType
      : bodies.includes("bytes")
        ? "application/octet-stream"
        : "application/json";
    const headers: Record<string, string> = {
      Accept: `${answers}, application/problem+json`,
    };
    if (body !== undefined) {
      headers["Content-Type"] = sends === "bytes" ? "application/octet-stream" : "application/json";
    }

    if (signed) {
      if (signer === undefined) return failure(new ApiSignatureError("missing_signer"));
      // Section 10.3 of the identity protocol: a signed request has a request
      // target in origin form. A forward proxy that tunnels TLS to the hub
      // cannot read the signature or rewrite the request target, while a
      // TLS-terminating intermediary trusted by the transport can do both.
      // Over cleartext HTTP a transport behind a forward proxy sends the
      // absolute form, signature included, so that is refused here.
      if (base.cleartext && !allowCleartextSigning) {
        return failure(new ApiSignatureError("cleartext_refused"));
      }
      let value: unknown;
      try {
        value = await signer({
          method: method.toUpperCase(),
          path: url.pathname,
          rawQuery: url.search.slice(1),
          body: body === undefined ? new Uint8Array(0) : body.slice(),
        });
      } catch {
        return failure(new ApiSignatureError("signer_failed"));
      }
      if (
        typeof value !== "string" ||
        value.length > maxSignatureLength ||
        !base64url.test(value)
      ) {
        return failure(new ApiSignatureError("invalid_signature_value"));
      }
      headers["Whitespace-Signature"] = value;
    }
    if (pass !== undefined) headers["Whitespace-Reading-Pass"] = pass;
    const secret = signed || pass !== undefined;

    const init: RequestInit = {
      method: method.toUpperCase(),
      headers,
      // The hub uses no cookies, so none are sent.
      credentials: "omit",
      // A redirect would carry the signature or the reading pass to wherever
      // it points, another origin included: fetch keeps custom headers
      // across redirects. So a request with either never follows one.
      redirect: secret ? "manual" : "follow",
      // No `cache` option but `reload`: the fetch of React Native adds a
      // `_=<time>` query parameter for `no-store` and `no-cache`, which would
      // change a signed query after signing.
      ...(reload && { cache: "reload" }),
    };
    if (body !== undefined) init.body = body;
    if (signal !== undefined) init.signal = signal;

    let response: Response;
    try {
      response = await fetchFunction(url.href, init);
    } catch (error) {
      return failure(new ApiNetworkError(isAbort(error, signal)));
    }

    const status = response.status;
    if (secret) {
      // The evidence of a followed redirect comes first, see `wasRedirected`
      // for what counts. A transport that
      // ignores `redirect: "manual"` may follow a 307 and then get a 302
      // without `Location` at the other place: that 3xx is the other place's
      // answer, and the signature has already reached it. This cannot undo
      // that. It only keeps the caller from taking the answer for the hub's.
      if (wasRedirected(response, url, status)) {
        return failure(new ApiRedirectError(status, true));
      }
      // Otherwise a 3xx or a browser's opaque redirect came back unfollowed.
      if (response.type === "opaqueredirect" || (status >= 300 && status < 400)) {
        return failure(new ApiRedirectError(status, false));
      }
    }

    let text: string | undefined;
    const readText = async (): Promise<ApiNetworkError | undefined> => {
      try {
        text = await response.text();
        return undefined;
      } catch (error) {
        return new ApiNetworkError(isAbort(error, signal));
      }
    };

    if (status >= 200 && status < 300) {
      const kind = success[String(status)];
      if (kind === undefined) {
        return failure(new ApiResponseError(status, "unexpected_status", response.headers));
      }
      if (kind === "none") return { ok: true, status, data: undefined, headers: response.headers };
      if (kind === "bytes") {
        return { ok: true, status, data: response, headers: response.headers };
      }
      if (kind === "sealed") {
        if (mediaType(response.headers) !== sealedExportType) {
          return failure(new ApiResponseError(status, "unexpected_content_type", response.headers));
        }
        const read = await readSealed(response, signal, onSealedBytes);
        if (read instanceof ApiNetworkError) return failure(read);
        if (typeof read === "string") {
          return failure(new ApiResponseError(status, read, response.headers));
        }
        return { ok: true, status, data: read, headers: response.headers };
      }
      if (mediaType(response.headers) !== "application/json") {
        return failure(new ApiResponseError(status, "unexpected_content_type", response.headers));
      }
      const readError = await readText();
      if (readError !== undefined) return failure(readError);
      try {
        return { ok: true, status, data: JSON.parse(text ?? ""), headers: response.headers };
      } catch {
        return failure(new ApiResponseError(status, "invalid_json", response.headers));
      }
    }

    if (mediaType(response.headers) !== "application/problem+json") {
      return failure(new ApiResponseError(status, "not_a_problem", response.headers));
    }
    const readError = await readText();
    if (readError !== undefined) return failure(readError);
    let parsed: unknown;
    try {
      parsed = JSON.parse(text ?? "");
    } catch {
      return failure(new ApiResponseError(status, "invalid_json", response.headers));
    }
    const problem = parseProblem(status, parsed, response.headers);
    return failure(problem ?? new ApiResponseError(status, "invalid_problem", response.headers));
  }

  const bind = (method: HttpMethod) =>
    ((path: string, options?: UntypedOptions) => call(method, path, options)) as never;
  return {
    get: bind("get"),
    put: bind("put"),
    post: bind("post"),
    delete: bind("delete"),
    patch: bind("patch"),
  };
}
