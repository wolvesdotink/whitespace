// Network conditions between the page and the hub.

import { randomBytes } from "node:crypto";
import type { Page, Route } from "@playwright/test";
import { type ApiClient, type components, createApiClient } from "@whitespace/api-client";
import {
  loadSession,
  MemorySecretStore,
  StaffClient,
  type StaffKey,
  type StaffSigner,
  type WhitespaceCrypto,
} from "@whitespace/crypto";
import { type Author, authorOf } from "@whitespace/crypto/test-author";
import { hubRoutes } from "../../hubProxy";
import type { Stack } from "../harness/stack";

const routes = hubRoutes();

/** Whether `url` is a request to the hub, by the same rules the server forwards by. */
export function isHubRequest(url: URL): boolean {
  return routes.test(`${url.pathname}${url.search}`);
}

/**
 * Makes the hub unreachable for `page`: every hub request fails as a refused
 * connection, as when the hub is down. Returns a function that brings it back.
 */
export async function hubDown(page: Page): Promise<() => Promise<void>> {
  const handler = (route: Route) => route.abort("connectionrefused");
  await page.route(isHubRequest, handler);
  return () => page.unroute(isHubRequest, handler);
}

export interface HeldCore {
  /** Whether the page has asked for the core. */
  requested(): boolean;
  /** Lets the core through. */
  release(): void;
}

/** Holds back the module of the client core until `release`, as on a very slow connection. */
export async function holdCore(page: Page, coreFile: string): Promise<HeldCore> {
  let asked = false;
  let release = () => {};
  const arrived = new Promise<void>((resolve) => {
    release = resolve;
  });
  await page.route(
    (url) => url.pathname === coreFile,
    async (route) => {
      asked = true;
      await arrived;
      await route.continue();
    },
  );
  return { requested: () => asked, release };
}

/**
 * The account id the hub gives `handle`, read straight from the hub, not
 * through a page: `GET /profiles/{handle}` needs no signature.
 */
export async function hubAccountOf(hubUrl: string, handle: string): Promise<string> {
  const answer = await fetch(new URL(`/profiles/${handle}`, hubUrl));
  if (!answer.ok)
    throw new Error(`The hub answered ${answer.status} for the profile of @${handle}`);
  const body: unknown = await answer.json();
  if (typeof body !== "object" || body === null || !("account" in body)) {
    throw new Error(`The hub's profile of @${handle} has no account`);
  }
  return String(body.account);
}

/**
 * The ids of the posts the hub holds for `account` and serves to anyone,
 * newest first: the first page of `GET /posts/by-account/{account}`, which
 * needs no signature.
 */
export async function hubPostIds(hubUrl: string, account: string): Promise<string[]> {
  const answer = await fetch(new URL(`/posts/by-account/${account}?limit=50`, hubUrl));
  if (!answer.ok) throw new Error(`The hub answered ${answer.status} for the posts of ${account}`);
  const body: unknown = await answer.json();
  if (
    typeof body !== "object" ||
    body === null ||
    !("posts" in body) ||
    !Array.isArray(body.posts)
  ) {
    throw new Error(`The hub's page of posts of ${account} has no list`);
  }
  return body.posts.map((post: unknown) =>
    typeof post === "object" && post !== null && "post_id" in post ? String(post.post_id) : "",
  );
}

/** Whether `request` publishes a post: `PUT /posts/{post_id}`. */
function isPublication(url: URL, method: string): boolean {
  return method === "PUT" && /^\/posts\/[0-9a-f]+$/.test(url.pathname) && isHubRequest(url);
}

export interface LostAnswers {
  /** How many publications the page sent since this started. */
  sent(): number;
  /** Lets publications through again. */
  stop(): Promise<void>;
}

/**
 * Loses the hub's answer to every post `page` publishes: with `delivered`,
 * the hub gets the post and stores it, and the page sees the connection
 * break before the answer; without, the post never reaches the hub.
 */
export async function loseAnswers(page: Page, delivered: boolean): Promise<LostAnswers> {
  let sent = 0;
  const handler = async (route: Route) => {
    const request = route.request();
    if (!isPublication(new URL(request.url()), request.method())) {
      await route.fallback();
      return;
    }
    sent += 1;
    if (delivered) {
      const answer = await route.fetch();
      if (!answer.ok()) throw new Error(`The hub refused the post: ${answer.status()}`);
    }
    await route.abort("connectionreset");
  };
  await page.route(isHubRequest, handler);
  return { sent: () => sent, stop: () => page.unroute(isHubRequest, handler) };
}

export interface HeldPublication {
  /** Resolves once the page sent a publication, which stays unanswered. */
  readonly sent: Promise<void>;
  /**
   * Lets publications through again, and ends the held ones the page has not
   * given up on yet: `answer` sends them on to the hub, whose answer reaches
   * the page; `drop` breaks their connection before they reach it.
   */
  release(how: "answer" | "drop"): Promise<void>;
}

/** Holds every post `page` publishes without an answer, as a hub that hangs. */
export async function holdPublications(page: Page): Promise<HeldPublication> {
  const held: Route[] = [];
  let arrived = () => {};
  const sent = new Promise<void>((resolve) => {
    arrived = resolve;
  });
  const handler = async (route: Route) => {
    const request = route.request();
    if (!isPublication(new URL(request.url()), request.method())) {
      await route.fallback();
      return;
    }
    held.push(route);
    arrived();
  };
  await page.route(isHubRequest, handler);
  return {
    sent,
    release: async (how) => {
      await page.unroute(isHubRequest, handler);
      // A request the page aborted is gone already, and Playwright refuses to end it again.
      await Promise.all(
        held.map((route) =>
          (how === "answer" ? route.continue() : route.abort("connectionreset")).catch(() => {}),
        ),
      );
    },
  };
}

/** A request a page sent to the hub, as the hub sees it. */
export interface HubRequest {
  readonly method: string;
  /** The path and the query. */
  readonly path: string;
  /** Whether it carries the device's signature, which names the account. */
  readonly signed: boolean;
}

/** Records every hub request `page` sends from now on. */
export function recordHubRequests(page: Page): HubRequest[] {
  const seen: HubRequest[] = [];
  page.on("request", (request) => {
    const url = new URL(request.url());
    if (!isHubRequest(url)) return;
    seen.push({
      method: request.method(),
      path: `${url.pathname}${url.search}`,
      signed: request.headers()["whitespace-signature"] !== undefined,
    });
  });
  return seen;
}

/**
 * The account this page's app signed in, as an author in the test's
 * process: the test reads the account record the app stored in IndexedDB,
 * so it can sign what the app has no screen for yet, such as a post with
 * images that the app shows as its own.
 */
export async function ownAuthor(
  page: Page,
  crypto: WhitespaceCrypto,
  hub: { readonly hubUrl: string; readonly hubRootKey: string },
): Promise<Author> {
  const record = await page.evaluate(async () => {
    const db = await new Promise<IDBDatabase>((resolve, reject) => {
      const request = indexedDB.open("whitespace");
      request.onsuccess = () => resolve(request.result);
      request.onerror = () => reject(request.error);
    });
    const value = await new Promise<unknown>((resolve, reject) => {
      const request = db.transaction("secrets").objectStore("secrets").get("account");
      request.onsuccess = () => resolve(request.result);
      request.onerror = () => reject(request.error);
    });
    db.close();
    if (value instanceof Uint8Array) return [...value];
    if (value instanceof ArrayBuffer) return [...new Uint8Array(value)];
    return null;
  });
  if (record === null) throw new Error("the app stored no account record");
  const store = new MemorySecretStore();
  await store.set("account", new Uint8Array(record));
  const session = await loadSession(crypto, store, Buffer.from(hub.hubRootKey, "base64url"));
  if (session === null) throw new Error("the app's account record holds no session");
  return authorOf(crypto, hub.hubUrl, session);
}

/** The hub's first owner, who moderates, and how they sign. */
export function ownerOf(stack: Stack, ownerKey: StaffKey) {
  if (stack.firstOwner === undefined) throw new Error("the hub enrolled no first owner");
  const hubRootKey = Buffer.from(stack.hubRootKey, "base64url");
  const signer = ownerKey.staffSigner({ hubRootKey, staffId: stack.firstOwner });
  const owner = new StaffClient({ baseUrl: stack.hubUrl, signer, allowCleartextSigning: true });
  return { owner, signer };
}

/**
 * Decides a complaint as the staff member `signer` signs for, straight at
 * the hub, as the admin app would (moderation protocol section 8.4), and
 * returns the hub's answer.
 */
export async function decideComplaint(
  hubUrl: string,
  signer: StaffSigner,
  complaintId: string,
  decision: components["schemas"]["NewComplaintDecision"],
): Promise<components["schemas"]["ComplaintDecisionView"]> {
  const client = createApiClient({
    baseUrl: hubUrl,
    signer: (input) => signer.sign(input),
    allowCleartextSigning: true,
  });
  const answer = await client.post("/moderation/complaints/{complaint_id}/decision", {
    path: { complaint_id: complaintId },
    body: decision,
  });
  if (!answer.ok) throw new Error(answer.error.message);
  return answer.data;
}

/**
 * Creates an organisation of `words` through `client`, whose account then
 * owns it, and answers its id. Its page is public once the hub runs with
 * `WS_TEST_HUB_PROVES_WEBSITES`.
 */
export async function createOrganisation(
  client: ApiClient,
  words: Required<Omit<components["schemas"]["PageWords"], "links" | "fund" | "goal">> & {
    readonly website: string;
    readonly legal_notice: components["schemas"]["LegalNotice"];
  },
): Promise<string> {
  const { name, description, website, legal_notice } = words;
  const creation_key = randomBytes(16).toString("hex");
  const made = await client.post("/organisations", { body: { name, description, creation_key } });
  if (!made.ok) throw new Error(made.error.message);
  const path = { id: made.data.id };
  const noticed = await client.put("/organisations/{id}/legal-notice", {
    path,
    body: legal_notice,
  });
  if (!noticed.ok) throw new Error(noticed.error.message);
  const named = await client.put("/organisations/{id}/website", { path, body: { website } });
  if (!named.ok) throw new Error(named.error.message);
  return made.data.id;
}
