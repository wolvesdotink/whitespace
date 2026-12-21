// The hub this build talks to, and the operations service if it names one,
// from the build's settings. The root key comes from the build, never from
// the hub at run time, so a hub cannot choose the key the admin app trusts.
// The export writes the same origins into the page's content security
// policy (scripts/policy.js).

import { fromBase64 } from "@whitespace/crypto";

export interface Hub {
  /** The hub's absolute `http:` or `https:` URL without a trailing slash. */
  readonly baseUrl: string;
  /** The hub's encoded ML-DSA-87 root key. */
  readonly rootKey: Uint8Array;
  /** True only for a hub on this machine over `http:`, for development and tests. */
  readonly cleartext: boolean;
}

const LOCAL_HOSTS = new Set(["localhost", "127.0.0.1", "[::1]"]);
/**
 * A host name of letters, digits, dots and hyphens. `URL` also takes `*`
 * and `;` in a host, and the hub's origin goes into the page's content
 * security policy, where the first is a wildcard and the second ends a
 * directive. `scripts/policy.js` refuses the same.
 */
const PLAIN_HOST = /^[a-z0-9.-]+$/;

/** The operations service (`bins/ws-ops`) this build names. */
export interface Ops {
  /** The service's origin, `http:` only on this machine. */
  readonly baseUrl: string;
  /** True only for a service on this machine over `http:`, for tests. */
  readonly cleartext: boolean;
}

/**
 * `url` parsed, if the policy may name its origin: `https:` with a plain
 * host, or `http:` on this machine, with no query and no user.
 */
function serviceUrl(url: string | undefined): URL | null {
  const parsed = new URL(url ?? "");
  const local = LOCAL_HOSTS.has(parsed.hostname);
  const allowed =
    (parsed.protocol === "https:" && PLAIN_HOST.test(parsed.hostname)) ||
    (parsed.protocol === "http:" && local);
  if (!allowed || parsed.search !== "" || parsed.username !== "" || parsed.password !== "") {
    return null;
  }
  return parsed;
}

/** The hub of `url` and `rootKey` (base64url), or `null` if either is missing or unusable. */
export function readHub(url: string | undefined, rootKey: string | undefined): Hub | null {
  try {
    const parsed = serviceUrl(url);
    if (parsed === null) return null;
    const key = fromBase64(rootKey ?? "");
    if (key.length === 0) return null;
    return {
      baseUrl: `${parsed.origin}${parsed.pathname.replace(/\/$/, "")}`,
      rootKey: key,
      cleartext: parsed.protocol === "http:",
    };
  } catch {
    return null;
  }
}

/**
 * The operations service at `url`, or `null` if it is missing or unusable.
 * Its routes all lie under `/ops/` at its origin, so a path is refused, as
 * `scripts/policy.js` refuses it.
 */
export function readOps(url: string | undefined): Ops | null {
  try {
    const parsed = serviceUrl(url);
    if (parsed === null || parsed.pathname !== "/" || /[?#]/.test(url ?? "")) return null;
    return { baseUrl: parsed.origin, cleartext: parsed.protocol === "http:" };
  } catch {
    return null;
  }
}

/** The hub this build names. Expo inlines `EXPO_PUBLIC_` settings by their full names. */
export function buildHub(): Hub | null {
  return readHub(process.env.EXPO_PUBLIC_HUB_URL, process.env.EXPO_PUBLIC_HUB_ROOT_KEY);
}

/** The operations service this build names, if any. */
export function buildOps(): Ops | null {
  return readOps(process.env.EXPO_PUBLIC_OPS_URL);
}
