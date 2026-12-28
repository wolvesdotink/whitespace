// The messages of the phone's own client core, against the one of the web, and
// what the phone keeps of them after the app ended.

import { loadCrypto, MemoryMessageStore, Messages } from "@whitespace/crypto";
import { imageAuthor } from "@whitespace/crypto/test-author";
import { newProfile } from "../../support/app";
import { hubAccountOf } from "../../support/hub";
import { signUp } from "../account";
import { expect, test } from "../phone";

test("two people write to each other, and the phone keeps what they wrote", async ({
  phone,
  hub,
}) => {
  const crypto = await loadCrypto();
  const ada = newProfile("Ada");
  const { client, session } = await imageAuthor(crypto, hub, ada);
  const viewer = crypto.createViewerState(hub.rootKey);
  const store = new MemoryMessageStore();
  const messages = await Messages.open({ crypto, client, session, viewer, store });
  const sync = async () => expect(await messages.sync()).toBeNull();
  // From now on there is a device to write to.
  await sync();

  const { handle } = await signUp(phone);
  await phone.run("open-person", { HANDLE: ada.handle, NAME: ada.name });
  await phone.run("write-message", { WORDS: "Hello Ada" });
  await sync();
  const [chat] = messages.conversations;
  if (chat === undefined) throw new Error("Ada has no conversation");
  expect(await messages.lines(chat.id, 1, 9)).toMatchObject([
    { kind: "message", text: "Hello Ada", account: await hubAccountOf(hub.url, handle) },
  ]);
  await messages.send(chat.id, "Hello Robin");
  await sync();
  await phone.run("hear", { WORDS: "Hello Robin" });

  await phone.stop();
  await messages.send(chat.id, "Are you there");
  await sync();
  await phone.run("open-again");
  await phone.run("open-chat", { NAME: ada.name });
  for (const WORDS of ["Hello Ada", "Hello Robin", "Are you there"]) {
    await phone.run("hear", { WORDS });
  }
});
