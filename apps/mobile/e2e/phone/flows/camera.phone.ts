// The question of Android, its camera app, and the photo that comes back as a
// file, also to an app that Android ended meanwhile. The copy that leaves the
// phone is written by the phone's own encoder.

import { createApiClient } from "@whitespace/api-client";
import {
  directoryAddresses,
  downloadImage,
  imagesOf,
  loadCrypto,
  readPost,
} from "@whitespace/crypto";
import type { TestHub } from "@whitespace/crypto/test-hub";
import { hubAccountOf, hubPostIds } from "../../support/hub";
import { COPY_MARKERS, segments } from "../../support/jpeg";
import { signUp } from "../account";
import { expect, test } from "../phone";

/** The one photo of the only post of `handle`, as anybody gets it. */
async function photoOf(hub: TestHub, handle: string): Promise<Buffer> {
  const crypto = await loadCrypto();
  const client = createApiClient({ baseUrl: hub.url });
  const viewer = crypto.createViewerState(hub.rootKey);
  const [postId = ""] = await hubPostIds(hub.url, await hubAccountOf(hub.url, handle));
  const read = await readPost({ client, viewer, postId });
  if (read.kind !== "verified") throw new Error(`the post is ${read.kind}`);
  const [image, ...more] = imagesOf(read.post);
  if (image === undefined || more.length > 0) throw new Error("the post has not one photo");
  const got = await downloadImage({
    crypto,
    image,
    addresses: directoryAddresses(client, viewer),
  });
  if (!got.ok) throw new Error(`the photo does not load: ${got.reason}`);
  return Buffer.from(got.bytes);
}

test("a photo from the camera becomes a post, also when Android ended the app", async ({
  phone,
  hub,
}) => {
  const { handle } = await signUp(phone);
  await phone.run("refuse-camera", { WORDS: "Low tide" });
  await phone.run("take-photo", {}, ["android.permission.CAMERA"]);

  await phone.run("open-camera");
  const before = await phone.process();
  await phone.ended();
  await phone.run("late-photo");
  expect(await phone.process(), "the app is a new process").not.toBe(before);

  const kinds = segments(await photoOf(hub, handle)).map(({ marker }) => marker);
  expect(kinds.filter((marker) => !COPY_MARKERS.has(marker))).toEqual([]);
});
