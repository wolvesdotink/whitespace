// The runs of a photo story in the story draft store: what each run gets
// back from the one before, when the next one starts, what a change or the
// end of the session stops, and when the copy's address goes. It runs
// against the account API in memory with a clock the test moves.

import { png } from "@whitespace/crypto/test-png";
import type { PhotoKit } from "../session/controller";
import type { Problem } from "../session/problems";
import { Announcer } from "../state/announcer";
import { StoryArchive } from "../state/storyArchive";
import { StoryDraftStore } from "../state/storyDraft";
import { storedFlag } from "../stories/publishedHere";
import { flush, manualClock } from "../testing/manualClock";
import { deferred, type ImageStoryStep, memoryApi, OWN } from "../testing/memoryApi";
import { memoryPhotos } from "../testing/memoryPhotos";

const hill = { name: "hill.png", blob: new Blob([png(160, 120, 1)]) };
const LOST: ImageStoryStep = {
  kind: "retry",
  reason: "network",
  after: null,
  signed: true,
  stored: true,
};

function setup(change: (kit: PhotoKit) => PhotoKit = (kit) => kit, avif = false) {
  const photos = memoryPhotos({ avif });
  const memory = memoryApi({}, { photos: change(photos.kit) });
  const time = manualClock();
  const announcer = new Announcer();
  const { api } = memory;
  const archive = new StoryArchive(OWN, api.archiveStore(), 1_000);
  const store = new StoryDraftStore(api, announcer, time.clock, undefined, archive);
  const published = storedFlag(undefined);
  return {
    photos,
    memory,
    time,
    store,
    archive,
    published,
    heard: announcer.getSnapshot,
    said: () => announcer.getSnapshot()?.message,
    publish: () => store.publish("en", published),
    /** The signed story each run was given back, or null for none. */
    given: () =>
      memory.imageStoryRuns.map(
        ({ resumable }) => resumable && (resumable.story?.signed.storyIdText ?? "unsigned"),
      ),
  };
}

it("lets go of a picked file it does not take", async () => {
  const { store } = setup();
  await store.addPhoto(hill);
  let gone = 0;
  const blob = Object.assign(new Blob([png(160, 120, 2)]), { release: () => (gone += 1) });
  await store.addPhoto({ name: "second.png", blob });
  await flush();
  expect(gone).toBe(1);
});

it("goes on by itself with what the last run returned, and the hub holds one story after a lost answer", async () => {
  const { store, memory, photos, time, given, publish, said, published } = setup();
  store.setText("Kept for later.");
  await store.addPhoto(hill);
  store.setAltText("A hill.");
  store.setPaidPartnership(true);
  memory.imageStorySteps(
    { kind: "retry", reason: "unavailable", after: null, signed: false },
    { ...LOST, after: 7 },
  );
  const took = publish();
  await flush();
  expect(time.pending()).toEqual([5_000]);
  expect(said()).toBe("storyWriter.paused");
  expect(store.getSnapshot()).toMatchObject({ unanswered: false });
  await time.advance(5_000);
  expect(time.pending()).toEqual([7_000]);
  expect(store.getSnapshot()).toMatchObject({
    status: { kind: "waiting", reason: "network" },
    unanswered: true,
  });
  await time.advance(7_000);
  expect(await took).toBe(true);
  expect(given()).toEqual([null, "unsigned", "story-1"]);
  expect(memory.world.stories.get(OWN)).toMatchObject([
    { id: "story-1", language: "en", paidPartnership: true },
  ]);
  expect(published.get()).toBe(true);
  expect(photos.revoked).toEqual(photos.made);
  // The text was not part of the story, and the label was the photo's.
  expect(store.getSnapshot()).toMatchObject({
    kind: "text",
    text: "Kept for later.",
    paidPartnership: false,
    unanswered: false,
  });
});

it("says on the device's copy, too, that a story for a partnership is advertising, and the next one is for none", async () => {
  const { store, archive, publish } = setup();
  await archive.turn(true);
  await store.addPhoto(hill);
  store.setPartnership({ id: "1".repeat(32), name: "Studio North" });
  expect(await publish()).toBe(true);
  expect(archive.getSnapshot()).toMatchObject({ stories: [{ paidPartnership: true }] });
  expect(store.getSnapshot()).toMatchObject({ paidPartnership: false, partnership: null });
});

it("says that a story may be published only once a run of it had no answer", async () => {
  const { store, memory, time, publish } = setup();
  await store.addPhoto(hill);
  const busy: ImageStoryStep = { kind: "retry", reason: "rate_limited", after: null, signed: true };
  memory.imageStorySteps(busy, LOST, busy);
  void publish();
  await flush();
  expect(store.getSnapshot().unanswered).toBe(false);
  await time.advance(5_000);
  expect(store.getSnapshot().unanswered).toBe(true);
  // The hub's limit says nothing about the send before it.
  await time.advance(10_000);
  expect(store.getSnapshot().unanswered).toBe(true);
});

it("counts its runs anew if each brings some bytes and then breaks off", async () => {
  const { store, memory, time, publish } = setup();
  await store.addPhoto(hill);
  memory.imageStorySteps(LOST, LOST, LOST);
  const arrived = [40, 80, 80];
  const run = memory.api.publishImageStory;
  memory.api.publishImageStory = (options) => {
    const heldBytes = arrived.shift() ?? 0;
    options.onProgress({ stage: "uploading", held: 0, total: 1, heldBytes, totalBytes: 120 });
    return run(options);
  };
  void publish();
  await flush();
  const waits: (number | undefined)[] = [];
  for (let step = 1; step <= 3; step += 1) {
    waits.push(time.pending()[0]);
    await time.advance(waits.at(-1) ?? 0);
  }
  expect(waits).toEqual([5_000, 5_000, 10_000]);
});

it("stops trying by itself after five runs, and a press starts the count again", async () => {
  const { store, memory, time, publish, said } = setup();
  await store.addPhoto(hill);
  memory.imageStorySteps(...Array.from({ length: 7 }, () => LOST));
  const took = publish();
  await flush();
  const waits: number[] = [];
  for (let wait = time.pending()[0]; wait !== undefined; wait = time.pending()[0]) {
    waits.push(wait);
    await time.advance(wait);
  }
  expect(waits).toEqual([5_000, 10_000, 20_000, 40_000, 60_000]);
  expect(await took).toBe(false);
  expect(store.getSnapshot()).toMatchObject({ status: { kind: "waiting", dueAt: null } });
  expect(said()).toBe("compose.wait.stopped");
  void publish();
  await flush();
  expect(time.pending()).toEqual([5_000]);
});

it("asks until the hub has checked a video, says so once, and counts no ask as a failure", async () => {
  const { store, memory, time, publish, heard } = setup();
  await store.addPhoto(hill);
  const checks: ImageStoryStep = { kind: "retry", reason: "scan_pending", after: 5, signed: false };
  memory.imageStorySteps(...Array.from({ length: 7 }, () => checks));
  const took = publish();
  await flush();
  const first = heard();
  expect(first?.message).toBe("compose.wait.scan");
  for (let ask = 0; ask < 7; ask += 1) {
    expect(store.getSnapshot().status).toMatchObject({ kind: "sending", checking: true });
    expect(heard()).toBe(first);
    await time.advance(5_000);
  }
  expect(await took).toBe(true);
});

it("keeps the own stories as they were published, none of an organisation, and says when it could not", async () => {
  const { store, memory, archive, photos, publish, said } = setup();
  await archive.turn(true);
  store.setVoice({ id: "c".repeat(32), name: "Moss", language: null, manages: true });
  store.setText("Ours.");
  expect(await publish()).toBe(true);
  store.setPaidPartnership(true);
  store.setText(" Fog. ");
  expect(await publish()).toBe(true);
  await store.addPhoto(hill);
  store.setAltText(" A hill. ");
  store.setWords({ place: "top", text: " Up here. " });
  expect(await publish()).toBe(true);
  expect(said()).toBe("storyWriter.published");
  const [size, mediaType] = [photos.written[0]?.size, "image/jpeg"];
  const at = memory.api.storyTime();
  const words = { place: "top", text: "Up here." };
  const photo = { size, mediaType, altText: "A hill.", words };
  const kept = [
    { id: "story-3", at, text: "", language: "en", paidPartnership: false, photo },
    { id: "story-2", at, text: "Fog.", language: "en", paidPartnership: true, photo: null },
  ];
  expect(archive.getSnapshot()).toMatchObject({ stories: kept });
  expect((await archive.photo("story-3"))?.length).toBe(size);

  store.setText("x".repeat(900));
  expect(await publish()).toBe(true);
  expect(said()).toBe("storyWriter.publishedNotKept");
  expect(archive.getSnapshot()).toMatchObject({ stories: kept });
});

it("says that no copy stayed of a video over the most a phone keeps", async () => {
  const { store, archive, said, publish } = setup();
  jest.spyOn(archive, "keep").mockResolvedValue("large");
  store.setText("Fog.");
  expect(await publish()).toBe(true);
  expect(said()).toBe("storyWriter.publishedNotKept");
});

it("mentions one person in a photo story, and nobody in the text that comes after it", async () => {
  const { store, memory, publish } = setup();
  const mention = { account: "b".repeat(32), name: "Aurelia", handle: "aurelia" };
  store.setText("Fog.");
  store.setMention(mention);
  await store.addPhoto(hill);
  expect(await publish()).toBe(true);
  expect(memory.world.stories.get(OWN)).toMatchObject([{ mentioned: mention.account }]);
  expect(store.getSnapshot()).toMatchObject({ kind: "text", text: "Fog.", mention: null });
});

it.each<[string, Problem, boolean, string | null, boolean]>([
  ["a failure the hub may have published under", { kind: "unexpected" }, true, "story-1", true],
  ["a clock the hub refuses", { kind: "clock" }, true, "story-1", false],
  ["a refused picture", { kind: "story_photo", fault: "unreadable" }, false, "unsigned", false],
  ["a story that is over", { kind: "story_over" }, true, null, false],
])(
  "after %s, says why and gives the next press what it needs",
  async (_, problem, signed, next, unanswered) => {
    const { store, memory, given, publish } = setup();
    await store.addPhoto(hill);
    memory.imageStorySteps({ kind: "refused", problem, signed });
    expect(await publish()).toBe(false);
    expect(store.getSnapshot()).toMatchObject({
      status: { kind: "open", problem },
      unanswered,
    });
    await publish();
    expect(given()).toEqual([null, next]);
  },
);

it.each<[string, (store: StoryDraftStore) => void, string]>([
  ["description", (store) => store.setAltText("Another hill."), "photo"],
  ["language", (store) => store.setLanguage("de"), "photo"],
  ["label", (store) => store.setPaidPartnership(true), "photo"],
  [
    "mention",
    (store) => store.setMention({ account: "b".repeat(32), name: "Aurelia", handle: "aurelia" }),
    "photo",
  ],
  ["photo", (store) => store.removeMedia(), "text"],
])(
  "a change of the %s after signing ends the wait, and warns until another story is signed",
  async (_, change, kind) => {
    const { store, memory, photos, time, given, publish } = setup();
    await store.addPhoto(hill);
    memory.imageStorySteps(LOST);
    const took = publish();
    await flush();
    change(store);
    expect(await took).toBe(false);
    expect(time.pending()).toEqual([]);
    expect(store.getSnapshot()).toMatchObject({ kind, status: { kind: "open" }, unanswered: true });
    expect(photos.revoked).toEqual(kind === "text" ? photos.made : []);
    if (kind === "text") await store.addPhoto(hill);
    // A run that signed nothing says nothing about the story sent before.
    memory.imageStorySteps({ kind: "refused", problem: { kind: "clock" }, signed: false });
    await publish();
    expect(store.getSnapshot().unanswered).toBe(true);
    expect(await publish()).toBe(true);
    // What the provider holds of the same photo counts for the changed story.
    expect(given()).toEqual([null, kind === "text" ? null : "unsigned", "unsigned"]);
    expect(memory.world.stories.get(OWN)?.map(({ id }) => id)).toEqual(["story-1", "story-2"]);
  },
);

const UNSIGNED = { kind: "retry", after: 5, signed: false } as const;

it.each<[string, Promise<undefined> | ImageStoryStep]>([
  ["the upload", deferred<undefined>().promise],
  ["the hub's check", { ...UNSIGNED, reason: "scan_pending" }],
  ["the wait for the next try", { ...UNSIGNED, reason: "unavailable" }],
])("Stop during %s opens the story as it was, and nothing goes on by itself", async (_, step) => {
  const { store, memory, time, given, publish, photos } = setup();
  await store.addPhoto(hill);
  store.setAltText("A hill.");
  const before = store.getSnapshot();
  const run = deferred<ImageStoryStep | undefined>();
  memory.imageStorySteps(run.promise);
  const took = publish();
  await flush();
  if (!(step instanceof Promise)) run.resolve(step);
  await flush();
  store.stop();
  run.resolve(undefined);
  expect(await took).toBe(false);
  expect(store.getSnapshot()).toEqual({ ...before, resumable: expect.anything() });
  expect(time.pending()).toEqual([]);
  expect(memory.world.stories.get(OWN) ?? []).toEqual([]);
  expect(photos.revoked).toEqual([]);
  expect(await publish()).toBe(true);
  expect(given()).toEqual([null, "unsigned"]);
});

it("says that a story may be published if it was signed as Stop came", async () => {
  const { store, memory, given, publish } = setup();
  await store.addPhoto(hill);
  const run = deferred<ImageStoryStep | undefined>();
  memory.imageStorySteps(run.promise);
  const took = publish();
  await flush();
  store.stop();
  run.resolve(LOST);
  expect(await took).toBe(false);
  expect(store.getSnapshot()).toMatchObject({ status: { kind: "open" }, unanswered: true });
  expect(await publish()).toBe(true);
  expect(given()).toEqual([null, "story-1"]);
});

it("starts no run after Stop when the answer unavailable comes all the same", async () => {
  const { store, memory, time, publish } = setup();
  await store.addPhoto(hill);
  const run = memory.api.publishImageStory;
  memory.api.publishImageStory = async (options) => {
    store.stop();
    const ended = await run(options);
    if (ended.kind !== "aborted" || ended.resumable === null) return ended;
    return { kind: "retry", reason: "unavailable", after: null, resumable: ended.resumable };
  };
  expect(await publish()).toBe(false);
  expect(store.getSnapshot().status).toEqual({ kind: "open", problem: null });
  expect(time.pending()).toEqual([]);
});

it("does not stop a story the hub may hold", async () => {
  const { store, memory, publish } = setup();
  await store.addPhoto(hill);
  const run = deferred<ImageStoryStep | undefined>();
  memory.imageStorySteps(run.promise, LOST);
  const took = publish();
  await flush();
  const bytes = { held: 1, total: 1, heldBytes: 9, totalBytes: 9 };
  memory.imageStoryRuns[0]?.onProgress({ stage: "publishing", ...bytes });
  store.stop();
  expect(memory.imageStoryRuns[0]?.signal.aborted).toBe(false);
  run.resolve(LOST);
  await flush();
  store.stop();
  expect(store.getSnapshot()).toMatchObject({ status: { kind: "waiting" }, unanswered: true });
  store.end();
  await took;
});

it.each([
  ["a run waits for its time", LOST],
  ["a request is out", deferred<ImageStoryStep | undefined>().promise],
])("the end of the session while %s starts no run and frees the copy", async (_, step) => {
  const { store, memory, photos, time, publish } = setup();
  await store.addPhoto(hill);
  memory.imageStorySteps(step);
  void publish();
  await flush();
  store.end();
  // A run that ended has nothing left to stop.
  expect(memory.imageStoryRuns[0]?.signal.aborted).toBe(step !== LOST);
  expect(time.pending()).toEqual([]);
  await time.advance(60_000);
  expect(memory.imageStoryRuns).toHaveLength(1);
  expect(photos.revoked).toEqual(photos.made);
  expect(store.getSnapshot()).toMatchObject({ kind: "text", text: "" });
});

it("publishes nothing while a copy is made, and frees one that comes after the session ended", async () => {
  const held = deferred<null>();
  const { store, memory, photos, publish } = setup((kit) => ({
    ...kit,
    prepare: async (...asked) => {
      await held.promise;
      return kit.prepare(...asked);
    },
  }));
  store.setText("Fog over the bay.");
  const adding = store.addPhoto(hill);
  expect(await publish()).toBe(false);
  expect(memory.requests).toEqual([]);
  store.end();
  held.resolve(null);
  await adding;
  expect(photos.made).toHaveLength(1);
  expect(photos.revoked).toEqual(photos.made);
  expect(store.getSnapshot().kind).toBe("text");
});

it("sends a photo as AVIF once that is made, and its picked file goes then", async () => {
  const { store, memory, photos, archive, publish } = setup(undefined, true);
  await archive.turn(true);
  const held = deferred<null>();
  photos.avifSteps.push(async (file) => {
    await held.promise;
    return file;
  });
  let gone = 0;
  const blob = Object.assign(new Blob([png(160, 120, 1)]), { release: () => (gone += 1) });
  await store.addPhoto({ name: "hill.png", blob });
  await flush();
  expect(gone).toBe(0);
  held.resolve(null);
  await flush();
  expect(gone).toBe(1);
  expect(store.getSnapshot()).toMatchObject({ photo: { mediaType: "image/jpeg" } });
  expect(await publish()).toBe(true);
  expect(memory.imageStoryRuns.map(({ photo }) => photo.mediaType)).toEqual(["image/avif"]);
  // The device keeps the file that is published, so a highlight of it is the same photo.
  expect(archive.getSnapshot()).toMatchObject({
    stories: [{ photo: { mediaType: "image/avif", size: memory.imageStoryRuns[0]?.photo.size } }],
  });
});

it.each(["media_type_not_supported", "image_malformed", "scan_failed"] as const)(
  "publishes one story with the JPEG once the hub answers %s to the AVIF",
  async (code) => {
    const { store, memory, publish } = setup(undefined, true);
    await store.addPhoto(hill);
    await flush();
    const problem: Problem = { kind: "story_photo", fault: "unreadable" };
    memory.imageStorySteps({ kind: "refused", problem, code, signed: false });
    expect(await publish()).toBe(true);
    expect(memory.imageStoryRuns.map(({ photo }) => photo.mediaType)).toEqual([
      "image/avif",
      "image/jpeg",
    ]);
    expect(memory.imageStoryRuns.map(({ hasOther }) => hasOther?.(""))).toEqual([true, false]);
    expect(memory.world.stories.get(OWN)).toHaveLength(1);
  },
);

it("keeps a signed story with its AVIF, whatever the hub says of it", async () => {
  const { store, memory, publish } = setup(undefined, true);
  await store.addPhoto(hill);
  await flush();
  const problem: Problem = { kind: "story_photo", fault: "unreadable" };
  const code = "media_type_not_supported";
  memory.imageStorySteps({ kind: "refused", problem, code, signed: true });
  expect(await publish()).toBe(false);
  expect(await publish()).toBe(true);
  expect(memory.imageStoryRuns.map(({ photo }) => photo.mediaType)).toEqual([
    "image/avif",
    "image/avif",
  ]);
  expect(memory.world.stories.get(OWN)).toHaveLength(1);
});

it("keeps the file of a story that may be published, also when its AVIF is ready later", async () => {
  const { store, memory, photos, time, publish } = setup(undefined, true);
  photos.avifSteps.push(() => new Promise(() => {}));
  await store.addPhoto(hill);
  await flush();
  memory.imageStorySteps(LOST);
  void publish();
  await flush();
  await time.advance(5_000);
  expect(memory.imageStoryRuns.map(({ photo }) => photo.mediaType)).toEqual([
    "image/jpeg",
    "image/jpeg",
  ]);
  expect(memory.world.stories.get(OWN)).toHaveLength(1);
  expect(photos.begun[0]?.aborted).toBe(true);
});
