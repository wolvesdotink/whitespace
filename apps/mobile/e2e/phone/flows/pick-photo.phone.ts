// The photo picker of an iPhone, which runs outside the app, and the decoder
// and the encoder behind it. `camera` shows the same on an Android.

import { writeFileSync } from "node:fs";
import { CAMERA_STRINGS, cameraFile } from "../../support/jpeg";
import { signUp } from "../account";
import { expect, test } from "../phone";
import { publishedFile } from "../published";

/** A low sun over the sea, as large as the app sends a photo. */
function evening(width: number, height: number): Buffer {
  const rgb = new Uint8Array(width * height * 3);
  const shore = height * 0.6;
  for (let y = 0; y < height; y++) {
    for (let x = 0; x < width; x++) {
      const sun = Math.exp(-(((x - width / 2) ** 2 + (y - shore) ** 2) / (width * 90)));
      const wave = y < shore ? 0 : 12 * Math.sin(y / 5 + 3 * Math.sin(x / 70));
      const light = (y < shore ? y / shore : 0.5) * 120 + 130 * sun + wave;
      rgb.set(
        [60 + light, 50 + light * 0.7, 90 + light * 0.3].map((c) => Math.min(c, 255)),
        (y * width + x) * 3,
      );
    }
  }
  return cameraFile({ width, height, rgb }, Buffer.from("no thumbnail"));
}

test("a picked photo becomes a post", async ({ phone, hub }, info) => {
  const taken = info.outputPath("evening.jpg");
  writeFileSync(taken, evening(2160, 2700));
  await phone.keep(taken, "evening.jpg");
  const { handle } = await signUp(phone);
  await Promise.all([phone.encodedPhoto(), phone.run("pick-photo", { WORDS: "Low tide" })]);
  await phone.run("post-photo");

  const file = (await publishedFile(hub, handle)).toString("latin1");
  expect(file.slice(4, 12)).toBe("ftypavif");
  for (const said of Object.values(CAMERA_STRINGS)) expect(file).not.toContain(said);
});
