// A hub in memory for the session tests: enough of the routes the app uses
// to walk through creation, the profile, reading posts and sign-out. It does
// not verify signatures (the flow test against the real hub does); it checks
// that a signed route got a signature header and that a signed-out key is
// refused. It serves whatever post pages and root key statements a test
// gives it, so a test can play a hub that lies.

import { createApiClient, type FetchFunction } from "@whitespace/api-client";
import { fromBase64, toHex, type WhitespaceCrypto } from "@whitespace/crypto";

/** What the hub answers to one request of a kind: a status and body, or a lost answer. */
/**
 * A scripted answer: a lost connection, an answer of its own, or `wait`,
 * which holds the request until the promise settles and then answers as a
 * working hub does.
 */
export type Scripted =
  | "lost"
  | { wait: Promise<unknown> }
  | { status: number; body: unknown; headers?: Record<string, string> };

function json(status: number, body: unknown, headers: Record<string, string> = {}): Response {
  const type = status >= 400 ? "application/problem+json" : "application/json";
  return new Response(status === 204 ? null : JSON.stringify(body), {
    status,
    headers: { "Content-Type": type, ...headers },
  });
}

/** A client whose hub gives `answers` to its requests, in order, and none after them. */
export const clientAnswering = (...answers: { status: number; body: unknown }[]) =>
  createApiClient({
    baseUrl: "https://hub.test",
    fetch: async () => {
      const answer = answers.shift();
      if (answer === undefined) throw new TypeError("Failed to fetch");
      return json(answer.status, answer.body);
    },
    signer: () => "AAAA",
  });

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
  removed_fields: never[];
  next_handle_change_at: number | null;
};

export type FakeHub = ReturnType<typeof fakeHub>;

type PostPage = {
  posts: { post: string; post_id: string; publication: string }[];
  directory: { key_standings: string[]; hub_key_certificates: string[] };
  rule: "newest_first";
  next_cursor: string | null;
};

/**
 * A sealed export whose framing is complete (identity protocol section
 * 10.9): the preamble, a header envelope of one byte, no certificates and
 * one last chunk of zeros. No device can open it: the header is no signed
 * envelope and the chunk is no ciphertext of any key.
 */
export function framedExport({ last = true }: { last?: boolean } = {}): Uint8Array {
  const chunk = [last ? 1 : 0, 0, 0, 0, 40, ...new Array<number>(40).fill(0)];
  return Uint8Array.from([0x77, 0x73, 0x78, 0x62, 1, 0, 0, 0, 1, 0, 0, ...chunk]);
}

const EMPTY_PAGE: PostPage = {
  posts: [],
  directory: { key_standings: [], hub_key_certificates: [] },
  rule: "newest_first",
  next_cursor: null,
};

/**
 * Routes: reservations, account creation, the own profile, the profiles of
 * other accounts, the own numbers, post pages, root key statements,
 * provider entries, sign-outs, the account deletion and the account export. The deletion
 * is not checked: the hub records it and from then on refuses the account's
 * keys, as the real hub does. The export answers `sealed`, which no device
 * can open unless a test puts in what one can. `script` holds answers for the next requests of a route, in
 * order; a route with no script left answers as a working hub does.
 *
 * `accounts` are the account ids the reservations hand out, in order; after
 * them, ids made from a counter.
 */
export function fakeHub(
  crypto: WhitespaceCrypto,
  now = 1_800_000_000,
  { accounts = [] }: { accounts?: readonly string[] } = {},
) {
  /** The page each post route serves: `feed`, or an account id. */
  const pages = new Map<string, PostPage>();
  /** The root key statement the hub serves for each account, in base64url. */
  const rootKeys = new Map<string, string>();
  /** The root key changes served with that statement, in base64url. */
  const rootKeyChanges = new Map<string, string[]>();
  /** The directory entry the hub serves for each provider id, in base64url. */
  const providers = new Map<string, string>();
  const script: Record<string, Scripted[]> = {};
  /** Each request the hub got. `query` is the query string, when there is one. */
  const requests: { method: string; path: string; query?: string; signed: boolean }[] = [];
  /** The body of each, empty for none. */
  const bodies: string[] = [];
  const rootKeyIds = new Map<string, string>();
  const created = new Set<string>();
  const revoked = new Set<string>();
  const profiles = new Map<string, Profile>();
  /** Accounts whose profile a read without the reading pass does not get. */
  const closed = new Set<string>();
  const takenHandles = new Set<string>(["taken"]);
  /** When the hub recorded the deletion of each deleted account. */
  const deleted = new Map<string, number>();
  let sealed = framedExport();
  let reservations = 0;
  /** The invitation code each reservation carried. */
  const invitations: (string | undefined)[] = [];

  const fetch: FetchFunction = async (url, init) => {
    const { pathname, searchParams } = new URL(url);
    const method = (init.method ?? "GET").toUpperCase();
    const body = init.body instanceof Uint8Array ? new TextDecoder().decode(init.body) : "";
    const signature = new Headers(init.headers).get("Whitespace-Signature");
    const query = searchParams.toString();
    bodies.push(body);
    requests.push({
      method,
      path: pathname,
      ...(query !== "" && { query }),
      signed: signature !== null,
    });
    const route = `${method} ${pathname.replace(/[0-9a-f]{66}/, "{post_id}").replace(/[0-9a-f]{32}/, "{account}")}`;
    let next = script[route]?.shift();
    if (next === "lost") throw new TypeError("connection reset");
    if (next !== undefined && "wait" in next) {
      await next.wait;
      next = undefined;
    }

    // The signature block holds the version, the account and the key id
    // (identity protocol section 10.5).
    const block = signature === null ? null : fromBase64(signature);
    const signer =
      block === null
        ? null
        : { account: toHex(block.subarray(1, 17)), key: toHex(block.subarray(17, 49)) };

    const answer = (status: number, data: unknown, headers?: Record<string, string>) =>
      next === undefined ? json(status, data, headers) : json(next.status, next.body, next.headers);
    const named = pathname.split("/")[3] ?? "";

    switch (route) {
      case "POST /identity/reservations": {
        const account = accounts[reservations] ?? (reservations + 1).toString(16).padStart(32, "a");
        reservations += 1;
        const { root_key, invitation } = JSON.parse(body) as {
          root_key: string;
          invitation?: string;
        };
        invitations.push(invitation);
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
      case "GET /identity/accounts/{account}/deletion": {
        const deleted_at = deleted.get(named);
        return deleted_at === undefined
          ? answer(404, problem(404, "not_deleted").body)
          : answer(200, { account: named, deleted_at, complete: false });
      }
      // Reading posts, profiles and root keys needs no signature.
      case "GET /posts/explore":
        return answer(200, pages.get("explore") ?? EMPTY_PAGE);
      case "GET /posts/collections":
        return answer(200, { collections: [] });
      case "GET /posts/collections/{account}":
        return answer(404, problem(404, "collection_not_found").body);
      case "GET /posts/areas":
        return answer(200, { areas: [], with_posts: [] });
      // A search, a topic and a place hold nothing, unless a test queues a page.
      case "GET /posts/by-topic/music":
      case "GET /posts/by-area/de-sn":
      case "GET /posts/search":
        return answer(200, EMPTY_PAGE);
      case "GET /projects/search":
        return answer(200, { projects: [], next_cursor: null });
      case "GET /posts/by-account/{account}":
        return answer(200, pages.get(pathname.split("/")[3] ?? "") ?? EMPTY_PAGE);
      case "GET /posts/highlights/{account}":
        return answer(200, pages.get("highlights") ?? EMPTY_PAGE);
      case "GET /posts/{post_id}": {
        const id = pathname.split("/")[2] ?? "";
        const found = [...pages.values()]
          .flatMap((page) => page.posts.map((post) => ({ post, directory: page.directory })))
          .find(({ post }) => post.post_id === id);
        return found === undefined
          ? answer(404, problem(404, "post_not_found").body)
          : answer(200, { ...found.post, directory: found.directory });
      }
      case "GET /directory/accounts/{account}/root-key": {
        const account = pathname.split("/")[3] ?? "";
        const statement = rootKeys.get(account);
        return statement === undefined
          ? answer(404, problem(404, "unknown_account").body)
          : answer(200, { statement, changes: rootKeyChanges.get(account) ?? [] });
      }
      case "GET /directory/root-keys": {
        const root_keys = searchParams.getAll("account").flatMap((account) => {
          const statement = rootKeys.get(account);
          const changes = rootKeyChanges.get(account) ?? [];
          return statement === undefined ? [] : [{ account, statement, changes }];
        });
        return answer(200, { root_keys });
      }
      // No post has comments, unless a test queues a page.
      case "GET /comments/by-post/{post_id}":
        return answer(200, {
          comments: [],
          directory: { key_standings: [], hub_key_certificates: [] },
          next_cursor: null,
        });
      // The account has no comments of its own, unless a test queues a page.
      case "GET /comments/mine":
        return answer(200, {
          comments: [],
          directory: { key_standings: [], hub_key_certificates: [] },
          next_cursor: null,
        });
      // No comment is withheld, unless a test queues one.
      case "GET /comments/withheld/{post_id}":
        return answer(404, problem(404, "comment_not_found").body);
      // No account shows a goal or who supports it, unless a test queues an answer.
      case "GET /payments/goals/{recipient}":
      case "GET /payments/supporters/{account}":
        return answer(404, problem(404, "nothing_shown").body);
      // No organisation has a public page, unless a test queues one.
      case "GET /organisations/{account}":
      case "GET /organisations/{account}/page":
        return answer(404, problem(404, "not_found").body);
      // No report and no statement, in the shape from before those of stories.
      case "GET /moderation/reports":
        return answer(200, { reports: [], comment_reports: [], next_cursor: null });
      case "POST /moderation/reports":
        return answer(201, { report_id: "3".repeat(32), received_at: now });
      case "GET /moderation/statements":
        return answer(200, { statements: [], comment_statements: [], next_cursor: null });
      case "GET /profiles/by-account": {
        const pass = new Headers(init.headers).get("Whitespace-Reading-Pass");
        const asked = searchParams.getAll("account");
        const shut = asked.filter((id) => profiles.has(id) && closed.has(id) && pass !== "pass");
        const open = asked.filter((id) => !shut.includes(id));
        const shown = open.flatMap((id) => profiles.get(id) ?? []);
        return answer(200, {
          profiles: shown.map(publicView),
          not_found: open.filter((id) => !profiles.has(id)),
          sign_in_required: shut,
        });
      }
      case "GET /profiles/by-account/{account}": {
        const profile = profiles.get(named);
        const pass = new Headers(init.headers).get("Whitespace-Reading-Pass");
        if (closed.has(named) && pass !== "pass")
          return json(401, problem(401, "sign_in_required").body);
        return profile === undefined
          ? answer(404, problem(404, "profile_not_found").body)
          : answer(200, publicView(profile));
      }
    }
    if (method === "GET" && pathname === "/profiles/search") {
      const q = searchParams.get("q") ?? "";
      if (q.length < 2) return answer(400, problem(400, "query_too_short").body);
      const matches = [...profiles.values()]
        .filter((p) => !deleted.has(p.account))
        .filter(
          (p) =>
            p.handle.startsWith(q.toLowerCase()) ||
            p.display_name.toLowerCase().includes(q.toLowerCase()),
        )
        .map(publicView);
      const sort = searchParams.get("sort") ?? "newest";
      if (sort === "handle")
        matches.sort((a, b) => (a.handle < b.handle ? -1 : a.handle > b.handle ? 1 : 0));
      return answer(200, { profiles: matches, next_cursor: null });
    }
    if (method === "GET" && pathname.startsWith("/directory/providers/")) {
      const entry = providers.get(pathname.slice("/directory/providers/".length));
      return entry === undefined
        ? answer(404, problem(404, "unknown_provider").body)
        : answer(200, { entry });
    }
    if (method === "GET" && pathname.startsWith("/profiles/") && pathname !== "/profiles/me") {
      const handle = pathname.slice("/profiles/".length);
      const profile = [...profiles.values()].find((p) => p.handle === handle);
      return profile === undefined
        ? answer(404, problem(404, "profile_not_found").body)
        : answer(200, publicView(profile));
    }

    // Every other route is signed.
    if (method === "GET" && pathname.startsWith("/media/pictures/")) {
      return answer(404, problem(404, "not_found").body);
    }
    if (signer === null) return json(401, problem(401, "missing_signature").body);
    if (revoked.has(signer.key) || deleted.has(signer.account)) {
      return json(401, problem(401, "wrong_signer").body);
    }
    const keys = signedKeys.get(signer.account) ?? new Set<string>();
    keys.add(signer.key);
    signedKeys.set(signer.account, keys);

    switch (route) {
      case "GET /identity/reading-pass":
        return answer(200, { pass: "pass", renew_in: 3300 });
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
          removed_fields: [],
          next_handle_change_at: null,
        };
        profiles.set(signer.account, profile);
        return json(before === undefined ? 201 : 200, profile);
      }
      case "GET /social/me":
        return answer(200, { follower_count: 3, following_count: 1, following_limit: 5000 });
      // Nobody follows or blocks anybody here.
      case "GET /social/following/{account}":
        return answer(200, { following: false });
      case "GET /social/blocks/{account}":
        return answer(200, { blocked: false });
      case "GET /social/followers":
      case "GET /social/following":
      case "GET /social/blocks":
        return answer(200, { accounts: [], next_cursor: null });
      case "GET /posts/feed":
        return answer(200, pages.get("feed") ?? EMPTY_PAGE);
      case "GET /posts/own":
        return answer(200, pages.get(signer?.account ?? "") ?? EMPTY_PAGE);
      // Nobody likes anything here, and no post has likers.
      case "GET /social/post-likes":
        return answer(200, {
          likes: (searchParams.get("post_ids") ?? "")
            .split(",")
            .map((post_id) => ({ post_id, liked: false })),
        });
      case "GET /social/story-likes":
        return answer(200, { story_ids: [], next_cursor: null });
      case "PUT /social/story-likes/{post_id}":
        return answer(200, { story_id: named, liked: true });
      case "DELETE /social/story-likes/{post_id}":
        return next === undefined ? new Response(null, { status: 204 }) : answer(0, null);
      case "GET /social/story-likes/{post_id}/likers":
        return answer(200, { story_id: named, total: 0, accounts: [], next_cursor: null });
      case "PUT /social/post-likes/{post_id}":
        return answer(200, { post_id: pathname.split("/")[3], liked: true });
      case "DELETE /social/post-likes/{post_id}":
        return next === undefined ? new Response(null, { status: 204 }) : answer(0, null);
      case "POST /posts/views":
      case "POST /stories/views":
        return answer(204, null);
      case "GET /posts/views":
      case "GET /stories/views":
        return answer(200, { counts: [] });
      case "GET /social/post-likes/{post_id}/likers":
        return answer(200, {
          post_id: pathname.split("/")[3],
          total: 0,
          accounts: [],
          next_cursor: null,
        });
      case "POST /identity/accounts/{account}/deletion":
        if (next !== undefined) return answer(0, null);
        deleted.set(named, now);
        return json(202, { account: named, deleted_at: now, complete: false });
      case "POST /identity/accounts/{account}/export":
        if (next !== undefined) return answer(0, null);
        return new Response(sealed.slice(), {
          status: 200,
          headers: { "Content-Type": "application/vnd.whitespace.sealed-export" },
        });
      case "GET /notifications/push":
        return answer(200, { kinds: [], application_server_key: "key", news: { when: "off" } });
      case "GET /identity/accounts/{account}/keys":
        return answer(200, {
          devices: [
            // Another device of the account, signed in earlier and new.
            { key_id: "0".repeat(64), recorded_at: now - 1, new_until: now, revoked_at: null },
            {
              key_id: signer.key,
              recorded_at: now,
              new_until: newUntil,
              revocation_due_at: pausedUntil,
              revoked_at: null,
            },
          ],
          next_cursor: null,
          changed_terms: [],
          email_mark: null,
        });
      case "GET /identity/accounts/{account}/recovery":
        return takeover === null
          ? answer(404, problem(404, "recovery_over").body)
          : answer(200, takeover);
      // No key of an organisation is shared with a device.
      case "GET /identity/key-shares":
        return answer(200, { shares: [] });
      case "GET /identity/openers": {
        const list = openers.get(signer.account) ?? null;
        return answer(200, { openers: list, notes: [], requests: [] });
      }
      case "PUT /identity/openers": {
        if (next !== undefined) return answer(0, null);
        const sent: { openers: string } = JSON.parse(body);
        openers.set(signer.account, sent.openers);
        return new Response(null, { status: 204 });
      }
      case "PUT /identity/receiving-key":
        return new Response(null, { status: 204 });
      case "GET /costs/usage":
        return answer(200, { days: [], next_before: null });
    }
    if (next !== undefined) return answer(0, null);
    throw new Error(`the fake hub has no route ${route}`);
  };
  const signedKeys = new Map<string, Set<string>>();
  /** The list of openers that the hub has of each account. */
  const openers = new Map<string, string>();
  let newUntil: number | null = null;
  let pausedUntil: number | null = null;
  let takeover: { started_at: number; opens_at: number; ends_at: number } | null = null;

  return {
    fetch,
    requests,
    bodies,
    profiles,
    closed,
    pages,
    rootKeys,
    rootKeyChanges,
    providers,
    created,
    invitations,
    deleted,
    openers,
    /** Lists the device that asks as new until `at`. */
    countAsNewUntil(at: number) {
      newUntil = at;
    },
    /** Somebody asks by mail for each account here, or nobody does. */
    askForAccount(request: typeof takeover) {
      takeover = request;
    },
    /** The device that signs is paused, and signed out for good at `until`; `null` lifts it. */
    pause: (until: number | null) => {
      pausedUntil = until;
    },
    /** Sets what the export route answers. */
    answerExportsWith(bytes: Uint8Array) {
      sealed = bytes;
    },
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

function publicView(profile: Profile) {
  const { account, handle, display_name, bio, created_at } = profile;
  return { account, handle, display_name, bio, created_at };
}
