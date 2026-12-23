// Where the hub is and which root key it signs with, from the build.

/** The hub this build talks to. */
export type HubConfig = {
  /** An absolute `http:` or `https:` URL without a query, as `createApiClient` takes it. */
  readonly baseUrl: string;
  /** The hub's encoded ML-DSA-87 root key. Its key id is the audience of every signed request. */
  readonly hubRootKey: Uint8Array;
  /**
   * True only for a hub on this machine over `http:`, for development. The
   * API client refuses signed requests over cleartext otherwise.
   */
  readonly allowCleartextSigning: boolean;
};

export type HubConfigResult =
  | { readonly ok: true; readonly config: HubConfig }
  | { readonly ok: false; readonly reason: "missing" | "invalid" };

/** The values a build sets, before they are checked. */
export type HubSettings = {
  readonly url?: string | undefined;
  readonly rootKey?: string | undefined;
};

const LOCAL_HOSTS = new Set(["localhost", "127.0.0.1", "[::1]"]);

/**
 * Checks the hub settings. `url` may be absolute, or a path such as `/` on
 * the web, which then means the page's own origin: the development server
 * forwards the hub's routes there (see the app README). `rootKey` is the
 * encoded hub root key in base64url or base64.
 *
 * The root key comes from the build, never from the hub at run time, so a
 * hub cannot choose the key the app trusts.
 */
export function readHubConfig(settings: HubSettings, origin?: string): HubConfigResult {
  const url = settings.url?.trim() ?? "";
  const rootKey = settings.rootKey?.trim() ?? "";
  if (url === "" || rootKey === "") return { ok: false, reason: "missing" };
  let parsed: URL;
  try {
    parsed = origin === undefined ? new URL(url) : new URL(url, origin);
  } catch {
    return { ok: false, reason: "invalid" };
  }
  if (parsed.protocol !== "https:" && parsed.protocol !== "http:") {
    return { ok: false, reason: "invalid" };
  }
  if (
    parsed.search !== "" ||
    parsed.hash !== "" ||
    parsed.username !== "" ||
    parsed.password !== ""
  ) {
    return { ok: false, reason: "invalid" };
  }
  const hubRootKey = decodeBase64(rootKey);
  if (hubRootKey === null) return { ok: false, reason: "invalid" };
  const local = LOCAL_HOSTS.has(parsed.hostname);
  if (parsed.protocol === "http:" && !local) return { ok: false, reason: "invalid" };
  const path = parsed.pathname.replace(/\/$/, "");
  return {
    ok: true,
    config: {
      baseUrl: `${parsed.origin}${path}`,
      hubRootKey,
      allowCleartextSigning: parsed.protocol === "http:" && local,
    },
  };
}

/** The bytes of base64 or base64url text, or `null` for any other text. */
export function decodeBase64(text: string): Uint8Array<ArrayBuffer> | null {
  if (!/^[A-Za-z0-9+/_-]+=*$/.test(text)) return null;
  try {
    const standard = text.replace(/-/g, "+").replace(/_/g, "/").replace(/=+$/, "");
    const binary = atob(standard.padEnd(Math.ceil(standard.length / 4) * 4, "="));
    const bytes = new Uint8Array(binary.length);
    for (let i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i);
    return bytes;
  } catch {
    return null;
  }
}

/**
 * The settings of this build. Expo inlines `EXPO_PUBLIC_` variables when it
 * bundles, so each one must be read by its full name.
 */
export function buildHubSettings(): HubSettings {
  return {
    url: process.env.EXPO_PUBLIC_HUB_URL,
    rootKey: process.env.EXPO_PUBLIC_HUB_ROOT_KEY,
  };
}

/** The origin of the web app, for the addresses an installed app shares, if the build names it. */
export const buildWebUrl = () => process.env.EXPO_PUBLIC_WEB_APP_URL;
