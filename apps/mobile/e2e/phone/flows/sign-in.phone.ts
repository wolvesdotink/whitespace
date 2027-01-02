// The 24 words in the field of a real phone, whose keyboard must hear each
// time that the field holds a secret, and must change nothing of the words.

import { text } from "../../support/messages";
import { signUp } from "../account";
import { expect, isIPhone, type Phone, test } from "../phone";

/** `TYPE_CLASS_TEXT` with `TYPE_TEXT_VARIATION_VISIBLE_PASSWORD`. */
const SHOWN_PASSWORD = 0x91;
const SECRET = { kind: SHOWN_PASSWORD, mayLearn: false };

/** An iPhone does not say what its keyboard was told. */
async function keyboardHears(phone: Phone): Promise<void> {
  const first = await phone.keyboard();
  expect.soft(first, "the field as it opens").toMatchObject(SECRET);

  await phone.run("wrong-words", { WRONG: text("signIn.error.wrong_count") });
  expect.soft(await phone.keyboard(), "after an error").toMatchObject(SECRET);

  await phone.textSize(1.3);
  await phone.run("words-field");
  expect.soft(await phone.keyboard(), "with larger text").toMatchObject(SECRET);

  await phone.run("leave-words-field");
  await phone.run("open-words-field");
  const second = await phone.keyboard();
  expect.soft(second, "the field shown again").toMatchObject(SECRET);
  expect(second.field, "a new field").not.toBe(first.field);
}

test("the 24 words sign in on a phone that knows nothing", async ({ phone }) => {
  const { handle, words } = await signUp(phone);
  await phone.run("install");
  await phone.run("open-words-field");
  if (!isIPhone) await keyboardHears(phone);

  await phone.type(words);
  await phone.run("sign-in", { LAST: words.slice(words.lastIndexOf(" ") + 1) });
  await phone.run("own-profile", { HANDLE: handle });
});
