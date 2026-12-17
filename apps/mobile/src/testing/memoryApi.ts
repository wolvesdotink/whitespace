// An account API in memory for screen and store tests: a small world of
// accounts, profiles, posts and follows that the API reads and changes,
// with a record of every request it got, as the hub would see it. A test
// can queue answers for the next calls of a method, such as a lost answer
// or a refusal. Posts here are already "verified": the flow test against the
// real hub covers signing and verification.

import type { ProviderAddresses } from "@whitespace/crypto";
import type { ImageRead, PostImage } from "../images/read";
import { type ExportSummary, exportFileName } from "../session/accountExport";
import {
  type AccountApi,
  constructText,
  isPostId,
  type Outcome,
  type OwnProfile,
  type Post,
  type PublicProfile,
  type VerifiedPost,
} from "../session/controller";
import type { Problem } from "../session/problems";

export const OWN = "a".repeat(32);

type Method = Exclude<keyof AccountApi, "account">;

/**
 * What a queued call answers: an outcome, a promise the test settles
 * itself, or, for `publish`, `STORED_THEN_LOST`: the hub stores the post and
 * the answer is lost on the way back.
 */
type Queued = Outcome<unknown> | Promise<Outcome<unknown>> | typeof STORED_THEN_LOST;

/** For `queue("publish", …)`: the hub stores the post, and its answer never arrives. */
export const STORED_THEN_LOST = Symbol("stored then lost");

export type World = {
  profiles: Map<string, PublicProfile>;
  /** Each account's posts, newest first. */
  posts: Map<string, Post[]>;
  /** Accounts the own account follows, newest first. */
  following: string[];
  /** Accounts that follow the own account, newest first. */
  followers: string[];
  deleted: Set<string>;
  /**
   * What a download of an image answers, by content id: a read, or a
   * function of the download's signal. Without an entry the image arrives
   * at the size its hints state.
   */
  images: Map<string, ImageRead | ((signal: AbortSignal) => Promise<ImageRead>)>;
  /**
   * The accounts that like each post, newest like first, by post id. The
   * own account's likes are here too. A deleted account stays until its
   * erasure, as on the hub: the author's total counts it, its list does not.
   */
  likes: Map<string, string[]>;
};

export function profileOf(
  account: string,
  handle: string,
  display_name: string,
  bio: string | null = null,
): PublicProfile {
  return { account, handle, display_name, bio, created_at: 1_800_000_000 };
}

export function textPost(id: string, author: string, text: string, publishedAt: number): Post {
  return { id, kind: "text", author, parts: [{ kind: "text", text }], language: "en", publishedAt };
}

/** The directory lookup of every `photo`: the memory API's `readImage` does not ask it. */
const NOWHERE: ProviderAddresses = async () => [];

/**
 * An image of a verified post, with hints of its size. `original` names it;
 * two images with one content id are one image to the store.
 */
export function photo(original: string, ratio = 4 / 5, altText = "A photo."): PostImage {
  const height = 1000;
  return {
    original,
    size: 4096,
    mediaType: "image/jpeg",
    locations: ["b".repeat(64)],
    ratio,
    altText,
    hints: {
      width: Math.round(height * ratio),
      height,
      blurhash: "LEHV6nWB2yk8pyo0adR*.7kCMdnj",
      dominantColour: "#6b7a5e",
      luminance: 420,
    },
    addresses: NOWHERE,
  };
}

/** A post with text and images in this order. */
export function imagePost(
  id: string,
  author: string,
  parts: readonly (string | PostImage)[],
  publishedAt: number,
): Post {
  return {
    id,
    kind: "text",
    author,
    parts: parts.map((part) =>
      typeof part === "string" ? { kind: "text", text: part } : { kind: "image", image: part },
    ),
    language: "en",
    publishedAt,
  };
}

/**
 * The API over a world. `pageSize` is how many items each page holds, so a
 * test can walk pages with few items.
 */
export function memoryApi(world: Partial<World> = {}, { pageSize = 20 } = {}) {
  const state: World = {
    profiles: world.profiles ?? new Map(),
    posts: world.posts ?? new Map(),
    following: world.following ?? [],
    followers: world.followers ?? [],
    deleted: world.deleted ?? new Set(),
    images: world.images ?? new Map(),
    likes: world.likes ?? new Map(),
  };
  /** The addresses of decoded images the app released, in order. */
  const released: string[] = [];
  /** Every request, as `METHOD /path`, in order. */
  const requests: string[] = [];
  /** The post ids of every publication the hub received, retries included. */
  const publications: string[] = [];
  const queue: Partial<Record<Method, Queued[]>> = {};
  let signed = 0;

  /** Post ids the account deleted: the hub never publishes them again. */
  const deletedPosts = new Set<string>();

  const queued = <T>(method: Method): Promise<Outcome<T>> | undefined => {
    const next = queue[method]?.shift();
    if (next === STORED_THEN_LOST) throw new Error(`${method} cannot lose a stored answer`);
    return next === undefined ? undefined : (Promise.resolve(next) as Promise<Outcome<T>>);
  };

  const page = <T>(items: readonly T[], cursor: string | null) => {
    const start = cursor === null ? 0 : Number(cursor);
    const end = start + pageSize;
    return {
      items: items.slice(start, end),
      nextCursor: end < items.length ? String(end) : null,
    };
  };

  /** The account that published the post, if the hub publishes it. */
  const authorOfPost = (postId: string) => {
    if (deletedPosts.has(postId)) return undefined;
    for (const [account, posts] of state.posts) {
      if (state.deleted.has(account)) continue;
      if (posts.some((post) => post.id === postId)) return account;
    }
    return undefined;
  };

  const feed = () =>
    state.following
      .flatMap((account) => state.posts.get(account) ?? [])
      .sort((a, b) => publishedOf(b) - publishedOf(a));

  const api: AccountApi = {
    account: OWN,
    readProfile: async () =>
      (await queued<OwnProfile | null>("readProfile")) ?? { ok: true, value: null },
    saveProfile: async () => ({ ok: false, problem: { kind: "unexpected" } }),
    readOwnNumbers: async () => ({
      ok: true,
      value: {
        follower_count: state.followers.length,
        following_count: state.following.length,
        following_limit: 5000,
      },
    }),
    readPosts: async (cursor) => {
      requests.push(`GET /posts/by-account/${OWN}`);
      const answer = queued<{ posts: Post[]; nextCursor: string | null }>("readPosts");
      if (answer !== undefined) return answer;
      const { items, nextCursor } = page(state.posts.get(OWN) ?? [], cursor);
      return { ok: true, value: { posts: items, nextCursor } };
    },
    readOwnPost: async (postId) => {
      requests.push(`GET /posts/${postId}`);
      const answer = queued<VerifiedPost | null>("readOwnPost");
      if (answer !== undefined) return answer;
      const found = (state.posts.get(OWN) ?? []).find((post) => post.id === postId);
      if (found?.kind === "unverified") return { ok: false, problem: { kind: "unexpected" } };
      return { ok: true, value: found ?? null };
    },
    readPostsOf: async (account, cursor) => {
      requests.push(`GET /posts/by-account/${account}`);
      const answer = queued<{ posts: Post[]; nextCursor: string | null }>("readPostsOf");
      if (answer !== undefined) return answer;
      const { items, nextCursor } = page(state.posts.get(account) ?? [], cursor);
      return { ok: true, value: { posts: items, nextCursor } };
    },
    readFeed: async (cursor) => {
      requests.push(`GET /posts/feed${cursor === null ? "" : `?cursor=${cursor}`}`);
      const answer = queued<{ posts: Post[]; nextCursor: string | null }>("readFeed");
      if (answer !== undefined) return answer;
      const { items, nextCursor } = page(feed(), cursor);
      return { ok: true, value: { posts: items, nextCursor } };
    },
    readProfileByHandle: async (handle) => {
      requests.push(`GET /profiles/${handle}`);
      const answer = queued<PublicProfile | null>("readProfileByHandle");
      if (answer !== undefined) return answer;
      const found = [...state.profiles.values()].find((profile) => profile.handle === handle);
      return { ok: true, value: found ?? null };
    },
    readProfileOf: async (account) => {
      requests.push(`GET /profiles/by-account/${account}`);
      const answer = queued<PublicProfile | null>("readProfileOf");
      if (answer !== undefined) return answer;
      return { ok: true, value: state.profiles.get(account) ?? null };
    },
    readDeleted: async (account) => {
      requests.push(`GET /identity/accounts/${account}/deletion`);
      return { ok: true, value: state.deleted.has(account) };
    },
    readFollow: async (account) => {
      requests.push(`GET /social/following/${account}`);
      const answer = queued<boolean>("readFollow");
      if (answer !== undefined) return answer;
      return { ok: true, value: state.following.includes(account) };
    },
    setFollow: async (account, on) => {
      requests.push(`${on ? "PUT" : "DELETE"} /social/following/${account}`);
      const answer = queued<null>("setFollow");
      if (answer !== undefined) return answer;
      if (on && state.deleted.has(account)) {
        return { ok: false, problem: { kind: "account_deleted" } };
      }
      state.following = state.following.filter((other) => other !== account);
      if (on) state.following.unshift(account);
      return { ok: true, value: null };
    },
    readPeople: async (list, cursor) => {
      requests.push(`GET /social/${list}`);
      const answer = queued<{ accounts: string[]; nextCursor: string | null }>("readPeople");
      if (answer !== undefined) return answer;
      const { items, nextCursor } = page(
        list === "followers" ? state.followers : state.following,
        cursor,
      );
      return { ok: true, value: { accounts: items, nextCursor } };
    },
    removeFollower: async (account) => {
      requests.push(`DELETE /social/followers/${account}`);
      const answer = queued<null>("removeFollower");
      if (answer !== undefined) return answer;
      state.followers = state.followers.filter((other) => other !== account);
      return { ok: true, value: null };
    },
    readLikes: async (postIds) => {
      requests.push(`GET /social/post-likes?post_ids=${postIds.join(",")}`);
      const answer = queued<ReadonlyMap<string, boolean>>("readLikes");
      if (answer !== undefined) return answer;
      return {
        ok: true,
        value: new Map(
          postIds.map((id) => [
            id,
            authorOfPost(id) !== undefined && (state.likes.get(id) ?? []).includes(OWN),
          ]),
        ),
      };
    },
    setLike: async (postId, on) => {
      requests.push(`${on ? "PUT" : "DELETE"} /social/post-likes/${postId}`);
      const answer = queued<null>("setLike");
      if (answer !== undefined) return answer;
      const others = (state.likes.get(postId) ?? []).filter((account) => account !== OWN);
      if (!on) {
        state.likes.set(postId, others);
        return { ok: true, value: null };
      }
      if (authorOfPost(postId) === undefined) return refused({ kind: "post_gone" });
      // A like given again keeps its place, as the hub's does.
      const before = state.likes.get(postId) ?? [];
      if (!before.includes(OWN)) state.likes.set(postId, [OWN, ...others]);
      return { ok: true, value: null };
    },
    readLikers: async (postId, cursor) => {
      // As the session's API: an id of another form is no post, unasked.
      if (!isPostId(postId)) return { ok: true, value: null };
      requests.push(`GET /social/post-likes/${postId}/likers`);
      const answer = queued<{ total: number; accounts: string[]; nextCursor: string | null }>(
        "readLikers",
      );
      if (answer !== undefined) return answer;
      if (authorOfPost(postId) !== OWN) return { ok: true, value: null };
      const all = state.likes.get(postId) ?? [];
      const { items, nextCursor } = page(
        all.filter((account) => !state.deleted.has(account)),
        cursor,
      );
      return { ok: true, value: { total: all.length, accounts: items, nextCursor } };
    },
    signText: (text, language) => {
      const answer = queue.signText?.shift();
      if (answer !== undefined && answer !== STORED_THEN_LOST && !(answer instanceof Promise)) {
        return answer as Outcome<{ postId: string; body: { post: string } }>;
      }
      signed += 1;
      const constructed = constructText(text);
      return {
        ok: true,
        value: {
          postId: `post-${signed}`,
          body: { post: JSON.stringify({ text: constructed, language }) },
        },
      };
    },
    publish: async (post) => {
      requests.push(`PUT /posts/${post.postId}`);
      publications.push(post.postId);
      const lost = queue.publish?.[0] === STORED_THEN_LOST;
      if (lost) queue.publish?.shift();
      else {
        const answer = queued<null>("publish");
        if (answer !== undefined) return answer;
      }
      // As the hub: a deleted id is never published again, and the same
      // signed post sent again is answered with the first record.
      if (deletedPosts.has(post.postId)) return refused({ kind: "post_deleted" });
      const own = state.posts.get(OWN) ?? [];
      if (!own.some((existing) => existing.id === post.postId)) {
        const { text } = JSON.parse(post.body.post) as { text: string };
        const newest = Math.max(1_800_000_000, ...own.map(publishedOf)) + 60;
        state.posts.set(OWN, [textPost(post.postId, OWN, text, newest), ...own]);
      }
      return lost ? refused({ kind: "unreachable" }) : { ok: true, value: null };
    },
    deletePost: async (postId) => {
      requests.push(`DELETE /posts/${postId}`);
      const answer = queued<null>("deletePost");
      if (answer !== undefined) return answer;
      deletedPosts.add(postId);
      state.posts.set(
        OWN,
        (state.posts.get(OWN) ?? []).filter((post) => post.id !== postId),
      );
      return { ok: true, value: null };
    },
    exportAccount: async () => {
      requests.push(`POST /identity/accounts/${OWN}/export`);
      const answer = queued<ExportSummary>("exportAccount");
      if (answer !== undefined) return answer;
      const exportedAt = 1_800_000_000;
      return {
        ok: true,
        value: { name: exportFileName(OWN, exportedAt), records: 7, exportedAt },
      };
    },
    readImage: async (image, signal) => {
      requests.push(`GET /v1/objects/${image.original}`);
      const answer = state.images.get(image.original);
      if (typeof answer === "function") return answer(signal);
      if (answer !== undefined) return answer;
      const uri = `memory:${image.original}`;
      return {
        kind: "shown",
        image: {
          uri,
          width: image.hints?.width ?? 1,
          height: image.hints?.height ?? 1,
          bytes: image.size,
          release: () => released.push(uri),
        },
        hintsFit: image.hints !== null,
      };
    },
  };

  return {
    api,
    world: state,
    requests,
    publications,
    released,
    /** Answers the next calls of `method` with these outcomes, in order. */
    queue(method: Method, ...answers: Queued[]) {
      queue[method] = [...(queue[method] ?? []), ...answers];
    },
    /** How many requests matched `prefix`. */
    count(prefix: string) {
      return requests.filter((request) => request.startsWith(prefix)).length;
    },
  };
}

function publishedOf(post: Post): number {
  return post.kind === "text" ? post.publishedAt : 0;
}

/** A refusal, for `queue`. */
export function refused(problem: Problem): Outcome<never> {
  return { ok: false, problem };
}

/** A promise the test resolves later, for an answer that has not come yet. */
export function deferred<T>() {
  let resolve: (value: T) => void = () => {};
  const promise = new Promise<T>((settle) => {
    resolve = settle;
  });
  return { promise, resolve };
}
