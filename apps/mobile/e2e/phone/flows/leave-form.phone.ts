// Android's own ways back and its dialog. Jest stands in for both, and a
// browser asks in its own words.

import { signUp } from "../account";
import { test } from "../phone";

test("Android's ways back ask before the words of a form go", async ({ phone }) => {
  const { name } = await signUp(phone);
  await phone.run("leave-form", { NAME: name, MORE: "son", TYPED: `${name}son` });
});
