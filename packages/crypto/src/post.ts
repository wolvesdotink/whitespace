// One post verified as posts protocol section 11 says: read by its id
// through the public route, as the admin app reads the post a reported
// comment stands under, or as a staff read of a case gave it.

import { type ApiClient, type ApiError, ApiProblem, type components } from "@whitespace/api-client";
import { claimedAccount, fromBase64, fromHex } from "./bytes.ts";
import type { VerifiedPost, ViewerState } from "./core.ts";
import { addCertificates, checkWithPins, pinAccounts } from "./directory.ts";

/** What a read of one post found. */
export type PostRead =
  | {
      readonly kind: "verified";
      readonly post: VerifiedPost;
      /**
       * The hub's word, outside every signature: the content ids of the
       * post's media it delisted as of this answer. A viewer shows none of
       * them and fetches none (storage protocol section 16).
       */
      readonly delisted: readonly string[];
    }
  /** The hub gave no post of this id: it was deleted or, on the public route, withheld or never published. */
  | { readonly kind: "not_found" }
  /** The hub gave a post that does not verify as the author's post of this id. */
  | { readonly kind: "unverified" }
  | { readonly kind: "failed"; readonly error: ApiError };

/** The structure type of a post envelope (posts protocol section 6.2). */
const POST_TYPE = 32;

/**
 * Reads the post `postId` with `GET /posts/{post_id}` and verifies it as the
 * post of the account it names itself, which its signature and the hub's
 * publication record must both bind.
 */
export async function readPost(options: {
  readonly client: ApiClient;
  readonly viewer: ViewerState;
  readonly postId: string;
  readonly signal?: AbortSignal;
  /** Said by whoever shows `cameBackAt` with the post (`ViewerState.verifyPost`). */
  readonly cameBack?: "shown";
}): Promise<PostRead> {
  const { client, postId } = options;
  const signal = options.signal === undefined ? {} : { signal: options.signal };
  const answer = await client.get("/posts/{post_id}", { path: { post_id: postId }, ...signal });
  if (!answer.ok) {
    const { error } = answer;
    const gone = error instanceof ApiProblem && error.is("post_not_found");
    return gone ? { kind: "not_found" } : { kind: "failed", error };
  }
  const { post, publication, manifest, directory, delisted } = answer.data;
  const given = { post, record: publication, manifest, directory, delisted };
  return verifyGivenPost({ ...options, author: null, given });
}

/**
 * Verifies the post the hub gave as the post `postId` of `author`, both hex,
 * or, with `author` null, of the account it names itself, with the directory
 * answers beside it: pins the author's root key in `viewer` from the hub's
 * signed statement (`GET /directory/accounts/{account}/root-key`) unless it
 * is pinned. A certificate or a statement that does not verify adds nothing,
 * and the post then fails as `unverified`.
 */
export async function verifyGivenPost(options: {
  readonly client: ApiClient;
  readonly viewer: ViewerState;
  readonly postId: string;
  readonly author: string | null;
  readonly given: {
    readonly post: string;
    readonly record: string;
    readonly manifest?: string | null | undefined;
    readonly directory: components["schemas"]["CaseDirectory"];
    readonly delisted: readonly string[];
  };
  readonly signal?: AbortSignal;
  /** Said by whoever shows `cameBackAt` with the post (`ViewerState.verifyPost`). */
  readonly cameBack?: "shown";
}): Promise<PostRead> {
  const { client, viewer, postId, given } = options;
  addCertificates(viewer, given.directory.hub_key_certificates);
  try {
    const author = options.author ?? claimedAccount(fromBase64(given.post), POST_TYPE);
    if (author === null) return { kind: "unverified" };
    const error = await pinAccounts(client, viewer, [author], options.signal);
    if (error?.kind === "network") return { kind: "failed", error };
    return await checkWithPins(client, viewer, options.signal, (failed): PostRead => {
      try {
        const input = {
          record: fromBase64(given.record),
          post: fromBase64(given.post),
          ...(given.manifest != null && { manifest: fromBase64(given.manifest) }),
          standings: given.directory.key_standings.map(fromBase64),
          requestedPost: fromHex(postId),
          requestedAccount: fromHex(author),
        };
        const post = viewer.verifyPost(input, options.cameBack);
        return { kind: "verified", post, delisted: given.delisted };
      } catch (failure: unknown) {
        failed(author, failure);
        return { kind: "unverified" };
      }
    });
  } catch {
    return { kind: "unverified" };
  }
}
