// The runs of a photo story in the story draft store: what each run gets
// back from the one before, when the next one starts, what a change or the
// end of the session stops, and when the copy's address goes. It runs
// against the account API in memory with a clock the test moves.

import { png } from "@whitespace/crypto/test-png";
import type { PhotoKit } from "../session/controller";
import type { Problem } from "../session/problems";
import { Announcer } from "../state/announcer";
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

function setup(change: (kit: PhotoKit) => PhotoKit = (kit) => kit) {
  const photos = memoryPhotos();
  const memory = memoryApi({}, { photos: change(photos.kit) });
  const time = manualClock();
  const announcer = new Announcer();
  const store = new StoryDraftStore(memory.api, announcer, time.clock);
  const published = storedFlag(undefined);
  return {
    photos,
    memory,
    time,
    store,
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
    expect(store.getSnapshot().status).toEqual({ kind: "sending", checking: true });
    expect(heard()).toBe(first);
    await time.advance(5_000);
  }
  expect(await took).toBe(true);
});

it.each<[string, Problem, boolean, string | null, boolean]>([
  ["a failure the hub may have published under", { kind: "unexpected" }, true, "story-1", true],
  ["a clock the hub refuses", { kind: "clock" }, true, "story-1", false],
  ["a refused picture", { kind: "story_photo", fault: "unreadable" }, false, "unsigned", false],
  ["a story that is over", { kind: "story_over" }, true, null, false],
  ["a device the hub no longer accepts", { kind: "device_not_accepted" }, true, null, false],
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
    expect(given()).toEqual([null, null, "unsigned"]);
    expect(memory.world.stories.get(OWN)?.map(({ id }) => id)).toEqual(["story-1", "story-2"]);
  },
);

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
  expect(memory.imageStoryRuns[0]?.signal.aborted).toBe(true);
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
