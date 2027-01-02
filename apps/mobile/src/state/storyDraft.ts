// The story being written: a text, a photo or a video. It lives in memory for as long
// as the account is signed in on this tab, so leaving the writer keeps it; a
// reload loses it (see the app README, "Decisions"). This store is the one
// owner of the text, the copy of the photo or the video and its address, the description, the
// words over it, the language, the advertising label, what a retry needs, and the requests that publish the story.

import type {
  MediaStoryResumable,
  PublishProgress,
  SignedStory,
  StoryWords,
} from "@whitespace/crypto";
import type { MessageId } from "@whitespace/i18n";
import type { OwnPartnership } from "../collaborations/partners";
import type { Speaker } from "../compose/voices";
import { PhotoFile } from "../photos/photoFile";
import { PUBLISH_TYPE } from "../photos/plan";
import type { PhotoPrep, PickedPhoto, PreparedPhoto } from "../photos/prepare";
import type { PlacePage } from "../places/pages";
import type { PickedRecording } from "../recordings/prepare";
import {
  type AccountApi,
  type AskedProject,
  constructText,
  type MediaStoryOutcome,
} from "../session/controller";
import { messageOf, type Problem } from "../session/problems";
import { STORY_ASPECT } from "../stories/localPicture";
import type { Announcer } from "./announcer";
import {
  autoWait,
  type DraftClock,
  type PartToDeliver,
  type PickRefusal,
  type Publishing,
  picking,
  platformClock,
  speaking,
} from "./draft";
import { KeptWords } from "./keptWords";
import { heldUploads, type LastDraft, type LoadPicture, lastRecording } from "./lastDraft";
import { type DraftRecording, isHere, RecordingFiles, recordingReady, takeBack } from "./recording";
import { type Keeping, StoryArchive } from "./storyArchive";
import { isStep, UploadReport } from "./uploadReport";

/** Nothing runs. `problem` is why the last send ended without the hub's yes, until the story changes. */
type Open = { readonly kind: "open"; readonly problem: Problem | null };
/**
 * A request runs; nothing changes until it ends. `checking`: all is uploaded,
 * and the store asks until the hub has checked the video. `progress` is as
 * the last step of a run of a story with media told it.
 */
type Sending = {
  readonly kind: "sending";
  readonly checking: boolean;
  readonly progress: PublishProgress | null;
  /** Tells of the upload of a video, while it lasts. */
  readonly upload: UploadReport | null;
};
/** A run stopped and can go on unchanged, as in the composer. */
type Waiting = Extract<Publishing, { kind: "waiting" }>;

/** A project in which a story is to show, with who would read it as the person saw it. */
export type StoryProject = {
  readonly id: string;
  readonly name: string;
  readonly readers: PlacePage["readers"];
};

/** What the hub is asked about the project of a story, by what its writer said. */
const askedOf = ({ project }: StoryDraft): AskedProject | null =>
  project && { id: project.id, membersOnly: project.readers === "members" };

/** Where a story for a project goes, and by whom: the person, or the organisation they act for there. */
export type ProjectToTell = {
  readonly project: StoryProject;
  readonly voice: Speaker | null;
};

/** Names one draft: that of the person or of `organisation` for `project`. */
export const projectStoryKey = (project: string, organisation: string | null) =>
  `${project}/${organisation}`;

/** Whom a story is to mention, as the person saw them when they chose. */
export type Mentioned = {
  readonly account: string;
  readonly name: string;
  readonly handle: string;
};

type Shared = {
  /** What the person typed. A story with a photo or a video does not send it: it shows again once that goes. */
  readonly text: string;
  /**
   * The language tag the story carries, `null` for none. `undefined` until
   * the person chooses: the writer then offers the device's language.
   */
  readonly language: string | null | undefined;
  /** Whether the story says it is advertising. The person says so anew for each story. */
  readonly paidPartnership: boolean;
  /** Whom it mentions. The person chooses it anew for each story, and after a reload. */
  readonly mention: Mentioned | null;
  /** The organisation it is by, or `null` for the person. They choose it anew for each story. */
  readonly voice: Speaker | null;
  /** The id of the one picked, now or before the app ended. Until it is read and set, nothing is published. */
  readonly unreadVoice: string | null;
  /** The partnership it counts for, or `null`, as that of a post. */
  readonly partnership: OwnPartnership | null;
  /** The project it shows in instead of on its author's page, or `null`. It is the store's own for good. */
  readonly project: StoryProject | null;
  /**
   * The last story sent may be published: a send of it ended without an
   * answer, and no answer since said the hub does not hold it. With a
   * signed story held, "Try again" settles it; without, the person changed
   * the story, and the next press may make a second one.
   */
  readonly unanswered: boolean;
  /** The other side has it as a draft of a part. It stays, for another one after changes. */
  readonly submitted: boolean;
};

export type TextStory = Shared & {
  readonly kind: "text";
  readonly status: Open | Sending;
  /**
   * The story signed for the text, language, label and mention, held after a send that did
   * not end in the hub's yes: the hub may hold it, so the next press sends
   * the same bytes, which name the same story.
   */
  readonly kept: SignedStory | null;
  /** The last picked file: its copy is being made, or why the app did not take it. */
  readonly pick: "making" | Omit<PickRefusal, "key"> | null;
};

/** What a photo and a video share. */
type SharedMedia = Shared & {
  readonly status: Open | Sending | Waiting;
  /** What lies over the picture, as typed; the session constructs it before it signs. It goes with the picture. */
  readonly words: StoryWords;
  /** What the last run returned, which the next one needs (`MediaStoryResumable`). */
  readonly resumable: MediaStoryResumable | null;
};

export type PhotoStory = SharedMedia & {
  readonly kind: "photo";
  /** The copy that the screen draws. Its address goes when the photo does. */
  readonly photo: PreparedPhoto;
  /** As typed; the session constructs it before it signs. */
  readonly altText: string;
};

export type VideoStory = SharedMedia & {
  readonly kind: "video";
  /** The video, its description and its picture. Its files go when the video does. */
  readonly recording: DraftRecording;
};

type MediaStory = PhotoStory | VideoStory;

export type StoryDraft = TextStory | MediaStory;

const OPEN: Open = { kind: "open", problem: null };
const SENDING: Sending = { kind: "sending", checking: false, progress: null, upload: null };

const EMPTY: TextStory = {
  kind: "text",
  text: "",
  language: undefined,
  paidPartnership: false,
  mention: null,
  voice: null,
  unreadVoice: null,
  partnership: null,
  project: null,
  status: OPEN,
  kept: null,
  unanswered: false,
  submitted: false,
  pick: null,
};

const noPhoto = () => Promise.reject(new Error("a text has no photo"));

/** What a new photo or video begins with. */
const NEW_MEDIA = { words: { place: "bottom", text: "" }, resumable: null } as const;

/** Whether the draft holds a signed story, which the next press sends again. */
export function holdsSigned(draft: StoryDraft): boolean {
  return (draft.kind === "text" ? draft.kept : (draft.resumable?.story ?? null)) !== null;
}

/**
 * Whether `stop` ends what is under way: a story with a photo or a video,
 * while the hub cannot hold it yet.
 */
export function stoppable(draft: StoryDraft): boolean {
  const { status } = draft;
  if (draft.kind === "text" || holdsSigned(draft)) return false;
  if (status.kind === "sending") return status.progress?.stage !== "publishing";
  return status.kind === "waiting" && status.dueAt !== null;
}

/** Whether the draft holds a photo, a video or text. The writer shows the preview while it does. */
export function holdsStory(draft: StoryDraft): boolean {
  return draft.kind !== "text" || draft.text.trim() !== "";
}

/** Whether a reload would lose the draft: the tab's unload guard then asks first. */
export function unfinishedStory(draft: StoryDraft): boolean {
  return holdsStory(draft) && !draft.submitted;
}

/** Whether a copy or a picture is being made, which publishing waits for. */
export function makingOf(draft: StoryDraft): boolean {
  if (draft.kind === "video") return !recordingReady(draft.recording);
  return draft.kind === "text" && draft.pick === "making";
}

/** The draft with its photo or its video gone: the text as the person left it. */
function withoutMedia(draft: MediaStory): TextStory {
  const { text, language, paidPartnership, mention, voice, unreadVoice, unanswered } = draft;
  const shared = { text, language, paidPartnership, mention, voice, unreadVoice, unanswered };
  return { ...EMPTY, ...shared, partnership: draft.partnership, project: draft.project };
}

/**
 * Whether the signed story is kept for the next press. It is dropped only
 * after a refusal that holds for these bytes whatever the hub holds: its
 * text rules, a story signed too long ago or ahead of the hub's clock, a
 * deleted account, a device or a voice key the hub no longer accepts, a page
 * of an organisation that is not public, a person it cannot mention. After anything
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
    case "story_words":
    case "mention_refused":
    case "story_stale":
    case "account_deleted":
    case "device_not_accepted":
    case "story_not_placed":
      return false;
    case "voice":
      // The hub asks for the role before it looks for an earlier copy.
      return problem.why === "role";
    case "collaboration":
      // Signed before the part had a price: the next one has the label.
      return problem.code !== "missing_partnership_label";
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
  draft: MediaStory,
  resumable: MediaStoryResumable | null,
  lost: boolean,
): MediaStory {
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
  readonly #archive: StoryArchive;
  /** Ends the run of a story with media that is under way. */
  #abort: AbortController | null = null;
  /** Ends the wait for the next run of a story with media, which then does not start. */
  #endWait: () => void = () => {};
  /** Counts the photos given, since the copy of an earlier one can end after a later one. */
  #picks = 0;
  readonly #recording: RecordingFiles;
  /** The files of the photo, while the draft has one. */
  #file: PhotoFile | null = null;
  /** Follows the runs of one story. */
  #report = new UploadReport(() => {}, false);
  #part: PartToDeliver | null;
  /** The id of the last draft of the part that the form sent or began with. */
  #last: string | null = null;
  /** The video that a run asked for and that this device does not have. */
  #isGone = false;

  constructor(
    api: AccountApi,
    announcer: Announcer,
    clock: DraftClock = platformClock,
    kept = new KeptWords(),
    archive = new StoryArchive(api.account, api.archiveStore()),
    /** Set for a draft of a part, which goes to the other side alone, and for a story in a project. */
    to: PartToDeliver | ProjectToTell | null = null,
  ) {
    this.#part = to !== null && "request" in to ? to : null;
    this.#api = api;
    this.#announcer = announcer;
    this.#clock = clock;
    this.#kept = kept;
    this.#archive = archive;
    const words = kept.read("story");
    const { text, language, paidPartnership, voice: unreadVoice = null } = words;
    const { partnership = null } = words;
    this.#draft = { ...EMPTY, text, language, paidPartnership, unreadVoice, partnership };
    if (to !== null) this.setPart(to);
    const show = (recording: DraftRecording) => {
      const draft = this.#draft;
      if (draft.kind === "video") this.#set({ ...draft, recording });
      else if (draft.kind === "text") {
        const { kept: _, pick: __, ...shared } = draft;
        this.#edit({ ...shared, kind: "video", recording, ...NEW_MEDIA });
      }
    };
    this.#recording = new RecordingFiles({
      kit: api.recordings,
      get: () => (this.#open() && this.#draft.kind === "video" ? this.#draft.recording : null),
      show,
      edit: (recording) => {
        if (this.#draft.kind === "video") this.#edit({ ...this.#draft, recording });
      },
      say: (id) => announcer.say(id),
    });
  }

  /** As `DraftStore.beginsWith`. */
  beginsWith(id: string): boolean {
    return this.#open() && id !== this.#last && !unfinishedStory(this.#draft);
  }

  /** As `DraftStore.begin`, for the last draft of a story, which mentions `mention`. */
  async begin(
    { id, content, shows, held }: LastDraft<"story">,
    mention: Mentioned | null,
    load: LoadPicture,
  ): Promise<void> {
    if (content === null) return;
    this.removeMedia();
    this.#last = id;
    const { language, paidPartnership } = shows;
    const text = content.kind === "text" ? content.text : "";
    const begun = { ...EMPTY, text, language, paidPartnership, mention, submitted: true };
    this.#set(begun);
    if (content.kind === "text" || held === null) return;
    const { signer, provider } = held;
    const resumable: MediaStoryResumable = {
      ...{ contentId: "", signer, uploads: heldUploads(held), manifest: null, story: null },
      provider: { id: provider, baseUrl: "" },
    };
    const media = { words: content.words ?? NEW_MEDIA.words, resumable };
    const refused = { name: "", refusal: { kind: "not_loaded" } } as const;
    if (content.kind === "video") {
      const recording = lastRecording(content.recording, held);
      if (recording === null) return;
      const came = this.#recording.takeOver(recording, load);
      if (this.#draft.kind === "video") this.#set({ ...this.#draft, ...media, submitted: true });
      if (!(await came) && !this.#stop.signal.aborted) this.#set({ ...begun, pick: refused });
      return;
    }
    this.#picks += 1;
    const pick = this.#picks;
    this.#set({ ...begun, pick: "making" });
    const photo = await load(content.image, STORY_ASPECT);
    const now = this.#draft;
    if (this.#stop.signal.aborted || now.kind !== "text" || pick !== this.#picks) photo?.release();
    else if (photo === null) this.#set({ ...now, pick: refused });
    else {
      const { kept: _, pick: __, ...shared } = now;
      // The provider holds it as it is.
      this.#file = new PhotoFile(photo);
      this.#set({ ...shared, kind: "photo", photo, altText: content.image.altText, ...media });
    }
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
    const voice = next.voice?.id ?? next.unreadVoice;
    const words = { text, language, paidPartnership, voice, partnership: next.partnership };
    this.#kept.keep("story", { ...words, photos, recording: next.kind === "video", sent });
    for (const listener of this.#listeners) listener();
  }

  /**
   * Where the part or the project stands now: a newer version of the terms can
   * move a part, and a project can go public. A story that is on its way, that
   * waits to be sent again or that is signed keeps the readers its writer was
   * told of: with others it would go out to them without a press.
   */
  setPart(to: PartToDeliver | ProjectToTell): void {
    if ("request" in to) this.#part = to;
    else if (this.#open() && this.#draft.status.kind === "open" && !holdsSigned(this.#draft))
      this.#draft = { ...this.#draft, ...to };
  }

  /** Whether the person may change the draft: no request runs, and the session lasts. */
  #open(): boolean {
    return this.#draft.status.kind !== "sending" && !this.#stop.signal.aborted;
  }

  /**
   * A change of the person's makes another story: the signed one, the last
   * problem and the wait for a next run go. What the provider holds of its
   * files stays, so that a new description does not send them all again.
   */
  #edit(next: StoryDraft): void {
    this.#endWait();
    this.#set(
      next.kind === "text"
        ? { ...next, status: OPEN, submitted: false, kept: null }
        : {
            ...next,
            status: OPEN,
            submitted: false,
            resumable: next.resumable && { ...next.resumable, manifest: null, story: null },
          },
    );
  }

  setText(text: string): void {
    if (this.#open() && this.#draft.kind === "text") this.#edit({ ...this.#draft, text });
  }

  setLanguage(language: string | null): void {
    if (this.#open()) this.#edit({ ...this.#draft, language });
  }

  setPaidPartnership(paidPartnership: boolean): void {
    if (this.#open() && this.#draft.partnership === null)
      this.#edit({ ...this.#draft, paidPartnership });
  }

  /** Whom the story mentions. */
  setMention(mention: Mentioned | null): void {
    if (this.#open()) this.#edit({ ...this.#draft, mention });
  }

  /** Whom the story is to be by, as `DraftStore.pickVoice`. */
  pickVoice(id: string): void {
    const picked = { ...picking(this.#draft, id), partnership: null };
    if (this.#open()) this.#edit({ ...this.#draft, ...picked });
  }

  /** The partnership that the story counts for, as `DraftStore.setPartnership`. */
  setPartnership(partnership: OwnPartnership | null): void {
    const { voice, unreadVoice } = this.#draft;
    if (this.#open() && voice === null && unreadVoice === null)
      this.#edit({
        ...this.#draft,
        partnership,
        ...(partnership !== null && { paidPartnership: true }),
      });
  }

  /** Whom the story is by. */
  setVoice(voice: Speaker | null): void {
    const spoken = {
      ...speaking(this.#draft, voice),
      ...(voice !== null && { partnership: null }),
    };
    if (this.#open()) this.#edit({ ...this.#draft, ...spoken });
  }

  /** The description of the photo or of the video. */
  setAltText(altText: string): void {
    const draft = this.#draft;
    if (!this.#open()) return;
    if (draft.kind === "photo") this.#edit({ ...draft, altText });
    if (draft.kind === "video") {
      this.#edit({ ...draft, recording: { ...draft.recording, words: altText } });
    }
  }

  /** The words over the photo or the video, or where they lie. */
  setWords(words: Partial<StoryWords>): void {
    const draft = this.#draft;
    if (!this.#open() || draft.kind === "text") return;
    this.#edit({ ...draft, words: { ...draft.words, ...words } });
  }

  /**
   * Makes the copy of a picked file in the 9:16 frame, which then takes the
   * text's place. A file the copy refuses leaves the text, with the reason
   * in `pick`. Nothing is sent. The last photo counts: the camera can give one
   * while the copy of a chosen file is made, or once it is there.
   */
  async addPhoto({ name, blob }: PickedPhoto): Promise<void> {
    const kit = this.#api.photos;
    if (!this.#open() || kit === undefined || this.#draft.kind === "video") {
      blob.release?.();
      return;
    }
    this.removeMedia();
    const draft: StoryDraft = this.#draft;
    if (draft.kind !== "text") return;
    this.#picks += 1;
    const pick = this.#picks;
    this.#set({ ...draft, pick: "making" });
    let prep: PhotoPrep;
    try {
      prep = await kit.prepare(blob, STORY_ASPECT);
    } catch {
      prep = { ok: false, refusal: { kind: "undecodable" } };
    }
    // The text and the language may have changed meanwhile.
    const now = this.#draft;
    if (this.#stop.signal.aborted || now.kind !== "text" || pick !== this.#picks) {
      if (prep.ok) prep.photo.release();
    } else if (prep.ok) {
      const { kept: _, pick: __, ...shared } = now;
      const file = new PhotoFile(prep.photo, kit.avif);
      this.#file = file;
      this.#edit({ ...shared, kind: "photo", photo: prep.photo, altText: "", ...NEW_MEDIA });
      void file.encode(blob).then(() => blob.release?.());
      return;
    } else {
      this.#set({ ...now, pick: { name, refusal: prep.refusal } });
    }
    blob.release?.();
  }

  /**
   * Makes the clean copy of a picked video and its picture, in the text's
   * place at once. A file a story cannot have brings the text back, with the
   * reason in `pick`. Nothing is sent.
   */
  async addVideo(picked: PickedRecording): Promise<void> {
    const draft = this.#draft;
    if (!this.#open() || draft.kind !== "text" || draft.pick === "making") {
      void picked.blob.release?.();
      return;
    }
    const refused = await this.#recording.make(picked, "story");
    const now = this.#draft;
    if (refused === null || now.kind !== "video") return;
    const refusal = { kind: "recording" as const, why: refused.why, size: refused.size };
    // A signed story stays the draft's, unless the person changed it meanwhile.
    const same =
      now.language === draft.language &&
      now.paidPartnership === draft.paidPartnership &&
      now.mention === draft.mention &&
      now.partnership === draft.partnership;
    const text = same ? draft : withoutMedia(now);
    this.#set({ ...text, pick: { name: picked.name, refusal } });
  }

  /** Whether the person says that they may publish the video. */
  setRights(rights: boolean): void {
    this.#recording.setRights(rights);
  }

  /** Takes the picture of the video at `seconds` in place of the one it has. */
  choosePicture(seconds: number): Promise<void> {
    return this.#recording.choosePicture(seconds);
  }

  /** Takes the photo or the video out, and brings the text back. */
  removeMedia(): void {
    const draft = this.#draft;
    if (!this.#open() || draft.kind === "text") return;
    if (draft.kind === "video" && draft.resumable !== null) {
      const { uploads, provider } = draft.resumable;
      const run = { uploads, provider, organisation: this.#organisationOf(draft) };
      takeBack(this.#api, this.#recording, draft.recording, run);
    }
    this.#release(draft);
    this.#edit(withoutMedia(draft));
  }

  #release(draft: MediaStory): void {
    if (draft.kind === "photo") {
      this.#file?.release();
      this.#file = null;
    } else this.#recording.drop();
  }

  /** Drops a refusal of `kind`, such as a block of this device, once that is over. */
  afterRefusal(kind: Problem["kind"]): void {
    const draft = this.#draft;
    if (draft.status.kind !== "open" || draft.status.problem?.kind !== kind) return;
    this.#set({ ...draft, status: OPEN });
  }

  /**
   * Stops the upload, the wait for the hub's check or the wait for the next
   * run. The story opens again as it was, and what the provider holds counts
   * for the next try. Once the hub may hold the story it does nothing.
   */
  stop(): void {
    const draft = this.#draft;
    if (draft.kind === "text" || !stoppable(draft)) return;
    if (this.#abort !== null) this.#abort.abort();
    else {
      this.#endWait();
      this.#set({ ...draft, status: OPEN });
    }
  }

  /**
   * Publishes the story or submits it for its part, or sends the signed one again. The requests go on
   * when the writer is left, so the store learns the answer. Resolves to
   * whether the hub took the story, for a photo or a video after the runs the
   * store starts by itself too; `published` is then set. Nothing starts while
   * a copy or a picture is made, or while a video lacks the person's tick
   * that they may publish it. The device keeps a copy first, if the person
   * wants that (`StoryArchive`), and the app says when it could not.
   */
  async publish(language: string | null, published: { set(): void }): Promise<boolean> {
    const draft = this.#draft;
    if (!this.#open() || makingOf(draft) || draft.unreadVoice !== null) return false;
    if (draft.kind === "video" && !draft.recording.rights) return false;
    const took =
      draft.kind === "text"
        ? await this.#publishText(draft, language)
        : await this.#publishMedia(language);
    if (took === null || this.#stop.signal.aborted) return false;
    if (this.#part !== null) {
      this.#announcer.say("collaborations.draft.submitted");
      return true;
    }
    published.set();
    const lost = took !== "off" && took !== "kept";
    this.#announcer.say(lost ? "storyWriter.publishedNotKept" : "storyWriter.published");
    return true;
  }

  /** Keeps a copy of the story `id`, which the hub took. An organisation's story is not the person's. */
  async #keep(id: string, draft: StoryDraft, language: string | null): Promise<Keeping> {
    if (draft.voice !== null || this.#part !== null) return "off";
    const paidPartnership = this.#isLabelled(draft);
    const shared = { id, at: this.#api.storyTime(), language, paidPartnership };
    if (draft.kind === "text") {
      const text = constructText(draft.text);
      return this.#archive.keep({ ...shared, text, photo: null }, noPhoto);
    }
    const over = { ...draft.words, text: constructText(draft.words.text) };
    const words = over.text === "" ? null : over;
    const story = { ...shared, text: "" };
    const read = async (file: Pick<Blob, "arrayBuffer"> | undefined) => {
      if (file === undefined) throw new Error("the draft let go of its file");
      return new Uint8Array(await file.arrayBuffer());
    };
    if (draft.kind === "photo") {
      const { size, mediaType, blob } = this.#file?.sent ?? draft.photo;
      const photo = { size, mediaType, altText: constructText(draft.altText), words };
      return this.#archive.keep({ ...story, photo }, () => read(blob));
    }
    const { poster, ...made } = this.#recording.composed(draft.recording) ?? { poster: null };
    if (poster === null || !("contentId" in made)) return "failed";
    const { contentId, size, durationMillis } = made;
    const altText = constructText(made.words);
    const photo = { size: poster.size, mediaType: PUBLISH_TYPE, altText, words };
    const { width, height } = poster;
    const video = { contentId, size, durationMillis, width, height };
    return this.#archive.keep({ ...story, photo, video }, (part) =>
      read(this.#recording.bytesOf(part === "video" ? contentId : poster.contentId)),
    );
  }

  /** Whether the story says that it is advertising. A part with a price always does. */
  #isLabelled({ paidPartnership }: StoryDraft): boolean {
    return paidPartnership || this.#part?.isPaid === true;
  }

  /** Resolves to what became of the device's copy, or `null` if the hub did not take the story. */
  async #publishText(draft: TextStory, language: string | null): Promise<Keeping | null> {
    let story = draft.kept;
    let mayHold = draft.unanswered;
    const by = this.#organisationOf(draft);
    this.#set({ ...draft, status: SENDING });
    if (story === null) {
      const { text, mention } = draft;
      const paidPartnership = this.#isLabelled(draft);
      const whom = mention?.account ?? null;
      const signed = await this.#api.signStory(text, language, paidPartnership, by, whom);
      if (this.#stop.signal.aborted) return null;
      if (!signed.ok) {
        return this.#fail({ ...draft, kept: null, unanswered: mayHold }, signed.problem);
      }
      story = signed.value;
      // The person read the sentence about a second story and pressed.
      mayHold = false;
    }
    const answer = await this.#api.publishStory(
      ...([story, by, this.#stop.signal, this.#part, draft.partnership?.id ?? null] as const),
      askedOf(draft),
    );
    if (this.#stop.signal.aborted) return null;
    if (!answer.ok) {
      const { problem } = answer;
      if (problem.kind === "voice" && problem.why === "key" && draft.kept !== null) {
        // The key ended since it was signed, so the hub never published it.
        return this.#publishText({ ...draft, kept: null, unanswered: false }, language);
      }
      const kept = keepsStory(problem) ? story : null;
      mayHold = kept !== null && (mayHold || unanswered(problem));
      return this.#fail({ ...draft, kept, unanswered: mayHold }, problem);
    }
    const keeping = await this.#keep(story.storyIdText, draft, language);
    const { voice, project } = draft;
    const empty = project === null ? EMPTY : { ...EMPTY, voice, project };
    this.#last = story.storyIdText;
    this.#set(this.#part === null ? empty : { ...draft, kept: null, submitted: true });
    return keeping;
  }

  /**
   * Runs `publishImageStory` or `publishVideoStory` until it ends or waits
   * for the person, on the composer's schedule (`autoWait`). Each run gets
   * what the one before returned: one without it could publish a second
   * story. The hub's check of a video is no failure: it takes minutes.
   */
  async #publishMedia(language: string | null): Promise<Keeping | null> {
    this.#endWait();
    if (this.#draft.status.kind === "open") {
      const say = (id: MessageId) => this.#announcer.say(id);
      this.#report = new UploadReport(say, this.#draft.kind === "video");
      // A signed story names its file, and goes out as it is.
      if (!holdsSigned(this.#draft)) this.#file?.choose();
    }
    const report = this.#report;
    let streak = 0;
    let checking = false;
    for (;;) {
      const draft = this.#draft;
      if (draft.kind === "text") return null;
      let step: PublishProgress | null = null;
      const show = () => {
        const upload = report.upload && report;
        this.#set({ ...draft, status: { kind: "sending", checking, progress: step, upload } });
      };
      show();
      const abort = new AbortController();
      this.#abort = abort;
      this.#isGone = false;
      const ended = await this.#run(draft, language, abort.signal, (progress) => {
        if (abort.signal.aborted) return;
        if (report.told(progress)) streak = 0;
        if (isStep(step, progress)) {
          step = progress;
          show();
        }
      });
      // An answer that was read as the person stopped starts no other run.
      const stopped = abort.signal.aborted && ended.kind === "retry";
      const answer = stopped ? { ...ended, kind: "aborted" as const } : ended;
      this.#abort = null;
      if (this.#stop.signal.aborted) return null;
      switch (answer.kind) {
        case "aborted":
          // The hub may hold a story that was signed before the person's press arrived.
          this.#set({ ...afterRun(draft, answer.resumable, true), status: OPEN });
          return null;
        case "submitted":
          // As in `DraftStore`: a video that is not here plays from the draft before.
          this.#last = draft.kind === "photo" || isHere(draft.recording) ? answer.storyId : null;
          this.#set({ ...draft, status: OPEN, resumable: answer.resumable, submitted: true });
          return "off";
        case "published": {
          const keeping = await this.#keep(answer.storyId, draft, language);
          // The end of the session released the files.
          if (this.#stop.signal.aborted) return null;
          this.#release(draft);
          // The text was not published, so it stays. The label, the mention and the
          // author were the photo's or the video's.
          this.#set({
            ...withoutMedia(draft),
            ...(draft.voice !== null &&
              draft.project === null && { voice: null, language: undefined }),
            paidPartnership: false,
            mention: null,
            partnership: null,
            unanswered: false,
          });
          return keeping;
        }
        case "refused": {
          const original = this.#file === null ? [] : [this.#file.sent.contentId];
          if (this.#file?.isRefusedBy(answer.code, original)) {
            this.#api.photos?.avif?.refuse();
            if (!answer.resumable?.story) {
              // The hub refused the AVIF: the JPEG goes out, as another story.
              this.#file.choose();
              const next = afterRun(draft, answer.resumable, false);
              this.#set({ ...next, status: abort.signal.aborted ? OPEN : SENDING });
              if (abort.signal.aborted) return null;
              break;
            }
          }
          const problem: Problem = this.#isGone
            ? { kind: "story_video", fault: "gone" }
            : answer.problem;
          // A story that is over is settled, and the next press makes a new one.
          const keeps = problem.kind !== "story_over" && keepsStory(problem);
          const next = keeps || !answer.resumable?.story ? answer.resumable : null;
          return this.#fail(afterRun(draft, next, unanswered(problem)), problem);
        }
        case "retry": {
          if (answer.reason === "scan_pending") {
            if (!checking) this.#announcer.say("compose.wait.scan");
            checking = true;
            const next = afterRun(draft, answer.resumable, false);
            this.#set({ ...next, status: { ...SENDING, checking } });
            if (!(await this.#waited((answer.after ?? 5) * 1000))) return null;
            break;
          }
          checking = false;
          streak += 1;
          const wait = autoWait(streak, answer.after);
          const dueAt = wait === null ? null : this.#clock.now() + wait;
          this.#set({
            ...afterRun(draft, answer.resumable, lostAnswer(answer.reason)),
            status: { kind: "waiting", reason: answer.reason, dueAt, upload: report.upload },
          });
          if (wait === null) this.#announcer.say("compose.wait.stopped");
          else if (streak === 1 && !report.pause(answer.reason)) {
            this.#announcer.say("storyWriter.paused");
          }
          if (wait === null || !(await this.#waited(wait))) return null;
        }
      }
    }
  }

  /** The organisation it is by: the terms say so for a part. */
  #organisationOf({ voice }: StoryDraft): string | null {
    return this.#part === null ? (voice?.id ?? null) : this.#part.organisation;
  }

  /** One run of the story, with what the one before returned. */
  #run(
    draft: MediaStory,
    language: string | null,
    signal: AbortSignal,
    onProgress: (progress: PublishProgress) => void,
  ): Promise<MediaStoryOutcome> {
    const { words, resumable } = draft;
    const paidPartnership = this.#isLabelled(draft);
    const mention = draft.mention?.account ?? null;
    const by = {
      organisation: this.#organisationOf(draft),
      part: this.#part,
      partnership: draft.partnership?.id ?? null,
      project: askedOf(draft),
    };
    const shared = { ...by, language, paidPartnership, mention, words };
    const run = { ...shared, resumable, signal, onProgress };
    if (draft.kind === "photo") {
      const { altText } = draft;
      const photo = this.#file?.sent ?? draft.photo;
      const hasJpeg = this.#file?.hasOther ?? false;
      return this.#api.publishImageStory({ ...run, photo, altText, hasOther: () => hasJpeg });
    }
    const recording = this.#recording.composed(draft.recording);
    if (recording === null) return Promise.resolve({ kind: "aborted", resumable });
    const bytes = async (contentId: string) => {
      const file = this.#recording.bytesOf(contentId);
      if (file !== undefined) return file;
      this.#isGone = true;
      throw new Error("no copy holds these bytes");
    };
    return this.#api.publishVideoStory({ ...run, recording, bytes });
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

  #fail(failed: StoryDraft, problem: Problem): null {
    const { project } = failed;
    const wentPublic = problem.kind === "story_not_placed" && problem.why === "now_public";
    // What the writer says of the project from now on, and what the next press sends.
    const draft: StoryDraft =
      project !== null && wentPublic
        ? { ...failed, project: { ...project, readers: "everyone" } }
        : failed;
    this.#set({ ...draft, status: { kind: "open", problem } });
    const { id, values } = messageOf(problem);
    // A writer on screen shows it as an alert, which says it.
    if (this.#listeners.size === 0) this.#announcer.say(id, values);
    return null;
  }

  /**
   * Sends nothing by itself any more, for a screen that is built anew. Unlike
   * `stop`, it also ends the wait of a story the hub may hold.
   */
  rest(): void {
    this.stop();
    this.#endWait();
  }

  /**
   * Ends the store with the session that made it: the request stops, no run
   * follows, and the story goes, with the copy of its photo or its video.
   */
  end(): void {
    this.#stop.abort();
    this.#abort?.abort();
    this.#endWait();
    if (this.#draft.kind !== "text") this.#release(this.#draft);
    this.#set(EMPTY);
  }
}
