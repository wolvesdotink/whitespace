// The video or the sound of a post or a story being written: which files its
// draft holds and lets go, what it says of a picture it cannot take, and
// where a refusal of it belongs. The browser suite picks real files.

import { png } from "@whitespace/crypto/test-png";
import { MESSAGES } from "@whitespace/i18n";
import { router, Stack } from "expo-router";
import { act, fireEvent, screen, waitFor, within } from "expo-router/testing-library";
import { ComposeScreen } from "../compose/ComposeScreen";
import { placeOf } from "../compose/refusals";
import type {
  NoRoom,
  Poster,
  RecordingCopy,
  RecordingKit,
  RecordingRefusal,
  RecordingUse,
} from "../recordings/prepare";
import { shapeFits } from "../recordings/prepare";
import type { AccountApi } from "../session/controller";
import { endStores, storesFor } from "../state/accountStores";
import { MAX_PHOTOS, unfinished } from "../state/draft";
import type { StoryDraftStore } from "../state/storyDraft";
import { StoryWriter } from "../stories/StoryWriter";
import { flush } from "../testing/manualClock";
import { deferred, type ImageStoryStep, memoryApi, OWN, OWN_NODE } from "../testing/memoryApi";
import { memoryPhotos } from "../testing/memoryPhotos";
import { renderScreens } from "../testing/screens";

jest.mock("../node/open", () => ({ OWN_COMPUTER_OPEN: true }));

const { en } = MESSAGES;
const PICKED = { name: "walk.mp4", blob: new Blob(["walk"]) };

/** A kit whose copy ends when the test says so, with the addresses still in use. */
function setup(stories = false) {
  const held = new Set<string>();
  const file = (uri: string) => {
    held.add(uri);
    return { uri, contentId: uri, blob: new Blob([uri]), release: () => held.delete(uri) };
  };
  const picture = { width: 320, height: 240 };
  const facts = { size: 4, durationMillis: 20_000, picture, hiddenStart: false };
  let done = (_: RecordingCopy | RecordingRefusal | NoRoom) => {};
  let share = (_: number, _converted?: boolean) => {};
  const poster = jest.fn(
    async (_: RecordingCopy, seconds: number): Promise<Poster | null> => ({
      ...file(`picture at ${seconds}`),
      ...picture,
    }),
  );
  const kit: RecordingKit = {
    stories,
    pick: async () => PICKED,
    copy: (_file, _use, _signal, onShare) =>
      new Promise((resolve) => {
        done = resolve;
        share = onShare;
      }),
    poster,
  };
  const photos = memoryPhotos();
  const memory = memoryApi({}, { photos: photos.kit, recordings: kit });
  const { api } = memory;
  const { draft, storyDraft } = storesFor(api);
  return {
    memory,
    photos,
    api,
    draft,
    storyDraft,
    poster,
    held: () => [...held],
    /** The copy is ready: a video of the size `shown`, or a sound for `null`. */
    finish: async (shown: RecordingCopy["picture"] = picture) => {
      done({ ...facts, picture: shown, ...file("copy") });
      await flush();
    },
    share: (...told: Parameters<typeof share>) => share(...told),
    refuse: async (why: RecordingRefusal | NoRoom = "hdr") => {
      done(why);
      await flush();
    },
  };
}

it("suggests a picture from a tenth of the video, and lets go of the one it replaces", async () => {
  const { draft, held, finish, poster } = setup();
  draft.setText("A walk");
  void draft.addRecording(PICKED);
  expect(await draft.publish(null)).toBe(false);
  await finish();
  expect(held()).toEqual(["copy", "picture at 2"]);
  draft.setWords("A walk.");
  draft.setRights(true);
  const chosen = draft.choosePicture(7);
  // The post waits for the picture the person chose.
  expect(await draft.publish(null)).toBe(false);
  await chosen;
  expect(held()).toEqual(["copy", "picture at 7"]);
  // The platform makes no picture there: the video keeps the one it has.
  poster.mockResolvedValueOnce(null);
  await draft.choosePicture(8);
  expect(held()).toEqual(["copy", "picture at 7"]);
  expect(draft.getSnapshot().recording).toMatchObject({
    words: "A walk.",
    copy: { poster: { uri: "picture at 7" } },
  });
  expect(unfinished(draft.getSnapshot())).toBe(true);
});

it("leaves no file behind once the recording is out of the draft, also in the middle of a copy", async () => {
  const { draft, held, finish, api } = setup();
  void draft.addRecording(PICKED);
  draft.removeRecording();
  await finish();
  expect(draft.getSnapshot()).toMatchObject({ recording: null, refused: [] });
  expect(held()).toEqual([]);

  void draft.addRecording(PICKED);
  await finish();
  expect(held()).toHaveLength(2);
  endStores(api);
  expect(held()).toEqual([]);
});

it("takes a video that it uploaded back from Whitespace as the person removes it", async () => {
  const { draft, storyDraft, memory, finish } = setup();
  const back = () => memory.requests.filter((request) => request.startsWith("DELETE"));
  const waits = { kind: "retry", reason: "scan_pending", after: 5 } as const;
  // One that never left the device.
  void draft.addRecording(PICKED);
  await finish();
  draft.removeRecording();
  expect(back()).toEqual([]);

  void draft.addRecording(PICKED);
  await finish();
  draft.setWords("A walk.");
  draft.setRights(true);
  memory.publishSteps(waits);
  void draft.publish("en");
  await waitFor(() =>
    expect(draft.getSnapshot().publishing).toMatchObject({ checking: true, progress: null }),
  );
  draft.stop();
  draft.removeRecording();
  expect(back()).toEqual(["DELETE /media/scans/16/copy"]);

  void storyDraft.addVideo(PICKED);
  await finish();
  storyDraft.setAltText("A walk.");
  storyDraft.setRights(true);
  memory.imageStorySteps({ ...waits, signed: false });
  void storyDraft.publish("en", { set: jest.fn() });
  await flush();
  storyDraft.stop();
  storyDraft.removeMedia();
  expect(back()).toEqual(["DELETE /media/scans/16/copy", "DELETE /media/scans/16/copy"]);
});

it("begins the next draft of a part with the files of the last one, and uploads only what is new", async () => {
  const { api, memory, finish } = setup();
  const { partDrafts, partStories } = storesFor(api);
  const part = { request: "1f".repeat(16), number: 1, part: 0, organisation: null, isPaid: false };
  const uploads = () => memory.requests.filter((sent) => sent.startsWith("POST /v1/uploads"));
  const post = partDrafts.of("post", part);
  void post.addRecording(PICKED);
  await finish();
  post.setWords("A walk.");
  post.setRights(true);
  expect(await post.publish("en")).toBe(true);
  expect(uploads()).toHaveLength(2);
  await post.choosePicture(7);
  // The words and the tick are still there.
  expect(await post.publish("en")).toBe(true);
  expect(uploads().slice(2)).toEqual(["POST /v1/uploads picture at 7"]);

  const story = partStories.of("story", part);
  void story.addVideo(PICKED);
  await finish();
  story.setRights(true);
  const publish = () => story.publish("en", { set: jest.fn() });
  expect(await publish()).toBe(true);
  story.setWords({ text: "Dawn" });
  expect(await publish()).toBe(true);
  expect(memory.videoStoryRuns.at(-1)?.resumable?.uploads).toEqual({ copy: { step: "held" } });
});

const NORTH = { id: "a".repeat(32), name: "North", language: null, manages: true };
it.each([
  [
    "the connected computer",
    null,
    { ok: true, value: OWN_NODE },
    /^This file goes to the connected/,
  ],
  ["no computer", null, { ok: true, value: null }, null],
  [
    "a computer that an editor cannot read",
    NORTH,
    { ok: false, problem: { kind: "unexpected" } },
    /^If the organisation has connected a computer/,
  ],
] as const)(
  "says before a file is sent that it waits at Whitespace first: %s",
  async (_, voice, answer, said) => {
    const { api, draft, storyDraft, memory, finish } = setup(true);
    for (const [store, show] of [
      [draft, () => <ComposeScreen api={api} />],
      [storyDraft, () => <StoryWriter api={api} />],
    ] as const) {
      memory.queue("readNode", answer);
      if (voice !== null) store.setVoice(voice);
      await renderScreens(api, { index: show }, "/");
      expect(screen.queryByTestId("compose-recording-computer")).toBeNull();
      await act(async () => {
        void ("addVideo" in store ? store.addVideo(PICKED) : store.addRecording(PICKED));
        await finish();
      });
      const notice = screen.queryByTestId("compose-recording-computer");
      if (said === null) expect(notice).toBeNull();
      else expect(notice).toHaveTextContent(said);
    }
    expect(memory.requests).toContain(
      `GET /media/nodes${voice === null ? "" : `?organisation=${NORTH.id}`}`,
    );
  },
);

it("says no more that a file goes to the computer once the person disconnected it on another screen", async () => {
  const { api, draft, memory, finish } = setup();
  // The composer stays under the other screen, as in the app.
  const routes = {
    _layout: () => <Stack />,
    index: () => <ComposeScreen api={api} />,
    account: () => null,
  };
  memory.queue("readNode", { ok: true, value: OWN_NODE }, { ok: true, value: null });
  await renderScreens(api, routes);
  await act(async () => {
    void draft.addRecording(PICKED);
    await finish();
  });
  expect(screen.getByTestId("compose-recording-computer")).toBeOnTheScreen();
  await act(() => router.push("/account"));
  await act(() => router.back());
  await waitFor(() => expect(screen.queryByTestId("compose-recording-computer")).toBeNull());
});

it("keeps the text and names the file and the reason when the copy is refused", async () => {
  const { draft, refuse } = setup();
  draft.setText("Kept");
  void draft.addRecording(PICKED);
  await refuse();
  expect(draft.getSnapshot()).toMatchObject({
    text: "Kept",
    recording: null,
    refused: [{ name: "walk.mp4", refusal: { kind: "recording", why: "hdr" } }],
  });
});

const rights = () =>
  screen.getByRole("checkbox", { name: MESSAGES.en["compose.recording.rights"] });

it("keeps a post with a sound back until the person ticks that they may publish it, anew for each file", async () => {
  const { api, draft, finish } = setup();
  await renderScreens(api, { index: () => <ComposeScreen api={api} /> }, "/");
  const post = () => screen.getByRole("button", { name: MESSAGES.en["compose.post"] });
  // A video or a sound alone is a post here, and the sentence says so.
  expect(screen.getByTestId("compose-blocked")).toHaveTextContent(
    MESSAGES.en["compose.blocked.emptyAny"],
  );
  await fireEvent.changeText(screen.getByTestId("compose-text"), "Listen.");
  // A text alone asks for nothing.
  expect(post()).toBeEnabled();
  for (const _ of ["the first file", "another file"]) {
    await act(async () => {
      void draft.addRecording(PICKED);
      await finish(null);
      draft.setWords("Bells");
    });
    expect(rights()).not.toBeChecked();
    expect(post()).toBeDisabled();
    expect(screen.getByTestId("compose-blocked")).toHaveTextContent(
      MESSAGES.en["compose.blocked.rights"],
    );
    expect(await draft.publish("en")).toBe(false);
    await fireEvent.press(rights());
    expect(rights()).toBeChecked();
    expect(post()).toBeEnabled();
    await act(() => draft.removeRecording());
  }
  endStores(api);
});

it("keeps a story with a video back until the person ticks that they may publish it, anew for each file", async () => {
  const { api, storyDraft, finish } = setup(true);
  await renderScreens(api, { index: () => <StoryWriter api={api} /> }, "/");
  const publish = () => screen.getByRole("button", { name: MESSAGES.en["storyWriter.publish"] });
  for (const _ of ["the first file", "another file"]) {
    await act(async () => {
      void storyDraft.addVideo(PICKED);
      await finish();
    });
    expect(rights()).not.toBeChecked();
    expect(publish()).toBeDisabled();
    expect(screen.getByTestId("story-blocked")).toHaveTextContent(
      MESSAGES.en["compose.blocked.rights"],
    );
    expect(await storyDraft.publish("en", { set: jest.fn() })).toBe(false);
    await fireEvent.press(rights());
    expect(publish()).toBeEnabled();
    expect(screen.queryByTestId("story-blocked")).toBeNull();
    await act(() => storyDraft.removeMedia());
  }
  endStores(api);
});

const square = (name: string, seed: number) => ({ name, blob: new Blob([png(120, 120, seed)]) });

it("publishes a sound with the cover the person picked and described", async () => {
  const { api, photos, finish } = setup();
  await renderScreens(api, { index: () => <ComposeScreen api={api} /> }, "/");
  const press = (id: "add" | "addCover") =>
    fireEvent.press(screen.getByRole("button", { name: MESSAGES.en[`compose.recording.${id}`] }));
  await press("add");
  await act(() => finish(null));
  await fireEvent.changeText(screen.getByTestId("compose-recording-words"), "Bells");
  await fireEvent.press(rights());
  photos.pick(square("tower.png", 1));
  await press("addCover");
  await act(flush);
  await fireEvent.changeText(screen.getByTestId("compose-cover-alt"), "A tower.");
  expect(screen.queryByTestId("compose-add-cover")).toBeNull();

  // The memory API takes no post of a sound alone.
  await fireEvent.changeText(screen.getByTestId("compose-text"), "Listen.");
  const prepare = jest.spyOn(api, "preparePost");
  const publish = jest.spyOn(api, "publishPost").mockReturnValue(new Promise(() => {}));
  await fireEvent.press(screen.getByRole("button", { name: MESSAGES.en["compose.post"] }));
  const cover = prepare.mock.calls[0]?.[0].recording?.cover;
  expect(cover).toMatchObject({ altText: "A tower." });
  const sent = publish.mock.calls[0]?.[0].bytes(cover?.contentId ?? "");
  expect(await sent).toBe(photos.written[0]);
  endStores(api);
});

it("refuses a cover the app cannot read or the post already shows, and lets go of one that leaves", async () => {
  const { draft, photos, finish } = setup();
  void draft.addRecording(PICKED);
  await finish(null);
  await draft.addPhotos([square("shown.png", 1)]);
  const refused = () =>
    draft.getSnapshot().refused.map(({ name, refusal }) => [name, refusal.kind]);
  await draft.addCover(square("again.png", 1));
  expect(refused()).toEqual([["again.png", "duplicate"]]);
  await draft.addCover({ name: "notes.txt", blob: new Blob(["notes"]) });
  expect(refused()).toEqual([["notes.txt", "not_image"]]);
  expect(draft.getSnapshot().recording).toMatchObject({ cover: null, copy: { drawing: false } });

  await draft.addCover(square("cover.png", 2));
  await draft.addPhotos([square("cover.png", 2)]);
  expect(refused()).toEqual([["cover.png", "duplicate"]]);
  const uri = draft.getSnapshot().recording?.cover?.uri;
  draft.removeCover();
  expect(draft.getSnapshot().recording?.cover).toBeNull();
  expect(photos.revoked).toContain(uri);
  await draft.addCover(square("cover.png", 2));
  draft.removeRecording();
  // The photo of the post alone is still drawn.
  expect(photos.made.filter((made) => !photos.revoked.includes(made))).toHaveLength(1);
});

it("counts a recording as one of the files a post holds", async () => {
  const { draft, finish } = setup();
  void draft.addRecording(PICKED);
  await finish();
  await draft.addPhotos(
    Array.from({ length: MAX_PHOTOS }, (_, i) => ({ name: `${i}`, blob: new Blob([`${i}`]) })),
  );
  expect(draft.getSnapshot().leftOut).toBe(1);
});

it("places a refusal at the recording, or at its words, which come before the photos", () => {
  const blocks = [
    { key: "recording-1", contentId: "a" },
    { key: "photo-1", contentId: "b" },
  ];
  expect(placeOf("video_too_long", 0, [], blocks)).toEqual({
    at: "recording",
    refusal: "too_long",
  });
  expect(placeOf("unsupported_ratio", 0, [], blocks)).toEqual({
    at: "recording",
    refusal: "shape",
  });
  expect(placeOf("upload_without_parts", null, ["a"], blocks)).toEqual({
    at: "recording",
    refusal: "no_parts",
  });
  expect(placeOf("too_long", 0, [], blocks)).toMatchObject({ at: "alt", photo: "recording-1" });
  expect(placeOf("too_long", 1, [], blocks)).toMatchObject({ at: "alt", photo: "photo-1" });
});

it.each<[number, number, RecordingUse, boolean]>([
  [1920, 1080, "post", true],
  [1080, 1920, "post", true],
  [1920, 1000, "post", false],
  [1000, 1920, "post", false],
  [1080, 1920, "story", true],
  [1920, 1080, "story", false],
])("takes a video of %i by %i for a %s: %s", (width, height, use, fits) => {
  expect(shapeFits(width, height, use)).toBe(fits);
});

it("publishes a story of a video once its files are ready, and lets go of them", async () => {
  const { storyDraft, memory, held, finish } = setup();
  storyDraft.setText("Kept for later.");
  void storyDraft.addVideo(PICKED);
  const published = { set: jest.fn() };
  expect(await storyDraft.publish("en", published)).toBe(false);
  await finish();
  storyDraft.setAltText(" The tide comes in. ");
  storyDraft.setRights(true);
  const chosen = storyDraft.choosePicture(7);
  // The story waits for the picture the person chose.
  expect(await storyDraft.publish("en", published)).toBe(false);
  await chosen;
  expect(await storyDraft.publish("en", published)).toBe(true);
  expect(published.set).toHaveBeenCalledTimes(1);
  expect(memory.videoStoryRuns).toMatchObject([
    { recording: { contentId: "copy", poster: { contentId: "picture at 7" } }, language: "en" },
  ]);
  expect(memory.world.stories.get(OWN)).toMatchObject([
    { content: { kind: "video", recording: { altText: "The tide comes in." } } },
  ]);
  expect(held()).toEqual([]);
  expect(storyDraft.getSnapshot()).toMatchObject({ kind: "text", text: "Kept for later." });
});

it("leaves no file of a story's video behind once it is taken out or the session ends", async () => {
  const { storyDraft, held, finish, api } = setup();
  void storyDraft.addVideo(PICKED);
  storyDraft.removeMedia();
  await finish();
  expect(storyDraft.getSnapshot()).toMatchObject({ kind: "text", pick: null });
  expect(held()).toEqual([]);

  void storyDraft.addVideo(PICKED);
  await finish();
  expect(held()).toHaveLength(2);
  endStores(api);
  expect(held()).toEqual([]);
});

it("offers a video in a story only in a build for it, and brings the text back with a story's limits when it refuses one", async () => {
  const label = MESSAGES.en["storyWriter.addVideo"];
  const show = (shown: AccountApi) =>
    renderScreens(shown, { index: () => <StoryWriter api={shown} /> }, "/");
  const { api: without } = setup();
  await show(without);
  expect(screen.queryByRole("button", { name: label })).toBeNull();
  endStores(without);

  const { api, storyDraft, refuse } = setup(true);
  storyDraft.setText("Kept.");
  await show(api);
  await fireEvent.press(screen.getByRole("button", { name: label }));
  await act(() => refuse("too_long"));
  expect(screen.getByTestId("story-refused")).toHaveTextContent(
    "walk.mp4 is longer than the 60 seconds a story can have. Cut it shorter and add it again.",
  );
  expect(screen.getByTestId("story-text")).toHaveDisplayValue("Kept.");
  endStores(api);
});

const AURELIA = { account: "b".repeat(32), name: "Aurelia", handle: "aurelia" };
it.each<[string, (store: StoryDraftStore) => void, object]>([
  ["language", (store) => store.setLanguage("de"), { language: "de" }],
  ["mention", (store) => store.setMention(AURELIA), { mention: AURELIA }],
])(
  "keeps the signed story for the next press when a video is refused, unless its %s changed",
  async (_, change, changed) => {
    const { storyDraft, memory, refuse } = setup();
    storyDraft.setText("Sent, no answer.");
    memory.queue("publishStory", { ok: false, problem: { kind: "unreachable" } });
    await storyDraft.publish("en", { set: jest.fn() });
    void storyDraft.addVideo(PICKED);
    await refuse("too_long");
    expect(storyDraft.getSnapshot()).toMatchObject({ kept: expect.anything(), unanswered: true });
    void storyDraft.addVideo(PICKED);
    change(storyDraft);
    await refuse("too_long");
    expect(storyDraft.getSnapshot()).toMatchObject({ kept: null, unanswered: true, ...changed });
  },
);

it("keeps a copy of a story's video with its picture, before the draft lets go of them", async () => {
  const { api, storyDraft, memory, held, finish } = setup();
  const { archive } = storesFor(api);
  await archive.turn(true);
  void storyDraft.addVideo(PICKED);
  await finish();
  storyDraft.setAltText(" The tide comes in. ");
  storyDraft.setRights(true);
  storyDraft.setWords({ place: "top", text: "Up here." });
  expect(await storyDraft.publish("en", { set: jest.fn() })).toBe(true);
  expect(held()).toEqual([]);
  const id = memory.world.stories.get(OWN)?.[0]?.id ?? "";
  expect(archive.getSnapshot()).toMatchObject({
    stories: [
      {
        ...{ id, text: "", language: "en" },
        photo: { altText: "The tide comes in.", words: { place: "top", text: "Up here." } },
        video: { contentId: "copy", size: 4, durationMillis: 20_000, width: 320, height: 240 },
      },
    ],
  });
  const text = (bytes: Uint8Array | null) => new TextDecoder().decode(bytes ?? undefined);
  expect(text(await archive.video(id))).toBe("copy");
  expect(text(await archive.photo(id))).toBe("picture at 2");
});

it("says of a story's video what is wrong with its description, and that the hub checks it", async () => {
  const { api, storyDraft, memory, finish } = setup(true);
  void storyDraft.addVideo(PICKED);
  await finish();
  storyDraft.setRights(true);
  const problem = { kind: "story_text", code: "invalid_characters" } as const;
  memory.imageStorySteps({ kind: "refused", problem, signed: false });
  let awake = false;
  const stayAwake = () => {
    awake = true;
    return () => {
      awake = false;
    };
  };
  const shown = Object.assign(api, {
    recordings: api.recordings && { ...api.recordings, stayAwake },
  });
  await renderScreens(shown, { index: () => <StoryWriter api={shown} /> }, "/");
  await act(() => storyDraft.publish("en", { set: jest.fn() }));
  expect(screen.getByText(MESSAGES.en["storyWriter.error.characters"])).toBeOnTheScreen();
  expect(awake).toBe(false);
  memory.imageStorySteps({ kind: "retry", reason: "scan_pending", after: 5, signed: false });
  await act(() => {
    void storyDraft.publish("en", { set: jest.fn() });
    return flush();
  });
  expect(screen.getByTestId("story-checking")).toHaveTextContent(MESSAGES.en["compose.wait.scan"]);
  // The screen of a phone, which would end the wait as it locks itself.
  expect(awake).toBe(true);
  const stop = () => screen.queryByRole("button", { name: MESSAGES.en["compose.stop"] });
  await fireEvent.press(screen.getByRole("button", { name: MESSAGES.en["compose.stop"] }));
  expect(screen.queryByTestId("story-checking")).toBeNull();

  // Stop goes once the hub may hold the story.
  const run = deferred<ImageStoryStep | undefined>();
  memory.imageStorySteps(run.promise);
  await act(() => {
    void storyDraft.publish("en", { set: jest.fn() });
    return flush();
  });
  const told = { held: 1, total: 2, heldBytes: 500_000, totalBytes: 3_000_000 };
  const tell = (stage: "uploading" | "publishing", heldBytes = told.heldBytes) =>
    act(() => memory.videoStoryRuns.at(-1)?.onProgress({ stage, ...told, heldBytes }));
  await tell("uploading", 100_000);
  // A part that arrives moves the bar and leaves the rest of the writer alone.
  const writer = storyDraft.getSnapshot();
  await tell("uploading");
  expect(storyDraft.getSnapshot()).toBe(writer);
  const state = "500.0\u00a0KB of 3.0\u00a0MB uploaded";
  const bar = screen.getByRole("progressbar", { name: MESSAGES.en["compose.upload.bar"] });
  expect(bar).toHaveAccessibilityValue({ min: 0, max: 100, now: 16, text: state });
  expect(screen.getByText(state)).toBeOnTheScreen();
  expect(stop()).toBeOnTheScreen();
  await tell("publishing");
  expect(screen.queryByTestId("story-progress")).toBeNull();
  expect(stop()).toBeNull();
  await tell("uploading");
  run.resolve({ kind: "retry", reason: "network", after: null, signed: false });
  await act(flush);
  const waiting = within(screen.getByTestId("compose-waiting"));
  expect(waiting.getByText(MESSAGES.en["compose.upload.gone"])).toBeOnTheScreen();
  expect(waiting.getByText(state)).toBeOnTheScreen();
  endStores(api);
});

it("shows how much of a post's video is there while the line is gone, and says that it went", async () => {
  const { api, draft, memory, finish } = setup();
  void draft.addRecording(PICKED);
  await finish();
  draft.setWords("A walk.");
  draft.setRights(true);
  const run = memory.api.publishPost;
  const composer = new Set();
  memory.api.publishPost = (options) => {
    for (const heldBytes of [0, 40]) {
      options.onProgress?.({ stage: "uploading", held: 0, total: 1, heldBytes, totalBytes: 100 });
      composer.add(draft.getSnapshot());
    }
    return run({ ...options, onProgress: () => {} });
  };
  memory.publishSteps({ kind: "retry", reason: "network", after: null });
  await renderScreens(api, { index: () => <ComposeScreen api={api} /> }, "/");
  await act(() => draft.publish("en"));
  const waiting = within(screen.getByTestId("compose-waiting"));
  expect(waiting.getByText("40 bytes of 100 bytes uploaded")).toBeOnTheScreen();
  expect(waiting.getByText(MESSAGES.en["compose.upload.gone"])).toBeOnTheScreen();
  expect(storesFor(api).announcer.getSnapshot()?.message).toBe("compose.upload.gone");
  // The part that arrived is no news for the rest of the composer.
  expect(composer.size).toBe(1);
  endStores(api);
});

it("neither shows an upload nor says a word more while the hub checks a post's video", async () => {
  // Whoever renders a screen leaves fake ones behind.
  jest.useRealTimers();
  const { api, draft, memory, finish } = setup();
  void draft.addRecording(PICKED);
  await finish();
  draft.setWords("A walk.");
  draft.setRights(true);
  const said: (string | undefined)[] = [];
  const { announcer } = storesFor(api);
  announcer.subscribe(() => said.push(announcer.getSnapshot()?.message));
  const shown: string[] = [];
  draft.subscribe(() => {
    const { publishing } = draft.getSnapshot();
    if (publishing.kind === "sending" && publishing.checking && publishing.upload !== null) {
      shown.push("an upload");
    }
  });
  const checks = { kind: "retry", reason: "scan_pending", after: 0 } as const;
  memory.publishSteps(checks, checks, checks);
  expect(await draft.publish("en")).toBe(true);
  expect(memory.calls().runs).toBe(4);
  expect(said).toEqual(["compose.upload.begins", "compose.wait.scan", "compose.published"]);
  expect(shown).toEqual([]);
  endStores(api);
});

it("offers a phone's two pickers, keeps its screen on while a video is copied and sent, and says how much room a copy needs", async () => {
  const { api, draft, memory, finish, refuse } = setup();
  const kit = api.recordings;
  if (kit === undefined) throw new Error("no kit");
  let awake = 0;
  const blob = {
    source: "picked:0",
    uri: "content://0",
    size: 50_000_000,
    release: async () => {},
  };
  const pickFile = jest.fn(async () => ({ name: "walk.mp4", blob }));
  const stayAwake = () => {
    awake += 1;
    return () => {
      awake -= 1;
    };
  };
  const shown = Object.assign(api, { recordings: { ...kit, pickFile, stayAwake } });
  await renderScreens(shown, { index: () => <ComposeScreen api={shown} /> }, "/");
  expect(screen.getByRole("button", { name: en["storyWriter.addVideo"] })).toBeEnabled();
  const add = () =>
    fireEvent.press(screen.getByRole("button", { name: en["compose.recording.addFile"] }));
  await add();
  await waitFor(() => expect(awake).toBe(1));
  await act(() => refuse("no_room"));
  expect(awake).toBe(0);
  expect(screen.getByText(/needs 250\.0 MB of free space/)).toBeOnTheScreen();
  await add();
  await act(() => finish());
  expect(awake).toBe(0);
  memory.publishSteps({ kind: "hang" });
  await act(async () => {
    draft.setRights(true);
    void draft.publish("en");
  });
  expect(awake).toBe(1);
  await act(async () => draft.stop());
  expect(awake).toBe(0);
  // The post has a video by now, so nobody would close this one.
  const release = jest.fn(async () => {});
  const other = { source: "picked:1", uri: "content://1", size: 1, release };
  void draft.addRecording({ name: "b.mp4", blob: other });
  expect(release).toHaveBeenCalledTimes(1);
  endStores(api);
});

it("says that a converted video can lose detail, also once it is ready, and how much room the work needs", async () => {
  const { api, draft, share, finish, refuse } = setup();
  await renderScreens(api, { index: () => <ComposeScreen api={api} /> }, "/");
  const sentence = () => screen.queryByText(en["compose.recording.converted"]);
  await act(async () => void draft.addRecording(PICKED));
  expect(sentence()).toBeNull();
  await act(() => share(0, true));
  expect(screen.getByText("Making walk.mp4 ready to publish, 0%")).toBeOnTheScreen();
  expect(sentence()).toBeOnTheScreen();
  await act(() => finish());
  expect(sentence()).toBeOnTheScreen();
  await act(async () => {
    draft.removeRecording();
    void draft.addRecording(PICKED);
  });
  await act(() => refuse({ noRoomFor: 120_000_000 }));
  expect(screen.getByText(/needs 320\.0 MB of free space/)).toBeOnTheScreen();
  endStores(api);
});

it("offers a video or a sound only where the session has a kit for it", async () => {
  const name = MESSAGES.en["compose.recording.add"];
  const { api } = setup();
  const show = (shown: typeof api) =>
    renderScreens(shown, { index: () => <ComposeScreen api={shown} /> }, "/");
  await show(api);
  expect(screen.getByRole("button", { name })).toBeEnabled();
  endStores(api);
  const { api: without } = memoryApi({}, { photos: memoryPhotos().kit });
  await show(without);
  expect(screen.queryByRole("button", { name })).toBeNull();
  endStores(without);
});
