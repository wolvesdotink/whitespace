// A link to a page of ours in another app of the phone: Android gives it to the
// app, which opens that page, also when it did not run.

import { loadCrypto } from "@whitespace/crypto";
import { imageAuthor } from "@whitespace/crypto/test-author";
import { newProfile } from "../../support/app";
import { signUp } from "../account";
import { expect, test } from "../phone";

const POST = "Low tide at seven.";

test("a shared link opens its page in the app", async ({ phone, hub }) => {
  const ada = newProfile("Ada");
  const { publish } = await imageAuthor(await loadCrypto(), hub, ada);
  const posted = await publish(POST, []);
  if (posted.kind !== "published") throw new Error(`the post is ${posted.kind}`);
  await signUp(phone);

  await phone.stop();
  await phone.openLink(`/u/${ada.handle}`);
  await phone.run("person-shows", { NAME: ada.name, POST });

  const before = await phone.process();
  await phone.openLink(`/post-comments/${posted.postId}`);
  await phone.run("comments-show", { POST });
  expect(await phone.process(), "the app went on").toBe(before);
});
