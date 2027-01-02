// Making a highlight of a story: an ordinary post with a manifest of its own,
// so it outlives the story. A story that is over leaves it.

import type { MemoryPendingStore, PublishResult } from "@whitespace/crypto";
import { scannedSize } from "@whitespace/crypto/image-header";
import { placeOf, problemOfRetry } from "../compose/refusals";
import type {
  AccountApi,
  ComposedPhoto,
  ComposedRecording,
  Outcome,
  Post,
  Story,
  VideoStoryContent,
} from "../session/controller";
import type { Problem } from "../session/problems";
import { STORY_ASPECT } from "../stories/localPicture";
import type { DraftClock } from "./draft";
import type { ImageStore } from "./images";
import type { PagedList } from "./pagedList";
import type { KeptStory, StoryArchive } from "./storyArchive";

/** What a story gives its highlight. */
type Kept = {
  readonly id: string;
  /** Its text, or the words over its photo or video, which stand below it there. */
  readonly text: string;
  readonly language: string | null;
  readonly paidPartnership: boolean;
  readonly photo: ComposedPhoto | null;
  readonly video: ComposedRecording | null;
  /** The provider that holds the photo or the video while the story lives, or null. */
  readonly heldAt: string | null;
};

/**
 * How often a run waits for a check before the person tries again: of a photo on
 * the person's own computer, or of a video that a kept copy sent, which takes minutes.
 */
const MOST_WAITS = { photo: 12, video: 120 };

const NO_PHOTO = { kind: "highlight", why: "no_photo" } as const satisfies Problem;
const NO_VIDEO = { kind: "highlight", why: "no_video" } as const satisfies Problem;

/** What a highlight shares with its story: the photo or the video, and the text. */
const markOf = (media: string | null, text: string) => JSON.stringify([media, text]);

const markOfPost = (post: Post) => {
  if (post.kind !== "text") return null;
  const media = post.parts.flatMap((part) => {
    if (part.kind === "image") return part.image.original;
    return part.kind === "recording" ? (part.recording.original ?? []) : [];
  });
  const texts = post.parts.map((part) => (part.kind === "text" ? part.text : ""));
  return markOf(media[0] ?? null, texts.join(""));
};

const markOfStory = ({ content }: Story) => {
  if (content.kind === "text") return markOf(null, content.text);
  const media = content.kind === "video" ? content.recording : content.image;
  return markOf(media.original, content.words?.text ?? "");
};

/** The highlight of `story` among `posts`, by its photo or video and its text: the hub keeps no link between the two. */
export const highlightOf = (story: Story, posts: readonly Post[]): Post | undefined => {
  const mark = markOfStory(story);
  return posts.find((post) => markOfPost(post) === mark);
};

/** What a refusal of the post means, in the words of a story, which is what the person sees. */
function problemOfRefusal(code: string): Problem {
  const placed = placeOf(code, 0, [], [{ key: "", contentId: "" }]);
  switch (placed.at) {
    case "text":
    case "screen":
      return placed.problem;
    case "alt":
      return { kind: "story_text", code: placed.code };
    case "photo":
      return { kind: "story_photo", fault: placed.fault };
    case "recording":
      return placed.refusal === "too_slow"
        ? { kind: "story_video", fault: "too_slow" }
        : { kind: "unexpected" };
  }
}

/**
 * Publishes highlights of the account's stories. Doing it twice makes one: it
 * looks into the row first, and a run whose answer was lost goes on with the
 * post it signed.
 */
export class HighlightKeeper {
  readonly #api: AccountApi;
  readonly #row: PagedList<Post>;
  readonly #images: ImageStore;
  readonly #archive: StoryArchive;
  readonly #clock: DraftClock;
  /** What a story's last run left, by the id of the story. */
  readonly #left = new Map<string, MemoryPendingStore>();
  readonly #stop = new AbortController();

  constructor(
    api: AccountApi,
    row: PagedList<Post>,
    images: ImageStore,
    archive: StoryArchive,
    clock: DraftClock,
  ) {
    this.#api = api;
    this.#row = row;
    this.#images = images;
    this.#archive = archive;
    this.#clock = clock;
  }

  /** Makes one of a live story, whose photo or video needs no upload. */
  async keepLive({ id, content, language, paidPartnership }: Story): Promise<Outcome<null>> {
    const shared = { id, language, paidPartnership, photo: null, video: null };
    if (content.kind === "text") return this.#keep({ ...shared, text: content.text, heldAt: null });
    if (content.kind === "video") {
      const video = await this.#liveVideo(content);
      if (!video.ok) return video;
      return this.#keep({ ...shared, text: content.words?.text ?? "", ...video.value });
    }
    const { original, size, mediaType, altText, locations } = content.image;
    const shown = this.#images.stateOf(content.image);
    if (shown.kind !== "shown" || mediaType === null) {
      return { ok: false, problem: { kind: "unreachable" } };
    }
    const { width, height } = shown;
    const photo = { contentId: original, size, mediaType, width, height, altText };
    return this.#keep({
      ...shared,
      text: content.words?.text ?? "",
      photo: { ...photo, aspect: STORY_ASPECT },
      heldAt: locations[0] ?? null,
    });
  }

  /** The video of a live story as a post states it, and the provider that holds it. */
  async #liveVideo({ recording, signed }: VideoStoryContent) {
    const { original, altText: words, picture } = recording;
    if (!signed || original === null || picture === null || typeof picture === "string") {
      return { ok: false, problem: { kind: "unexpected" } } as const;
    }
    const { manifest, durationMillis, width, height } = signed;
    const size = await this.#api.readVideoSize(manifest, original);
    if (!size.ok) return size;
    const poster = { contentId: picture.original, size: picture.size, width, height };
    const file = { contentId: original, size: size.value, durationMillis };
    const video = { ...file, words, poster, cover: null };
    return { ok: true, value: { video, heldAt: picture.locations[0] ?? null } } as const;
  }

  /** Makes one of a story that this device keeps, from its copy of the photo or the video. */
  async keepCopy({ id, text, photo, video: film, language, paidPartnership }: KeptStory) {
    const shared = { id, language, paidPartnership, video: null, heldAt: null };
    if (photo === null) return this.#keep({ ...shared, text, photo: null });
    const bytes = await this.#archive.photo(id).catch(() => null);
    const size = bytes === null ? null : scannedSize(bytes, photo.mediaType);
    if (bytes === null || size === null) return { ok: false, problem: NO_PHOTO } as const;
    const contentId = this.#api.contentIdOf(bytes);
    const { mediaType, altText, words } = photo;
    if (film) {
      const { width, height, ...file } = film;
      const poster = { contentId, size: bytes.length, width, height };
      const video = { ...file, words: altText, poster, cover: null };
      return this.#keep({ ...shared, text: words?.text ?? "", photo: null, video });
    }
    const described = { contentId, size: bytes.length, mediaType, altText, ...size };
    const whole = { ...described, aspect: STORY_ASPECT } as const;
    return this.#keep({ ...shared, text: words?.text ?? "", photo: whole });
  }

  /** Stops what runs, once the session ended. */
  end(): void {
    this.#stop.abort();
  }

  async #keep(kept: Kept): Promise<Outcome<null>> {
    await this.#row.refresh();
    const { first, items } = this.#row.getSnapshot();
    if (first.kind === "error") return { ok: false, problem: first.problem };
    const mark = markOf((kept.video ?? kept.photo)?.contentId ?? null, kept.text);
    if (items.some((post) => markOfPost(post) === mark)) {
      this.#left.delete(kept.id);
      return { ok: true, value: null };
    }
    const store = this.#left.get(kept.id) ?? this.#api.pendingStore();
    if (store.value === null) {
      const prepared = this.#api.preparePost(
        {
          text: kept.text,
          language: kept.language,
          paidPartnership: kept.paidPartnership,
          photos: kept.photo === null ? [] : [kept.photo],
          recording: kept.video,
          places: { organisation: null, project: null, onTimeline: true },
          commentsFrom: "everyone",
          organisation: null,
          highlight: true,
          topic: null,
          heldAt: kept.heldAt,
        },
        null,
      );
      if (!prepared.ok) return { ok: false, problem: { kind: "unexpected" } };
      store.put(prepared.pending);
      this.#left.set(kept.id, store);
    }
    const lost = { file: false };
    const bytes = async (contentId: string) => {
      const isVideo = contentId === kept.video?.contentId;
      const copy = await (isVideo ? this.#archive.video(kept.id) : this.#archive.photo(kept.id));
      if (copy !== null) return copy;
      lost.file = true;
      throw new Error("no copy of the file");
    };
    const most = kept.video === null ? MOST_WAITS.photo : MOST_WAITS.video;
    const result = await this.#run(store, bytes, most).catch(() => null);
    if (result?.kind === "published") {
      this.#left.delete(kept.id);
      await this.#row.refresh();
      return { ok: true, value: null };
    }
    // Only a signed post can be at the hub, so only that is sent again, and
    // not once the hub deleted its files: then it published no such post.
    if (store.value?.post === null || result?.kind === "abandoned") this.#left.delete(kept.id);
    if (lost.file) return { ok: false, problem: kept.video === null ? NO_PHOTO : NO_VIDEO };
    if (result?.kind === "retry") return { ok: false, problem: problemOfRetry(result.reason) };
    if (result?.kind === "refused") {
      return { ok: false, problem: problemOfRefusal(result.refusal.code) };
    }
    return { ok: false, problem: { kind: "unexpected" } };
  }

  async #run(
    store: MemoryPendingStore,
    bytes: (contentId: string) => Promise<Uint8Array>,
    most: number,
  ): Promise<PublishResult | null> {
    const { signal } = this.#stop;
    for (let waits = 0; store.value !== null; waits += 1) {
      const { value: pending, save } = store;
      const result = await this.#api.publishPost({ pending, save, bytes, signal });
      const waiting = result.kind === "retry" && result.reason === "scan_pending";
      if (!waiting || waits === most) return result;
      const ms = (result.after ?? 5) * 1000;
      await new Promise<void>((resolve) => void this.#clock.after(ms, resolve));
    }
    return null;
  }
}
