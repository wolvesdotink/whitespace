// What a phone keeps of the words not sent once the system ends the app, and
// what the next start says of a post or a story that this cut off.

import { render } from "@testing-library/react-native";
import { loadCrypto } from "@whitespace/crypto";
import { png } from "@whitespace/crypto/test-png";
import { MESSAGES } from "@whitespace/i18n";
import { act, fireEvent, screen, waitFor } from "expo-router/testing-library";
import { Activity } from "react";
import { Text } from "react-native";
import { type CommentMode, useCommentMode } from "../comments/CommentWriter";
import { AccountNotices } from "../devices/AccountNotices";
import type { RecordingKit } from "../recordings/prepare";
import { ReportsScreen } from "../reports/ReportsScreen";
import type { AccountApi } from "../session/controller";
import type { SessionEnvironment } from "../session/environment-types";
import { SessionEnvironmentContext, SessionProvider, useSession } from "../session/SessionProvider";
import { endStores, storesFor } from "../state/accountStores";
import { storedWords } from "../state/keptWords";
import { StatementsScreen } from "../statements/StatementsScreen";
import { P, press, renderComments, world, write } from "../testing/comments";
import { fakeHub } from "../testing/fakeHub";
import { flush } from "../testing/manualClock";
import { memoryApi, OWN, type PublishStep, refused } from "../testing/memoryApi";
import { memoryPhotos } from "../testing/memoryPhotos";
import { memoryStorage } from "../testing/memoryStorage";
import { noMessages } from "../testing/noMessages";
import { renderScreens, turnApp as turn } from "../testing/screens";
import { environmentFor, newDevice, startedController } from "../testing/session";

const en = MESSAGES.en;

/** A run of the app on what the run with the storage `before` left on the phone when it ended. */
function start(
  before = memoryStorage(),
  more: Parameters<typeof memoryApi>[0] = {},
  recordings?: RecordingKit,
) {
  const KEY = "whitespace.unsentWords";
  const storage = memoryStorage();
  storage.setItem(KEY, before.getItem(KEY) ?? "null");
  const kept = storedWords(storage).of(OWN);
  const memory = memoryApi(
    { ...world(), ...more },
    { kept, photos: memoryPhotos().kit, ...(recordings && { recordings }) },
  );
  return { memory, storage, ...storesFor(memory.api) };
}

/** The words of messages that a device holds, and what gives them to the conversations of `api`. */
function sealedWords() {
  const words = new Map<string, string>();
  const messages: typeof noMessages = {
    ...noMessages,
    unsent: async () =>
      Object.fromEntries([...words].map(([name, text]) => [name, { text, at: 1 }])),
    keepUnsent: async (all) => {
      const kept = [...words].map(([name, text]) => [name, { text, at: 1 }] as const);
      for (const [name, text] of all(Object.fromEntries(kept))) words.set(name, text);
    },
  };
  const holdFor = (api: AccountApi) =>
    void Object.assign(api, { openMessages: async () => messages });
  return { words, holdFor };
}

type Stores = ReturnType<typeof start>;
const FILM = { name: "sea.mp4", blob: new Blob(["sea"]) };

const notices = ({ memory }: ReturnType<typeof start>) =>
  renderScreens(memory.api, {
    index: () => <AccountNotices api={memory.api} onShown={() => {}} onStopped={() => {}} />,
    create: () => <Text>composer</Text>,
  });

it("keeps the text of a post and a story, with the language, the label, the page, the comments, the topic and the place of the post, and says nothing of it", async () => {
  const first = start();
  const words = { text: "Hello there", language: "de", paidPartnership: true };
  for (const store of [first.draft, first.storyDraft]) {
    store.setText("H");
    store.setText(words.text);
    store.setLanguage("de");
    store.setPaidPartnership(true);
  }
  const partnership = { id: "1".repeat(32), name: "Studio North" };
  first.storyDraft.setPartnership(partnership);
  const page = {
    id: "b1",
    name: "",
    readers: "members",
    publicAt: null,
    publicWithPart: false,
    takesPosts: true,
  } as const;
  first.draft.setPage("project", page);
  first.draft.setCommentsFrom("followers");
  first.draft.setTopic("music");
  const area = { id: "q2079", within: "de-sn", name: { en: "Leipzig", de: "Leipzig" } };
  first.draft.setArea(area);
  await turn("background");
  const next = start(first.storage);
  const unread = { organisation: null, project: page.id };
  expect(next.draft.getSnapshot()).toMatchObject({
    ...words,
    unread,
    commentsFrom: "followers",
    topic: "music",
    area,
  });
  expect(next.storyDraft.getSnapshot()).toMatchObject({ ...words, partnership });
  expect(next.kept.getSnapshot()).toEqual([]);
});

it.each<[string, PublishStep, "no" | "maybe"]>([
  ["did not go out", { kind: "hang" }, "no"],
  ["may be published", { kind: "stored_then_lost" }, "maybe"],
])(
  "says after a start that a post %s and that its photo is gone, until the person reads it",
  async (_, step, sent) => {
    const first = start();
    first.draft.setText("On its way");
    await first.draft.addPhotos([{ name: "hill.png", blob: new Blob([png(160, 120, 1)]) }]);
    first.memory.publishSteps(step);
    // A locked iPhone takes no write. The next one makes up for it.
    jest.spyOn(first.storage, "setItem").mockImplementationOnce(() => {
      throw new Error("locked");
    });
    void first.draft.publish("en");
    await flush();
    await turn("active");
    const next = start(first.storage);
    endStores(first.memory.api);
    await notices(next);
    expect(await screen.findByText(en[`cutOff.post.${sent}`])).toBeOnTheScreen();
    expect(screen.getByText(en["cutOff.photos"])).toBeOnTheScreen();
    expect(next.draft.getSnapshot()).toMatchObject({ text: "On its way", photos: [] });
    // Writing on is no answer to the notice: the next start says it again.
    await act(async () => next.draft.setText("On its way!"));
    await turn("background");
    expect(start(next.storage).kept.getSnapshot()).toMatchObject([
      { name: "post", sent, photos: 1 },
    ]);
    await fireEvent.press(screen.getByRole("button", { name: en["cutOff.open"] }));
    expect(screen.getByText("composer")).toBeOnTheScreen();
    expect(start(next.storage).kept.getSnapshot()).toEqual([]);
  },
);

describe("while the person writes", () => {
  beforeEach(() => jest.useFakeTimers());
  afterEach(() => jest.useRealTimers());
  const rest = () => jest.advanceTimersByTime(60_000);

  it("keeps the text once they rest, so that a crash takes little", () => {
    const first = start();
    first.draft.setText("A");
    first.draft.setText("A post");
    first.storyDraft.setText("A");
    first.storyDraft.setText("A story");
    rest();
    const next = start(first.storage);
    expect(next.draft.getSnapshot().text).toBe("A post");
    expect(next.storyDraft.getSnapshot().text).toBe("A story");
  });

  it.each([
    ["was published", ({ draft }: ReturnType<typeof start>) => draft.publish("en")],
    ["was deleted", ({ draft }: ReturnType<typeof start>) => draft.setText("")],
  ])("brings back nothing of a post that %s", async (_, go) => {
    const first = start();
    first.draft.setText("A");
    first.draft.setText("A post");
    await go(first);
    rest();
    expect(start(first.storage).kept.read("post").text).toBe("");
  });

  it("writes no more once the session ended", () => {
    const first = start();
    first.draft.setText("A");
    first.draft.setText("A post");
    endStores(first.memory.api);
    first.storage.removeItem("whitespace.unsentWords");
    rest();
    expect(first.storage.getItem("whitespace.unsentWords")).toBeNull();
  });
});

it.each([
  ["a post", (store: Stores) => void store.draft.addRecording(FILM)],
  ["a story", (store: Stores) => void store.storyDraft.addVideo(FILM)],
])("brings the words of %s back without its video, and says so", async (_, add) => {
  const never = () => new Promise<null>(() => {});
  const kit = { stories: true, pick: never, copy: never, poster: never };
  const first = start(memoryStorage(), {}, kit);
  first.draft.setText("The sea");
  first.storyDraft.setText("The sea");
  add(first);
  await turn("background");
  const next = start(first.storage);
  await notices(next);
  expect(await screen.findByText(en["cutOff.recording"])).toBeOnTheScreen();
  expect(next.draft.getSnapshot()).toMatchObject({ text: "The sea", recording: null });
  expect(next.storyDraft.getSnapshot()).toMatchObject({ kind: "text", text: "The sea" });
});

it("keeps nothing of a post and a story that went out behind other apps", async () => {
  const first = start();
  first.draft.setText("A post");
  first.storyDraft.setText("A story");
  await turn("background");
  await first.draft.publish("en");
  await first.storyDraft.publish("en", { set: () => {} });
  const next = start(first.storage);
  expect(next.draft.getSnapshot().text + next.storyDraft.getSnapshot().text).toBe("");
  expect(next.kept.getSnapshot()).toEqual([]);
});

it("says that a story on its way may be published, until the person dismisses it", async () => {
  const first = start();
  first.storyDraft.setText("A story");
  first.memory.queue("publishStory", new Promise(() => {}));
  void first.storyDraft.publish("en", { set: () => {} });
  const next = start(first.storage);
  await notices(next);
  expect(await screen.findByText(en["cutOff.story.maybe"])).toBeOnTheScreen();
  await fireEvent.press(screen.getByRole("button", { name: en["devices.dismiss"] }));
  next.storyDraft.setText("A story!");
  await turn("background");
  const last = start(next.storage);
  expect(last.storyDraft.getSnapshot()).toMatchObject({ text: "A story!" });
  expect(last.kept.getSnapshot()).toEqual([]);
});

it("holds no words in the storage of a blocked device, until the block is lifted", async () => {
  const run = start();
  const own = { id: "own", own: true, signedInAt: 1, newUntil: null, endedAt: null };
  const { words, holdFor } = sealedWords();
  holdFor(run.memory.api);
  await run.conversations.look();
  run.conversations.write("ada", " A message");
  const stored = () =>
    start(run.storage).draft.getSnapshot().text + (words.get("ada") ?? "never kept");
  run.draft.setText("A post");
  run.memory.world.devices = [{ ...own, pausedUntil: 1_800_086_400 }];
  await notices(run);
  expect(stored()).toBe("");
  run.memory.world.devices = [{ ...own, pausedUntil: null }];
  await turn("active");
  expect(stored()).toBe("A post A message");
  run.memory.queue("readDevices", refused({ kind: "device_not_accepted" }));
  await turn("active");
  await turn("background");
  expect(stored()).toBe("");
});

it("keeps a comment under its post until it is sent", async () => {
  const first = start();
  await renderComments(first.memory);
  await write("A start");
  await turn("background");
  const next = start(first.storage);
  await renderComments(next.memory);
  expect(await screen.findByLabelText(en["comments.label"])).toHaveProp("value", "A start");
  expect(screen.queryByText(en["cutOff.comment"])).toBeNull();
  next.memory.queue("sendComment", new Promise(() => {}));
  await press(en["comments.send"]);

  const last = start(next.storage);
  await renderComments(last.memory);
  expect(await screen.findByText(en["cutOff.comment"])).toBeOnTheScreen();
  await write("A start, and more");
  await turn("background");
  const kept = { text: "A start, and more", sent: "maybe" };
  expect(start(last.storage).kept.read(`comment:${P}`)).toMatchObject(kept);
  await press(en["comments.send"]);
  expect(start(last.storage).kept.read(`comment:${P}`)).toMatchObject({ text: "" });
});

it("keeps a complaint for the next start, and one about a report, which speaks of somebody else, for this one alone", async () => {
  const complaint = { state: "possible" } as const;
  const decision = { decided_at: 1, automated: false, ground: "guideline", complaint } as const;
  const more: Parameters<typeof start>[1] = {
    statements: [
      {
        ...{ ...decision, case_id: "9".repeat(32), outcome: "removed", rule: "hate", law: null },
        ...{ reach: "platform", ends_at: null, started_by: "report", media_delisted: false },
        ...{ content: { kind: "post", author: OWN, post_id: P }, explanation: "Hateful." },
      },
    ],
    reports: [
      {
        ...{ report_id: "3".repeat(32), received_at: 1, category: "hate", post_id: P },
        decision: { ...decision, outcome: "no_action" },
      },
    ],
  };
  const first = start(undefined, more);
  const open = async (run: typeof first, page: "statements" | "reports") => {
    const Page = page === "statements" ? StatementsScreen : ReportsScreen;
    await renderScreens(run.memory.api, { index: () => <Page api={run.memory.api} /> });
    await screen.findByTestId("statement-complaint");
    return screen.queryByLabelText(en["complaint.label"]);
  };
  for (const page of ["statements", "reports"] as const) {
    expect(await open(first, page)).toBeNull();
    await fireEvent.press(screen.getByRole("button", { name: /^Complain about/ }));
    await fireEvent.changeText(screen.getByLabelText(en["complaint.label"]), `Of ${page}`);
    expect(await open(first, page)).toHaveProp("value", `Of ${page}`);
  }
  await turn("background");
  const next = start(first.storage, more);
  expect(await open(next, "reports")).toBeNull();
  expect(await open(next, "statements")).toHaveProp("value", "Of statements");
  await press(en["complaint.send"]);
  expect(next.memory.complaints).toMatchObject([{ explanation: "Of statements" }]);
  await turn("background");
  expect(await open(start(next.storage, more), "statements")).toBeNull();
});

type Screens = {
  readonly session: ReturnType<typeof useSession>;
  readonly api: AccountApi;
  readonly mode: CommentMode;
};
const { signal } = new AbortController();
const nothing = () => {};

function Field({ api, onDraw }: { api: AccountApi; onDraw: (screens: Screens) => void }) {
  onDraw({ session: useSession(), api, mode: useCommentMode(api, P, signal, nothing, nothing) });
  return null;
}

function App({ onDraw }: { onDraw: (screens: Screens) => void }) {
  const { state } = useSession();
  return state.status === "signed_in" ? <Field api={state.api} onDraw={onDraw} /> : null;
}

/** The app's session with a comment field, on a signed-in device. */
async function open(environment: SessionEnvironment) {
  const drawn: Screens[] = [];
  const tree = (shown: "visible" | "hidden") => (
    <SessionEnvironmentContext value={() => environment}>
      <Activity mode={shown}>
        <SessionProvider>
          <App onDraw={(screens) => drawn.push(screens)} />
        </SessionProvider>
      </Activity>
    </SessionEnvironmentContext>
  );
  const { rerender, unmount } = await render(tree("visible"));
  await waitFor(() => expect(drawn).not.toEqual([]));
  const last = () => {
    const screens = drawn.at(-1);
    if (screens === undefined) throw new Error("nothing drawn");
    return screens;
  };
  return {
    draft: storesFor(last().api).draft,
    api: last().api,
    messages: storesFor(last().api).conversations,
    signOut: () => act(() => last().session.actions.signOut()),
    comment: () => last().mode.text,
    write: (text: string) => act(async () => last().mode.changeText(text)),
    /** React may undo the effects of a tree and run them again. */
    again: async () => {
      await rerender(tree("hidden"));
      await rerender(tree("visible"));
    },
    unmount,
  };
}

it("keeps the words when Android builds the screens anew, and the old ones bring none back", async () => {
  const crypto = await loadCrypto();
  const root = crypto.generateRootKey();
  const device = newDevice();
  const hub = { fetch: fakeHub(crypto).fetch, hubRootKey: root.verifyingKey };
  const environment = environmentFor(device, hub);
  const maker = await startedController(environment);
  await maker.create();
  const state = maker.getState();
  if (state.status !== "signed_in") throw new Error("not signed in");
  maker.dispose();

  const old = await open(environment);
  await old.again();
  old.draft.setText("A post");
  await old.write("A comment");
  const { holdFor } = sealedWords();
  holdFor(old.api);
  await old.messages.look();
  old.messages.write("ada", "A message");
  await turn("background");
  await old.unmount();
  old.messages.write("ada", "A late word");
  await turn("background");
  const now = await open(environment);
  holdFor(now.api);
  await now.messages.look();
  expect(now.messages.draftOf("ada")).toBe("A message");
  expect(now.draft.getSnapshot().text).toBe("A post");
  expect(now.comment()).toBe("A comment");

  await now.signOut();
  old.draft.setText("");
  old.draft.setText("A late word");
  await turn("background");
  expect(device.kept.of(state.account).read()).toBeNull();
});
