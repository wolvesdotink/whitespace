// A hub and its hosted provider played by one fake `fetch`, for the unit
// tests of publishing and downloading. It keeps what a real pair keeps
// (grants, stored objects, manifests, posts) and answers as the API
// description and the storage HTTP binding say. A test changes one answer
// with `once`, or cuts the answer of a request after the fake applied it
// with `lose`, as a dropped connection does.

import type { FetchFunction } from "@whitespace/api-client";
import { toBase64Url } from "../src/index.ts";

export const hubUrl = "https://hub.test";
export const providerUrl = "https://provider.test/storage";
export const providerId = "9e".repeat(32);

const OFFSET = "Whitespace-Upload-Offset";

export interface Request {
  readonly method: string;
  /** The URL without the origin of the hub or the provider. */
  readonly url: string;
  readonly init: RequestInit;
  readonly body: Uint8Array | null;
}

/** An answer to give instead of the fake's own. */
type Answer = (request: Request) => Response | Promise<Response>;

export function problem(
  status: number,
  code: string,
  extra: object = {},
  headers: Record<string, string> = {},
): Response {
  return new Response(JSON.stringify({ type: "about:blank", title: "x", status, code, ...extra }), {
    status,
    headers: { "Content-Type": "application/problem+json", ...headers },
  });
}

function json(status: number, body: unknown): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json" },
  });
}

async function bodyOf(init: RequestInit): Promise<Uint8Array | null> {
  const body = init.body;
  if (body === undefined || body === null) return null;
  if (body instanceof Uint8Array) return new Uint8Array(body);
  if (typeof body === "string") return new TextEncoder().encode(body);
  if (body instanceof Blob) return new Uint8Array(await body.arrayBuffer());
  throw new TypeError("a body the fake does not read");
}

export class World {
  /** Every request, in order. */
  readonly requests: Request[] = [];
  /** The objects the provider holds, by content id. */
  readonly objects = new Map<string, Uint8Array>();
  /** Manifest envelopes (base64url) the hub accepted, by id. */
  readonly manifests = new Map<string, string>();
  /** Posts the hub published, by id. */
  readonly posts = new Map<string, string>();
  /** What each draft of a part came with, in order. */
  readonly drafts: { readonly url: string; readonly body: unknown }[] = [];
  /** The pages each post came with. Anybody reads one that came without. */
  readonly pages = new Map<string, unknown>();
  /** Whose comments each post takes that came with a limit. */
  readonly limits = new Map<string, unknown>();
  readonly topics = new Map<string, unknown>();
  /** Manifests deleted, in order. A deleted id is never accepted again. */
  readonly deleted: string[] = [];
  /**
   * Whether the provider is the account's own storage node. A video or a sound
   * then goes to the hub, under `/storage`, which sends it on.
   */
  ownNode = false;
  /** Whether the provider takes uploads in parts, as a hub that knows them says. */
  parts = false;
  /** The unfinished uploads in parts, by their grant. */
  readonly unfinished = new Map<string, Uint8Array>();
  /** For each part to come, after how many of its bytes the line breaks, or null. */
  readonly cuts: (number | null)[] = [];
  /**
   * Manifests a published post names. The fake reads no envelope, so a
   * post counts as naming every manifest the hub held when it took it: a
   * test world holds the manifests of one draft.
   */
  readonly inUse = new Set<string>();
  /** The hub's clock, for grant expiry and the `Date` of its own answers. */
  now: number;
  #grants = 0;
  #once: { match: string; answer: Answer }[] = [];
  #lose: string[] = [];

  constructor(now: number) {
    this.now = now;
  }

  /** The next request whose `METHOD url` starts with `match` gets `answer`. */
  once(match: string, answer: Answer): void {
    this.#once.push({ match, answer });
  }

  /** The next request whose `METHOD url` starts with `match` is applied, then its answer is lost. */
  lose(match: string): void {
    this.#lose.push(match);
  }

  /** The requests whose `METHOD url` starts with `match`. */
  sent(match: string): Request[] {
    return this.requests.filter((r) => `${r.method} ${r.url}`.startsWith(match));
  }

  readonly fetch: FetchFunction = async (input, init) => {
    const full = String(input);
    const url = full.startsWith(providerUrl)
      ? `provider:${full.slice(providerUrl.length)}`
      : full.slice(hubUrl.length);
    const method = init.method ?? "GET";
    const request = { method, url, init, body: await bodyOf(init) };
    this.requests.push(request);
    if (init.signal?.aborted === true) throw new DOMException("aborted", "AbortError");
    const key = `${method} ${url}`;
    const special = this.#once.findIndex((o) => key.startsWith(o.match));
    const [given] = special >= 0 ? this.#once.splice(special, 1) : [];
    if (given !== undefined) return given.answer(request);
    const response = this.answer(request);
    // The hub's own answers carry its time, as a real hub's do; one a test
    // gives with `once` carries what the test gives it.
    if (!url.startsWith("provider:")) {
      response.headers.set("Date", new Date(this.now * 1000).toUTCString());
    }
    const lost = this.#lose.findIndex((match) => key.startsWith(match));
    if (lost >= 0) {
      this.#lose.splice(lost, 1);
      throw new TypeError("the connection broke");
    }
    return response;
  };

  /** A part of `size` bytes in all, by section 5.8 of the binding. */
  #part(grant: string, id: string, size: number, offset: number, part: Uint8Array): Response {
    const before = this.unfinished.get(grant) ?? new Uint8Array();
    if (offset !== before.length) {
      return problem(409, "offset_mismatch", {}, { [OFFSET]: String(before.length) });
    }
    const cut = this.cuts.shift() ?? null;
    const arrived = part.subarray(0, cut ?? part.length);
    const bytes = new Uint8Array(before.length + arrived.length);
    bytes.set(before);
    bytes.set(arrived, before.length);
    if (bytes.length === size) {
      this.unfinished.delete(grant);
      this.objects.set(id, bytes);
      return new Response(null, { status: 204 });
    }
    this.unfinished.set(grant, bytes);
    if (cut !== null) throw new TypeError("the connection broke");
    return new Response(null, { status: 202, headers: { [OFFSET]: String(bytes.length) } });
  }

  answer(request: Request): Response {
    const { method, init } = request;
    // Whom a media request acts for changes no answer here.
    const url = request.url
      .replace(/^(\/media\/.*)\?organisation=[0-9a-f]{32}$/, "$1")
      .replace(/^\/storage\//, "provider:/");
    if (method === "POST" && url === "/media/grants") {
      const body = JSON.parse(new TextDecoder().decode(request.body ?? new Uint8Array())) as {
        content_id: string;
        media_type: number;
        size: number;
      };
      const relayed = this.ownNode && [16, 20].includes(body.media_type);
      // A real hub limits grants per account: a loop ends here, not in a hung test.
      if (this.#grants >= 50) return problem(429, "rate_limited");
      this.#grants += 1;
      return json(200, {
        // The fake provider reads the content id and the size from its grants.
        grant: toBase64Url(
          new TextEncoder().encode(`grant-${this.#grants}-${body.content_id}-${body.size}`),
        ),
        grant_id: this.#grants.toString(16).padStart(32, "0"),
        provider_id: relayed ? "cd".repeat(32) : providerId,
        location_id: providerId,
        base_url: relayed ? `${hubUrl}/storage` : providerUrl,
        own_node: this.ownNode && !relayed,
        parts: this.parts,
        expires_at: this.now + 900,
      });
    }
    if (method === "POST" && url === "provider:/v1/uploads") {
      const grant = new Headers(init.headers).get("Whitespace-Grant") ?? "";
      const text = new TextDecoder().decode(
        Uint8Array.from(atob(grant.replace(/-/g, "+").replace(/_/g, "/")), (c) => c.charCodeAt(0)),
      );
      const [, , id = "", size] = text.split("-");
      const body = request.body ?? new Uint8Array();
      const offset = new Headers(init.headers).get(OFFSET);
      if (offset !== null) return this.#part(grant, id, Number(size), Number(offset), body);
      this.objects.set(id, body);
      return new Response(null, { status: 204 });
    }
    if (method === "HEAD" && url === "provider:/v1/uploads") {
      const grant = new Headers(init.headers).get("Whitespace-Grant") ?? "";
      const reached = this.unfinished.get(grant)?.length ?? 0;
      return new Response(null, { status: 204, headers: { [OFFSET]: String(reached) } });
    }
    if (method === "DELETE" && url === "provider:/v1/uploads") {
      this.unfinished.delete(new Headers(init.headers).get("Whitespace-Grant") ?? "");
      return new Response(null, { status: 204 });
    }
    const object = url.match(/^provider:\/v1\/objects\/([0-9a-f]{66})$/);
    if (object !== null) {
      const held = this.objects.get(object[1] ?? "");
      if (held === undefined) return problem(404, "not_found");
      return new Response(method === "HEAD" ? null : new Uint8Array(held), { status: 200 });
    }
    const scan = url.match(/^\/media\/scans\/(?:16|20)\/([0-9a-f]{66})$/);
    if (method === "DELETE" && scan !== null) {
      this.objects.delete(scan[1] ?? "");
      return new Response(null, { status: 204 });
    }
    const manifest = url.match(/^\/media\/manifests\/([0-9a-f]{66})$/);
    if (manifest !== null) {
      const id = manifest[1] ?? "";
      if (method === "DELETE") {
        if (this.inUse.has(id)) return problem(409, "manifest_in_use");
        if (!this.manifests.delete(id)) return problem(404, "manifest_not_found");
        this.deleted.push(id);
        return new Response(null, { status: 204 });
      }
      const envelope = (
        JSON.parse(new TextDecoder().decode(request.body ?? new Uint8Array())) as {
          manifest: string;
        }
      ).manifest;
      if (this.deleted.includes(id)) return problem(409, "manifest_deleted");
      const known = this.manifests.has(id);
      this.manifests.set(id, envelope);
      return json(known ? 200 : 201, { manifest_id: id, received_at: this.now, expires_at: null });
    }
    const post = url.match(/^\/posts\/([0-9a-f]{66})$/);
    if (post !== null && method === "GET") {
      const id = post[1] ?? "";
      if (!this.posts.has(id) || this.pages.has(id)) return problem(404, "post_not_found");
      return json(200, { post_id: id, post: "", publication: "", manifest: null });
    }
    if (post !== null && method === "PUT") {
      const id = post[1] ?? "";
      const known = this.posts.has(id);
      this.posts.set(id, id);
      const { pages, comments, topic } = JSON.parse(
        new TextDecoder().decode(request.body ?? new Uint8Array()),
      ) as { pages?: unknown; comments?: unknown; topic?: unknown };
      if (pages !== undefined && !known) this.pages.set(id, pages);
      if (comments !== undefined && !known) this.limits.set(id, comments);
      if (topic !== undefined && !known) this.topics.set(id, topic);
      for (const manifest of this.manifests.keys()) this.inUse.add(manifest);
      return json(known ? 200 : 201, {
        post_id: id,
        publication: toBase64Url(new Uint8Array([1, 2, 3])),
      });
    }
    // The own list, whose first page holds none of them.
    if (method === "PUT" && url.includes("/drafts/")) {
      const body: unknown = JSON.parse(new TextDecoder().decode(request.body ?? new Uint8Array()));
      this.drafts.push({ url, body });
      for (const id of this.manifests.keys()) this.inUse.add(id);
      return json(200, { version: this.drafts.length });
    }
    if (method === "POST" && url.startsWith("/collaborations/requests/")) {
      const body: unknown = JSON.parse(new TextDecoder().decode(request.body ?? new Uint8Array()));
      this.drafts.push({ url, body });
      for (const id of this.manifests.keys()) this.inUse.add(id);
      return json(201, { holds: 1, parts: [] });
    }
    if (method === "GET" && url.startsWith("/posts/own?")) {
      const first = !url.includes("cursor=");
      const posts = first ? [] : [...this.posts.keys()].map((post_id) => ({ post_id }));
      return json(200, { posts, next_cursor: first ? "older" : null });
    }
    return problem(404, "not_found");
  }
}
