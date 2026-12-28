// The person's own stories that this device keeps after they end, if the
// person turned that on. No copy is anywhere else, the hub learns nothing of
// it, and it goes with the account (`eraseStoryArchive`).

import type { SecretStore, StoryWords } from "@whitespace/crypto";
import { Platform } from "react-native";
import type { Outcome } from "../session/controller";

/** What one device keeps at most, with the photos and videos. */
export const ARCHIVE_MAX_BYTES = 300 * 2 ** 20;
/** The largest video it keeps. A phone seals the file in one piece, in its memory. */
export const KEPT_VIDEO_MAX_BYTES = Platform.OS === "web" ? ARCHIVE_MAX_BYTES : 50_000_000;

/** A photo of a kept story, or the picture of its video, without its bytes. */
export type KeptPhoto = {
  readonly size: number;
  readonly mediaType: string;
  readonly altText: string;
  /** What lay over it, if anything. */
  readonly words: StoryWords | null;
};

/** The video of a kept story as it was published, an MP4, without its bytes. */
export type KeptVideo = {
  readonly contentId: string;
  readonly size: number;
  readonly durationMillis: number;
  readonly width: number;
  readonly height: number;
};

/** One story as it was published. Whom it mentioned is not kept. */
export type KeptStory = {
  readonly id: string;
  /** When it was published, in seconds. */
  readonly at: number;
  /** Empty for one with a photo or a video. */
  readonly text: string;
  readonly language: string | null;
  readonly paidPartnership: boolean;
  /** For one with a video its picture, with the description. */
  readonly photo: KeptPhoto | null;
  readonly video?: KeptVideo;
};

/** The one record, which holds the choice too. Each photo and each video has a name of its own. */
type Archive = {
  readonly account: string;
  readonly on: boolean;
  /** Newest first. */
  readonly stories: readonly KeptStory[];
};

/** What the page shows: the archive as this tab read it last. */
export type ShownArchive =
  | { readonly kind: "reading" | "failed" }
  | {
      readonly kind: "ready";
      readonly on: boolean;
      readonly stories: readonly KeptStory[];
      /** How much of `ARCHIVE_MAX_BYTES` it takes. */
      readonly bytes: number;
    };

/**
 * What became of a story the hub took: `large` for a video over
 * `KEPT_VIDEO_MAX_BYTES`, `failed` where the device refused or the session ended.
 */
export type Keeping = "off" | "kept" | "large" | "full" | "failed";

const RECORD = "story-archive";
/** What the file `id` of the record is stored under: a photo has the id of its story. */
const fileOf = (id: string) => `${RECORD}-${id}` as const;
/** The id of the video of the story `id`, which has a picture under the story's own. */
const videoOf = (id: string) => `${id}-video`;

/**
 * Each video has an entry of its own beside its story, `{ id, file: true }`. An
 * app from before videos takes the record for one it cannot read: it shows
 * nothing false and changes nothing, and at the end of the session it erases
 * the file of every entry, so also this one.
 */
function encoded({ stories, ...archive }: Archive): Uint8Array {
  const files = stories.flatMap(({ id, video }) => (video ? { id: videoOf(id), file: true } : []));
  return new TextEncoder().encode(JSON.stringify({ ...archive, stories: [...stories, ...files] }));
}
const fileBytes = (archive: Archive) =>
  archive.stories.reduce(
    (sum, { photo, video }) => sum + (photo?.size ?? 0) + (video?.size ?? 0),
    0,
  );

function isPhoto(value: unknown): value is KeptPhoto {
  const { size, mediaType, altText, words }: Partial<Record<keyof KeptPhoto, unknown>> =
    Object(value);
  const { place, text }: Partial<Record<keyof StoryWords, unknown>> = Object(words);
  return (
    typeof size === "number" &&
    typeof mediaType === "string" &&
    typeof altText === "string" &&
    (words === null ||
      (typeof text === "string" && (place === "top" || place === "middle" || place === "bottom")))
  );
}

function isVideo(value: unknown): value is KeptVideo {
  const { contentId, ...numbers }: Partial<Record<keyof KeptVideo, unknown>> = Object(value);
  const { size, durationMillis, width, height } = numbers;
  return (
    typeof contentId === "string" &&
    [size, durationMillis, width, height].every((one) => typeof one === "number")
  );
}

function isStory(value: unknown): value is KeptStory {
  const story: Partial<Record<keyof KeptStory, unknown>> = Object(value);
  return (
    typeof story.id === "string" &&
    typeof story.at === "number" &&
    typeof story.text === "string" &&
    (story.language === null || typeof story.language === "string") &&
    typeof story.paidPartnership === "boolean" &&
    (story.photo === null ? story.video === undefined : isPhoto(story.photo)) &&
    (story.video === undefined || isVideo(story.video))
  );
}

const heldIn = (bytes: Uint8Array): Partial<Record<keyof Archive, unknown>> =>
  Object(JSON.parse(new TextDecoder().decode(bytes)));

/** The archive in `bytes`. Throws for bytes this version did not write: they are never replaced unread. */
function decoded(bytes: Uint8Array): Archive {
  const { account, on, stories: entries } = heldIn(bytes);
  const stories: unknown[] = Array.isArray(entries)
    ? entries.filter((entry) => Object(entry).file !== true)
    : [null];
  if (typeof account !== "string" || typeof on !== "boolean" || !stories.every(isStory)) {
    throw new Error("no story archive of this version");
  }
  return { account, on, stories };
}

/** Deletes the photos and videos that `bytes` names, also where another version of the app wrote them. */
async function eraseFiles(store: SecretStore, bytes: Uint8Array): Promise<void> {
  const { stories } = heldIn(bytes);
  for (const story of Array.isArray(stories) ? stories : []) {
    const { id }: { id?: unknown } = Object(story);
    if (typeof id === "string") await store.delete(fileOf(id));
  }
}

/**
 * Erases the archive of whichever account has it. The files go before the
 * record that names them, so that a call after an interrupted one ends it.
 */
export async function eraseStoryArchive(store: SecretStore): Promise<void> {
  const bytes = await store.get(RECORD);
  if (bytes === null) return;
  await eraseFiles(store, bytes);
  await store.delete(RECORD);
}

/**
 * The archive of one signed-in account. The record in `store` is the owner,
 * and each change reads it again and replaces what it read, so two tabs lose
 * nothing to each other. `store` refuses a write once the session ended.
 */
export class StoryArchive {
  readonly #account: string;
  readonly #store: SecretStore;
  readonly #most: number;
  readonly #mostVideo: number;
  readonly #listeners = new Set<() => void>();
  /** The stories in the record whose files are on their way. No page shows them yet. */
  readonly #storing = new Set<string>();
  readonly #missed = new Map<string, Keeping>();
  #shown: ShownArchive = { kind: "reading" };

  constructor(
    account: string,
    store: SecretStore,
    most = ARCHIVE_MAX_BYTES,
    mostVideo = KEPT_VIDEO_MAX_BYTES,
  ) {
    this.#account = account;
    this.#store = store;
    this.#most = most;
    this.#mostVideo = mostVideo;
  }

  getSnapshot = (): ShownArchive => this.#shown;

  subscribe = (listener: () => void): (() => void) => {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  };

  #show(archive: Archive | null): void {
    this.#shown =
      archive === null
        ? { kind: "failed" }
        : {
            kind: "ready",
            on: archive.on,
            stories: archive.stories.filter(({ id }) => !this.#storing.has(id)),
            bytes: fileBytes(archive) + encoded(archive).length,
          };
    for (const listener of this.#listeners) listener();
  }

  /** `others`: the record is another account's, whose erasing was cut off, or who came after this one. */
  async #read(): Promise<{ bytes: Uint8Array | null; archive: Archive; others: boolean }> {
    const bytes = await this.#store.get(RECORD);
    const archive = bytes === null ? null : decoded(bytes);
    const others = archive !== null && archive.account !== this.#account;
    return archive === null || others
      ? { bytes, archive: { account: this.#account, on: false, stories: [] }, others }
      : { bytes, archive, others };
  }

  /** Changes the record by `next`, which can run again; `null` leaves it. Resolves what it holds then. */
  async #change(next: (archive: Archive) => Archive | null): Promise<Archive> {
    for (;;) {
      const { bytes, archive, others } = await this.#read();
      const changed = next(archive);
      if (changed === null) return archive;
      if (await this.#store.replace(RECORD, bytes, encoded(changed))) {
        // Only now: the write says that this account is the one signed in.
        if (others && bytes !== null) await eraseFiles(this.#store, bytes);
        this.#show(changed);
        return changed;
      }
    }
  }

  async #settled<T>(run: () => Promise<T>): Promise<Outcome<T>> {
    try {
      return { ok: true, value: await run() };
    } catch {
      return { ok: false, problem: { kind: "storage" } };
    }
  }

  /** Reads the archive for the snapshot. Resolves to whether it is on. */
  async read(): Promise<Outcome<boolean>> {
    const read = await this.#settled(() => this.#read());
    this.#show(read.ok ? read.value.archive : null);
    return read.ok ? { ok: true, value: read.value.archive.on } : read;
  }

  /** Turns keeping on or off. What is kept stays either way. */
  turn(on: boolean): Promise<Outcome<boolean>> {
    return this.#settled(async () => (await this.#change((archive) => ({ ...archive, on }))).on);
  }

  /**
   * Keeps `story`, with the files that `read` gives, if the person turned that on.
   * Nothing makes room by itself: a story that does not fit is not kept. After
   * a failure nothing of the story stays.
   */
  async keep(
    story: KeptStory,
    read: (part: "photo" | "video") => Promise<Uint8Array>,
  ): Promise<Keeping> {
    if (story.photo !== null) this.#storing.add(story.id);
    let keeping = await this.#enter(story).catch((): Keeping => "failed");
    if (keeping === "kept" && story.photo !== null) {
      // The record names the files before they are there, so nothing lies here unnamed.
      try {
        await this.#store.replace(fileOf(story.id), null, await read("photo"));
        if (story.video) {
          await this.#store.replace(fileOf(videoOf(story.id)), null, await read("video"));
        }
      } catch {
        keeping = "failed";
      }
    }
    this.#storing.delete(story.id);
    if (keeping === "failed") await this.remove(story.id);
    else if (keeping === "kept" && story.photo !== null) await this.read();
    if (keeping !== "off" && keeping !== "kept") this.#missed.set(story.id, keeping);
    return keeping;
  }

  /** Puts `story` into the record, if it is on and has the room. */
  async #enter(story: KeptStory): Promise<Keeping> {
    const entered: { keeping: Keeping } = { keeping: "off" };
    await this.#change((archive) => {
      const next = { ...archive, stories: [story, ...archive.stories] };
      const fits = fileBytes(next) + encoded(next).length <= this.#most;
      const large = (story.video?.size ?? 0) > this.#mostVideo;
      entered.keeping = !archive.on ? "off" : large ? "large" : fits ? "kept" : "full";
      return entered.keeping === "kept" ? next : null;
    });
    return entered.keeping;
  }

  /** Why this tab did not keep the story, if it was to. */
  missed(id: string): Keeping | undefined {
    return this.#missed.get(id);
  }

  /** Deletes the copy of a story, if there is one. */
  remove(id: string): Promise<Outcome<null>> {
    return this.#drop(async () => [id]);
  }

  /** Deletes every copy. The choice stays. */
  clear(): Promise<Outcome<null>> {
    return this.#drop(async () => (await this.#read()).archive.stories.map((story) => story.id));
  }

  #drop(which: () => Promise<readonly string[]>): Promise<Outcome<null>> {
    return this.#settled(async () => {
      const ids = new Set(await which());
      for (const id of ids) {
        await this.#store.delete(fileOf(id));
        await this.#store.delete(fileOf(videoOf(id)));
      }
      await this.#change((archive) => {
        const stories = archive.stories.filter((story) => !ids.has(story.id));
        return stories.length === archive.stories.length ? null : { ...archive, stories };
      });
      return null;
    });
  }

  /** The photo of a kept story, or the picture of its video, `null` if this device lost it. */
  photo(id: string): Promise<Uint8Array | null> {
    return this.#store.get(fileOf(id));
  }

  /** The video of a kept story, `null` if it has none or this device lost it. */
  video(id: string): Promise<Uint8Array | null> {
    return this.#store.get(fileOf(videoOf(id)));
  }
}
