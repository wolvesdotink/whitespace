// A video of the phone, from the system's choice of files to the player. The
// app gets an address that is no path, and only an Android opens one.

import { join } from "node:path";
import { appDir } from "../../harness/paths";
import { text } from "../../support/messages";
import { signUp } from "../account";
import { test } from "../phone";

test("a picked video is posted, and published as a story, and plays", async ({ phone }) => {
  const fixtures = join(appDir, "../../crates/ws-video/tests/fixtures");
  await phone.keep(join(fixtures, "portrait.mp4"), "harbour.mp4");
  const { handle } = await signUp(phone);
  await phone.run("post-video", { FILE: "harbour\\.mp4", HANDLE: handle });
  await phone.run("play-video", { END: text("recording.at", { at: "0:01", length: "0:01" }) });
  await phone.motion(false);
  await phone.run("post-video-story", { FILE: "harbour\\.mp4", HANDLE: handle });
});
