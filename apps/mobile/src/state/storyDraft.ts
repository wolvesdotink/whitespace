// The story being written: a text or a photo. It lives in memory for as long
// as the account is signed in on this tab, so leaving the writer keeps it; a
// reload loses it (see the app README, "Decisions"). This store is the one
// owner of the text, the photo's copy and its address, the description, the
// language, the advertising label, what a retry needs, and the requests that publish the story.

import type { ImageStoryResumable, SignedStory } from "@whitespace/crypto";
import type { PhotoPrep, PickedPhoto, PreparedPhoto } from "../photos/prepare";
import type { AccountApi } from "../session/controller";
import { messageOf, type Problem } from "../session/problems";
import type { Announcer } from "./announcer";
import {
  autoWait,
  type DraftClock,
  type PickRefusal,
  type Publishing,
  platformClock,
} from "./draft";
import { KeptWords } from "./keptWords";

/** Nothing runs. `problem` is why the last send ended without the hub's yes, until the story changes. */
type Open = { readonly kind: "open"; readonly problem: Problem | null };
/** A request runs; nothing changes until it ends. */
type Sending = { readonly kind: "sending" };
/** A run stopped and can go on unchanged, as in the composer. */
type Waiting = Extract<Publishing, { kind: "waiting" }>;

type Shared = {
  /** What the person typed. A photo story does not send it: it shows again once the photo goes. */
  readonly text: string;
  /**
   * The language tag the story carries, `null` for none. `undefined` until
   * the person chooses: the writer then offers the device's language.
   */
  readonly language: string | null | undefined;
  /** Whether the story says it is advertising. The person says so anew for each story. */
  readonly paidPartnership: boolean;
  /**
   * The last story sent may be published: a send of it ended without an
   * answer, and no answer since said the hub does not hold it. With a
   * signed story held, "Try again" settles it; without, the person changed
   * the story, and the next press may make a second one.
   */
  readonly unanswered: boolean;
};

export type TextStory = Shared & {
  readonly kind: "text";
  readonly status: Open | Sending;
  /**
   * The story signed for the text, language and label, held after a send that did
   * not end in the hub's yes: the hub may hold it, so the next press sends
   * the same bytes, which name the same story.
   */
  readonly kept: SignedStory | null;
  /** The last picked file: its copy is being made, or why the app did not take it. */
  readonly pick: "making" | Omit<PickRefusal, "key"> | null;
};

export type PhotoStory = Shared & {
  readonly kind: "photo";
  readonly status: Open | Sending | Waiting;
  /** The copy the story publishes. Its address goes when the photo does. */
  readonly photo: PreparedPhoto;
  /** As typed; the session constructs it before it signs. */
  readonly altText: string;
  /** What the last run returned, which the next one needs (`ImageStoryResumable`). */
  readonly resumable: ImageStoryResumable | null;
};

export type StoryDraft = TextStory | PhotoStory;

const OPEN: Open = { kind: "open", problem: null };
const SENDING: Sending = { kind: "sending" };

const EMPTY: TextStory = {
  kind: "text",
  text: "",
  language: undefined,
  paidPartnership: false,
  status: OPEN,
  kept: null,
  unanswered: false,
  pick: null,
};

/** The aspect ratio code of 9:16, the one a story takes (stories protocol section 7.2). */
const STORY_ASPECT = 4;

/** Whether the draft holds a signed story, which the next press sends again. */
export function holdsSigned(draft: StoryDraft): boolean {
  return (draft.kind === "text" ? draft.kept : (draft.resumable?.story ?? null)) !== null;
}

/**
 * Whether the draft holds a photo or text. The writer shows the preview
 * while it does, and the tab's unload guard asks before a reload drops it.
 */
export function unfinishedStory(draft: StoryDraft): boolean {
  return draft.kind === "photo" || draft.text.trim() !== "";
}

/** The draft with its photo gone: the text as the person left it. */
function withoutPhoto({ text, language, paidPartnership, unanswered }: PhotoStory): TextStory {
  return { ...EMPTY, text, language, paidPartnership, unanswered };
}

/**
 * Whether the signed story is kept for the next press. It is dropped only
 * after a refusal that holds for these bytes whatever the hub holds: its
 * text rules, a story signed too long ago or ahead of the hub's clock, a
 * deleted account, a device the hub no longer accepts. After anything
 * else it is kept, also after a refusal of the request alone, such as a
 * clock the hub refuses: an earlier try may have reached the hub, and
 * signing anew would then make a second story.
 *
 * A retry of a story the hub published gets its first record until the
 * story ends, and one it never published is `expired` from 300 seconds
 * after its created at on (stories protocol, section 10): so `story_stale`
 * after a lost answer also says the story is not live.
 */
function keepsStory(problem: Problem): boolean {
  switch (problem.kind) {
    case "story_text":
    case "story_stale":
    case "account_deleted":
    case "device_not_accepted":
      return false;
    default:
      return true;
  }
}

/** Problems that leave open whether the request reached the hub. */
function unanswered(problem: Problem): boolean {
  switch (problem.kind) {
    case "unreachable":
    case "server":
    case "unexpected":
    case "storage":
      return true;
    default:
      return false;
  }
}

/** Stops of a run that leave open whether the hub published the signed story. */
function lostAnswer(reason: Waiting["reason"]): boolean {
  return reason === "network" || reason === "unavailable" || reason === "unexpected";
}

/**
 * The draft after a run that returned `resumable`; `lost` says whether the
 * hub may have published the story with no answer. A story sent before the
 * person changed it stays unanswered until this one is signed.
 */
function afterRun(
  draft: PhotoStory,
  resumable: ImageStoryResumable | null,
  lost: boolean,
): PhotoStory {
  const next = { ...draft, resumable };
  const sameStory = holdsSigned(draft) === holdsSigned(next);
  const open = draft.unanswered && sameStory;
  return { ...next, unanswered: open || (lost && holdsSigned(next)) };
}

export class StoryDraftStore {
  #draft: StoryDraft = EMPTY;
  readonly #listeners = new Set<() => void>();
  readonly #api: AccountApi;
  readonly #announcer: Announcer;
  /** Stops the requests when the session ends; leaving the writer does not. */
  readonly #stop = new AbortController();
  readonly #clock: DraftClock;
  readonly #kept: KeptWords;
  /** Ends the wait for a photo story's next run, which then does not start. */
  #endWait: () => void = () => {};

  constructor(
    api: AccountApi,
    announcer: Announcer,
    clock: DraftClock = platformClock,
    kept = new KeptWords(),
  ) {
    this.#api = api;
    this.#announcer = announcer;
    this.#clock = clock;
    this.#kept = kept;
    const { text, language, paidPartnership } = kept.read("story");
    this.#draft = { ...EMPTY, text, language, paidPartnership };
  }

  getSnapshot = (): StoryDraft => this.#draft;

  subscribe = (listener: () => void): (() => void) => {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  };

  #set(next: StoryDraft): void {
    this.#draft = next;
    const { text, language, paidPartnership, unanswered, status } = next;
    const { kind } = status;
    const sent = unanswered || kind === "sending" ? "maybe" : kind === "waiting" ? "no" : null;
    const photos = next.kind === "photo" ? 1 : 0;
    this.#kept.keep("story", { text, language, paidPartnership, photos, sent });
    for (const listener of this.#listeners) listener();
  }

  /** Whether the person may change the draft: no request runs, and the session lasts. */
  #open(): boolean {
    return this.#draft.status.kind !== "sending" && !this.#stop.signal.aborted;
  }

  /**
   * A change of the person's makes another story: the signed one, the last
   * problem and the wait for a next run go. The core takes a changed photo
   * story only without the `resumable` of the one before.
   */
  #edit(next: StoryDraft): void {
    this.#endWait();
    this.#set(
      next.kind === "text"
        ? { ...next, status: OPEN, kept: null }
        : { ...next, status: OPEN, resumable: null },
    );
  }

  setText(text: string): void {
    if (this.#open() && this.#draft.kind === "text") this.#edit({ ...this.#draft, text });
  }

  setLanguage(language: string | null): void {
    if (this.#open()) this.#edit({ ...this.#draft, language });
  }

  setPaidPartnership(paidPartnership: boolean): void {
    if (this.#open()) this.#edit({ ...this.#draft, paidPartnership });
  }

  setAltText(altText: string): void {
    if (this.#open() && this.#draft.kind === "photo") this.#edit({ ...this.#draft, altText });
  }

  /**
   * Makes the copy of a picked file in the 9:16 frame, which then takes the
   * text's place. A file the copy refuses leaves the text, with the reason
   * in `pick`. Nothing is sent.
   */
  async addPhoto({ name, blob }: PickedPhoto): Promise<void> {
    const kit = this.#api.photos;
    const draft = this.#draft;
    if (!this.#open() || kit === undefined || draft.kind !== "text" || draft.pick === "making") {
      blob.release?.();
      return;
    }
    this.#set({ ...draft, pick: "making" });
    let prep: PhotoPrep;
    try {
      prep = await kit.prepare(blob, STORY_ASPECT);
    } catch {
      prep = { ok: false, refusal: { kind: "undecodable" } };
    }
    blob.release?.();
    // The text and the language may have changed meanwhile.
    const now = this.#draft;
    if (this.#stop.signal.aborted || now.kind !== "text") {
      if (prep.ok) prep.photo.release();
    } else if (prep.ok) {
      const { kept: _, pick: __, ...shared } = now;
      this.#edit({ ...shared, kind: "photo", photo: prep.photo, altText: "", resumable: null });
    } else {
      this.#set({ ...now, pick: { name, refusal: prep.refusal } });
    }
  }

  removePhoto(): void {
    const draft = this.#draft;
    if (!this.#open() || draft.kind !== "photo") return;
    draft.photo.release();
    this.#edit(withoutPhoto(draft));
  }

  /**
   * Publishes the story, or sends the signed one again. The requests go on
   * when the writer is left, so the store learns the answer. Resolves to
   * whether the hub took the story, for a photo after the runs the store
   * starts by itself too; `published` is then set. Nothing starts while a
   * photo's copy is made.
   */
  async publish(language: string | null, published: { set(): void }): Promise<boolean> {
    const draft = this.#draft;
    if (!this.#open() || (draft.kind === "text" && draft.pick === "making")) return false;
    const took =
      draft.kind === "text"
        ? await this.#publishText(draft, language)
        : await this.#publishPhoto(language);
    if (!took) return false;
    published.set();
    this.#announcer.say("storyWriter.published");
    return true;
  }

  async #publishText(draft: TextStory, language: string | null): Promise<boolean> {
    let story = draft.kept;
    let mayHold = draft.unanswered;
    if (story === null) {
      const signed = this.#api.signStory(draft.text, language, draft.paidPartnership);
      if (!signed.ok) {
        return this.#fail({ ...draft, kept: null, unanswered: mayHold }, signed.problem);
      }
      story = signed.value;
      // The person read the sentence about a second story and pressed.
      mayHold = false;
    }
    this.#set({ ...draft, status: SENDING });
    const answer = await this.#api.publishStory(story, this.#stop.signal);
    if (this.#stop.signal.aborted) return false;
    if (!answer.ok) {
      const { problem } = answer;
      const kept = keepsStory(problem) ? story : null;
      mayHold = kept !== null && (mayHold || unanswered(problem));
      return this.#fail({ ...draft, kept, unanswered: mayHold }, problem);
    }
    this.#set(EMPTY);
    return true;
  }

  /**
   * Runs `publishImageStory` until it ends or waits for the person, on the
   * composer's schedule (`autoWait`). Each run gets what the one before
   * returned: one without it could publish a second story.
   */
  async #publishPhoto(language: string | null): Promise<boolean> {
    this.#endWait();
    for (let streak = 1; ; streak += 1) {
      const draft = this.#draft;
      if (draft.kind !== "photo") return false;
      this.#set({ ...draft, status: SENDING });
      const { photo, altText, paidPartnership, resumable } = draft;
      const signal = this.#stop.signal;
      const run = { photo, altText, language, paidPartnership, resumable, signal };
      const answer = await this.#api.publishImageStory(run);
      if (this.#stop.signal.aborted || answer.kind === "aborted") return false;
      switch (answer.kind) {
        case "published":
          photo.release();
          // The text was not published, so it stays. The label was the photo's.
          this.#set({ ...withoutPhoto(draft), paidPartnership: false, unanswered: false });
          return true;
        case "refused": {
          const { problem } = answer;
          // A story that is over is settled, and the next press makes a new one.
          const keeps = problem.kind !== "story_over" && keepsStory(problem);
          const next = keeps || !answer.resumable?.story ? answer.resumable : null;
          return this.#fail(afterRun(draft, next, unanswered(problem)), problem);
        }
        case "retry": {
          const wait = autoWait(streak, answer.after);
          const dueAt = wait === null ? null : this.#clock.now() + wait;
          this.#set({
            ...afterRun(draft, answer.resumable, lostAnswer(answer.reason)),
            status: { kind: "waiting", reason: answer.reason, dueAt },
          });
          if (wait === null) this.#announcer.say("compose.wait.stopped");
          else if (streak === 1) this.#announcer.say("storyWriter.paused");
          if (wait === null || !(await this.#waited(wait))) return false;
        }
      }
    }
  }

  /** Waits `ms` milliseconds. Resolves to false if `#endWait` ended the wait before. */
  #waited(ms: number): Promise<boolean> {
    return new Promise((resolve) => {
      const cancel = this.#clock.after(ms, () => resolve(true));
      this.#endWait = () => {
        cancel();
        resolve(false);
      };
    });
  }

  #fail(draft: StoryDraft, problem: Problem): false {
    this.#set({ ...draft, status: { kind: "open", problem } });
    const { id, values } = messageOf(problem);
    // A writer on screen shows it as an alert, which says it.
    if (this.#listeners.size === 0) this.#announcer.say(id, values);
    return false;
  }

  /** Ends the wait for a photo story's next run, which the person can then start. */
  stop(): void {
    this.#endWait();
  }

  /**
   * Ends the store with the session that made it: the request stops, no run
   * follows, and the story goes, with the address of its photo's copy.
   */
  end(): void {
    this.#stop.abort();
    this.#endWait();
    if (this.#draft.kind === "photo") this.#draft.photo.release();
    this.#set(EMPTY);
  }
}
