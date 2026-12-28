// The stories a device keeps for the person: when one is kept, what a full or
// failing device does, what two tabs do to each other, and what erases them.

import { MemorySecretStore, type SecretStore } from "@whitespace/crypto";
import { eraseStoryArchive, type KeptStory, StoryArchive } from "../state/storyArchive";
import { OWN } from "../testing/memoryApi";

const OTHER = "c".repeat(32);
const PHOTO = new Uint8Array(400).fill(7);
const photo = async () => PHOTO;
const none = () => Promise.reject(new Error("no photo"));

function text(id: string): KeptStory {
  return {
    id,
    at: 1_800_000_000,
    text: "Fog.",
    language: "en",
    paidPartnership: false,
    photo: null,
  };
}
const pictured = (id: string): KeptStory => ({
  ...text(id),
  text: "",
  photo: {
    size: PHOTO.length,
    mediaType: "image/jpeg",
    altText: "A hill.",
    words: { place: "top", text: "Up here." },
  },
});

const FILM = new Uint8Array(500).fill(9);
const filmed = (id: string): KeptStory => ({
  ...pictured(id),
  video: { contentId: "f1", size: FILM.length, durationMillis: 5000, width: 9, height: 16 },
});
const film = async (part: "photo" | "video") => (part === "video" ? FILM : PHOTO);

async function turnedOn(store: SecretStore = new MemorySecretStore(), most?: number) {
  const archive = new StoryArchive(OWN, store, most);
  expect(await archive.turn(true)).toEqual({ ok: true, value: true });
  return archive;
}

/** What a tab opened now finds: the ids, and which of them have their photo. */
async function found(store: SecretStore, account = OWN) {
  const archive = new StoryArchive(account, store);
  await archive.read();
  const read = archive.getSnapshot();
  if (read.kind !== "ready") throw new Error(read.kind);
  const photos = await Promise.all(read.stories.map(({ id }) => archive.photo(id)));
  return { on: read.on, ids: read.stories.map(({ id }) => id), photos: photos.map(Boolean) };
}

/** `store` with one of its calls in another way. */
function changed(store: SecretStore, change: Partial<SecretStore>): SecretStore {
  return {
    get: (name) => store.get(name),
    set: (name, value) => store.set(name, value),
    delete: (name) => store.delete(name),
    replace: (name, expected, next) => store.replace(name, expected, next),
    ...change,
  };
}

it("keeps nothing until the person turns it on, and turning it off leaves what it has", async () => {
  const store = new MemorySecretStore();
  const archive = new StoryArchive(OWN, store);
  expect(await archive.keep(text("a"), none)).toBe("off");
  await archive.turn(true);
  expect(await archive.keep(text("b"), none)).toBe("kept");
  expect(await archive.keep(pictured("c"), photo)).toBe("kept");
  await archive.turn(false);
  expect(await archive.keep(text("d"), none)).toBe("off");
  expect(await found(store)).toEqual({ on: false, ids: ["c", "b"], photos: [true, false] });
  expect(await archive.photo("c")).toEqual(PHOTO);
  expect(archive.getSnapshot()).toMatchObject({ stories: [pictured("c"), text("b")] });
});

it("drops nothing to make room, and says which story it did not keep", async () => {
  const store = new MemorySecretStore();
  const archive = await turnedOn(store, 1_000);
  expect(await archive.keep(pictured("a"), photo)).toBe("kept");
  expect(await archive.keep(pictured("b"), photo)).toBe("full");
  expect(["a", "b"].map((id) => archive.missed(id))).toEqual([undefined, "full"]);
  expect((await found(store)).ids).toEqual(["a"]);
});

it("leaves nothing of a story whose photo the device refuses", async () => {
  const store = new MemorySecretStore();
  const refusing = changed(store, {
    replace: async (name, expected, next) => {
      if (name !== "story-archive") throw new Error("no room");
      return store.replace(name, expected, next);
    },
  });
  const archive = await turnedOn(refusing);
  expect(await archive.keep(pictured("a"), photo)).toBe("failed");
  expect(archive.missed("a")).toBe("failed");
  expect((await found(store)).ids).toEqual([]);
});

it("loses no story of two tabs that keep one at the same time", async () => {
  const store = new MemorySecretStore();
  const [one, two] = [await turnedOn(store), await turnedOn(store)];
  await Promise.all([one.keep(text("a"), none), two.keep(text("b"), none)]);
  expect((await found(store)).ids.sort()).toEqual(["a", "b"]);
});

it("deletes a copy with its photo, or all, and stays on", async () => {
  const store = new MemorySecretStore();
  const archive = await turnedOn(store);
  for (const id of ["a", "b", "c"]) await archive.keep(pictured(id), photo);
  expect(await archive.remove("b")).toEqual({ ok: true, value: null });
  expect(await archive.photo("b")).toBeNull();
  expect(await found(store)).toEqual({ on: true, ids: ["c", "a"], photos: [true, true] });
  await archive.clear();
  expect(await archive.photo("a")).toBeNull();
  expect(await found(store)).toEqual({ on: true, ids: [], photos: [] });
});

it("shows a new account nothing of the one before, and erases that with the first write", async () => {
  const store = new MemorySecretStore();
  await (await turnedOn(store)).keep(pictured("a"), photo);
  expect(await found(store, OTHER)).toEqual({ on: false, ids: [], photos: [] });
  const next = new StoryArchive(OTHER, store);
  await next.turn(true);
  expect(await next.photo("a")).toBeNull();
});

it("changes nothing of a new account from a tab whose session ended", async () => {
  const store = new MemorySecretStore();
  const ended = changed(store, {
    replace: () => Promise.reject(new Error("the session ended")),
  });
  await (await turnedOn(store)).keep(pictured("a"), photo);
  const late = new StoryArchive(OTHER, ended);
  expect(await late.keep(pictured("b"), photo)).toBe("off");
  expect(await late.turn(true)).toMatchObject({ ok: false });
  expect(await late.clear()).toMatchObject({ ok: true });
  expect(await found(store)).toEqual({ on: true, ids: ["a"], photos: [true] });
});

it("keeps a video with its picture, counts both, and deletes both", async () => {
  const store = new MemorySecretStore();
  const archive = await turnedOn(store, 1_300);
  expect(await archive.keep(filmed("a"), film)).toBe("kept");
  expect(await archive.keep(filmed("b"), film)).toBe("full");
  expect(await archive.photo("a")).toEqual(PHOTO);
  expect(await archive.video("a")).toEqual(FILM);
  await archive.read();
  const read = archive.getSnapshot();
  expect(read).toMatchObject({ stories: [filmed("a")] });
  expect(read.kind === "ready" && read.bytes).toBeGreaterThan(PHOTO.length + FILM.length);
  await archive.remove("a");
  expect([await archive.photo("a"), await archive.video("a")]).toEqual([null, null]);
});

it("shows an open page a story once its files are there, and says nothing of one that failed", async () => {
  const archive = await turnedOn();
  const pictures: unknown[] = [];
  archive.subscribe(() => {
    const read = archive.getSnapshot();
    const [first] = read.kind === "ready" ? read.stories : [];
    if (first !== undefined) pictures.push(archive.photo(first.id));
  });
  expect(await archive.keep(filmed("a"), none)).toBe("failed");
  expect(pictures).toEqual([]);
  expect(await archive.keep(filmed("b"), film)).toBe("kept");
  expect(await Promise.all(pictures)).toEqual([PHOTO]);
});

it("keeps no video over the most a phone takes, reads none of it, and says so", async () => {
  const store = new MemorySecretStore();
  const archive = new StoryArchive(OWN, store, undefined, FILM.length - 1);
  await archive.turn(true);
  expect(await archive.keep(filmed("a"), none)).toBe("large");
  expect(archive.missed("a")).toBe("large");
  expect((await found(store)).ids).toEqual([]);
});

it("names each file of a video in the record, so that an app from before videos erases both and shows neither", async () => {
  const store = new MemorySecretStore();
  await (await turnedOn(store)).keep(filmed("a"), film);
  const record = await store.get("story-archive");
  const { stories } = JSON.parse(new TextDecoder().decode(record ?? new Uint8Array()));
  const [, file] = stories;
  // It erased the file of each id, and took no record with an entry that had no time.
  expect(stories.map(({ id }: { id: string }) => id)).toEqual(["a", "a-video"]);
  expect(file).not.toHaveProperty("at");
  await eraseStoryArchive(store);
  expect(await store.get("story-archive-a")).toBeNull();
  expect(await store.get("story-archive-a-video")).toBeNull();
});

it("erases photos and record, also of a record another version wrote", async () => {
  const store = new MemorySecretStore();
  await store.set("story-archive", new TextEncoder().encode('{"stories":[{"id":"a"}]}'));
  await store.set("story-archive-a", PHOTO);
  const archive = new StoryArchive(OWN, store);
  // It is not replaced by a version that cannot read it.
  expect(await archive.turn(true)).toMatchObject({ ok: false, problem: { kind: "storage" } });
  await eraseStoryArchive(store);
  expect(await store.get("story-archive-a")).toBeNull();
  expect(await store.get("story-archive")).toBeNull();
});
