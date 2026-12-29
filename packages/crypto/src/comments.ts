// Comments over the hub's API (crates/modules/comments/README.md): send a
// signed comment, read one's own, delete one, read a post's published
// comments, and, as the post's author, hide one, show it again and read
// the hidden ones. Every comment this returns passed its checks first; one that
// fails is left out and counted, so a page never fails as a whole.

import type { ApiClient, ApiError, components } from "@whitespace/api-client";
import { claimedAccount, fromBase64, fromHex, toHex } from "./bytes.ts";
import { type SignedComment, unixSeconds, type VerifiedComment, type ViewerState } from "./core.ts";
import { addCertificates, checkWithPins, pinAccounts, readableStandings } from "./directory.ts";

type Schemas = components["schemas"];

/** The structure type of a comment envelope (comments protocol section 6.2). */
const COMMENT_TYPE = 64;

/** Where a comment is in its review, as the hub says. */
export type CommentState = Schemas["CommentState"];
/** Why the reviewer sent a comment back or held it. */
export type CommentReason = Schemas["CommentReason"];

/** Where a comment's appeal stands, as the hub says. */
export type AppealState = Schemas["Appeal"];

/** One of the writer's own comments: what the viewer checked, and the hub's word on its review. */
export interface OwnComment {
  readonly comment: VerifiedComment;
  /** Hub data, unsigned, as are the reason, the receipt time and `replaces`. */
  readonly state: CommentState;
  readonly reason: CommentReason | null;
  readonly receivedAt: number;
  /** The comment this one replaced, hex, if any. */
  readonly replaces: string | null;
  /** Where the writer's appeal stands: `open`, `rejected`, or absent. */
  readonly appeal: AppealState | null;
}

/** A published comment, verified. `publishedAt` and the order are the hub's word, outside every signature. */
export interface PublishedComment {
  readonly comment: VerifiedComment;
  readonly publishedAt: number;
  /** Also the hub's word: only the members of the project it was sent in read it. */
  readonly membersOnly?: true;
}

/** A page of comments: those that passed, in the hub's order, and those that failed. */
/**
 * Whose new comments a post takes, as its author set it. `followers` lets in
 * the author too, and the members of the organisation whose post it is.
 */
export type CommentsFrom = "everyone" | "followers" | "nobody";

export type CommentPage<C> =
  | {
      readonly ok: true;
      readonly comments: readonly C[];
      readonly failed: number;
      /**
       * The comment ids the hub listed for the entries that failed, as it
       * sent them, unchecked. An id can stand here and among `comments`
       * when the hub repeated it.
       */
      readonly failedIds: readonly string[];
      readonly nextCursor: string | null;
      /**
       * The comment the post's author pinned, if it passed. The hub names it on
       * the first page of a post's list, and lists it at its place as well.
       */
      readonly pinned?: C;
      /** Whose new comments the post takes, from the hub's answer: left out for everyone's. */
      readonly commentsFrom?: CommentsFrom;
    }
  | { readonly ok: false; readonly error: ApiError };

export interface PageOptions {
  readonly client: ApiClient;
  readonly cursor?: string;
  readonly limit?: number;
  readonly signal?: AbortSignal;
}

/** The query with which a request acts for an organisation in the place of the caller. */
const actingFor = (organisation: string | undefined) =>
  organisation === undefined ? {} : { query: { organisation } };

/** The `query` and `signal` of a page request. */
function pageRequest(options: PageOptions) {
  return {
    query: {
      ...(options.cursor !== undefined && { cursor: options.cursor }),
      ...(options.limit !== undefined && { limit: options.limit }),
    },
    ...(options.signal !== undefined && { signal: options.signal }),
  };
}

/** `check(entry)` for each entry, keeping what passes and the ids of what throws. */
function checkEach<E extends { readonly comment_id: string }, C>(
  entries: readonly E[],
  check: (entry: E) => C,
  failed?: (entry: E, error: unknown) => void,
) {
  const comments: C[] = [];
  const failedIds: string[] = [];
  for (const entry of entries) {
    try {
      comments.push(check(entry));
    } catch (error: unknown) {
      failedIds.push(entry.comment_id);
      failed?.(entry, error);
    }
  }
  return { comments: Object.freeze(comments), failedIds };
}

/**
 * Sends `comment` to the hub. A comment in place of one the reviewer sent
 * back, or one the hub could not review, names that one in `replaces`
 * (hex). Sending the same signed comment again converges: the hub answers
 * with what it holds. On a lost answer, send the same `comment` again;
 * signing anew makes another comment.
 */
export async function sendComment(options: {
  readonly client: ApiClient;
  readonly comment: SignedComment;
  readonly replaces?: string;
  readonly signal?: AbortSignal;
}): Promise<
  | { readonly ok: true; readonly state: CommentState }
  | { readonly ok: false; readonly error: ApiError }
> {
  const { comment } = options;
  const answer = await options.client.put("/comments/{comment_id}", {
    path: { comment_id: comment.commentIdText },
    body: {
      ...comment.body,
      ...(options.replaces !== undefined && { replaces: options.replaces }),
    },
    ...(options.signal !== undefined && { signal: options.signal }),
  });
  return answer.ok ? { ok: true, state: answer.data.state } : { ok: false, error: answer.error };
}

/**
 * Deletes one of the caller's comments, in any state. The hub answers a
 * comment it deleted before as it answers the first time, so a retry after
 * a lost answer succeeds.
 */
export async function deleteComment(options: {
  readonly client: ApiClient;
  /** Hex. */
  readonly commentId: string;
  readonly signal?: AbortSignal;
}): Promise<{ readonly ok: true } | { readonly ok: false; readonly error: ApiError }> {
  const answer = await options.client.delete("/comments/{comment_id}", {
    path: { comment_id: options.commentId },
    ...(options.signal !== undefined && { signal: options.signal }),
  });
  return answer.ok ? { ok: true } : { ok: false, error: answer.error };
}

/**
 * Verifies `entries`, comments of the viewer's own `account` (hex) that the
 * hub serves without a record (`ViewerState.verifyOwnComment`). Asks the
 * hub for no root key: `viewer` must hold the account's (`pinOwnRootKey`).
 * An entry whose comment id is not the signed comment's fails, and with
 * `device`, a key id in hex, one that another key signed.
 */
export function verifyOwnComments<
  E extends Pick<Schemas["OwnComment"], "comment_id" | "comment" | "received_at">,
>(options: {
  readonly viewer: ViewerState;
  readonly account: string;
  readonly device?: string;
  readonly directory: Schemas["CommentDirectory"];
  readonly entries: readonly E[];
}) {
  const { viewer, device, directory } = options;
  addCertificates(viewer, directory.hub_key_certificates);
  const standings = readableStandings(directory.key_standings);
  const account = fromHex(options.account);
  return checkEach(options.entries, (entry) => {
    const comment = viewer.verifyOwnComment({
      comment: fromBase64(entry.comment),
      standings,
      account,
      receivedAt: unixSeconds(entry.received_at),
    });
    if (comment.commentIdText !== entry.comment_id) throw new Error("another comment id");
    if (device !== undefined && toHex(comment.signerKeyId) !== device) {
      throw new Error("another device");
    }
    return { entry, comment };
  });
}

/**
 * Reads a page of the comments of the caller, `account` (hex), that are not
 * published, newest first, and verifies them (`verifyOwnComments`). With
 * `device`, a key id in hex, all that this device of the caller signed, the
 * published ones too.
 */
export async function readOwnComments(
  options: PageOptions & {
    readonly viewer: ViewerState;
    readonly account: string;
    readonly device?: string;
  },
): Promise<CommentPage<OwnComment>> {
  const { query, ...request } = pageRequest(options);
  const { device } = options;
  const answer = await options.client.get("/comments/mine", {
    ...request,
    query: { ...query, ...(device !== undefined && { device }) },
  });
  if (!answer.ok) return { ok: false, error: answer.error };
  const { comments, failedIds } = verifyOwnComments({
    ...options,
    directory: answer.data.directory,
    entries: answer.data.comments,
  });
  return {
    ok: true,
    comments: comments.map(({ entry, comment }) =>
      Object.freeze({
        comment,
        state: entry.state,
        reason: entry.reason ?? null,
        receivedAt: entry.received_at,
        replaces: entry.replaces ?? null,
        appeal: entry.appeal ?? null,
      }),
    ),
    failed: failedIds.length,
    failedIds,
    nextCursor: answer.data.next_cursor ?? null,
  };
}

/**
 * Reads a page of the published comments of the post `postId` (hex),
 * oldest first, and verifies each with `viewer` (`verifyComments`). Only
 * the comments that pass are returned. Store `viewer` afterwards: the
 * call can advance its floor and add keys, pins and evidence. With
 * `asMember` the request is signed, and the hub also answers for a post in
 * a private project of the caller's.
 */
export async function readPostComments({
  asMember = false,
  ...options
}: PostPageOptions & { readonly asMember?: boolean }): Promise<CommentPage<PublishedComment>> {
  const path = asMember ? "/comments/by-post/{post_id}/in-project" : "/comments/by-post/{post_id}";
  const answer = await options.client.get(path, {
    path: { post_id: options.postId },
    ...pageRequest(options),
  });
  return verifyPostPage(answer, options);
}

/**
 * Reads a page of the comments the caller hid under its post `postId`
 * (hex), oldest first, in a signed request, and verifies them as
 * `readPostComments` does. The hub answers 404 `post_not_found` for a post
 * of another account. With `organisation`, those hidden under a post in its
 * voice, for its editors and above.
 */
export async function readHiddenComments({
  organisation,
  ...options
}: PostPageOptions & { readonly organisation?: string }): Promise<CommentPage<PublishedComment>> {
  const { query, ...request } = pageRequest(options);
  const answer = await options.client.get("/comments/by-post/{post_id}/hidden", {
    path: { post_id: options.postId },
    query: { ...query, ...actingFor(organisation).query },
    ...request,
  });
  return verifyPostPage(answer, options);
}

/**
 * Hides a published comment under one of the caller's posts, or with
 * `hidden: false` shows a hidden one again. Doing it twice converges: the
 * hub answers 204 also when the comment is already in that state.
 */
export async function setCommentHidden(options: {
  readonly client: ApiClient;
  /** Hex. */
  readonly commentId: string;
  readonly hidden: boolean;
  /** Act for this organisation, of whose post the comment is, as an editor or above. */
  readonly organisation?: string;
  readonly signal?: AbortSignal;
}): Promise<{ readonly ok: true } | { readonly ok: false; readonly error: ApiError }> {
  const request = {
    path: { comment_id: options.commentId },
    ...actingFor(options.organisation),
    ...(options.signal !== undefined && { signal: options.signal }),
  };
  const answer = options.hidden
    ? await options.client.put("/comments/{comment_id}/hidden", request)
    : await options.client.delete("/comments/{comment_id}/hidden", request);
  return answer.ok ? { ok: true } : { ok: false, error: answer.error };
}

/**
 * Pins a published comment under one of the caller's posts, in place of the
 * one pinned before, or with `pinned: false` takes its pin away. Doing it
 * twice converges.
 */
export async function setCommentPinned(options: {
  readonly client: ApiClient;
  /** Hex. */
  readonly commentId: string;
  readonly pinned: boolean;
  /** Act for this organisation, of whose post the comment is, as an editor or above. */
  readonly organisation?: string;
}): Promise<{ readonly ok: true } | { readonly ok: false; readonly error: ApiError }> {
  const request = {
    path: { comment_id: options.commentId },
    ...actingFor(options.organisation),
  };
  const answer = options.pinned
    ? await options.client.put("/comments/{comment_id}/pinned", request)
    : await options.client.delete("/comments/{comment_id}/pinned", request);
  return answer.ok ? { ok: true } : { ok: false, error: answer.error };
}

/**
 * Sets whose new comments one of the caller's posts takes. Doing it twice
 * converges: the hub answers 204 also when the post is already set so.
 */
export async function setCommentsFrom(options: {
  readonly client: ApiClient;
  readonly postId: string;
  readonly from: CommentsFrom;
  /** Act for this organisation, whose post it is, as an editor or above. */
  readonly organisation?: string;
  readonly signal?: AbortSignal;
}): Promise<{ readonly ok: true } | { readonly ok: false; readonly error: ApiError }> {
  const request = {
    path: { post_id: options.postId },
    ...actingFor(options.organisation),
    ...(options.signal !== undefined && { signal: options.signal }),
  };
  const answer =
    options.from === "everyone"
      ? await options.client.delete("/comments/by-post/{post_id}/closed", request)
      : await options.client.put("/comments/by-post/{post_id}/closed", {
          ...request,
          query: {
            ...actingFor(options.organisation).query,
            ...(options.from === "followers" && { except: "followers" }),
          },
        });
  return answer.ok ? { ok: true } : { ok: false, error: answer.error };
}

type PostPageOptions = PageOptions & {
  readonly viewer: ViewerState;
  readonly postId: string;
  /** As for `verifyComments`. */
  readonly cameBack?: "shown";
};

/** Verifies a page of a post's comments, public or hidden, as `readPostComments` says. */
async function verifyPostPage(
  answer:
    | { readonly ok: true; readonly data: Schemas["CommentPage"] }
    | { readonly ok: false; readonly error: ApiError },
  options: PostPageOptions,
): Promise<CommentPage<PublishedComment>> {
  if (!answer.ok) return { ok: false, error: answer.error };
  const page = answer.data;
  // The first entry of each comment id counts; a repeat fails, so no
  // comment shows twice on one page.
  const seen = new Set<string>();
  const repeats: string[] = [];
  const entries = page.comments.filter((entry) => {
    if (seen.has(entry.comment_id)) {
      repeats.push(entry.comment_id);
      return false;
    }
    seen.add(entry.comment_id);
    return true;
  });
  // The pinned one is checked once, as the entry of the page if it is there too.
  const pinnedId = page.pinned?.comment_id;
  if (page.pinned && !seen.has(page.pinned.comment_id)) entries.push(page.pinned);
  const checked = await verifyComments({ ...options, directory: page.directory, entries });
  if (!checked.ok) return checked;
  const { failedIds } = checked;
  const idOf = ({ comment }: PublishedComment) => comment.commentIdText;
  const comments = checked.comments.filter((comment) => seen.has(idOf(comment)));
  const pinned = checked.comments.find((comment) => idOf(comment) === pinnedId);
  return {
    ok: true,
    comments,
    failed: failedIds.length + repeats.length,
    failedIds: [...failedIds, ...repeats],
    nextCursor: page.next_cursor ?? null,
    ...(pinned !== undefined && { pinned }),
    ...(page.followers_only === true && { commentsFrom: "followers" }),
    ...(page.closed === true && { commentsFrom: "nobody" }),
  };
}

/**
 * Verifies `entries` with `viewer` as comments of the post `postId` (hex)
 * against the directory answers the hub served beside them (comments
 * protocol section 9): a post's list, or the comment a case names. The
 * root key of each writer that `viewer` has not pinned is pinned first
 * from the hub's signed statement (`GET /directory/accounts/{account}/root-key`);
 * one that does not verify pins nothing, and that writer's comments fail.
 * An entry whose comment id is not the signed comment's fails. Answers the
 * comments that pass, in order, and the ids of those that fail, or an
 * abort of `signal`.
 */
export async function verifyComments(options: {
  readonly client: ApiClient;
  readonly viewer: ViewerState;
  readonly postId: string;
  readonly directory: Schemas["CommentDirectory"];
  readonly entries: readonly Schemas["PublishedComment"][];
  readonly signal?: AbortSignal;
  /** Said by whoever shows `cameBackAt` with each comment (`ViewerState.verifyComment`). */
  readonly cameBack?: "shown";
}): Promise<
  | {
      readonly ok: true;
      readonly comments: readonly PublishedComment[];
      readonly failedIds: string[];
    }
  | { readonly ok: false; readonly error: ApiError }
> {
  const { viewer, entries } = options;
  addCertificates(viewer, options.directory.hub_key_certificates);
  const writers = new Map<Schemas["PublishedComment"], string>();
  for (const entry of entries) {
    let writer: string | null = null;
    try {
      writer = claimedAccount(fromBase64(entry.comment), COMMENT_TYPE);
    } catch {
      // Not base64url: the comment fails on its own.
    }
    if (writer !== null) writers.set(entry, writer);
  }
  const accounts = new Set(writers.values());
  const error = await pinAccounts(options.client, viewer, accounts, options.signal);
  // An abort is the caller's answer, not a writer's comments that failed.
  if (error?.kind === "network" && error.aborted) return { ok: false, error };
  const requestedPost = fromHex(options.postId);
  let standings: Uint8Array[] | undefined;
  const check = (entry: Schemas["PublishedComment"]): PublishedComment => {
    // Decoded inside the check: standings that do not decode fail the
    // comments, not the page.
    standings ??= options.directory.key_standings.map(fromBase64);
    const input = {
      record: fromBase64(entry.record),
      comment: fromBase64(entry.comment),
      standings,
      requestedPost,
    };
    const comment = viewer.verifyComment(input, options.cameBack);
    if (comment.commentIdText !== entry.comment_id) throw new Error("another comment id");
    return Object.freeze({
      comment,
      publishedAt: entry.published_at,
      ...(entry.members_only === true && { membersOnly: true }),
    });
  };
  const { comments, failedIds } = await checkWithPins(
    options.client,
    viewer,
    options.signal,
    (failed) =>
      checkEach(entries, check, (entry, error) => {
        const writer = writers.get(entry);
        if (writer !== undefined) failed(writer, error);
      }),
  );
  return { ok: true, comments, failedIds };
}
