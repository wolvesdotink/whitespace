// The words of a post that is not sent yet, while Android changes the size of
// the text or ends the app to free memory.

import { text } from "../../support/messages";
import { signUp } from "../account";
import { expect, test } from "../phone";

const WORDS = "What I wrote so far";

test("a post begun stands after larger text and after Android ended the app", async ({ phone }) => {
  await signUp(phone);
  await phone.run("write-post", { WORDS });
  // A small text: Android leaves large ones as they are.
  const label = text("compose.post");
  const small = await phone.heightOf(label);

  await phone.textSize(1.3);
  await phone.run("keyboard-again");
  expect(await phone.heightOf(label), "the page has the larger text").toBeGreaterThan(small);
  await phone.run("post-stands", { WORDS });

  const before = await phone.process();
  await phone.endedBehindOthers();
  await phone.run("come-back");
  expect(await phone.process(), "the app is a new process").not.toBe(before);
  await phone.run("post-stands", { WORDS });
});
