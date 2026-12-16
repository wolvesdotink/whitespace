// A hub in memory for the session tests: enough of the routes the app uses
// to walk through creation, the profile and sign-out. It does not verify
// signatures (the flow test against the real hub does); it checks that a
// signed route got a signature header and that a signed-out key is refused.

import type { FetchFunction } from "@whitespace/api-client";
import { fromBase64, toHex, type WhitespaceCrypto } from "@whitespace/crypto";

/** What the hub answers to one request of a kind: a status and body, or a lost answer. */
export type Scripted = "lost" | { status: number; body: unknown; headers?: Record<string, string> };

function json(status: number, body: unknown, headers: Record<string, string> = {}): Response {
  const type = status >= 400 ? "application/problem+json" : "application/json";
  return new Response(status === 204 ? null : JSON.stringify(body), {
    status,
    headers: { "Content-Type": type, ...headers },
  });
}

export function problem(
  status: number,
  code: string,
  pointer?: string,
): { status: number; body: unknown } {
  return {
    status,
    body: { type: "about:blank", title: code, status, code, ...(pointer && { pointer }) },
  };
}

type Profile = {
  account: string;
  handle: string;
  display_name: string;
  bio: string | null;
  created_at: number;
  updated_at: number;
  held_handles: never[];
  next_handle_change_at: number | null;
};

export type FakeHub = ReturnType<typeof fakeHub>;

/**
 * Routes: reservations, account creation, the own profile, the own numbers,
 * the account's posts (always empty) and sign-outs. `script` holds answers
 * for the next requests of a route, in order; a route with no script left
 * answers as a working hub does.
 */
export function fakeHub(crypto: WhitespaceCrypto, now = 1_800_000_000) {
  const script: Record<string, Scripted[]> = {};
  const requests: { method: string; path: string; signed: boolean }[] = [];
  const rootKeyIds = new Map<string, string>();
  const created = new Set<string>();
  const revoked = new Set<string>();
  const profiles = new Map<string, Profile>();
  const takenHandles = new Set<string>(["taken"]);
  let reservations = 0;

  const fetch: FetchFunction = async (url, init) => {
    const { pathname } = new URL(url);
    const method = (init.method ?? "GET").toUpperCase();
    const body = init.body instanceof Uint8Array ? new TextDecoder().decode(init.body) : "";
    const signature = new Headers(init.headers).get("Whitespace-Signature");
    requests.push({ method, path: pathname, signed: signature !== null });
    const route = `${method} ${pathname.replace(/[0-9a-f]{32}/, "{account}")}`;
    const next = script[route]?.shift();
    if (next === "lost") throw new TypeError("connection reset");

    // The signature block holds the version, the account and the key id
    // (identity protocol section 10.5).
    const block = signature === null ? null : fromBase64(signature);
    const signer =
      block === null
        ? null
        : { account: toHex(block.subarray(1, 17)), key: toHex(block.subarray(17, 49)) };

    const answer = (status: number, data: unknown, headers?: Record<string, string>) =>
      next === undefined ? json(status, data, headers) : json(next.status, next.body, next.headers);

    switch (route) {
      case "POST /identity/reservations": {
        reservations += 1;
        const account = reservations.toString(16).padStart(32, "a");
        const { root_key } = JSON.parse(body) as { root_key: string };
        rootKeyIds.set(account, toHex(crypto.hubAudience(fromBase64(root_key))));
        return answer(201, { account, expires_at: now + 600 });
      }
      case "POST /identity/accounts": {
        const { account } = JSON.parse(body) as { account: string };
        if (next !== undefined) return answer(0, null);
        // The hub records the account, and an answer can still be lost
        // after that: `script` above covers it with "lost".
        created.add(account);
        return json(201, {
          account,
          root_key_id: rootKeyIds.get(account),
          device_key_id: signer?.key,
          recorded_at: now,
        });
      }
      case "POST /identity/accounts/{account}/sign-outs": {
        if (next !== undefined) return answer(0, null);
        const account = pathname.split("/")[3] ?? "";
        // The sign-out names the key it revokes in its envelope; the fake
        // hub revokes every key of the account it has seen sign.
        for (const request of signedKeys.get(account) ?? []) revoked.add(request);
        return json(201, { key_id: "00".repeat(32), kind: "sign_out", recorded_at: now });
      }
      // Reading posts needs no signature.
      case "GET /posts/by-account/{account}":
        return answer(200, {
          posts: [],
          directory: { key_standings: [], hub_key_certificates: [] },
          rule: "newest_first",
          next_cursor: null,
        });
    }

    // Every other route is signed.
    if (signer === null) return json(401, problem(401, "missing_signature").body);
    if (revoked.has(signer.key)) return json(401, problem(401, "wrong_signer").body);
    const keys = signedKeys.get(signer.account) ?? new Set<string>();
    keys.add(signer.key);
    signedKeys.set(signer.account, keys);

    switch (route) {
      case "GET /profiles/me": {
        const profile = profiles.get(signer.account);
        return profile === undefined
          ? answer(404, problem(404, "profile_not_found").body)
          : answer(200, profile);
      }
      case "PUT /profiles/me": {
        const input = JSON.parse(body) as {
          handle: string;
          display_name: string;
          bio: string | null;
        };
        if (next !== undefined) return answer(0, null);
        const handle = input.handle.toLowerCase();
        if (takenHandles.has(handle)) {
          return json(409, problem(409, "handle_taken", "/handle").body);
        }
        const before = profiles.get(signer.account);
        const profile: Profile = {
          account: signer.account,
          handle,
          display_name: input.display_name.trim(),
          bio: input.bio == null || input.bio.trim() === "" ? null : input.bio.trim(),
          created_at: before?.created_at ?? now,
          updated_at: now,
          held_handles: [],
          next_handle_change_at: null,
        };
        profiles.set(signer.account, profile);
        return json(before === undefined ? 201 : 200, profile);
      }
      case "GET /social/me":
        return answer(200, { follower_count: 3, following_count: 1, following_limit: 5000 });
      // Nobody posts here, so the feed of every account is empty.
      case "GET /posts/feed":
        return answer(200, {
          posts: [],
          directory: { key_standings: [], hub_key_certificates: [] },
          rule: "newest_first",
          next_cursor: null,
        });
    }
    throw new Error(`the fake hub has no route ${route}`);
  };
  const signedKeys = new Map<string, Set<string>>();

  return {
    fetch,
    requests,
    profiles,
    created,
    /** Queues answers for the next requests of a route such as `POST /identity/accounts`. */
    queue(route: string, ...answers: Scripted[]) {
      script[route] = [...(script[route] ?? []), ...answers];
    },
    count(route: string) {
      return requests.filter(
        (r) => `${r.method} ${r.path.replace(/[0-9a-f]{32}/, "{account}")}` === route,
      ).length;
    },
  };
}
