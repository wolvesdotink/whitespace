// Publishing through the session's own road, for tests against the real
// hub: `preparePost`, a pending store of its own, and `publishPost`, as the
// composer's store runs them.

import type { PublishResult } from "@whitespace/crypto";
import type { AccountApi, ComposedPost, PostPlaces } from "../session/controller";

/**
 * Runs one post through `preparePost` and `publishPost` until it ends with
 * anything but `retry`, at most `tries` runs. `bytes` gives the copies by
 * content id; a text post asks for none.
 */
export async function publishThrough(
  api: AccountApi,
  post: ComposedPost,
  bytes: (contentId: string) => Promise<Blob | Uint8Array> = async () => {
    throw new Error("a text post asks for no bytes");
  },
  tries = 3,
): Promise<PublishResult> {
  const store = api.pendingStore();
  const prepared = api.preparePost(post, null);
  if (!prepared.ok) throw new Error(`the client core refused the post: ${prepared.fault.code}`);
  store.put(prepared.pending);
  let result: PublishResult | null = null;
  for (let run = 0; run < tries; run += 1) {
    const pending = store.value;
    if (pending === null) throw new Error("the pending post is gone");
    result = await api.publishPost({ pending, save: store.save, bytes });
    if (result.kind !== "retry") return result;
  }
  if (result === null) throw new Error("no run");
  return result;
}

/** The places of a post that is on no page. */
export const ON_PROFILE: PostPlaces = { organisation: null, project: null, onTimeline: true };

/** Publishes a text post and answers its id. */
export async function publishText(api: AccountApi, text: string, language = "en"): Promise<string> {
  const result = await publishThrough(api, {
    text,
    language,
    paidPartnership: false,
    photos: [],
    recording: null,
    places: ON_PROFILE,
    commentsFrom: "everyone",
    topic: null,
    organisation: null,
  });
  if (result.kind !== "published") throw new Error(`not published: ${result.kind}`);
  return result.postId;
}

/**
 * What `publishPost` of the client core reports for a post of two photos
 * the provider holds none of, as `composer.hub.test.ts` reads it and the
 * memory API repeats it: the stage, then how many the provider holds of all.
 */
export const CORE_PROGRESS = [
  "uploading 0/2",
  "uploading 0/2",
  "uploading 1/2",
  "uploading 1/2",
  "uploading 2/2",
  "registering 2/2",
  "publishing 2/2",
];
