// The system's own player, which gets the pieces of a video from a server
// inside the app. Jest stands in for the player, and Chromium has another.

import { readFileSync } from "node:fs";
import { join } from "node:path";
import { loadCrypto } from "@whitespace/crypto";
import { imageAuthor } from "@whitespace/crypto/test-author";
import { appDir } from "../../harness/paths";
import { newProfile } from "../../support/app";
import { text } from "../../support/messages";
import { signUp } from "../account";
import { expect, test } from "../phone";

/** A video of one second and its picture. */
const film = (name: string) =>
  new Uint8Array(readFileSync(join(appDir, "../../crates/ws-video/tests/fixtures", name)));

test("a video in a post plays to its end", async ({ phone, hub }) => {
  const author = newProfile("Ada Author");
  const { publish } = await imageAuthor(await loadCrypto(), hub, author);
  const posted = await publish("A video of mine.", [], {
    file: film("portrait.mp4"),
    poster: film("portrait.jpg"),
    altText: "Coloured bars that move.",
  });
  expect(posted.kind).toBe("published");

  await signUp(phone);
  await phone.run("open-person", { HANDLE: author.handle, NAME: author.name });
  await phone.run("play-video", { END: text("recording.at", { at: "0:01", length: "0:01" }) });
});
