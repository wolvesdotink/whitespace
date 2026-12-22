import { MESSAGES } from "@whitespace/i18n";
import { act, fireEvent, screen } from "expo-router/testing-library";
import { useState } from "react";
import { Pressable } from "react-native";
import { ReadersScreen } from "../account/Readers";
import type { AccountApi } from "../session/controller";
import { deferred, memoryApi, refused } from "../testing/memoryApi";
import { renderScreens } from "../testing/screens";

const en = MESSAGES.en;
const choice = (name: string, selected: boolean) => screen.findByRole("button", { name, selected });

async function open() {
  const memory = memoryApi();
  await renderScreens(memory.api, { index: () => <ReadersScreen api={memory.api} /> }, "/");
  await choice(en["readers.everybody"], true);
  return memory;
}

it("saves a press at once and shows the choice as made only once the hub confirmed it", async () => {
  const memory = await open();
  const answer = deferred<{ ok: true; value: "signed_in" }>();
  memory.queue("setReaders", answer.promise);
  await fireEvent.press(await choice(en["readers.signedIn"], false));
  expect(memory.requests).toEqual(["GET /identity/readers", "PUT /identity/readers signed_in"]);
  expect(screen.getByText(en["readers.saving"])).toBeOnTheScreen();
  await choice(en["readers.everybody"], true);
  answer.resolve({ ok: true, value: "signed_in" });
  await choice(en["readers.signedIn"], true);
  expect(screen.getByTestId("readers-now")).toHaveTextContent(en["readers.nowSignedIn"]);
});

it("asks the hub what it holds after a lost answer, and shows no choice until it knows", async () => {
  const memory = await open();
  const lost = refused({ kind: "unreachable" });
  // The hub took this one, and only its answer was lost.
  memory.queue("setReaders", lost);
  memory.queue("readReaders", { ok: true, value: "signed_in" });
  await fireEvent.press(await choice(en["readers.signedIn"], false));
  await choice(en["readers.signedIn"], true);
  expect(screen.queryByText(en["common.tryAgain"])).toBeNull();

  memory.queue("setReaders", lost);
  memory.queue("readReaders", lost);
  await fireEvent.press(await choice(en["readers.everybody"], false));
  const again = await screen.findByRole("button", { name: en["common.tryAgain"] });
  await choice(en["readers.signedIn"], false);
  await choice(en["readers.everybody"], false);
  await fireEvent.press(again);
  await choice(en["readers.everybody"], true);
  expect(memory.requests.at(-1)).toBe("PUT /identity/readers everybody");
});

it("sends one save at a time", async () => {
  const memory = await open();
  memory.queue("setReaders", deferred<never>().promise);
  const press = await choice(en["readers.signedIn"], false);
  await act(async () => {
    fireEvent.press(press);
    fireEvent.press(press);
  });
  expect(memory.requests).toEqual(["GET /identity/readers", "PUT /identity/readers signed_in"]);
});

function TwoSessions({ before, after }: { before: AccountApi; after: AccountApi }) {
  const [api, setApi] = useState(before);
  return (
    <>
      <Pressable testID="replace" onPress={() => setApi(after)} />
      <ReadersScreen api={api} />
    </>
  );
}

it("takes no answer that comes after a new session replaced the one that asked", async () => {
  const [before, after] = [memoryApi(), memoryApi()];
  const late = deferred<{ ok: true; value: "signed_in" }>();
  before.queue("setReaders", late.promise);
  const index = () => <TwoSessions before={before.api} after={after.api} />;
  await renderScreens(before.api, { index }, "/");
  await choice(en["readers.everybody"], true);
  await fireEvent.press(await choice(en["readers.signedIn"], false));
  await fireEvent.press(screen.getByTestId("replace"));
  expect(after.requests).toEqual(["GET /identity/readers"]);
  await act(async () => late.resolve({ ok: true, value: "signed_in" }));
  await choice(en["readers.everybody"], true);
  expect(screen.getByTestId("announcements")).toHaveTextContent("");
});
