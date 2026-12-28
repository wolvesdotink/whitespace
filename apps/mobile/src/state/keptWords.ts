// The words a person did not send. Their owners write them here and read them
// back. They are held in memory for the session, and a phone, whose system ends
// an app behind others to free memory, also keeps them for the next start,
// which tells what that end cut off.

import { AppState } from "react-native";
import { type Area, areaIn } from "../areas/areas";
import type { OwnPartnership } from "../collaborations/partners";
import type { CommentsFrom } from "../session/controller";
import { type AccountValue, type DeviceValue, storedValue } from "../session/deviceValue";
import type { PageKind } from "../session/problems";
import type { KeyValue } from "../stories/opened";
import { isTopic, type Topic } from "../topics/topics";

export type Words = {
  readonly text: string;
  readonly language?: string | null | undefined;
  readonly paidPartnership: boolean;
  /** The ids of the pages chosen for a post, without which it would come back for everyone. */
  readonly pages?: PageIds;
  /** Whose comments a post takes, for the same reason. */
  readonly commentsFrom?: CommentsFrom;
  /** What a post is about. */
  readonly topic?: Topic | null;
  /** The place it is about. */
  readonly area?: Area | null;
  /** The id of the organisation a post is by, without which it would come back as the person's own. */
  readonly voice?: string | null;
  /** The partnership they count for, without which they would come back without the label. */
  readonly partnership?: OwnPartnership | null;
  /** How many photos were with the text. They are not kept. */
  readonly photos: number;
  /** Whether a video or a sound was. It is not kept either. */
  readonly recording?: boolean;
  /** While a send is not settled: whether the hub may have it. */
  readonly sent: "no" | "maybe" | null;
};

export type PageIds = Readonly<Record<PageKind, string | null>>;

export const NO_WORDS: Words = { text: "", paidPartnership: false, photos: 0, sent: null };

/**
 * By `post`, `story`, `comment:` and the id of the post it is for, or
 * `complaint:` and the id of the case about the person's own content. What
 * they write about somebody else, in a report, is never here.
 */
export type Kept = Readonly<Record<string, Words>>;

/** What the last run of the app did not finish. */
type CutOff = Pick<Words, "sent" | "photos" | "recording"> & { readonly name: "post" | "story" };

function wordsIn(value: unknown): Words {
  const {
    text,
    language,
    paidPartnership,
    pages,
    commentsFrom,
    topic,
    area,
    voice,
    partnership,
    photos,
    recording,
    sent,
  }: Partial<Record<keyof Words, unknown>> = Object(value);
  const { id, name }: Partial<Record<keyof OwnPartnership, unknown>> = Object(partnership);
  const { organisation, project }: Partial<Record<PageKind, unknown>> = Object(pages);
  return {
    text: typeof text === "string" ? text : "",
    language: typeof language === "string" || language === null ? language : undefined,
    paidPartnership: paidPartnership === true,
    pages: {
      organisation: typeof organisation === "string" ? organisation : null,
      project: typeof project === "string" ? project : null,
    },
    commentsFrom:
      commentsFrom === "followers" || commentsFrom === "nobody" ? commentsFrom : "everyone",
    topic: isTopic(topic) ? topic : null,
    area: areaIn(area),
    voice: typeof voice === "string" ? voice : null,
    partnership: typeof id === "string" && typeof name === "string" ? { id, name } : null,
    photos: typeof photos === "number" ? photos : 0,
    recording: recording === true,
    sent: sent === "no" || sent === "maybe" ? sent : null,
  };
}

export const storedWords = (storage: KeyValue): DeviceValue<Kept> =>
  storedValue(storage, "whitespace.unsentWords", (all) =>
    Object.fromEntries(Object.entries(all ?? {}).map(([name, words]) => [name, wordsIn(words)])),
  );

/**
 * How long after the last letter the text goes to the disk. A phone that
 * leaves the front writes at once, so this is what a crash can cost.
 */
const REST = 2000;

export class KeptWords {
  readonly #storage: AccountValue<Kept> | null;
  readonly #listeners = new Set<() => void>();
  #front: { remove(): void } | null = null;
  #all: Kept;
  #cutOff: readonly CutOff[];
  #blocked = false;
  /** The storage did not take the last write. */
  #stale = false;
  /** A write that waits for the person to rest. */
  #late: ReturnType<typeof setTimeout> | null = null;

  /** Without a storage, as in a browser, they stay in memory alone. */
  constructor(storage: AccountValue<Kept> | null = null) {
    this.#storage = storage;
    this.#all = storage?.read() ?? {};
    this.#cutOff = (["post", "story"] as const)
      .map((name) => {
        const { sent, photos, recording = false } = this.read(name);
        return { name, sent, photos, recording };
      })
      .filter(({ sent, photos, recording }) => sent !== null || photos > 0 || recording);
    for (const { name } of this.#cutOff) {
      this.#all = {
        ...this.#all,
        [name]: { ...this.read(name), sent: null, photos: 0, recording: false },
      };
    }
    this.start();
  }

  /** Writes from now on. */
  start(): void {
    if (this.#storage === null) return;
    // The app leaves the front before a system ends it.
    this.#front ??= AppState.addEventListener("change", (state) => {
      if (state !== "active" || this.#stale) this.#write();
    });
  }

  /** Writes no more: the storage may belong to another run or session now. */
  end(): void {
    this.#front?.remove();
    this.#front = null;
    this.#forget();
  }

  getSnapshot = (): readonly CutOff[] => this.#cutOff;

  subscribe = (listener: () => void): (() => void) => {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  };

  read(name: string): Words {
    return this.#all[name] ?? NO_WORDS;
  }

  /** The words kept under `name` as text alone. */
  text(name: string) {
    return {
      read: () => this.read(name).text,
      write: (text: string) => this.keep(name, { ...NO_WORDS, text }),
    };
  }

  /**
   * Takes the place of what is kept under `name`. A write waits for the disk,
   * too long for each letter: a change of the text alone waits until the
   * person rests or leaves the front. Who they are by, and for which
   * partnership, does not: a crash would make them the person's own, or take
   * the label from them.
   */
  keep(name: string, words: Words): void {
    const { [name]: before, ...others } = this.#all;
    const { text, photos, recording = false, sent } = words;
    const empty = text.trim() === "" && photos === 0 && !recording && sent === null;
    if (empty && before === undefined) return;
    this.#all = empty ? others : { ...others, [name]: words };
    // The person sent it again.
    if (sent !== null) this.#settle(name);
    const same =
      before?.sent === sent &&
      before.photos === photos &&
      (before.recording ?? false) === recording &&
      before.voice === words.voice &&
      before.partnership?.id === words.partnership?.id;
    if (this.#stale || empty || !same) this.#write();
    else if (this.#front !== null) {
      this.#forget();
      this.#late = setTimeout(() => this.#write(), REST);
    }
  }

  /** The person read the notice about `name`. */
  dismiss(name: string): void {
    this.#settle(name);
    this.#write();
  }

  /** While the device is blocked, its storage holds none of the words. */
  block(blocked: boolean): void {
    if (blocked === this.#blocked) return;
    this.#blocked = blocked;
    this.#write();
  }

  /** A notice nobody dismissed is there again after the next end. */
  #write(): void {
    // This one says all that the waiting one would, and what went since.
    this.#forget();
    if (this.#front === null) return;
    const all = { ...this.#all };
    for (const { name, sent, photos, recording } of this.#cutOff) {
      const words = this.read(name);
      const files = {
        photos: words.photos || photos,
        recording: words.recording || recording === true,
      };
      all[name] = { ...words, sent, ...files };
    }
    this.#stale = this.#storage?.write(this.#blocked ? {} : all) === false;
  }

  #forget(): void {
    if (this.#late !== null) clearTimeout(this.#late);
    this.#late = null;
  }

  #settle(name: string): void {
    if (!this.#cutOff.some((entry) => entry.name === name)) return;
    this.#cutOff = this.#cutOff.filter((entry) => entry.name !== name);
    for (const listener of this.#listeners) listener();
  }
}
