import { fireEvent, screen, waitFor, within } from "@testing-library/react-native";
import type { MESSAGES } from "@whitespace/i18n";

type Texts = (typeof MESSAGES)["en" | "de"];

const press = async (name: string) => fireEvent.press(await screen.findByRole("button", { name }));

/** On the recovery step: goes on without the words, so the device keeps the root key. */
export async function putPhraseOff(m: Texts): Promise<void> {
  await press(m["recovery.later"]);
  await press(m["recovery.confirmGoOn"]);
}

/**
 * On the recovery step: shows the words and types them back, up to the
 * button that checks them. Resolves the words.
 */
export async function typePhrase(m: Texts): Promise<string> {
  await press(m["recovery.show"]);
  const words = within(await screen.findByTestId("recovery-words")).getAllByText(/^[a-z]+$/);
  const phrase = words.map((word) => String(word.props["children"])).join(" ");
  await press(m["recovery.written"]);
  await fireEvent.changeText(screen.getByTestId("phrase"), phrase);
  return phrase;
}

/** On the account screen, with the question open: signs out once the app knows what to say. */
export async function confirmSignOut(m: Texts): Promise<void> {
  const name = m["account.signOut"];
  const confirm = () => within(screen.getByTestId("confirm")).getByRole("button", { name });
  await waitFor(() => expect(confirm()).toBeEnabled());
  await fireEvent.press(confirm());
}
