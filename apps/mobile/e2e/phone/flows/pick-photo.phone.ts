// The photo picker of an iPhone, which runs outside the app, and the decoder
// and the encoder behind it. `camera` shows the same on an Android.

import { writeFileSync } from "node:fs";
import { CAMERA_STRINGS, cameraFile } from "../../support/jpeg";
import { signUp } from "../account";
import { expect, test } from "../phone";
import { publishedFile } from "../published";

const WIDTH = 2160;
const HEIGHT = 2700;

/** A low sun over the sea, stored on its side, as a phone held upright stores a photo. */
function evening(): Buffer {
  const rgb = new Uint8Array(WIDTH * HEIGHT * 3);
  const shore = HEIGHT * 0.6;
  for (let y = 0; y < HEIGHT; y++) {
    for (let x = 0; x < WIDTH; x++) {
      const sun = 130 * Math.exp(-((x - WIDTH / 2) ** 2 + (y - shore) ** 2) / (WIDTH * 90));
      const sky = y < shore ? (y / shore) * 120 : 60 + 12 * Math.sin(y / 5 + 3 * Math.sin(x / 70));
      const colour = [60 + sky + sun, 50 + (sky + sun) * 0.7, 90 + (sky + sun) * 0.3];
      rgb.set(
        colour.map((channel) => Math.min(channel, 255)),
        ((WIDTH - 1 - x) * HEIGHT + y) * 3,
      );
    }
  }
  return cameraFile({ width: HEIGHT, height: WIDTH, rgb }, Buffer.from("no thumbnail"), 6);
}

test("a picked photo becomes a post, upright and without what the camera wrote", async ({
  phone,
  hub,
}, info) => {
  const taken = info.outputPath("evening.jpg");
  writeFileSync(taken, evening());
  await phone.keep(taken, "evening.jpg");
  const { handle } = await signUp(phone);
  await Promise.all([phone.encodedPhoto(), phone.run("pick-photo", { WORDS: "Low tide" })]);
  await phone.run("post-photo");

  const file = await publishedFile(hub, handle);
  const said = file.toString("latin1");
  expect(said.slice(4, 12)).toBe("ftypavif");
  // The box with the size of the picture: 4 bytes of flags, the width and the height.
  const size = said.indexOf("ispe") + 8;
  expect(file.readUInt32BE(size + 4)).toBeGreaterThan(file.readUInt32BE(size));
  for (const words of Object.values(CAMERA_STRINGS)) expect(said).not.toContain(words);
});
