// The typed client of the hub API. It uses only web platform APIs (fetch,
// URL, URLSearchParams, TextEncoder, Headers), so it runs in React Native, a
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
import type {
  ApiFailure,
  ApiResult,
  HttpMethod,
  Operation,
  PathsWith,
  RequestArgs,
  Signer,
} from "./types.ts";

/** The part of `fetch` the client uses. */
export type FetchFunction = (input: string, init: RequestInit) => Promise<Response>;

export interface ApiClientConfig {
  /**
   * The hub's base URL, such as `https://hub.example` or
   * `https://hub.example/api`. Its path is put in front of every path of the
   * spec. It must be http or https and have no query, fragment or user info.
   */
  readonly baseUrl: string;
  /** Defaults to the global `fetch`, looked up at each call. */
  readonly fetch?: FetchFunction;
  /** Signs the operations that the spec marks with `whitespace_signature`. */
  readonly signer?: Signer;
}

type Call<M extends HttpMethod> = <P extends PathsWith<M>>(
  path: P,
  ...args: RequestArgs<Operation<P, M>>
) => Promise<ApiResult<Operation<P, M>>>;

/**
 * One method per HTTP method. Each takes a path of the spec, as written there
 * with its `{parameters}`, and the operation's options. It never throws and
 * never retries: every failure comes back as `{ ok: false, error }`.
 */
export interface ApiClient {
  readonly get: Call<"get">;
  readonly put: Call<"put">;
  readonly post: Call<"post">;
  readonly delete: Call<"delete">;
  readonly patch: Call<"patch">;
}

interface UntypedOptions {
  path?: Record<string, unknown>;
  query?: Record<string, unknown>;
  body?: unknown;
  signal?: AbortSignal;
}

interface OperationEntry {
  readonly signed: boolean;
  readonly success: Readonly<Record<string, "json" | "none">>;
}

const operations: Readonly<Record<string, Readonly<Partial<Record<HttpMethod, OperationEntry>>>>> =
  operationTable;

const encoder = new TextEncoder();
const base64url = /^[A-Za-z0-9_-]+$/;
// Identity protocol section 10.5: a server refuses a longer header value.
const maxSignatureLength = 8192;

function failure(error: ApiError): ApiFailure {
  return { ok: false, error };
}

function parseBaseUrl(baseUrl: string): { origin: string; path: string } {
  let url: URL;
  try {
    url = new URL(baseUrl);
  } catch {
    throw new TypeError("baseUrl is not an absolute URL.");
  }
  if (url.protocol !== "https:" && url.protocol !== "http:") {
    throw new TypeError("baseUrl must be an http or https URL.");
  }
  if (url.search !== "" || url.hash !== "" || url.username !== "" || url.password !== "") {
    throw new TypeError("baseUrl must not have a query, a fragment or user info.");
  }
  return { origin: url.origin, path: url.pathname.replace(/\/+$/, "") };
}

/** Fills the `{name}` segments of a spec path, or returns undefined if a value is unusable. */
function fillPath(
  template: string,
  values: Record<string, unknown> | undefined,
): string | undefined {
  let ok = true;
  const filled = template.replace(/\{([^}]+)\}/g, (_, name: string) => {
    const value = values?.[name];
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
    try {
      return encodeURIComponent(text);
    } catch {
      // A lone surrogate has no UTF-8 form.
      ok = false;
      return "";
    }
  });
  return ok ? filled : undefined;
}

function buildQuery(query: Record<string, unknown> | undefined): string {
  const params = new URLSearchParams();
  for (const [name, value] of Object.entries(query ?? {})) {
    for (const item of Array.isArray(value) ? value : [value]) {
      if (item !== undefined && item !== null) params.append(name, String(item));
    }
  }
  return params.toString();
}

function mediaType(headers: Headers): string {
  return (headers.get("content-type") ?? "").split(";")[0]?.trim().toLowerCase() ?? "";
}

function isAbort(error: unknown, signal: AbortSignal | undefined): boolean {
  return signal?.aborted === true || (error instanceof Error && error.name === "AbortError");
}

export function createApiClient(config: ApiClientConfig): ApiClient {
  const base = parseBaseUrl(config.baseUrl);
  const fetchFunction: FetchFunction = config.fetch ?? ((input, init) => fetch(input, init));
  const signer = config.signer;

  async function call(
    method: HttpMethod,
    template: string,
    options: UntypedOptions = {},
  ): Promise<{ ok: true; status: number; data: unknown; headers: Headers } | ApiFailure> {
    const entry = Object.hasOwn(operations, template) ? operations[template]?.[method] : undefined;
    if (entry === undefined) return failure(new ApiRequestError("unknown_operation"));
    const { signed, success } = entry;

    const filled = fillPath(template, options.path);
    if (filled === undefined) return failure(new ApiRequestError("invalid_path_parameter"));
    const path = base.path + filled;
    const query = buildQuery(options.query);
    const url = new URL(query === "" ? path : `${path}?${query}`, base.origin);
    // The signer signs what the URL parser made of the target, and fetch sends
    // exactly that. If the parser changed the path, the request would not go
    // where the caller asked, so it is not sent at all.
    if (url.pathname !== path || url.search.slice(1) !== query) {
      return failure(new ApiRequestError("path_changed"));
    }

    // The body is serialised once. These bytes are what the signer gets a
    // copy of and what fetch sends.
    let body: Uint8Array<ArrayBuffer> | undefined;
    if (options.body !== undefined) {
      let json: string | undefined;
      try {
        json = JSON.stringify(options.body);
      } catch {
        json = undefined;
      }
      if (json === undefined) return failure(new ApiRequestError("invalid_body"));
      body = encoder.encode(json);
    }

    const headers: Record<string, string> = {
      Accept: "application/json, application/problem+json",
    };
    if (body !== undefined) headers["Content-Type"] = "application/json";

    if (signed) {
      if (signer === undefined) return failure(new ApiSignatureError("missing_signer"));
      let value: unknown;
      try {
        value = await signer({
          method: method.toUpperCase(),
          path: url.pathname,
          rawQuery: url.search.slice(1),
          body: body === undefined ? new Uint8Array(0) : body.slice(),
        });
      } catch (error) {
        return failure(new ApiSignatureError("signer_failed", error));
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

    const init: RequestInit = {
      method: method.toUpperCase(),
      headers,
      // The hub uses no cookies, so none are sent.
      credentials: "omit",
      // A redirect of a signed request would carry the signature header to
      // wherever it points, another origin included: fetch keeps custom
      // headers across redirects. So a signed request never follows one.
      redirect: signed ? "manual" : "follow",
      // No `cache` option: the fetch of React Native adds a `_=<time>` query
      // parameter for `no-store` and `no-cache`, which would change a signed
      // query after signing.
    };
    if (body !== undefined) init.body = body;
    if (options.signal !== undefined) init.signal = options.signal;

    let response: Response;
    try {
      response = await fetchFunction(url.href, init);
    } catch (error) {
      return failure(new ApiNetworkError(isAbort(error, options.signal), error));
    }

    const status = response.status;
    if (signed && (response.type === "opaqueredirect" || (status >= 300 && status < 400))) {
      return failure(new ApiRedirectError(status));
    }

    let text: string | undefined;
    const readText = async (): Promise<ApiNetworkError | undefined> => {
      try {
        text = await response.text();
        return undefined;
      } catch (error) {
        return new ApiNetworkError(isAbort(error, options.signal), error);
      }
    };

    if (status >= 200 && status < 300) {
      const kind = success[String(status)];
      if (kind === undefined) {
        return failure(new ApiResponseError(status, "unexpected_status", response.headers));
      }
      if (kind === "none") return { ok: true, status, data: undefined, headers: response.headers };
      if (mediaType(response.headers) !== "application/json") {
        return failure(new ApiResponseError(status, "unexpected_content_type", response.headers));
      }
      const readError = await readText();
      if (readError !== undefined) return failure(readError);
      try {
        return { ok: true, status, data: JSON.parse(text ?? ""), headers: response.headers };
      } catch (error) {
        return failure(new ApiResponseError(status, "invalid_json", response.headers, error));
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
    } catch (error) {
      return failure(new ApiResponseError(status, "invalid_json", response.headers, error));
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
