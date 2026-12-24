// Making a highlight of a story: an ordinary post with a manifest of its own,
// so it outlives the story. A story that is over leaves it.

import type { MemoryPendingStore, PublishResult, RetryReason } from "@whitespace/crypto";
import { headerSize } from "@whitespace/crypto/image-header";
import { placeOf } from "../compose/refusals";
import type { AccountApi, ComposedPhoto, Outcome, Post, Story } from "../session/controller";
import type { Problem } from "../session/problems";
import { STORY_ASPECT } from "../stories/localPicture";
import type { DraftClock } from "./draft";
import type { ImageStore } from "./images";
import type { PagedList } from "./pagedList";
import type { KeptStory, StoryArchive } from "./storyArchive";

/** What a story gives its highlight. */
type Kept = {
  readonly id: string;
  /** Its text, or the words over its photo, which stand below it there. */
  readonly text: string;
  readonly language: string | null;
  readonly paidPartnership: boolean;
  readonly photo: ComposedPhoto | null;
  /** The provider that holds the photo while the story lives, or null. */
  readonly heldAt: string | null;
};

/** How often a run waits for the check of a photo on the person's own computer before the person tries again. */
const MOST_WAITS = 12;

const NO_PHOTO = { kind: "highlight", why: "no_photo" } as const satisfies Problem;

/** What a highlight shares with its story: the photo, and the text. */
const markOf = (photo: string | null, text: string) => JSON.stringify([photo, text]);

const markOfPost = (post: Post) => {
  if (post.kind !== "text") return null;
  const photo = post.parts.find((part) => part.kind === "image")?.image.original ?? null;
  return markOf(photo, post.parts.map((part) => (part.kind === "text" ? part.text : "")).join(""));
};

const markOfStory = ({ content }: Story) => {
  if (content.kind === "video") return null;
  if (content.kind === "text") return markOf(null, content.text);
  return markOf(content.image.original, content.words?.text ?? "");
};

/** The highlight of `story` among `posts`, by its photo and text: the hub keeps no link between the two. */
export const highlightOf = (story: Story, posts: readonly Post[]): Post | undefined => {
  const mark = markOfStory(story);
  return mark === null ? undefined : posts.find((post) => markOfPost(post) === mark);
};

function problemOfRetry(reason: RetryReason): Problem {
  switch (reason) {
    case "network":
      return { kind: "unreachable" };
    case "rate_limited":
      return { kind: "rate_limited" };
    case "node_off":
    case "node_full":
    case "node_slow":
      return { kind: "node_unreachable" };
    case "unavailable":
    case "upload_running":
    case "scan_pending":
    case "unexpected":
    case "in_flight":
      return { kind: "server" };
  }
}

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
      return { kind: "unexpected" };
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

  /** Makes one of a live story, whose photo needs no upload. */
  async keepLive({ id, content, language, paidPartnership }: Story): Promise<Outcome<null>> {
    if (content.kind === "video") return { ok: false, problem: { kind: "unexpected" } };
    const shared = { id, language, paidPartnership };
    if (content.kind === "text") {
      return this.#keep({ ...shared, text: content.text, photo: null, heldAt: null });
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

  /** Makes one of a story that this device keeps, from its copy of the photo. */
  async keepCopy({ id, text, photo, language, paidPartnership }: KeptStory) {
    const shared = { id, language, paidPartnership, heldAt: null };
    if (photo === null) return this.#keep({ ...shared, text, photo: null });
    const bytes = await this.#archive.photo(id).catch(() => null);
    const size = bytes === null ? null : headerSize(bytes, photo.mediaType);
    if (bytes === null || size === null) return { ok: false, problem: NO_PHOTO } as const;
    const contentId = this.#api.contentIdOf(bytes);
    const { mediaType, altText, words } = photo;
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
    const mark = markOf(kept.photo?.contentId ?? null, kept.text);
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
          recording: null,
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
    const lost = { photo: false };
    const bytes = async () => {
      const copy = await this.#archive.photo(kept.id);
      if (copy !== null) return copy;
      lost.photo = true;
      throw new Error("no copy of the photo");
    };
    const result = await this.#run(store, bytes).catch(() => null);
    if (result?.kind === "published") {
      this.#left.delete(kept.id);
      await this.#row.refresh();
      return { ok: true, value: null };
    }
    // Only a signed post can be at the hub, so only that is sent again.
    if (store.value?.post === null) this.#left.delete(kept.id);
    if (lost.photo) return { ok: false, problem: NO_PHOTO };
    if (result?.kind === "retry") return { ok: false, problem: problemOfRetry(result.reason) };
    if (result?.kind === "refused") {
      return { ok: false, problem: problemOfRefusal(result.refusal.code) };
    }
    return { ok: false, problem: { kind: "unexpected" } };
  }

  async #run(
    store: MemoryPendingStore,
    bytes: () => Promise<Uint8Array>,
  ): Promise<PublishResult | null> {
    const { signal } = this.#stop;
    for (let waits = 0; store.value !== null; waits += 1) {
      const { value: pending, save } = store;
      const result = await this.#api.publishPost({ pending, save, bytes, signal });
      const waiting = result.kind === "retry" && result.reason === "scan_pending";
      if (!waiting || waits === MOST_WAITS) return result;
      const ms = (result.after ?? 5) * 1000;
      await new Promise<void>((resolve) => void this.#clock.after(ms, resolve));
    }
    return null;
  }
}
