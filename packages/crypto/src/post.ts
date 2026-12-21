// One published post read by its id through the public route and verified
// as posts protocol section 11 says, for a reader that knows the post id,
// such as the admin app reading the post a case names or the post a
// reported comment stands under.

import { type ApiClient, type ApiError, ApiProblem } from "@whitespace/api-client";
import { claimedAccount, fromBase64, fromHex } from "./bytes.ts";
import type { VerifiedPost, ViewerState } from "./core.ts";

/** What `readPost` found. */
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
  /** The hub serves no post with this id: it was deleted, withheld, or never published. */
  | { readonly kind: "not_found" }
  /** The hub served a post that does not verify as the requested author's post of this id. */
  | { readonly kind: "unverified" }
  | { readonly kind: "failed"; readonly error: ApiError };

/** The structure type of a post envelope (posts protocol section 6.2). */
const POST_TYPE = 32;

/**
 * Reads the post `postId` of `author` (hex) with `GET /posts/{post_id}`,
 * or, with `author` null, of the account the post names, which the post's
 * signature and the hub's publication record must then both bind; pins
 * the author's root key in `viewer` from the hub's signed statement
 * (`GET /directory/accounts/{account}/root-key`) unless it is pinned, and
 * verifies the post with the directory answers served beside it. A
 * certificate or a statement that does not verify adds nothing, and the
 * post then fails as `unverified`.
 */
export async function readPost(options: {
  readonly client: ApiClient;
  readonly viewer: ViewerState;
  readonly postId: string;
  readonly author: string | null;
  readonly signal?: AbortSignal;
}): Promise<PostRead> {
  const { client, viewer, postId } = options;
  const signal = options.signal === undefined ? {} : { signal: options.signal };
  const answer = await client.get("/posts/{post_id}", { path: { post_id: postId }, ...signal });
  if (!answer.ok) {
    const { error } = answer;
    const gone = error instanceof ApiProblem && error.is("post_not_found");
    return gone ? { kind: "not_found" } : { kind: "failed", error };
  }
  const view = answer.data;
  for (const certificate of view.directory.hub_key_certificates) {
    try {
      viewer.addHubKeyCertificate(fromBase64(certificate));
    } catch {
      // Adds nothing; the post then fails on its own.
    }
  }
  try {
    const author = options.author ?? claimedAccount(fromBase64(view.post), POST_TYPE);
    if (author === null) return { kind: "unverified" };
    const account = fromHex(author);
    if (viewer.pinnedRootKey(account) === null) {
      const statement = await client.get("/directory/accounts/{account}/root-key", {
        path: { account: author },
        ...signal,
      });
      if (!statement.ok) {
        const { error } = statement;
        return error.kind === "network" ? { kind: "failed", error } : { kind: "unverified" };
      }
      viewer.pinRootKey(account, fromBase64(statement.data.statement));
    }
    const post = viewer.verifyPost({
      record: fromBase64(view.publication),
      post: fromBase64(view.post),
      ...(view.manifest != null && { manifest: fromBase64(view.manifest) }),
      standings: view.directory.key_standings.map(fromBase64),
      requestedPost: fromHex(postId),
      requestedAccount: account,
    });
    return { kind: "verified", post, delisted: view.delisted };
  } catch {
    return { kind: "unverified" };
  }
}
