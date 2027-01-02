// What an account leaves on the phone once it signed out: Jest stands in for
// the files and the key store.

import { basename } from "node:path";
import { signUp } from "../account";
import { expect, isIPhone, type Phone, test } from "../phone";

/** What the app stored and what it kept of the hub's answers. */
async function kept(phone: Phone): Promise<string[]> {
  const files = await phone.files();
  return files.filter((file) => /\/(vault|http-cache)\//.test(file)).map((file) => basename(file));
}

test("signing out takes the account off the phone", async ({ phone }) => {
  await signUp(phone);
  expect(await kept(phone)).toContain("account");
  await phone.run("sign-out");
  await phone.run("open-new");
  // The store, which is empty now, and on an Android its key, wrapped by
  // Android's. An iPhone has it in the Keychain. The other key is made when it
  // has to seal a key to an account, and none is here.
  expect(await kept(phone)).toEqual(["journal", ...(isIPhone ? [] : [".key-device"])]);
});
