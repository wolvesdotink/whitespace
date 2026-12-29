// A video of the phone, from the system's choice of files to the player. The
// app gets an address that is no path, and only an Android opens one.

import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { appDir } from "../../harness/paths";
import { text } from "../../support/messages";
import { signUp } from "../account";
import { expect, test } from "../phone";
import { publishedFile } from "../published";

const fixtures = join(appDir, "../../crates/ws-video/tests/fixtures");

test("a picked video is posted, and published as a story, and plays", async ({ phone }) => {
  await phone.keep(join(fixtures, "portrait.mp4"), "harbour.mp4");
  const { handle } = await signUp(phone);
  await phone.run("post-video", { FILE: "harbour\\.mp4", HANDLE: handle });
  await phone.run("play-video", { END: text("recording.at", { at: "0:01", length: "0:01" }) });
  await phone.motion(false);
  await phone.run("post-video-story", { FILE: "harbour\\.mp4", HANDLE: handle });
});

/** `video`, whose last box is its `moov`, with a place as a phone writes it. */
function filmedAt(video: Buffer, place: string): Buffer {
  const box = (kind: string, body: Buffer) => {
    const size = Buffer.alloc(4);
    size.writeUInt32BE(8 + body.length);
    return Buffer.concat([size, Buffer.from(kind, "latin1"), body]);
  };
  const moov = video.lastIndexOf("moov") - 4;
  const words = Buffer.concat([Buffer.from([0, place.length, 0x15, 0xc7]), Buffer.from(place)]);
  const inside = [video.subarray(moov + 8), box("udta", box("\u00a9xyz", words))];
  return Buffer.concat([video.subarray(0, moov), box("moov", Buffer.concat(inside))]);
}

test("a video in HEVC is published in H.264, without its place", async ({ phone, hub }, info) => {
  const place = "+53.5461+9.9661/";
  const file = info.outputPath("elbe.mp4");
  writeFileSync(file, filmedAt(readFileSync(join(fixtures, "hevc.mp4")), place));
  await phone.keep(file, "elbe.mp4");
  const { handle } = await signUp(phone);
  await phone.run("post-video", { FILE: "elbe\\.mp4", HANDLE: handle });
  const published = await publishedFile(hub, handle);
  expect(published.includes("avcC")).toBe(true);
  expect(published.includes(place)).toBe(false);
});
