// The question of Android, its camera app, and the photo that comes back as a
// file, also to an app that Android ended meanwhile. The copy that leaves the
// phone is an AVIF, which the app writes from the pixels alone.

import { signUp } from "../account";
import { expect, test } from "../phone";
import { publishedFile } from "../published";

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
  const encoded = phone.encodedPhoto();
  await phone.run("late-photo");
  expect(await phone.process(), "the app is a new process").not.toBe(before);

  await encoded;
  await phone.run("post-photo");

  // The hub took it, and it takes no AVIF with anything beside the picture.
  const file = await publishedFile(hub, handle);
  expect(file.toString("latin1", 4, 12)).toBe("ftypavif");
});
