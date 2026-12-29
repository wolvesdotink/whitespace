// What a flow published, read back from the hub as anybody gets it.

import { createApiClient } from "@whitespace/api-client";
import {
  directoryAddresses,
  downloadImage,
  imagesOf,
  loadCrypto,
  readPost,
} from "@whitespace/crypto";
import type { TestHub } from "@whitespace/crypto/test-hub";
import { hubAccountOf, hubPostIds } from "../support/hub";

/** The one photo of the only post of `handle`, or its video. */
export async function publishedFile(hub: TestHub, handle: string): Promise<Buffer> {
  const crypto = await loadCrypto();
  const client = createApiClient({ baseUrl: hub.url });
  const viewer = crypto.createViewerState(hub.rootKey);
  const [postId = ""] = await hubPostIds(hub.url, await hubAccountOf(hub.url, handle));
  const read = await readPost({ client, viewer, postId });
  if (read.kind !== "verified") throw new Error(`the post is ${read.kind}`);
  // A video lies where its picture does.
  const videos = read.post.blocks.flatMap(
    ({ recordingOriginal: original, recordingSize: size, imageLocations: locations }) =>
      original === null || size === null ? [] : [{ original, size, locations, mediaType: null }],
  );
  const [image, ...more] = [...imagesOf(read.post), ...videos];
  if (image === undefined || more.length > 0) throw new Error("the post has not one file");
  const addresses = directoryAddresses(client, viewer);
  const got = await downloadImage({ crypto, image, addresses });
  if (!got.ok) throw new Error(`the file does not load: ${got.reason}`);
  return Buffer.from(got.bytes);
}
