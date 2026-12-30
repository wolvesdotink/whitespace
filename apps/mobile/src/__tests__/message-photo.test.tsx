// A photo in a conversation, on made-up messages. The browser test sends one
// over a real hub.

import type { MessageLine, PhotoHalt } from "@whitespace/crypto";
import { png } from "@whitespace/crypto/test-png";
import { MESSAGES } from "@whitespace/i18n";
import { act, fireEvent, screen, waitFor, within } from "expo-router/testing-library";
import type { ImageRead } from "../images/read";
import { ConversationScreen } from "../messages/ConversationScreen";
import { GroupScreen } from "../messages/GroupScreen";
import type { AccountApi } from "../session/controller";
import { inSentence } from "../testing/fixtures";
import { memoryApi, NODE, OWN, profileOf } from "../testing/memoryApi";
import { memoryPhotos } from "../testing/memoryPhotos";
import { noMessages } from "../testing/noMessages";
import { renderScreens } from "../testing/screens";

const en = MESSAGES.en;
const ADA = "b".repeat(32);
const SIGHT = "c".repeat(64);
const PLACE = "d".repeat(64);

type Messages = Awaited<ReturnType<AccountApi["openMessages"]>>;
type Message = Extract<MessageLine, { kind: "message" }>;
const message = (more: Partial<Message>): Message => ({
  ...{ kind: "message", id: null, account: ADA, at: 1_800_000_000, text: "", replyTo: null },
  ...{ state: "received", ...more },
});
const photo = (content_id: string, locations = [PLACE]) => ({
  ...{ content_id, key: "k", size: 1, media_type: "image/jpeg", locations },
});

/**
 * The conversation with Ada that holds `lines`, or with `id` a group that Ada
 * started. `halt` stops what is sent, for a reason or for good.
 */
async function open(
  lines: Message[],
  halt?: { reason: PhotoHalt["reason"]; final?: boolean },
  id = "1",
) {
  const kit = memoryPhotos();
  const profiles = new Map([[ADA, profileOf(ADA, "ada", "Ada")]]);
  const memory = memoryApi({ profiles }, { photos: kit.kit });
  const written: { bytes: Uint8Array; mediaType: string; caption: string | undefined }[] = [];
  const group = id === "1" ? null : { founder: ADA, name: "Choir", full: false };
  const whose = group === null ? { with: ADA, group } : { with: null, group };
  const now = () => [
    { ...({ id, ...whose, state: "open", at: 1, unread: false } as const), lines: lines.length },
  ];
  const messages: Omit<Messages, "conversations"> & { conversations: ReturnType<typeof now> } = {
    ...noMessages,
    conversations: now(),
    lines: async (_, from, to) => lines.slice(from - 1, to),
    send: async (_, text, _to, words) => {
      words?.onWritten();
      return write({ text });
    },
    sendPhoto: async (_, { bytes, mediaType }, caption, words) => {
      words?.onWritten();
      written.push({ bytes, mediaType, caption });
      return write({ text: caption ?? "", photo: photo("own", []) });
    },
    uploadPhotos: async ({ onStart } = {}) => {
      const at = lines.findIndex(
        (line) => line.state === "waiting" && line.photo?.locations.length === 0,
      );
      const line = lines[at];
      if (line === undefined) return [];
      onStart?.(id, at + 1);
      const { reason, final } = halt ?? {};
      if (reason === undefined) lines[at] = { ...line, state: "sent", photo: photo("own") };
      else if (final === true) lines[at] = { ...line, state: "refused" };
      messages.conversations = now();
      return reason === undefined ? [] : [{ id, line: at + 1, reason }];
    },
  };
  function write(more: Partial<Message>) {
    lines.push(message({ account: OWN, state: "waiting", ...more }));
    messages.conversations = now();
    return lines.length;
  }
  const api: AccountApi = { ...memory.api, openMessages: async () => messages };
  await renderScreens(api, {
    index: () =>
      group === null ? (
        <ConversationScreen api={api} account={ADA} />
      ) : (
        <GroupScreen api={api} id={id} />
      ),
  });
  await screen.findByTestId("message-text");
  const loads = () => memory.requests.filter((one) => one.startsWith("GET /v1/objects/"));
  return { kit, loads, written, world: memory.world, change: (next: typeof halt) => (halt = next) };
}

const button = (name: string) => screen.getByRole("button", { name });
const press = (name: string) => fireEvent.press(button(name));
const own = () => within(screen.getByTestId("message"));

/** Picks a photo of this size and waits for its copy. */
async function choose(kit: Awaited<ReturnType<typeof open>>["kit"]) {
  const bytes = png(800, 1000, 1);
  kit.pick({ name: "a.png", blob: new Blob([bytes], { type: "image/png" }) });
  await press(en["storyWriter.addPhoto"]);
  await screen.findByTestId("chosen-photo");
}

it("loads a photo of somebody it never answered on a press only, and all once it wrote", async () => {
  const slow = "e".repeat(64);
  const { loads, world } = await open([
    message({ text: "A bridge.", photo: photo(SIGHT) }),
    message({ photo: photo(slow) }),
  ]);
  const stopped = (signal: AbortSignal) =>
    new Promise<ImageRead>((resolve) => {
      signal.addEventListener("abort", () => resolve({ kind: "aborted" }));
    });
  world.images.set(slow, stopped);
  const [asked] = await screen.findAllByRole("button", { name: en["node.show"] });
  if (asked === undefined) throw new Error("no question");
  expect(screen.getAllByText(en["messages.photo.asks"])).toHaveLength(2);
  // Also of the first in a row, which has no words to say it.
  expect(screen.getAllByLabelText(/^From .?Ada/)).toHaveLength(2);
  expect(screen.getByRole("img", { name: "A bridge." })).toBeOnTheScreen();
  expect(loads()).toEqual([]);

  await fireEvent.press(asked);
  await waitFor(() => expect(loads()).toEqual([`GET /v1/objects/${SIGHT}`]));
  await fireEvent.press(await screen.findByRole("button", { name: en["image.enlarge"] }));
  expect(await screen.findByTestId("photo-viewer")).toBeOnTheScreen();
  await press(en["image.close"]);

  await fireEvent.changeText(screen.getByTestId("message-text"), "Where is that?");
  await press(en["messages.send"]);
  await waitFor(() => expect(loads()).toHaveLength(2));
  expect(screen.queryByText(en["messages.photo.asks"])).toBeNull();
  // Another message does not start a slow one again.
  await fireEvent.changeText(screen.getByTestId("message-text"), "In the south?");
  await press(en["messages.send"]);
  expect(await screen.findByText("In the south?")).toBeOnTheScreen();
  expect(loads()).toHaveLength(2);
});

it("asks before a photo loads from somebody's own computer, also in a conversation it wrote in", async () => {
  const { loads } = await open([
    message({ account: OWN, text: "Show me.", state: "sent" }),
    message({ photo: photo(SIGHT, [NODE]) }),
  ]);
  expect(await screen.findByText(en["node.kept"])).toBeOnTheScreen();
  await press(en["node.show"]);
  expect(await screen.findByText(en["node.ask"], { exact: false })).toBeOnTheScreen();
  expect(loads()).toEqual([]);
  await press(en["node.yes"]);
  await waitFor(() => expect(loads()).toEqual([`GET /v1/objects/${SIGHT}`]));
});

it("sends the copy of the chosen photo with its description, and none that was taken out", async () => {
  const { kit, written } = await open([]);
  await choose(kit);
  expect(screen.getByText(/^The photo goes to .+ without the place/)).toBeOnTheScreen();
  await press(en["storyWriter.removePhoto"]);
  expect(screen.queryByTestId("chosen-photo")).toBeNull();
  expect(kit.revoked).toEqual(kit.made);
  expect(button(en["messages.send"])).toBeDisabled();

  await choose(kit);
  await fireEvent.changeText(screen.getByLabelText(en["messages.photo.label"]), "A lake.");
  await press(en["messages.send"]);
  expect(await screen.findByRole("img", { name: "A lake." })).toBeOnTheScreen();
  const copy = new Uint8Array((await kit.written[1]?.arrayBuffer()) ?? []);
  expect(written).toEqual([{ bytes: copy, mediaType: "image/jpeg", caption: "A lake." }]);
  expect(screen.queryByTestId("chosen-photo")).toBeNull();
  expect(kit.revoked).toEqual(kit.made);
  expect(screen.getByLabelText(en["messages.label"])).toHaveDisplayValue("");

  // A photo can go without words.
  await choose(kit);
  await press(en["messages.send"]);
  await waitFor(() => expect(written).toHaveLength(2));
});

it("shows an own photo from before its upload, and loads it no second time after it", async () => {
  const { kit, loads, change } = await open([], { reason: "network" });
  await choose(kit);
  await press(en["messages.send"]);
  expect(await screen.findByRole("button", { name: en["image.enlarge"] })).toBeOnTheScreen();
  change(undefined);
  await press(en["common.tryAgain"]);
  expect(await own().findByLabelText(/ Sent\.$/)).toBeOnTheScreen();
  expect(loads()).toHaveLength(1);
});

it("says why a chosen file is no photo", async () => {
  const { kit } = await open([]);
  kit.pick({ name: "notes.txt", blob: new Blob(["notes"], { type: "text/plain" }) });
  await press(en["storyWriter.addPhoto"]);
  expect(await screen.findByTestId("photo-refused")).toHaveTextContent("notes.txt", {
    exact: false,
  });
});

it("says why a photo is not on its way, tries it again, and says when it never will be", async () => {
  const { kit, change } = await open([], { reason: "network" });
  await choose(kit);
  await press(en["messages.send"]);
  expect(await screen.findByText(en["compose.wait.network"])).toBeOnTheScreen();
  expect(own().getByLabelText(/Not sent yet\.$/)).toBeOnTheScreen();

  change({ reason: "storage_full", final: true });
  await act(() => press(en["common.tryAgain"]));
  const never = `Whitespace did not take this photo, so ${inSentence("Ada")} did not get the message.`;
  expect(await own().findByText(never, { exact: false })).toBeOnTheScreen();
  expect(own().getByText(en["messages.photo.noRoom"])).toBeOnTheScreen();
  expect(screen.queryByRole("button", { name: en["common.tryAgain"] })).toBeNull();
});

it("sends a photo to a group, and names nobody when it goes nowhere", async () => {
  const { kit, written } = await open([], { reason: "storage_full", final: true }, "7".repeat(64));
  await choose(kit);
  expect(screen.getByText(en["messages.group.photo.about"])).toBeOnTheScreen();
  await fireEvent.changeText(screen.getByLabelText(en["messages.photo.label"]), "A lake.");
  await press(en["messages.send"]);
  expect(await own().findByText(/so nobody got the message\.$/)).toBeOnTheScreen();
  expect(written).toMatchObject([{ mediaType: "image/jpeg", caption: "A lake." }]);
  expect(screen.queryByTestId("chosen-photo")).toBeNull();
});
