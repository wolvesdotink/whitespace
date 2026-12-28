// The keys lie sealed under a key of the phone's key store. Only a new
// process shows that they open again.

import { hubAccountOf } from "../../support/hub";
import { signUp } from "../account";
import { expect, test } from "../phone";

test("an account is still there after the app ended", async ({ phone, hub }) => {
  const { handle } = await signUp(phone);
  await hubAccountOf(hub.url, handle);
  const before = await phone.process();
  await phone.run("open-again");
  expect(await phone.process(), "the app is a new process").not.toBe(before);
  await phone.run("own-profile", { HANDLE: handle });
});
