// An account that a flow makes on the phone, as a person does.

import { newProfile, type Profile } from "../support/app";
import { expect, type Phone } from "./phone";

export interface PhoneAccount extends Profile {
  /** The 24 words, as somebody has them on paper. */
  readonly words: string;
}

/** Signs up in an app that was just installed. Ends on the home tab. */
export async function signUp(phone: Phone): Promise<PhoneAccount> {
  const profile = newProfile();
  await phone.run("install");
  await phone.run("sign-up");
  const words = await phone.words();
  expect(words, "the recovery phrase on the screen").toHaveLength(24);
  await phone.run("keep-words", {
    WORDS: words.join(" "),
    HANDLE: profile.handle,
    NAME: profile.name,
  });
  return { ...profile, words: words.join(" ") };
}
