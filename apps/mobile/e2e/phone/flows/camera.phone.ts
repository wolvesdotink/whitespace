// The question of Android, its camera app, and the photo that comes back as a
// file, also to an app that Android ended meanwhile. The copy that leaves the
// phone is written by the phone's own encoder.

import { COPY_MARKERS, segments } from "../../support/jpeg";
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
  await phone.run("late-photo");
  expect(await phone.process(), "the app is a new process").not.toBe(before);

  const kinds = segments(await publishedFile(hub, handle)).map(({ marker }) => marker);
  expect(kinds.filter((marker) => !COPY_MARKERS.has(marker))).toEqual([]);
});
