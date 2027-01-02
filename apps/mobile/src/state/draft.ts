// The post being written. It lives in memory for as long as the account is
// signed in on this tab, so leaving the create tab keeps it; a reload loses
// it (see the app README, "Decisions"). This store is the one owner of the
// draft the person edits, of the copies of its photos and their addresses,
// and of the pending post that `publishPost` advances.

import type {
  AspectRatioCode,
  PartOfTerms,
  PendingPost,
  PublishProgress,
  PublishResult,
  RetryReason,
  SavePending,
  SharedDraftOf,
} from "@whitespace/crypto";
import type { MessageId } from "@whitespace/i18n";
import type { Area } from "../areas/areas";
import type { HeldFiles } from "../collaborations/api";
import type { OwnPartnership } from "../collaborations/partners";
import { type ComposeProblem, type NamedPhoto, placeOf } from "../compose/refusals";
import type { Speaker } from "../compose/voices";
import { newCreationKey } from "../members/api";
import type { SharedDraft } from "../organisations/drafts";
import { PhotoFile } from "../photos/photoFile";
import type {
  FileBytes,
  PhotoPrep,
  PhotoRefusal,
  PickedPhoto,
  PreparedPhoto,
} from "../photos/prepare";
import { type ChosenPages, NO_PAGES, type PlacePage, placesOfNew } from "../places/pages";
import type { PickedRecording, RecordingRefusal } from "../recordings/prepare";
import type { AccountApi, CommentsFrom, ComposedPhoto } from "../session/controller";
import {
  mayHaveArrived,
  type PageKind,
  type Problem,
  problemOf,
  sharedDraftRefusal,
} from "../session/problems";
import type { Topic } from "../topics/topics";
import { KeptWords, type PageIds } from "./keptWords";
import {
  aspectOf,
  heldUploads,
  type LastDraft,
  type LoadPicture,
  lastRecording,
} from "./lastDraft";
import { type DraftRecording, isHere, RecordingFiles, recordingReady, takeBack } from "./recording";
import { isStep, type Upload, UploadReport } from "./uploadReport";

/**
 * The most photos a post holds: the posts protocol allows 32 blocks
 * (section 16), and one stays free for the text, so a person who picked
 * the most photos can still write. Picked files past it are left out.
 */
export const MAX_PHOTOS = 31;

/**
 * How many runs in a row the store starts by itself after `retry`. Then it
 * waits for the person ("Try again"), so a device that stays offline does
 * not send for ever.
 */
export const AUTO_RETRIES = 5;

/**
 * The longest wait the store schedules by itself. A hub that asks for more,
 * as a rate limit of many minutes does, gets a "Try again" instead of a
 * timer the person cannot see end.
 */
export const MAX_AUTO_WAIT_MS = 15 * 60_000;

/**
 * The wait before the `streak`-th automatic run after a retry without a
 * time of its own, such as a lost connection: 5 seconds, doubling, at most
 * a minute. The five runs of `AUTO_RETRIES` take 5 + 10 + 20 + 40 + 60
 * seconds, a little over two minutes, before the store stops by itself.
 */
function backoff(streak: number): number {
  return Math.min(60_000, 5_000 * 2 ** Math.max(0, streak - 1));
}

/**
 * The wait before the `streak`-th run in a row that a draft starts by
 * itself after `retry`, in milliseconds, or null where it leaves the next
 * run to the person. `after` is the hub's own wait in seconds, if it named one.
 */
export function autoWait(streak: number, after: number | null): number | null {
  const wait = after === null ? backoff(streak) : after * 1000;
  return streak <= AUTO_RETRIES && wait <= MAX_AUTO_WAIT_MS ? wait : null;
}

/** The copy of a photo that the post publishes, once the platform made it. */
export type PhotoCopy =
  | { readonly kind: "making" }
  | {
      readonly kind: "ready";
      /** Of the file that the screen draws. */
      readonly contentId: string;
      /** Of the AVIF that can go out in its place, once it is made. */
      readonly avif?: string;
      readonly size: number;
      readonly mediaType: string;
      readonly width: number;
      readonly height: number;
      /** The frame the copy has: the one chosen, or the nearest one. */
      readonly aspect: AspectRatioCode;
      /** Where the screen draws the copy, until the photo leaves the draft. */
      readonly uri: string;
    };

/** The content ids under which the picture of `copy` can be published. */
export const filesOf = ({ contentId, avif }: Extract<PhotoCopy, { kind: "ready" }>) =>
  avif === undefined ? [contentId] : [contentId, avif];

export type DraftPhoto = {
  /** The photo's own name in this draft, for lists and focus. */
  readonly key: string;
  /** The picked file's name, for what the composer says about it. */
  readonly name: string;
  /** The frame the person chose, or `null` for the one nearest to the photo's shape. */
  readonly aspect: AspectRatioCode | null;
  /** As typed; the session constructs it before it signs. */
  readonly altText: string;
  readonly copy: PhotoCopy;
};

/** A picked file that did not become a photo or the recording of the post. */
export type PickRefusal = {
  /** The key the file had as a photo of the draft. */
  readonly key: string;
  readonly name: string;
  readonly refusal:
    | PhotoRefusal
    | { readonly kind: "duplicate" }
    /** A picture of the last draft of a part, which did not load. */
    | { readonly kind: "not_loaded" }
    | { readonly kind: "recording"; readonly why: RecordingRefusal; readonly size: number };
};

export type Publishing =
  /** Nothing runs, and the draft is open. `problem` is why the last try ended, until the draft changes. */
  | { readonly kind: "open"; readonly problem: ComposeProblem | null }
  /**
   * A run of `publishPost` is under way, or with `checking` the hub checks
   * the recording, and the store asks again and again whether it is done.
   */
  | {
      readonly kind: "sending";
      /** As the last step of the run told it. `upload` tells of the bytes since. */
      readonly progress: PublishProgress | null;
      readonly checking: boolean;
      /** Tells of the upload of a video or a sound, while it lasts. */
      readonly upload: UploadReport | null;
    }
  /**
   * A run stopped and can go on unchanged. The store starts the next one
   * by itself at `dueAt` (milliseconds of its clock), or, once `dueAt` is
   * `null`, when the person asks.
   */
  | {
      readonly kind: "waiting";
      readonly reason: RetryReason;
      readonly dueAt: number | null;
      readonly upload: Upload | null;
    }
  /**
   * The hub refused, or the person stopped, while it may hold the signed
   * post: only sending the same post again or giving it up goes on.
   */
  | { readonly kind: "kept"; readonly problem: ComposeProblem | null }
  /** The person chose to edit: the app gives the pending post up at the hub first. */
  | { readonly kind: "checking" }
  /**
   * The hub took the last post, and the draft is empty again. One for a part
   * stays, for another draft after changes. Editing leaves this state.
   */
  | { readonly kind: "published" };

/**
 * What the pending post holds, read from it whenever it changes: nothing;
 * a value with no signed post; a signed post the hub may hold; or a value
 * given up whose abandon has not finished, without a signed post
 * (`abandoning`), or with one the hub may hold (`abandoning_signed`).
 */
export type PendingKind = "none" | "unsigned" | "signed" | "abandoning" | "abandoning_signed";

/**
 * A post whose place, which goes in a request of its own after it, the hub did
 * not confirm. `problem` is `null` while a request is under way.
 */
export type Unplaced = {
  readonly post: string;
  readonly organisation: string | null;
  readonly area: Area;
  readonly problem: Problem | null;
  /** Whether the hub may have the place, since the answer to a request was lost. */
  readonly isUnsure: boolean;
};

export type Draft = {
  readonly text: string;
  /**
   * The language tag the post carries, `null` for none. `undefined` until
   * the person chooses: the composer then offers the device's language.
   */
  readonly language: string | null | undefined;
  /** Whether the post says it is advertising. The person says so anew for each post. */
  readonly paidPartnership: boolean;
  /** The pages the post is for. The person chooses them anew for each post. */
  readonly pages: ChosenPages;
  /**
   * The ids of pages chosen before the app ended. Until each is read and set
   * again, nothing says who would see the post, and it is not published.
   */
  readonly unread: PageIds;
  /** Whose comments the post takes. The person chooses it anew for each post. */
  readonly commentsFrom: CommentsFrom;
  /** What the post is about, or `null` for no topic. The person chooses it anew for each post. */
  readonly topic: Topic | null;
  /** The place it is about, or `null` for none. The person chooses it anew for each post. */
  readonly area: Area | null;
  /** The posts whose place the hub did not confirm, the newest last, until it does or their author leaves one without. */
  readonly unplaced: readonly Unplaced[];
  /**
   * The organisation the post is by, or `null` for the person. They choose it
   * anew for each post. Such a post stands on its page, so of `pages` it can
   * have a project alone, which the organisation is in.
   */
  readonly voice: Speaker | null;
  /** The id of the one picked, now or before the app ended. Until it is read and set, nothing is published. */
  readonly unreadVoice: string | null;
  /**
   * The partnership it counts for, or `null`. The person chooses it anew for
   * each post. Such a post is theirs, says that it is advertising and stands
   * on their profile alone.
   */
  readonly partnership: OwnPartnership | null;
  /** The photos in the post's order. */
  readonly photos: readonly DraftPhoto[];
  /** At most one: an upload has to end within the time of a grant, and each fills up to 1 GiB. */
  readonly recording: DraftRecording | null;
  /** The files of the last pick that did not become photos. */
  readonly refused: readonly PickRefusal[];
  /** How many files of the last pick were left out past `MAX_PHOTOS`. */
  readonly leftOut: number;
  readonly publishing: Publishing;
  readonly pending: PendingKind;
  /** Whether the pending post is a shared draft to save, and no post. */
  readonly saves: boolean;
};

/** The one pending post, with the compare and set of `SavePending` (`MemoryPendingStore`). */
export type PendingStore = {
  readonly value: PendingPost | null;
  put(pending: PendingPost): PendingPost;
  clear(): void;
  readonly save: SavePending;
};

/** What the store tells the rest of the account's screens. */
export type DraftEvents = {
  /** The hub took a post, or with `false` a draft of one. */
  readonly published: (isPost: boolean) => void;
  /** The hub may hold a post this device sent: the own timeline should read again. */
  readonly mayHold: () => void;
  /** Says something to screen readers once. */
  readonly say: (message: MessageId) => void;
};

/** The store's clock and timer, the platform's by default and fakes in tests. */
export type DraftClock = {
  readonly now: () => number;
  /** Calls `run` after `ms` milliseconds, unless the returned function is called first. */
  readonly after: (ms: number, run: () => void) => () => void;
};

export const platformClock: DraftClock = {
  now: () => Date.now(),
  after: (ms, run) => {
    const handle = setTimeout(run, ms);
    return () => clearTimeout(handle);
  },
};

/**
 * Whether closing the tab would lose work or leave something behind: text;
 * photos or a recording the person picked, with their descriptions; or a
 * pending post in any state, also in a draft emptied after Stop or a
 * refusal, whose manifest may be registered at the hub. A run and its wait
 * keep the text and the photos they send. What a draft of a part keeps once
 * it was submitted is at the hub. The tab's unload guard asks before closing
 * while this holds.
 */
export function unfinished(draft: Draft): boolean {
  if (draft.pending !== "none") return true;
  if (draft.publishing.kind === "published") return false;
  return draft.photos.length > 0 || draft.recording !== null || draft.text.trim() !== "";
}

/** Whether the pending post was given up, so only finishing the abandon goes on. */
export function givenUp(pending: PendingKind): boolean {
  return pending === "abandoning" || pending === "abandoning_signed";
}

/** What the store reads from the pending post. */
type Held = "pending" | "saves";

const EMPTY: Omit<Draft, Held> = {
  text: "",
  language: undefined,
  paidPartnership: false,
  pages: NO_PAGES,
  unread: { organisation: null, project: null },
  commentsFrom: "everyone",
  topic: null,
  area: null,
  unplaced: [],
  voice: null,
  unreadVoice: null,
  partnership: null,
  photos: [],
  recording: null,
  refused: [],
  leftOut: 0,
  publishing: { kind: "open", problem: null },
};

/** The key of the recording of the last draft among `refused`. */
export const RECORDING = "recording";

const OPEN: Publishing = { kind: "open", problem: null };

/** Who a draft is by, and in which language. */
type Spoken = Pick<Draft, "voice" | "unreadVoice" | "language">;

/** `draft` once the organisation `id` is picked. The language chosen for another author does not count for it. */
export function picking({ voice, unreadVoice, language }: Spoken, id: string): Spoken {
  const same = id === (voice?.id ?? unreadVoice);
  return { voice: null, unreadVoice: id, language: same ? language : undefined };
}

/** The pages of `draft` go with whom it is by: only that account is in them. They stay if that is `id` already. */
const pagesFor = ({ voice, unreadVoice }: Spoken, id: string | null) =>
  id === (voice?.id ?? unreadVoice) ? {} : { pages: NO_PAGES, unread: EMPTY.unread };

/** `draft` by `voice`, in the language chosen for it, also before the app ended. */
export function speaking({ unreadVoice, language }: Spoken, voice: Speaker | null): Spoken {
  const same = voice !== null && voice.id === unreadVoice;
  return { voice, unreadVoice: null, language: same ? language : undefined };
}

/**
 * The part of a collaboration that a store writes for, the organisation that
 * delivers it, if one does, and whether the other side pays for it. Then its
 * draft says that it is advertising, whatever the person chose.
 */
export type PartToDeliver = PartOfTerms & {
  readonly organisation: string | null;
  readonly isPaid: boolean;
};

/** The organisation whose members share the draft that a store writes. */
export type DraftToShare = { readonly sharedBy: string };

/** The shared draft as this device knows it. */
type Shared = Pick<SharedDraftOf, "id" | "version" | "list"> & {
  /** The content ids of the files in `list`. */
  readonly files: readonly string[];
};

const newShared = (): Shared => ({ id: newCreationKey(), version: null, list: null, files: [] });

/** What a sign-out learns from giving up the pending post first. */
export type SignOutGate = { readonly ok: true } | { readonly ok: false; readonly problem: Problem };

export class DraftStore {
  #draft: Draft = { ...EMPTY, pending: "none", saves: false };
  readonly #listeners = new Set<() => void>();
  readonly #api: AccountApi;
  readonly #events: DraftEvents;
  readonly #clock: DraftClock;
  readonly #pending: PendingStore;
  readonly #kept: KeptWords;
  /**
   * What the last draft of the part uploaded, for the next one. The hub keeps
   * those files with that draft until the next takes its place, and a run
   * uploads what is gone by then.
   */
  #sent: PendingPost | null = null;
  /** The same of a last draft that the hub gave the form (`begin`). */
  #held: HeldFiles | null = null;
  /** The id of the last draft that the form sent or began with. */
  #last: string | null = null;
  /** The recording that a run asked for and that this device does not have. */
  #isGone = false;
  #part: PartToDeliver | null = null;
  /** The organisation whose shared draft this is, and that draft. */
  #sharedBy: string | null = null;
  #shared: Shared = newShared();
  /** The picked file of each photo, for a copy in another frame. Never uploaded. */
  readonly #sources = new Map<string, FileBytes>();
  /** The files of each photo by key: the bytes `publishPost` asks for, and the address to free. */
  readonly #copies = new Map<string, PhotoFile>();
  /** The copy each photo waits for: a newer request for the same photo wins. */
  readonly #making = new Map<string, number>();
  readonly #recording: RecordingFiles;
  #copyQueue: Promise<void> = Promise.resolve();
  #made = 0;
  #keys = 0;
  #abort: AbortController | null = null;
  #running: Promise<void> = Promise.resolve();
  #cancelTimer: (() => void) | null = null;
  /** Automatic runs in a row since the person last acted. */
  #streak = 0;
  /** Follows the runs of one post. */
  #report: UploadReport;
  /** A sign-out is giving the pending post up: nothing new may start. */
  #signingOut = false;
  #ended = false;

  constructor(
    api: AccountApi,
    events: DraftEvents,
    pending: PendingStore,
    clock: DraftClock = platformClock,
    kept = new KeptWords(),
    /** Set for a draft of a part, which the run submits, and for a shared one. */
    to: PartToDeliver | DraftToShare | null = null,
  ) {
    this.#api = api;
    this.#events = events;
    this.#report = new UploadReport(events.say, false);
    this.#pending = pending;
    this.#clock = clock;
    this.#kept = kept;
    if (to !== null) this.setPart(to);
    const words = kept.read("post");
    const { text, language, paidPartnership, pages: unread = EMPTY.unread } = words;
    const { commentsFrom = EMPTY.commentsFrom, topic = null, area = null } = words;
    const { voice: unreadVoice = null, partnership = null } = words;
    this.#draft = {
      ...this.#draft,
      text,
      language,
      paidPartnership,
      unread,
      commentsFrom,
      topic,
      area,
      unreadVoice,
      partnership,
    };
    this.#recording = new RecordingFiles({
      kit: api.recordings,
      photos: api.photos,
      get: () => (this.#open() ? this.#draft.recording : null),
      show: (recording) => this.#set({ ...this.#draft, recording }),
      edit: (recording) => this.#edit({ recording }),
      say: (id) => events.say(id),
    });
  }

  /** Where the part stands now: a newer version of the terms can move it. */
  setPart(to: PartToDeliver | DraftToShare): void {
    if ("sharedBy" in to) this.#sharedBy = to.sharedBy;
    else this.#part = to;
  }

  /** The shared draft that the form goes on with: `version` is null until it is saved. */
  get shared(): { readonly id: string; readonly version: number | null } {
    return this.#shared;
  }

  /** Fills the form with `draft`, which another member may have saved, as `begin` does. */
  async take({ id, version, list, files, shows }: SharedDraft, load: LoadPicture): Promise<void> {
    const left = this.#pending.value;
    // An upload list of the words that go is of no use. One that stays ends by itself.
    if (left !== null) void this.#api.abandonPost({ pending: left, save: async () => true });
    this.#shared = { id, version, list, files };
    await this.begin(shows, load);
  }

  /** Empties the form for a new shared draft. Only right after `beginsWith` said yes. */
  renew(): void {
    this.#clear();
    this.#sent = null;
    this.#held = null;
    this.#shared = newShared();
    this.#publishing(OPEN);
  }

  /** The refusals that stay after another pick: what of a shared draft did not load is missing until it is saved. */
  #missing(): readonly PickRefusal[] {
    if (this.#sharedBy === null) return [];
    return this.#draft.refused.filter(({ refusal }) => refusal.kind === "not_loaded");
  }

  /** What the form holds goes in place of `version`, which somebody else saved, once it is saved. */
  keepMine(version: number): void {
    if (!this.#open()) return;
    this.#shared = { ...this.#shared, version, list: null };
    this.#edit({});
  }

  /** What the form holds is a draft of its own from now on, as when the hub has the one it was no more. */
  asNew(): void {
    if (!this.#open()) return;
    this.#shared = newShared();
    this.#edit({ refused: [] });
  }

  /** The organisation by which this account can post the shared draft, or null. No change of the person's. */
  speaksAs(voice: Speaker | null): void {
    if (this.#open()) this.#set({ ...this.#draft, voice });
  }

  /**
   * Whether the form for the next draft is to begin with the last one, `id`:
   * it holds nothing that the hub does not have, and has not begun with it.
   */
  beginsWith(id: string): boolean {
    return this.#open() && id !== this.#last && !unfinished(this.#draft);
  }

  /**
   * Fills the form with the last draft of the part: its words and its files, of
   * which the next run uploads none. A picture that `load` does not bring joins
   * `refused`. The person says of a video or a sound anew that they may publish it.
   * Only right after `beginsWith` said yes: it replaces what the form holds.
   */
  async begin(
    last: Pick<LastDraft<"text">, "id" | "parts" | "language" | "paidPartnership" | "held">,
    load: LoadPicture,
  ): Promise<void> {
    const { id, parts, language, paidPartnership, held } = last;
    this.#clear();
    this.#last = id;
    this.#sent = null;
    this.#held = held;
    const text = parts.flatMap((part) => (part.kind === "text" ? part.text : [])).join("\n\n");
    const pictures = parts.flatMap((part) => {
      const aspect = part.kind === "image" && held !== null ? aspectOf(part.image, held) : null;
      if (part.kind !== "image" || aspect === null) return [];
      this.#keys += 1;
      return { key: `photo-${this.#keys}`, image: part.image, aspect };
    });
    const photos = pictures.map(({ key, image, aspect }): DraftPhoto => {
      return { key, name: "", aspect, altText: image.altText, copy: { kind: "making" } };
    });
    const now = { ...this.#draft, text, language, paidPartnership, photos };
    this.#set({ ...now, publishing: { kind: "published" } });
    const shown = parts.find((part) => part.kind === "recording")?.recording;
    const recording = shown && held && lastRecording(shown, held);
    /** Says of a file that did not come that it is missing, and lets go of what cannot be without it. */
    const settle = async (part: string, came: Promise<boolean>) => {
      if ((await came) || this.#ended) return;
      const { photos, recording, refused } = this.#draft;
      // A sound stays without its cover.
      const isCover = part === RECORDING && this.#recording.contentId !== undefined;
      const key = isCover ? "cover" : part;
      this.#set({
        ...this.#draft,
        photos: photos.filter((photo) => photo.key !== key),
        recording: this.#recording.contentId === undefined ? null : recording,
        refused: [...refused, { key, name: "", refusal: { kind: "not_loaded" } }],
      });
      // Whoever comes back before they change anything gets another try.
      if (this.#sharedBy !== null) this.#last = null;
    };
    await Promise.all([
      shown &&
        settle(
          RECORDING,
          recording ? this.#recording.takeOver(recording, load) : Promise.resolve(false),
        ),
      ...pictures.map(({ key, image, aspect }) =>
        settle(key, this.#takeOver(key, load(image, aspect))),
      ),
    ]);
  }

  /** Makes a photo of the last draft one of this one. Answers whether it came, or left the draft before. */
  async #takeOver(key: string, loading: Promise<PreparedPhoto | null>): Promise<boolean> {
    const copy = await loading;
    if (this.#ended || !this.#draft.photos.some((photo) => photo.key === key)) {
      copy?.release();
      return true;
    }
    if (copy === null) return false;
    this.#sources.set(key, copy.blob);
    // The provider holds it as it is.
    this.#ready(key, new PhotoFile(copy));
    return true;
  }

  getSnapshot = (): Draft => this.#draft;

  subscribe = (listener: () => void): (() => void) => {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  };

  #set(next: Omit<Draft, Held>): void {
    const value = this.#pending.value;
    const pending: PendingKind =
      value === null
        ? "none"
        : value.abandoned
          ? value.post !== null
            ? "abandoning_signed"
            : "abandoning"
          : value.post !== null
            ? "signed"
            : "unsigned";
    this.#draft = { ...next, pending, saves: value?.shared?.saves === true };
    const { text, language, paidPartnership, commentsFrom, topic, area } = next;
    const { publishing } = next;
    const pages = {
      organisation: next.pages.organisation?.id ?? next.unread.organisation,
      project: next.pages.project?.id ?? next.unread.project,
    };
    const signed = pending === "signed" || pending === "abandoning_signed";
    const settled = publishing.kind === "open" || publishing.kind === "published";
    const sent = settled ? null : signed ? "maybe" : "no";
    const voice = next.voice?.id ?? next.unreadVoice;
    const { partnership } = next;
    const words = { text, language, paidPartnership, pages, commentsFrom, topic, area, voice };
    const files = { photos: next.photos.length, recording: next.recording !== null };
    this.#kept.keep("post", { ...words, partnership, ...files, sent });
    for (const listener of this.#listeners) listener();
  }

  #publishing(publishing: Publishing): void {
    this.#set({ ...this.#draft, publishing });
  }

  /** Whether the person may change the draft: nothing runs, waits or is kept. */
  #open(): boolean {
    const { kind } = this.#draft.publishing;
    return !this.#ended && !this.#signingOut && (kind === "open" || kind === "published");
  }

  /** The draft with a change of the person's: the last problem and "published" go. */
  #edit(change: Partial<Omit<Draft, Held | "publishing">>): void {
    this.#set({ ...this.#draft, ...change, publishing: OPEN });
  }

  setText(text: string): void {
    if (this.#open()) this.#edit({ text });
  }

  setLanguage(language: string | null): void {
    if (this.#open()) this.#edit({ language });
  }

  setPaidPartnership(paidPartnership: boolean): void {
    if (this.#open() && this.#draft.partnership === null) this.#edit({ paidPartnership });
  }

  setCommentsFrom(commentsFrom: CommentsFrom): void {
    if (this.#open()) this.#edit({ commentsFrom });
  }

  setTopic(topic: Topic | null): void {
    if (this.#open()) this.#edit({ topic });
  }

  setArea(area: Area | null): void {
    if (this.#open()) this.#edit({ area });
  }

  setPage(kind: PageKind, page: PlacePage | null): void {
    const { partnership, pages, unread, voice, unreadVoice } = this.#draft;
    if (!this.#open() || partnership !== null) return;
    if (kind === "organisation" && (voice !== null || unreadVoice !== null)) return;
    this.#edit({ pages: { ...pages, [kind]: page }, unread: { ...unread, [kind]: null } });
  }

  /** Whom the post is to be by, once that organisation is read. Until then it goes out for nobody. */
  pickVoice(id: string): void {
    if (!this.#open()) return;
    const placed = pagesFor(this.#draft, id);
    this.#edit({ ...placed, ...picking(this.#draft, id), partnership: null });
  }

  /**
   * The partnership that the post counts for. An organisation's counts for
   * none. It sets the label, which stays when the person takes the partnership
   * off: whoever still gets something for the post has to leave it on.
   */
  setPartnership(partnership: OwnPartnership | null): void {
    const { voice, unreadVoice } = this.#draft;
    if (!this.#open() || voice !== null || unreadVoice !== null) return;
    const placed =
      partnership === null ? {} : { pages: NO_PAGES, unread: EMPTY.unread, paidPartnership: true };
    this.#edit({ ...placed, partnership });
  }

  /** Whom the post is by. */
  setVoice(voice: Speaker | null): void {
    if (!this.#open()) return;
    const placed = pagesFor(this.#draft, voice?.id ?? null);
    const counts = voice === null ? {} : { partnership: null };
    this.#edit({ ...placed, ...counts, ...speaking(this.#draft, voice) });
  }

  setAltText(key: string, altText: string): void {
    if (!this.#open()) return;
    this.#edit({ photos: this.#draft.photos.map((p) => (p.key === key ? { ...p, altText } : p)) });
  }

  /**
   * Adds picked files after the photos the draft holds, up to
   * `MAX_PHOTOS`, and makes their copies one at a time, in the order
   * picked: a file the copy refuses leaves the draft and joins `refused`.
   * Nothing is sent: the copies stay on this device until the person
   * publishes.
   */
  addPhotos(picked: readonly PickedPhoto[]): Promise<void> {
    if (!this.#open() || this.#api.photos === undefined) {
      for (const { blob } of picked) blob.release?.();
      return Promise.resolve();
    }
    const { photos, recording } = this.#draft;
    const room = Math.max(0, MAX_PHOTOS - photos.length - (recording === null ? 0 : 1));
    const taken = picked.slice(0, room);
    for (const { blob } of picked.slice(room)) blob.release?.();
    const added = taken.map((file): DraftPhoto => {
      this.#keys += 1;
      const key = `photo-${this.#keys}`;
      this.#sources.set(key, file.blob);
      return { key, name: file.name, aspect: null, altText: "", copy: { kind: "making" } };
    });
    this.#edit({
      photos: [...photos, ...added],
      refused: this.#missing(),
      leftOut: picked.length - taken.length,
    });
    return Promise.all(added.map((photo) => this.#queueCopy(photo.key))).then(() => {});
  }

  /** Makes the photo's copy in the frame `aspect` instead, from the picked file. */
  setAspect(key: string, aspect: AspectRatioCode): Promise<void> {
    const photo = this.#draft.photos.find((p) => p.key === key);
    if (!this.#open() || photo === undefined) return Promise.resolve();
    if (photo.copy.kind === "ready" && photo.copy.aspect === aspect && photo.aspect === aspect) {
      return Promise.resolve();
    }
    this.#release(key);
    this.#edit({
      photos: this.#draft.photos.map((p) =>
        p.key === key ? { ...p, aspect, copy: { kind: "making" } } : p,
      ),
    });
    return this.#queueCopy(key);
  }

  /** Moves a photo one place towards the start (`-1`) or the end (`1`) of the post. */
  movePhoto(key: string, step: -1 | 1): void {
    if (!this.#open()) return;
    const photos = [...this.#draft.photos];
    const from = photos.findIndex((p) => p.key === key);
    const to = from + step;
    const moved = photos[from];
    const other = photos[to];
    if (moved === undefined || other === undefined) return;
    photos[from] = other;
    photos[to] = moved;
    this.#edit({ photos });
  }

  removePhoto(key: string): void {
    if (!this.#open()) return;
    this.#release(key);
    this.#forget(key);
    this.#making.delete(key);
    this.#edit({ photos: this.#draft.photos.filter((p) => p.key !== key) });
  }

  /**
   * Makes `picked` the recording of the post: its clean copy, and for a
   * video a picture from a tenth of its length, past a fade from black. A
   * file the post cannot have joins `refused`. Nothing is sent.
   */
  async addRecording(picked: PickedRecording): Promise<void> {
    const { recording, photos } = this.#draft;
    const full = recording !== null || photos.length >= MAX_PHOTOS;
    if (!this.#open() || this.#api.recordings === undefined || full) {
      void picked.blob.release?.();
      return;
    }
    this.#edit({ refused: this.#missing(), leftOut: 0 });
    const refused = await this.#recording.make(picked, "post");
    if (refused === null) return;
    const { key, why, size } = refused;
    const refusal = { kind: "recording" as const, why, size };
    const all = [...this.#draft.refused, { key, name: picked.name, refusal }];
    this.#set({ ...this.#draft, recording: null, refused: all });
  }

  setWords(words: string): void {
    const { recording } = this.#draft;
    if (this.#open() && recording !== null) this.#edit({ recording: { ...recording, words } });
  }

  /** Whether the person says that they may publish the recording. */
  setRights(rights: boolean): void {
    this.#recording.setRights(rights);
  }

  /** Takes the picture of the video at `seconds` in place of the one it has. */
  choosePicture(seconds: number): Promise<void> {
    return this.#recording.choosePicture(seconds);
  }

  /** Makes the picked file the cover of the sound; one it cannot have joins `refused`. */
  async addCover({ name, blob }: PickedPhoto): Promise<void> {
    if (this.#open()) this.#edit({ refused: this.#missing(), leftOut: 0 });
    const refusal = await this.#recording.chooseCover(blob, (contentId) =>
      [...this.#copies.values()].some((file) => file.isOf(contentId)),
    );
    if (refusal === null) return;
    const refused = [...this.#draft.refused, { key: "cover", name, refusal }];
    this.#set({ ...this.#draft, refused });
  }

  setCoverAlt(altText: string): void {
    const { recording } = this.#draft;
    if (!this.#open() || !recording?.cover) return;
    this.#edit({ recording: { ...recording, cover: { ...recording.cover, altText } } });
  }

  removeCover(): void {
    this.#recording.removeCover();
  }

  /** The organisation it is by, or `null` for the person. The terms say so for a part. */
  get organisation(): string | null {
    return this.#part?.organisation ?? this.#sharedBy ?? this.#draft.voice?.id ?? null;
  }

  removeRecording(): void {
    const { recording } = this.#draft;
    if (!this.#open()) return;
    if (recording !== null) {
      takeBack(this.#api, this.#recording, recording, this.#pending.value);
    }
    this.#recording.drop();
    this.#edit({ recording: null });
  }

  #queueCopy(key: string): Promise<void> {
    this.#made += 1;
    const ticket = this.#made;
    this.#making.set(key, ticket);
    const made = this.#copyQueue.then(() => this.#makeCopy(key, ticket));
    // One that failed holds up no other.
    this.#copyQueue = made.catch(() => {});
    return made;
  }

  async #makeCopy(key: string, ticket: number): Promise<void> {
    const source = this.#sources.get(key);
    const kit = this.#api.photos;
    const wanted = () =>
      !this.#ended &&
      this.#making.get(key) === ticket &&
      this.#draft.photos.some((p) => p.key === key);
    if (source === undefined || kit === undefined || !wanted()) return;
    const aspect = this.#draft.photos.find((p) => p.key === key)?.aspect ?? null;
    let prep: PhotoPrep;
    try {
      prep = await kit.prepare(source, aspect);
    } catch {
      prep = { ok: false, refusal: { kind: "undecodable" } };
    }
    if (!wanted()) {
      if (prep.ok) prep.photo.release();
      return;
    }
    this.#making.delete(key);
    const photo = this.#draft.photos.find((p) => p.key === key);
    if (photo === undefined) return;
    const duplicate =
      prep.ok &&
      (this.#recording.bytesOf(prep.photo.contentId) !== undefined ||
        [...this.#copies.values()].some((file) => file.isOf(prep.photo.contentId)));
    if (!prep.ok || duplicate) {
      if (prep.ok) prep.photo.release();
      this.#forget(key);
      const refusal: PickRefusal["refusal"] = prep.ok ? { kind: "duplicate" } : prep.refusal;
      // Not an edit: a refusal the platform found does not clear the last
      // problem, nor the published state, which only the person's changes do.
      this.#set({
        ...this.#draft,
        photos: this.#draft.photos.filter((p) => p.key !== key),
        refused: [...this.#draft.refused, { key, name: photo.name, refusal }],
      });
      return;
    }
    const file = new PhotoFile(prep.photo, kit.avif);
    this.#ready(key, file);
    // After the copies that the person waits for.
    void this.#copyQueue.then(async () => {
      const avif = await file.encode(source);
      if (avif !== null) this.#setCopy(key, (copy) => ({ ...copy, avif }));
    });
  }

  /** The photo `key` has its copy. */
  #ready(key: string, file: PhotoFile): void {
    this.#copies.set(key, file);
    const { blob: _, release: __, ...copy } = file.shown;
    this.#setCopy(key, () => ({ kind: "ready", ...copy }));
  }

  #setCopy(key: string, next: (copy: PhotoCopy) => PhotoCopy): void {
    this.#set({
      ...this.#draft,
      photos: this.#draft.photos.map((p) => (p.key === key ? { ...p, copy: next(p.copy) } : p)),
    });
  }

  /** Lets go of a picked file, which the platform may keep on the disk until then. */
  #forget(key: string): void {
    this.#sources.get(key)?.release?.();
    this.#sources.delete(key);
  }

  #release(key: string): void {
    this.#copies.get(key)?.release();
    this.#copies.delete(key);
  }

  /** The bytes `publishPost` asks for: the copy with this content id, never a picked file. */
  #bytesOf = async (contentId: string): Promise<FileBytes> => {
    for (const { sent } of this.#copies.values()) {
      if (sent.contentId === contentId) return sent.blob;
    }
    const file = this.#recording.bytesOf(contentId);
    if (file !== undefined) return file;
    this.#isGone = contentId === this.#recording.contentId;
    throw new Error("no copy holds these bytes");
  };

  #named(): NamedPhoto[] {
    const { recording, photos } = this.#draft;
    const { contentId } = this.#recording;
    return [
      ...(recording !== null && contentId ? [{ key: recording.key, contentId }] : []),
      ...photos.flatMap(({ key }) => {
        const file = this.#copies.get(key);
        return file === undefined ? [] : [{ key, contentId: file.sent.contentId }];
      }),
    ];
  }

  #composed(): ComposedPhoto[] {
    return this.#draft.photos.flatMap(({ key, altText }) => {
      const sent = this.#copies.get(key)?.sent;
      if (sent === undefined) return [];
      const { contentId, size, mediaType, width, height, aspect } = sent;
      return [{ contentId, size, mediaType, width, height, aspect, altText }];
    });
  }

  /** Chooses the file of each photo, before anything is signed for the post. */
  #chooseFiles(): void {
    for (const [key, file] of this.#copies) {
      const others = [...this.#copies].filter(([other]) => other !== key);
      file.choose(
        (contentId) =>
          this.#recording.bytesOf(contentId) !== undefined ||
          others.some(([, { sent }]) => sent.contentId === contentId),
      );
    }
  }

  /**
   * Publishes the draft with `language`, or goes on with the pending post
   * after a wait or a refusal while the hub may hold it ("Send again").
   * The first time it makes the pending post; after a refusal that left no
   * signed post it makes the next value of the same one (`revisePost`), so
   * what the provider holds of the photos that stay is not uploaded again.
   * Resolves `true` once the hub took the post.
   */
  publish(language: string | null): Promise<boolean> {
    return this.#send(language, false);
  }

  /** Saves the shared draft for the members in the same way, and publishes nothing. */
  save(language: string | null): Promise<boolean> {
    return this.#send(language, true);
  }

  /** The content ids of every file that the draft holds. */
  #files(): string[] {
    const photos = this.#composed().map(({ contentId }) => contentId);
    return [...photos, ...(this.#draft.recording === null ? [] : this.#recording.contentIds)];
  }

  /** The shared draft as a run takes it. The upload list counts again only while it has the same files. */
  #sharedOf(saves: boolean): SharedDraftOf | null {
    if (this.#sharedBy === null) return null;
    const { id, version, list, files } = this.#shared;
    const now = this.#files();
    const isSame = now.length === files.length && now.every((one) => files.includes(one));
    return { id, version, saves, list: saves && isSame ? list : null };
  }

  async #send(language: string | null, saves: boolean): Promise<boolean> {
    const { publishing } = this.#draft;
    switch (publishing.kind) {
      case "open":
      case "published": {
        if (!this.#open()) return false;
        const { photos, recording, unread, unreadVoice } = this.#draft;
        if (unreadVoice !== null) return false;
        if (unread.organisation !== null || unread.project !== null) return false;
        if (photos.some((photo) => photo.copy.kind === "making")) return false;
        if (recording !== null && !recordingReady(recording)) return false;
        if (recording !== null && !(recording.rights || (saves && !isHere(recording))))
          return false;
        this.#chooseFiles();
        if (!(await this.#prepare(language, saves))) return false;
        this.#set({ ...this.#draft, language });
        this.#report = new UploadReport(this.#events.say, recording !== null);
        break;
      }
      case "waiting":
      case "kept":
        if (this.#ended || this.#signingOut || givenUp(this.#draft.pending)) return false;
        break;
      case "sending":
      case "checking":
        return false;
    }
    this.#streak = 0;
    return this.#run();
  }

  /** Makes the pending post, or its next value, of what the form holds. Answers whether it could. */
  async #prepare(language: string | null, saves: boolean): Promise<boolean> {
    const { text, paidPartnership, commentsFrom, topic, partnership } = this.#draft;
    const { recording, pages } = this.#draft;
    const held = this.#pending.value;
    const goesOn = held !== null && !held.abandoned;
    const prepared = this.#api.preparePost(
      {
        text,
        language,
        paidPartnership: paidPartnership || this.#part?.isPaid === true,
        photos: this.#composed(),
        recording: recording && this.#recording.composed(recording),
        places: placesOfNew(pages),
        commentsFrom,
        topic,
        organisation: this.organisation,
        part: this.#part,
        shared: this.#sharedOf(saves),
        partnership: partnership?.id ?? null,
      },
      goesOn ? held : this.#sent,
    );
    if (!prepared.ok) {
      const { code, block } = prepared.fault;
      this.#publishing({ kind: "open", problem: placeOf(code, block, [], this.#named()) });
      return false;
    }
    if (!goesOn) this.#pending.put(this.#withHeld(prepared.pending));
    else if (!(await this.#pending.save(prepared.pending))) {
      this.#publishing({
        kind: "open",
        problem: { at: "screen", problem: { kind: "unexpected" } },
      });
      return false;
    }
    return true;
  }

  /**
   * Whether the hub refused an AVIF of the post. Then every photo is its JPEG
   * from here on, and those of later posts too, until the app starts again. A
   * post that is signed keeps its files: the hub may hold it.
   */
  #wantsJpeg(result: Extract<PublishResult, { kind: "refused" }>): boolean {
    const { code, objects } = result.refusal;
    const files = [...this.#copies.values()];
    if (!files.some((file) => file.isRefusedBy(code, objects))) return false;
    this.#api.photos?.avif?.refuse();
    if (result.pending.post !== null) return false;
    this.#chooseFiles();
    return true;
  }

  /** Sends the post again with its JPEGs, as the next value of the same one. */
  async #sendJpegs(): Promise<boolean> {
    const { language, saves } = this.#draft;
    if (!(await this.#prepare(language ?? null, saves))) return false;
    // The person stopped it, or signs out.
    if (this.#ended || this.#signingOut || this.#draft.publishing.kind !== "sending") return false;
    return this.#run();
  }

  /** `pending` without an upload of what the provider holds since the last draft. */
  #withHeld(pending: PendingPost): PendingPost {
    if (!this.#held?.provider) return pending;
    const held = heldUploads(this.#held);
    const uploads = Object.entries(pending.uploads).map(([id, one]) => [id, held[id] ?? one]);
    const provider = { id: this.#held.provider, baseUrl: "" };
    return { ...pending, provider, uploads: Object.fromEntries(uploads) };
  }

  /** While a run waits for its time: starts it now. */
  tryNow(): Promise<boolean> {
    if (this.#draft.publishing.kind !== "waiting") return Promise.resolve(false);
    // The pending post carries its language; a run does not read it again.
    return this.publish(null);
  }

  /**
   * Stops a run, or the wait for the next one, while the hub cannot hold
   * the post yet. The draft opens again, and the uploads the provider holds
   * count for the next try.
   */
  stop(): void {
    const { publishing } = this.#draft;
    if (this.#draft.pending === "signed") return;
    if (this.#abort !== null) this.#abort.abort();
    else if (publishing.kind === "waiting" || publishing.kind === "sending") {
      this.#stopTimer();
      this.#publishing(OPEN);
    }
  }

  async #run(checking = false): Promise<boolean> {
    const pending = this.#pending.value;
    if (pending === null) return false;
    this.#stopTimer();
    const controller = new AbortController();
    this.#abort = controller;
    const report = this.#report;
    this.#isGone = false;
    let step: PublishProgress | null = null;
    const show = () => {
      const upload = report.upload && report;
      this.#publishing({ kind: "sending", progress: step, checking, upload });
    };
    show();
    const run = this.#api.publishPost({
      pending,
      save: this.#pending.save,
      bytes: this.#bytesOf,
      hasOther: (contentId) =>
        [...this.#copies.values()].some((f) => f.hasOther && f.sent.contentId === contentId),
      signal: controller.signal,
      onProgress: (progress) => {
        if (this.#abort === controller && !this.#ended) {
          if (report.told(progress)) this.#streak = 0;
          if (isStep(step, progress)) {
            step = progress;
            show();
          }
        }
      },
    });
    this.#running = run.then(
      () => {},
      () => {},
    );
    let result: PublishResult;
    try {
      result = await run;
    } catch {
      result = {
        kind: "refused",
        pending: this.#pending.value ?? pending,
        refusal: { code: "unexpected", objects: [], block: null },
      };
    } finally {
      if (this.#abort === controller) this.#abort = null;
    }
    if (this.#ended || this.#signingOut) return false;
    const stopped = controller.signal.aborted;
    const wantsJpeg = result.kind === "refused" && this.#wantsJpeg(result);
    if (wantsJpeg && !stopped) return this.#sendJpegs();
    // An answer that was read as the person stopped starts no other run.
    if (stopped && (result.kind === "retry" || (result.kind === "refused" && wantsJpeg))) {
      return this.#after({ kind: "aborted", pending: result.pending });
    }
    return this.#after(result);
  }

  #after(result: PublishResult): boolean | Promise<boolean> {
    switch (result.kind) {
      case "published":
        return this.#published(result.postId);
      case "submitted":
        // The hub deletes the manifest with the draft that names it.
        this.#sent = { ...result.pending, manifest: null, post: null };
        this.#held = null;
        // A recording that is not here plays from the draft before, which has no files now:
        // the form then begins with this draft.
        this.#last =
          this.#draft.recording === null || isHere(this.#draft.recording)
            ? (result.pending.post?.id ?? null)
            : null;
        return this.#published(null);
      case "saved": {
        const { pending, version, list } = result;
        // The draft needs its upload list now, so no later run takes it back.
        this.#sent = { ...pending, manifest: null, post: null };
        this.#held = null;
        this.#shared = { id: this.#shared.id, version, list, files: this.#files() };
        this.#last = `${this.#shared.id}/${version}`;
        this.#set({ ...this.#draft, refused: [] });
        return this.#published(null);
      }
      case "retry": {
        if (result.reason === "scan_pending") {
          const { publishing } = this.#draft;
          if (publishing.kind !== "sending" || !publishing.checking) {
            this.#events.say("compose.wait.scan");
          }
          this.#publishing({ kind: "sending", progress: null, checking: true, upload: null });
          // Still the same try of the person: it ends when the check does.
          return new Promise((resolve) => {
            const cancel = this.#clock.after((result.after ?? 5) * 1000, () => {
              this.#cancelTimer = null;
              resolve(this.#run(true));
            });
            this.#cancelTimer = () => {
              cancel();
              resolve(false);
            };
          });
        }
        if (result.pending.post !== null) this.#events.mayHold();
        this.#streak += 1;
        const wait = autoWait(this.#streak, result.after);
        if (this.#streak === 1 && !this.#report.pause(result.reason)) {
          this.#events.say("compose.paused");
        }
        const dueAt = wait === null ? null : this.#clock.now() + wait;
        if (wait !== null) {
          this.#cancelTimer = this.#clock.after(wait, () => {
            this.#cancelTimer = null;
            if (this.#draft.publishing.kind === "waiting") void this.#run();
          });
        }
        const { upload } = this.#report;
        this.#publishing({ kind: "waiting", reason: result.reason, dueAt, upload });
        return false;
      }
      case "refused": {
        const { code, block, objects } = result.refusal;
        const { pages, voice, saves } = this.#draft;
        const ofShared = this.#sharedBy === null ? null : sharedDraftRefusal(code, saves);
        // The next try uploads what the hub misses in the list of the draft.
        if (code === "draft_photos_missing") this.#shared = { ...this.#shared, list: null };
        const problem: ComposeProblem = this.#isGone
          ? { at: "recording", refusal: "gone" }
          : ofShared !== null
            ? { at: "screen", problem: ofShared }
            : code === "project_public" && voice !== null
              ? { at: "screen", problem: { kind: "voice", why: "now_public" } }
              : placeOf(code, block, objects, this.#named());
        if (code === "project_public" && pages.project !== null) {
          // What the form says of the project from now on, and the next press sends.
          const now = { readers: "everyone", publicAt: null, publicWithPart: false } as const;
          const project = { ...pages.project, ...now };
          this.#set({ ...this.#draft, pages: { ...pages, project } });
        }
        if (code === "post_deleted") {
          // Published once and deleted since: nothing is left to send.
          this.#clear();
          this.#publishing({ kind: "open", problem });
        } else if (result.pending.post !== null) {
          this.#events.mayHold();
          this.#publishing({ kind: "kept", problem });
        } else {
          this.#publishing({ kind: "open", problem });
        }
        return false;
      }
      case "aborted":
        this.#publishing(result.pending.post !== null ? { kind: "kept", problem: null } : OPEN);
        return false;
      case "abandoned":
        // The hub deleted the manifest of this value: the next try starts anew.
        this.#pending.clear();
        this.#publishing({
          kind: "open",
          problem: { at: "screen", problem: { kind: "unexpected" } },
        });
        return false;
      case "superseded":
        // An abandon took the value; it sets the state.
        return false;
    }
  }

  #stopTimer(): void {
    this.#cancelTimer?.();
    this.#cancelTimer = null;
  }

  /**
   * Empties the draft and frees every copy, keeping the language the person
   * chose for their own posts, and what is said of the places of the last ones.
   */
  #clear(): void {
    this.#pending.clear();
    this.#recording.drop();
    for (const key of this.#copies.keys()) this.#release(key);
    for (const key of this.#sources.keys()) this.#forget(key);
    this.#making.clear();
    const { language, voice, unplaced } = this.#draft;
    const kept = voice === null ? language : undefined;
    // Who can post a shared draft stays so when the form begins with another version.
    const by = this.#sharedBy === null ? null : voice;
    this.#set({ ...EMPTY, language: kept, voice: by, unplaced });
  }

  /** The hub took the post, or with `null` a draft of a part or a shared one. Answers whether it also knows its place, if it has one. */
  #published(post: string | null): Promise<boolean> {
    const { area, voice } = this.#draft;
    if (this.#part !== null || (post === null && this.#sharedBy !== null)) this.#pending.clear();
    // The shared draft ended with the post, if it was one.
    else this.renew();
    this.#publishing({ kind: "published" });
    this.#events.published(post !== null);
    if (post === null || area === null) return Promise.resolve(true);
    const organisation = voice?.id ?? null;
    return this.#place({ post, organisation, area, problem: null, isUnsure: false }, area.id);
  }

  /**
   * Tells the hub the place of a post it took. The publication does not carry
   * it: nothing signs a place, and a wrong one must not hold a post up. If the
   * request fails, the composer says so. With `null` it takes the place off.
   */
  async #place(unplaced: Unplaced, area: string | null): Promise<boolean> {
    const { post, organisation } = unplaced;
    this.#setUnplaced(post, unplaced);
    const answer = await this.#api.setArea(post, area, organisation ?? undefined);
    if (this.#ended || !this.#draft.unplaced.includes(unplaced)) return answer.ok;
    const problem = answer.ok ? null : answer.problem;
    const isUnsure = unplaced.isUnsure || (problem !== null && mayHaveArrived(problem));
    this.#setUnplaced(post, problem && { ...unplaced, problem, isUnsure });
    return answer.ok;
  }

  /** What is said of the place of `post`, in its row among the others, or with `null` nothing more. */
  #setUnplaced(post: string, now: Unplaced | null): void {
    const { unplaced } = this.#draft;
    const rows = unplaced.some((one) => one.post === post)
      ? unplaced.flatMap((one) => (one.post === post ? (now ?? []) : one))
      : [...unplaced, ...(now === null ? [] : [now])];
    this.#set({ ...this.#draft, unplaced: rows });
  }

  /** Sends the place of `post` again, after a failure. */
  placeAgain(post: string): Promise<void> {
    return this.#settle(post, (area) => area.id);
  }

  /** Leaves `post` without a place. The hub hears of it if it may have the place. */
  async leaveUnplaced(post: string): Promise<void> {
    const left = this.#draft.unplaced.find((one) => one.post === post);
    if (left?.isUnsure) return this.#settle(post, () => null);
    this.#setUnplaced(post, null);
  }

  async #settle(post: string, to: (area: Area) => string | null): Promise<void> {
    const left = this.#draft.unplaced.find((one) => one.post === post);
    if (!left?.problem || this.#ended) return;
    const sent = await this.#place({ ...left, problem: null }, to(left.area));
    if (sent) this.#events.say("area.changed");
  }

  /**
   * "Edit the post", while the hub may hold the signed post: gives the
   * pending post up first (`abandonPost`), since an edited post would be a
   * second one. If the hub has the post, it stays published and the draft
   * empties. If the hub holds none and no copy can still arrive, the draft
   * opens as it was. Otherwise the post stays kept with the reason.
   */
  async edit(): Promise<void> {
    const { publishing } = this.#draft;
    if (
      (publishing.kind !== "waiting" && publishing.kind !== "kept") ||
      this.#draft.pending === "none" ||
      this.#signingOut
    ) {
      return;
    }
    const pending = this.#pending.value;
    if (pending === null) return;
    this.#stopTimer();
    if (this.#part !== null && !pending.abandoned) {
      // Nobody published it: if a copy is at the hub, it waits there as an earlier draft.
      const opened = { ...pending, post: null, revision: pending.revision + 1 };
      if (await this.#pending.save(opened)) this.#publishing(OPEN);
      return;
    }
    this.#publishing({ kind: "checking" });
    const answer = await this.#api.abandonPost({ pending, save: this.#pending.save });
    if (this.#ended || this.#signingOut) return;
    switch (answer.kind) {
      case "abandoned":
        this.#pending.clear();
        this.#publishing(OPEN);
        // The warning leaves and the fields unlock, which nothing says aloud.
        this.#events.say(this.#part === null ? "compose.absent" : "collaborations.draft.absent");
        return;
      case "published":
        await this.#published(answer.postId);
        return;
      case "in_flight":
        this.#publishing({
          kind: "kept",
          problem: { at: "screen", problem: this.#settling(answer.after) },
        });
        return;
      case "retry":
        this.#publishing({
          kind: "kept",
          problem: {
            at: "screen",
            problem:
              answer.error === null ? { kind: "unreachable" } : problemOf(answer.error, "signed"),
          },
        });
        return;
      case "device_not_accepted":
        this.#publishing({
          kind: "kept",
          problem: { at: "screen", problem: { kind: "device_not_accepted" } },
        });
        return;
      case "superseded":
        this.#publishing({
          kind: "kept",
          problem: { at: "screen", problem: { kind: "unexpected" } },
        });
        return;
    }
  }

  #settling(after: number): Problem {
    return { kind: "post_settling", retryAt: Math.ceil(this.#clock.now() / 1000) + after };
  }

  /**
   * Before this device signs out: stops a run and gives the pending post up
   * at the hub, since after the sign-out the hub refuses this device's
   * deletions and a registered manifest would stay at the hub. Answers
   * whether the sign-out may go on: it may when nothing is pending, when
   * the abandon ended, when the hub has the post, and when the hub no
   * longer accepts this device or closed the account, which then can give up
   * nothing anyway. A copy that may still arrive, or an abandon that failed, stops the
   * sign-out with the reason, and the composer keeps the post.
   *
   * Without `withdraw`, as after "Sign out anyway", it only stops the run
   * and its timer and lets the sign-out go on: the pending post is left as
   * it is, and leaves with the store when the session ends.
   */
  async beforeSignOut(withdraw = true): Promise<SignOutGate> {
    if (this.#ended) return { ok: true };
    this.#signingOut = true;
    this.#stopTimer();
    this.#abort?.abort();
    await this.#running;
    if (!withdraw) return { ok: true };
    // A run stopped here ends unread, so the state is set from what is left.
    const stay = (problem: Problem): SignOutGate => {
      this.#signingOut = false;
      this.#publishing({ kind: "kept", problem: { at: "screen", problem } });
      return { ok: false, problem };
    };
    const go = (): SignOutGate => {
      this.#publishing(OPEN);
      return { ok: true };
    };
    // A save that answers false means a newer value: abandon that one.
    for (let tries = 0; tries < 3; tries += 1) {
      const pending = this.#pending.value;
      if (pending === null) return go();
      const answer = await this.#api.abandonPost({ pending, save: this.#pending.save });
      switch (answer.kind) {
        case "abandoned":
          this.#pending.clear();
          return go();
        case "published":
          if (this.#part === null) this.#clear();
          else this.#pending.clear();
          this.#publishing({ kind: "published" });
          return { ok: true };
        case "device_not_accepted":
          return go();
        case "in_flight":
          return stay(this.#settling(answer.after));
        case "retry": {
          const problem: Problem =
            answer.error === null ? { kind: "unreachable" } : problemOf(answer.error, "signed");
          return problem.kind === "account_closed" ? go() : stay(problem);
        }
        case "superseded":
          break;
      }
    }
    return stay({ kind: "unexpected" });
  }

  /** Drops a refusal of `kind`, such as a block of this device, once that is over. */
  afterRefusal(kind: Problem["kind"]): void {
    const { publishing } = this.#draft;
    if (publishing.kind !== "open" && publishing.kind !== "kept") return;
    const { problem } = publishing;
    if (problem?.at === "screen" && problem.problem.kind === kind) {
      this.#publishing({ ...publishing, problem: null });
    }
  }

  /** A sign-out that did not go through: the composer acts again. */
  signOutFailed(): void {
    this.#signingOut = false;
    this.#set({ ...this.#draft });
  }

  /**
   * Ends the store with the session that made it: stops any run and timer
   * and frees every copy's address. The pending post leaves with the
   * page's memory.
   */
  end(): void {
    this.#ended = true;
    this.#stopTimer();
    this.#abort?.abort();
    this.#recording.drop();
    for (const key of this.#copies.keys()) this.#release(key);
    for (const key of this.#sources.keys()) this.#forget(key);
    this.#making.clear();
  }
}
