// Stories over the hub's API (crates/modules/stories/README.md): publish a
// text, image or video story, delete one's own, read an account's live stories, and
// read which followed accounts have one. Every story this returns passed its
// checks first; one that fails is left out and counted, and one that ended
// by the viewer's clock is left out.

import {
  type ApiClient,
  type ApiError,
  ApiProblem,
  type CollaborationProblemCode,
  collaborationProblemCodes,
  type components,
  knownCode,
  type StoryProblemCode,
  storyProblemCodes,
} from "@whitespace/api-client";
import { claimedAccount, fromBase64, fromHex, namesSigner, toBase64Url, toHex } from "./bytes.ts";
import type {
  DerivedObject,
  DraftBlock,
  DraftImage,
  DraftVideo,
  Session,
  SignedManifest,
  SignedStory,
  StoryDraft,
  UnixSeconds,
  VerifiedStory,
  ViewerState,
  WhitespaceCrypto,
} from "./core.ts";
import { addCertificates, checkWithPins, pinAccounts } from "./directory.ts";
import { checkedHints, type HubHints } from "./download.ts";
import { CryptoError, type ErrorCode } from "./errors.ts";
import { scannedSize, withinScanLimit } from "./imageHeader.ts";
import {
  Author,
  actingFor,
  type GrantProvider,
  type Halt,
  hubHalt,
  lostOriginals,
  OriginalUpload,
  type PartOfTerms,
  type PublishOptions,
  type PublishProgress,
  progressOf,
  refused,
  registerManifest,
  type UploadRefusalCode,
  type UploadState,
  unreadWithOther,
} from "./publish.ts";

/** The structure type of a story's envelope (stories protocol section 5). */
const STORY_TYPE = 34;

/** A verified story with the hub's metadata for its media. */
export interface ShownStory {
  readonly story: VerifiedStory;
  /** The manifest envelope it verified with, for one with a photo or a video. Its content id is the manifest id. */
  readonly manifest: Uint8Array | null;
  /** Display hints from the hub for its image or its poster (storage section 11). */
  readonly displayHints: HubHints | null;
  /** Content ids the hub delisted (storage section 16). */
  readonly delisted: readonly string[];
  /** Whether the hub marked it as advertising that lacks its author's label: the hub's word, unsigned. */
  readonly markedAsAd: boolean;
  /** The organisation that paid for it, hex, by the hub's word, unsigned: a public page. */
  readonly paidBy: string | null;
  /** Whether it was taken off its project, so that its author alone reads it: the hub's word, unsigned. */
  readonly takenOff: boolean;
  /** The project it is in, hex, or `null` for its account's page: the hub's word, unsigned. */
  readonly project: string | null;
  /** What a player may load for a video story, and the provider ids to load it from. */
  readonly playback: {
    readonly objects: readonly DerivedObject[];
    readonly locations: readonly string[];
  } | null;
}

/**
 * An account's live stories that passed, newest first as the hub sent them,
 * and how many failed, were delisted, or are of a kind this version cannot
 * show.
 */
export type StoryList =
  | {
      readonly ok: true;
      readonly stories: readonly ShownStory[];
      readonly failed: number;
      readonly delisted: number;
      /** The ids the hub gave them, hex. */
      readonly unsupported: readonly string[];
    }
  | { readonly ok: false; readonly error: ApiError };

/** Where a story goes: to its account's page or a project, or as a draft to the other side of a collaboration alone. */
export interface StoryPlace {
  /**
   * The project it shows in instead of on its account's page, hex. Sent while
   * the project is private, only its members read it until it ends.
   */
  readonly project?: string | null;
  /**
   * Whether the author read that only the members of `project` will see it. The
   * hub then refuses one that is public, with `project_public`.
   */
  readonly membersOnly?: boolean;
  /** The part it is a draft of. The other side approves it, and nobody publishes it. */
  readonly part?: PartOfTerms | null;
  /** The organisation that delivers the part, or `null` for the person. */
  readonly organisation?: string | null;
  /** The id of the approved draft that a story shows, hex, if it runs as the part of a collaboration. */
  readonly approved?: string;
  /** The request whose partnership it counts for, hex. The hub then asks for the label. */
  readonly partnership?: string | null;
}

/**
 * Publishes `story`, or submits it as a draft of `part`. Sending the same signed story again converges: the
 * hub answers with the record it signed the first time. On a lost answer,
 * send the same `story` again; after an `expired` refusal, sign anew.
 */
export async function publishStory(
  options: StoryPlace & {
    readonly client: ApiClient;
    readonly story: SignedStory;
    readonly signal?: AbortSignal;
  },
): Promise<{ readonly ok: true } | { readonly ok: false; readonly error: ApiError }> {
  const answer = await sendStory(options, options.story);
  return answer.ok ? { ok: true } : { ok: false, error: answer.error };
}

/** The request that publishes or submits a story, with the record of a publication. */
async function sendStory(
  {
    client,
    signal,
    part = null,
    organisation,
    approved,
    partnership = null,
    project = null,
    membersOnly = false,
  }: StoryPlace & {
    readonly client: ApiClient;
    readonly signal?: AbortSignal | undefined;
  },
  story: SignedStory,
): Promise<
  | { readonly ok: true; readonly publication: string | null }
  | { readonly ok: false; readonly error: ApiError }
> {
  const aborted = signal !== undefined && { signal };
  if (part !== null) {
    const answer = await client.post("/collaborations/requests/{id}/drafts", {
      path: { id: part.request },
      query: actingFor(organisation),
      body: { number: part.number, part: part.part, ...story.body },
      ...aborted,
    });
    return answer.ok ? { ok: true, publication: null } : answer;
  }
  const answer = await client.put("/stories/{story_id}", {
    path: { story_id: story.storyIdText },
    body: {
      ...story.body,
      ...(approved !== undefined && { draft: approved }),
      ...(partnership !== null && { partnership }),
      ...(project !== null && { project, ...(membersOnly && { members_only: true }) }),
    },
    ...aborted,
  });
  return answer.ok ? { ok: true, publication: answer.data.publication } : answer;
}

/**
 * Deletes one of the caller's stories, or with `organisation` one of that
 * organisation's, whoever published it. The hub answers a story it deleted
 * before as it answers the first time, so a retry after a lost answer
 * succeeds.
 */
export async function deleteStory(options: {
  readonly client: ApiClient;
  /** Hex. */
  readonly storyId: string;
  /** Hex. */
  readonly organisation?: string;
  readonly signal?: AbortSignal;
}): Promise<{ readonly ok: true } | { readonly ok: false; readonly error: ApiError }> {
  const { organisation } = options;
  const answer = await options.client.delete("/stories/{story_id}", {
    path: { story_id: options.storyId },
    ...(organisation !== undefined && { query: { organisation } }),
    ...(options.signal !== undefined && { signal: options.signal }),
  });
  return answer.ok ? { ok: true } : { ok: false, error: answer.error };
}

/**
 * Takes the caller's name out of the story `storyId` that mentions them, for
 * good. The story stays. The hub answers alike for a story that does not
 * mention them, so a retry succeeds and nobody learns of a story by asking.
 */
export async function endStoryMention(options: {
  readonly client: ApiClient;
  /** Hex. */
  readonly storyId: string;
  readonly signal?: AbortSignal;
}): Promise<{ readonly ok: true } | { readonly ok: false; readonly error: ApiError }> {
  const answer = await options.client.delete("/stories/{story_id}/mention", {
    path: { story_id: options.storyId },
    ...(options.signal !== undefined && { signal: options.signal }),
  });
  return answer.ok ? { ok: true } : { ok: false, error: answer.error };
}

/** Whether `id` is a string of hex digits. */
function isHexString(id: unknown): id is string {
  return typeof id === "string" && /^[0-9a-fA-F]+$/.test(id);
}

/**
 * Reads the live stories of `account` (hex) and verifies each with
 * `viewer` against the directory answers the hub served beside them
 * (stories protocol section 9). If `viewer` has not pinned the account's
 * root key, it is pinned first from the hub's signed statement; one that
 * does not verify pins nothing, and the stories fail. A story whose
 * entry names another id, or that repeats an id, fails. A story that
 * ended by the viewer's clock (`expired`) is left out and not counted:
 * the hub lists a story until its end by its own clock, and the viewer
 * stops 300 seconds before it by its own. Store `viewer` afterwards: the
 * call can advance its floor and add keys, pins and evidence.
 *
 * An image or a video story of which the hub delisted a part is withheld and
 * counted in `delisted`, not in `failed`: the caller can tell "taken down"
 * from "could not be checked".
 * So is a story whose one block this version cannot show, in `unsupported`:
 * the client core reads the block only after the signature verified
 * (section 9, steps 6 and 7). A video whose derivation does not verify
 * failed.
 */
export async function readAccountStories(options: {
  readonly client: ApiClient;
  readonly viewer: ViewerState;
  readonly account: string;
  readonly signal?: AbortSignal;
  /**
   * Hears of each account whose root key does not vouch for a story of its
   * own, and which one `viewer` had pinned then.
   */
  readonly refused?: Refused;
  /** Said by whoever shows `cameBackAt` with each story (`ViewerState.verifyStory`). */
  readonly cameBack?: "shown";
}): Promise<StoryList> {
  const signal = options.signal !== undefined && { signal: options.signal };
  const answer = await options.client.get("/stories/by-account/{account}", {
    path: { account: options.account },
    ...signal,
  });
  if (!answer.ok) return { ok: false, error: answer.error };
  return checkPage(options, answer.data, () => options.account);
}

/**
 * Reads the live stories of the caller, `account` (hex), that the device key
 * `device` (its key id in hex) signed, also those in projects, and verifies them
 * as `readAccountStories` does. At most 50, the newest. Signed. A story that
 * another key signed fails, and one under an id that is not its own, also
 * where this version cannot show it.
 */
export async function readDeviceStories(options: {
  readonly crypto: Pick<WhitespaceCrypto, "contentIdText">;
  readonly client: ApiClient;
  readonly viewer: ViewerState;
  readonly account: string;
  readonly device: string;
  readonly signal?: AbortSignal;
  readonly refused?: Refused;
}): Promise<StoryList> {
  const answer = await options.client.get("/stories/by-device/{device}", {
    path: { device: options.device },
    ...(options.signal !== undefined && { signal: options.signal }),
  });
  if (!answer.ok) return { ok: false, error: answer.error };
  const { stories: listed } = answer.data;
  const stories = listed.filter(
    ({ story, story_id: id }) =>
      namesSigner(story, options.device) && options.crypto.contentIdText(fromBase64(story)) === id,
  );
  const page = { ...answer.data, stories };
  const checked = await checkPage(options, page, () => options.account);
  if (!checked.ok) return checked;
  return { ...checked, failed: checked.failed + listed.length - stories.length };
}

/**
 * Reads the live stories in `project` (hex), which come from several accounts,
 * and verifies each as `readAccountStories` does, against the account that
 * its own envelope names. One that fails leaves the others. The hub alone says
 * that a story is in the project: no signature holds it.
 *
 * A `member` of the project also reads what was sent for its members, in a
 * signed request, and their own that was taken off it. Everybody else reads what
 * everyone does.
 */
export async function readProjectStories(options: {
  readonly client: ApiClient;
  readonly viewer: ViewerState;
  readonly project: string;
  readonly member: boolean;
  readonly signal?: AbortSignal;
  readonly refused?: Refused;
  readonly cameBack?: "shown";
}): Promise<StoryList> {
  const { client, project } = options;
  const signal = options.signal !== undefined && { signal: options.signal };
  const answer = options.member
    ? await client.get("/stories/by-project/{project}", { path: { project }, ...signal })
    : await client.get("/stories/by-account/{account}", { path: { account: project }, ...signal });
  if (!answer.ok) return { ok: false, error: answer.error };
  return checkPage(options, answer.data, ({ story }) => {
    try {
      return claimedAccount(fromBase64(story), STORY_TYPE);
    } catch {
      // Not base64url: the story fails on its own.
      return null;
    }
  });
}

type StoryPage = components["schemas"]["StoryPage"];
type Refused = (account: string, pinned: Uint8Array | null) => void;

/** Pins who wrote the stories of `list`, as `authorOf` says, and checks each against them. */
async function checkPage(
  options: {
    readonly client: ApiClient;
    readonly viewer: ViewerState;
    readonly signal?: AbortSignal;
    readonly refused?: Refused;
    readonly cameBack?: "shown";
  },
  list: StoryPage,
  authorOf: (entry: StoryPage["stories"][number]) => string | null,
): Promise<StoryList> {
  const { client, viewer } = options;
  addCertificates(viewer, list.directory.hub_key_certificates);
  const authors = list.stories.map(authorOf);
  const known = new Set(authors.filter((author) => author !== null));
  if (known.size > 0) {
    const error = await pinAccounts(client, viewer, known, options.signal);
    // An abort is the caller's answer, not stories that failed.
    if (error?.kind === "network" && error.aborted) return { ok: false, error };
  }
  const refused = new Map<string, Uint8Array | null>();
  const checked = await checkWithPins(client, viewer, options.signal, (wrong) => {
    refused.clear();
    return checkStories(viewer, options.cameBack, authors, list, (author, error) => {
      if (error instanceof CryptoError && error.code === "wrong_signer")
        refused.set(author, viewer.rootKeyPin(fromHex(author)));
      wrong(author, error);
    });
  });
  for (const [author, pinned] of refused) options.refused?.(author, pinned);
  return checked;
}

/** `authors` has the account that each story of `list` has to be of, in its order. */
function checkStories(
  viewer: ViewerState,
  cameBack: "shown" | undefined,
  authors: readonly (string | null)[],
  list: StoryPage,
  wrong: (author: string, error: unknown) => void,
): StoryList {
  const stories: ShownStory[] = [];
  const seen = new Set<string>();
  let failed = 0;
  let delistedCount = 0;
  const unsupported: string[] = [];
  let standings: Uint8Array[] | undefined;
  for (const [i, entry] of list.stories.entries()) {
    const author = authors[i] ?? null;
    try {
      if (author === null) throw new Error("no story");
      if (seen.has(entry.story_id)) throw new Error("a repeated story");
      seen.add(entry.story_id);
      standings ??= list.directory.key_standings.map(fromBase64);
      const input = {
        record: fromBase64(entry.publication),
        story: fromBase64(entry.story),
        standings,
        requestedAccount: fromHex(author),
        ...(entry.mention != null && { mention: fromBase64(entry.mention) }),
      };
      const manifest = entry.manifest == null ? undefined : fromBase64(entry.manifest);
      const story = viewer.verifyStory(
        { ...input, ...(manifest !== undefined && { manifest }) },
        cameBack,
      );
      if (story.storyIdText !== entry.story_id) throw new Error("another story id");
      const { content } = story;
      const originals =
        content.kind === "text"
          ? []
          : [content.imageOriginal, "recordingOriginal" in content && content.recordingOriginal];
      const derived =
        content.kind === "video"
          ? entry.derivations?.find(({ source }) => source === content.recordingOriginal)
          : undefined;
      // Withhold a delisted story and count it apart.
      if (content.kind !== "text") {
        const rawDelisted: unknown = entry.delisted;
        if (!Array.isArray(rawDelisted) || !rawDelisted.every((id) => typeof id === "string")) {
          failed++;
          continue;
        }
        const gone = rawDelisted.some((id: string) => originals.includes(id.toLowerCase()));
        if (gone || (derived?.delisted.length ?? 0) > 0) {
          delistedCount++;
          continue;
        }
      }
      let playback: ShownStory["playback"] = null;
      if (content.kind === "video") {
        if (derived === undefined || manifest === undefined) throw new Error("nothing to play");
        const whole = { ...input, manifest, requestedStory: fromHex(entry.story_id) };
        playback = Object.freeze({
          objects: viewer.verifyStoryDerivation(whole, fromBase64(derived.derivation), false),
          locations: Object.freeze(derived.locations.map(({ provider_id: id }) => id)),
        });
      }
      let displayHints: HubHints | null = null;
      if (content.kind !== "text") {
        const raw: unknown = entry.display_hints;
        if (Array.isArray(raw)) {
          const match = raw.find(
            (h) => h != null && typeof h === "object" && h.original === content.imageOriginal,
          );
          if (match != null) displayHints = checkedHints(match);
        }
      }
      stories.push(
        Object.freeze({
          story,
          manifest: manifest ?? null,
          displayHints,
          delisted: Object.freeze(
            Array.isArray(entry.delisted) ? entry.delisted.filter(isHexString) : [],
          ),
          markedAsAd: entry.marked_as_ad === true,
          paidBy: isHexString(entry.paid_by) ? entry.paid_by : null,
          takenOff: entry.taken_off === true,
          project: isHexString(entry.project) ? entry.project : null,
          playback,
        }),
      );
    } catch (error: unknown) {
      const code = error instanceof CryptoError ? error.code : null;
      if (code === "unsupported_block") unsupported.push(entry.story_id);
      else if (code !== "expired") failed++;
      if (author !== null) wrong(author, error);
    }
  }
  return {
    ok: true,
    stories: Object.freeze(stories),
    failed,
    delisted: delistedCount,
    unsupported: Object.freeze(unsupported),
  };
}

/** A followed account with a live story, as the hub names it (stories protocol section 15). */
export type FollowedStory = {
  /** Whether `account` is the id of a project, whose stories `readProjectStories` reads. */
  readonly isProject: boolean;
  /** Hex. */
  readonly account: string;
  /** Hex: the id of the account's newest live story. */
  readonly newestStoryId: string;
};

/**
 * Reads which accounts the caller follows have a live story, newest story
 * first, in the hub's order, which this keeps. The request is signed as the
 * caller's. The answer is a hint and holds no story: nothing in it is
 * signed, so show an account's stories only after `readAccountStories`
 * verified them.
 */
export async function readFollowedStories(options: {
  readonly client: ApiClient;
  readonly signal?: AbortSignal;
}): Promise<
  | { readonly ok: true; readonly accounts: readonly FollowedStory[] }
  | { readonly ok: false; readonly error: ApiError }
> {
  const answer = await options.client.get("/stories/following", {
    ...(options.signal !== undefined && { signal: options.signal }),
  });
  if (!answer.ok) return { ok: false, error: answer.error };
  const accounts = answer.data.accounts.map(
    (entry): FollowedStory =>
      Object.freeze({
        isProject: entry.kind === "project",
        account: entry.account,
        newestStoryId: entry.newest_story_id,
      }),
  );
  return { ok: true, accounts: Object.freeze(accounts) };
}

/** The aspect ratio code of 9:16, the one a story takes (stories protocol section 7.2). */
const STORY_RATIO = 4;

/** How long a story is live from its publication, in seconds (stories protocol section 8.1). */
const STORY_LIFETIME = 86400;

/** How far a clock may be from the hub's, in seconds (stories protocol section 8.1). */
const MAX_SKEW = 300;

/**
 * What a retry of one story with media needs. The app's story composer owns it:
 * it holds the latest one in memory and passes it back with the same files
 * and options, one call at a time. While `story` is null, a draft the
 * person changed starts without one, or with its `uploads` and `provider`
 * alone, which count for the files that stay. Once `story` is set, the next call
 * sends that story as it was signed, whatever the options say by then, and
 * a call without this value can publish a second story.
 */
export interface MediaStoryResumable {
  /** Of each original, hex, joined. Of a value of other files only the uploads of those that stay count. */
  readonly contentId: string;
  /** The device key that signs or the organisation it is by, hex. A value of another one is ignored. */
  readonly signer: string;
  /** By the content id of each original, hex. */
  readonly uploads: Readonly<Record<string, UploadState>>;
  /** The provider of the latest grant. */
  readonly provider: GrantProvider | null;
  readonly manifest: {
    readonly id: string;
    readonly envelope: string;
    readonly registered: boolean;
    /** The key that signed it, hex: a story goes out only over a manifest of its own key. */
    readonly signer: string;
  } | null;
  /**
   * The signed story, until an answer proves that the hub did not publish
   * it. While it is set, nothing else is signed in its place.
   */
  readonly story: { readonly signed: SignedStory; readonly createdAt: UnixSeconds } | null;
}

/**
 * Why a story with media was refused: a fault of the draft (`ErrorCode`), or a
 * code of the upload, the registration or the publication. A picture that
 * is not 9:16 is `aspect_mismatch`, one that is no image of its type
 * `image_malformed`, whether this package or the hub found it.
 */
export type MediaStoryRefusalCode =
  | ErrorCode
  | UploadRefusalCode
  | StoryProblemCode
  | CollaborationProblemCode;

export type MediaStoryResult =
  /** The hub published the story. `publication` is the record it signed. */
  | {
      readonly kind: "published";
      readonly storyId: string;
      readonly publication: Uint8Array;
    }
  /**
   * The hub keeps the story as a draft of its part, for the other side to
   * answer. The next draft can start with `resumable`: the provider holds the
   * files for as long as the hub keeps this one.
   */
  | {
      readonly kind: "submitted";
      readonly storyId: string;
      readonly resumable: MediaStoryResumable;
    }
  /** Not published by this call, see `Halt`. Pass `resumable` to the next call. */
  | (Halt<MediaStoryRefusalCode> & { readonly resumable: MediaStoryResumable });

/** What the runs of a story need of the session. */
type StoryRun = Pick<
  PublishOptions,
  | "crypto"
  | "session"
  | "client"
  | "fetch"
  | "clock"
  | "voice"
  | "hasOther"
  | "signal"
  | "onProgress"
>;

interface MediaStoryOptions extends Omit<StoryDraft, "forApproval">, StoryPlace, StoryRun {
  /** The organisation it is by, which `voice` answers for, or `null` for the person. */
  readonly organisation?: string | null;
  /** What the call before returned. Its signed story, if set, goes out as it is. */
  readonly resumable?: MediaStoryResumable;
}

export interface ImageStoryOptions extends MediaStoryOptions {
  readonly image: DraftImage;
  /**
   * The bytes of the original, upright: a JPEG whose orientation tag turns
   * it by a quarter does not have the size `image` states.
   */
  readonly bytes: () => Promise<Uint8Array | Pick<Blob, "arrayBuffer">>;
}

export interface VideoStoryOptions extends MediaStoryOptions {
  readonly video: DraftVideo;
  /** The bytes of the clean copy or of the poster, by content id, as `publishPost` takes them. */
  readonly bytes: PublishOptions["bytes"];
}

/** What differs between the two kinds of story with media. */
interface StoryMedia {
  readonly block: DraftBlock;
  /** Whether it is stated to fill the frame of 9:16. */
  readonly fits: boolean;
  readonly bytes: PublishOptions["bytes"];
  readonly originals: readonly { contentId: string; size: number; mediaType: string }[];
  /** The one that is a picture, whose header must state this size. */
  readonly picture: {
    readonly contentId: string;
    readonly mediaType: string;
    readonly width: number;
    readonly height: number;
  };
  readonly manifest: (
    session: Session,
    provider: Uint8Array,
    createdAt: UnixSeconds,
  ) => SignedManifest;
  readonly story: (
    session: Session,
    manifest: Uint8Array,
    options: Parameters<Session["signImageStory"]>[2],
  ) => SignedStory;
}

/**
 * Publishes an image story: uploads the original, registers its expiring
 * manifest, which waits for the hub's scan, and publishes the story, or
 * says why not. It never waits: `retry` names the seconds. The README
 * ("Stories") states the time rule and what a retry sends again.
 */
export async function publishImageStory(options: ImageStoryOptions): Promise<MediaStoryResult> {
  const { image } = options;
  const original = { ...image, contentId: toHex(image.contentId) };
  return publishMedia(options, {
    block: { kind: "image", image },
    fits: image.aspectRatio === STORY_RATIO,
    bytes: options.bytes,
    originals: [original],
    picture: original,
    manifest: (session, ...at) => session.signStoryManifest(image, ...at),
    story: (session, ...named) => session.signImageStory(image, ...named),
  });
}

/** Publishes a video story with its poster, as `publishImageStory` does an image story. */
export async function publishVideoStory(options: VideoStoryOptions): Promise<MediaStoryResult> {
  const { video } = options;
  const { size, width, height, posterSize } = video;
  const poster = { contentId: toHex(video.poster), mediaType: "image/jpeg" };
  return publishMedia(options, {
    block: { kind: "video", video },
    // Posts protocol section 10.5, for 9:16.
    fits: 2 * Math.abs(width * 16 - height * 9) <= 16,
    bytes: options.bytes,
    originals: [
      { contentId: toHex(video.contentId), size, mediaType: "video/mp4" },
      { ...poster, size: posterSize },
    ],
    picture: { ...poster, width, height },
    manifest: (session, ...at) => session.signVideoStoryManifest(video, ...at),
    story: (session, ...named) => session.signVideoStory(video, ...named),
  });
}

async function publishMedia(
  options: MediaStoryOptions,
  media: StoryMedia,
): Promise<MediaStoryResult> {
  const author = new Author(options, options.organisation ?? null);
  try {
    return await runMedia(options, media, author);
  } finally {
    author.dispose();
  }
}

async function runMedia(
  options: MediaStoryOptions,
  media: StoryMedia,
  author: Author,
): Promise<MediaStoryResult> {
  const { crypto, client, clock, language, paidPartnership, words, mention } = options;
  const { hasOther, signal, onProgress } = options;
  const organisation = options.organisation ?? null;
  const part = options.part ?? null;
  const { originals, picture } = media;
  const contentId = originals.map((original) => original.contentId).join("");
  const signer = organisation ?? toHex(options.session.deviceKeyId);
  const earlier = options.resumable?.signer === signer ? options.resumable : undefined;
  const uploads = Object.freeze(
    Object.fromEntries(
      originals.map((one): [string, UploadState] => [
        one.contentId,
        { step: "needs_grant", altered: 0 },
      ]),
    ),
  );
  const stay = Object.keys(uploads).flatMap((id) => {
    const upload = earlier?.uploads[id];
    return upload === undefined ? [] : [[id, upload] as const];
  });
  let state: MediaStoryResumable =
    earlier?.contentId === contentId
      ? earlier
      : {
          ...{ contentId, signer, manifest: null, story: null },
          uploads: Object.freeze({ ...uploads, ...Object.fromEntries(stay) }),
          provider: earlier?.provider ?? null,
        };
  const set = (next: Partial<MediaStoryResumable>) => {
    state = Object.freeze({ ...state, ...next });
  };
  const report = (stage: PublishProgress["stage"]) =>
    onProgress?.(progressOf(stage, originals, state.uploads));
  const end = (halt: Halt<MediaStoryRefusalCode>): MediaStoryResult => ({
    ...halt,
    resumable: state,
  });

  const codes = [...storyProblemCodes, ...(part === null ? [] : collaborationProblemCodes)];
  // A run uploads again once, and signs anew once before and once after that, so it ends.
  let renewed = false;
  // What the other side approved never goes up again: this device may not have its files.
  let uploadedAgain = options.approved !== undefined;
  /** Gives up what was signed: null to sign anew in this run, or the end of the run. */
  const renew = (): MediaStoryResult | null => {
    set({ manifest: null, story: null });
    if (renewed) return end(refused("expired"));
    renewed = true;
    // The voice names the time to sign, which passed with it.
    author.dispose();
    return null;
  };
  /** After a failed registration or publication: null to go on from the new state. */
  const failed = (error: ApiError): MediaStoryResult | null => {
    // The hub answers a story it published before its key ended with the record.
    if (author.lostKey(error)) {
      set({ manifest: null, story: null });
      return null;
    }
    const named = lostOriginals(error);
    const lost = Object.entries(uploads).filter(([id]) => named.includes(id));
    if (lost.length > 0 && !uploadedAgain) {
      uploadedAgain = true;
      // The manifest can grow too old while they upload.
      renewed = false;
      // The provider holds the others.
      set({ uploads: Object.freeze({ ...state.uploads, ...Object.fromEntries(lost) }) });
      return null;
    }
    // A story of a day ago may have been published by a copy whose answer
    // was lost, and have ended since: the hub answers that with `expired` too.
    // The device's clock may have been ahead of the hub's when it signed and
    // be behind it now.
    const ended =
      state.story !== null && clock() >= state.story.createdAt + STORY_LIFETIME - 2 * MAX_SKEW;
    if (isExpired(error) && !ended) return renew();
    // A signed story names its file.
    const unread = state.story === null ? unreadWithOther(error, hasOther) : null;
    const halt = unread ?? hubHalt(error, codes);
    if (halt.kind === "refused" && (state.story === null || provesUnpublished(error, codes))) {
      set({ manifest: null, story: null });
      // The account uploads to another provider now, which does not hold the picture.
      if (error instanceof ApiProblem && error.is("unsupported_location")) {
        set({ uploads, provider: null });
        if (!uploadedAgain) {
          uploadedAgain = true;
          return null;
        }
      }
    }
    return end(halt);
  };

  if (!media.fits) return end(refused("aspect_mismatch", [picture.contentId]));
  const fault = crypto.checkPostDraft({
    blocks: [media.block],
    ...(language !== undefined && { language }),
  });
  if (fault !== null) return end(refused(fault.code));
  const wrongWords = words === undefined ? null : crypto.storyWordsFault(words);
  if (wrongWords !== null) return end(refused(wrongWords));
  let bytes: Uint8Array | null = null;
  if (state.uploads[picture.contentId]?.step !== "held") {
    const given = await media.bytes(picture.contentId);
    bytes = new Uint8Array(given instanceof Uint8Array ? given : await given.arrayBuffer());
    const header = scannedSize(bytes, picture.mediaType);
    if (header === null) return end(refused("image_malformed", [picture.contentId]));
    if (!withinScanLimit(header)) return end(refused("image_over_limit", [picture.contentId]));
    if (header.width !== picture.width || header.height !== picture.height) {
      return end(refused("aspect_mismatch", [picture.contentId]));
    }
  }
  const senders = originals.map(
    (original) =>
      new OriginalUpload({
        ...options,
        ...original,
        // Not read yet if an earlier call uploaded them and the provider lost them since.
        bytes: async (id) => (id === picture.contentId ? bytes : null) ?? (await media.bytes(id)),
        state: () => state.uploads[original.contentId] ?? { step: "needs_grant", altered: 0 },
        setState: async (next) =>
          set({ uploads: Object.freeze({ ...state.uploads, [original.contentId]: next }) }),
        provider: () => state.provider,
        // A manifest names the provider of its grant.
        setProvider: async (provider) =>
          set({ provider, ...(provider.id !== state.provider?.id && { manifest: null }) }),
        onProgress: () => report("uploading"),
      }),
  );

  for (;;) {
    for (const sender of senders) {
      const halt = await sender.run();
      if (halt !== null) return end(halt);
    }
    let manifest = state.manifest;
    if (manifest === null) {
      if (state.provider === null) return end(refused("unexpected"));
      const by = await author.signer();
      if ("kind" in by) return end(by);
      const provider = fromHex(state.provider.id);
      // The other side has days to answer, so what it approves lasts.
      const signed =
        part === null
          ? media.manifest(by.session, provider, by.createdAt)
          : by.session.signManifest({ blocks: [media.block] }, provider, by.createdAt);
      const envelope = toBase64Url(signed.envelope);
      const key = toHex(by.session.deviceKeyId);
      manifest = { id: signed.manifestIdText, envelope, registered: false, signer: key };
      set({ manifest });
    }
    if (!manifest.registered) {
      report("registering");
      const answer = await registerManifest(client, { ...manifest, organisation }, signal);
      if (!answer.ok) {
        const result = failed(answer.error);
        if (result !== null) return result;
        continue;
      }
      set({ manifest: { ...manifest, registered: true } });
    }
    let story = state.story;
    if (story === null) {
      const by = await author.signer();
      if ("kind" in by) return end(by);
      if (manifest.signer !== toHex(by.session.deviceKeyId)) {
        set({ manifest: null });
        continue;
      }
      const { createdAt } = by;
      try {
        const signed = media.story(by.session, fromBase64(manifest.envelope), {
          ...(language !== undefined && { language }),
          ...(paidPartnership !== undefined && { paidPartnership }),
          ...(words !== undefined && { words }),
          ...(mention !== undefined && { mention }),
          forApproval: part !== null,
          createdAt,
        });
        story = { signed, createdAt };
        set({ story });
      } catch (error: unknown) {
        // The manifest is too old for a story signed now.
        if (!(error instanceof CryptoError && error.code === "expired")) throw error;
        const result = renew();
        if (result !== null) return result;
        continue;
      }
    }
    // From here on the hub may hold the story.
    report("publishing");
    const answer = await sendStory(options, story.signed);
    if (answer.ok) {
      const storyId = story.signed.storyIdText;
      return answer.publication === null
        ? { kind: "submitted", storyId, resumable: { ...state, manifest: null, story: null } }
        : { kind: "published", storyId, publication: fromBase64(answer.publication) };
    }
    const result = failed(answer.error);
    if (result !== null) return result;
  }
}

/**
 * Publishes what the other side of a collaboration approved: a story signed
 * now that shows the same as `approved`, a draft that `verifyStoryDraft` gave.
 * The provider holds its files since the draft was submitted, so no bytes
 * are needed and any device of its author can do it. If it lost one, or the
 * account uploads elsewhere now, the refusal says so (`objects_missing`,
 * `unsupported_location`): only another draft helps then. After a lost answer a
 * second call is refused with `draft_not_approved`, because the part is live:
 * read the part again then.
 */
export async function publishApprovedStory(
  options: StoryRun & { readonly organisation?: string | null; readonly approved: VerifiedStory },
): Promise<MediaStoryResult | Halt<MediaStoryRefusalCode>> {
  const { approved: draft, session, organisation = null } = options;
  const { content, language, words, mentioned, paidPartnership } = draft;
  const approved = draft.storyIdText;
  const beside = {
    ...(language !== null && { language }),
    ...(words !== null && { words }),
    ...(mentioned !== null && { mention: mentioned }),
    paidPartnership,
  };
  if (content.kind === "text") {
    const author = new Author(options, organisation);
    try {
      const by = await author.signer();
      if ("kind" in by) return by;
      const story = by.session.signStory(content.text, { ...beside, createdAt: by.createdAt });
      const answer = await sendStory({ ...options, approved }, story);
      if (!answer.ok) return hubHalt(answer.error, storyProblemCodes);
      const publication = fromBase64(answer.publication ?? "");
      return { kind: "published", storyId: story.storyIdText, publication };
    } finally {
      author.dispose();
    }
  }
  const { imageOriginal: contentId, imageSize: size, imageMediaType: mediaType } = content;
  const [id] = content.imageLocations;
  if (id === undefined || contentId === null || size === null || mediaType === null) {
    return refused("unsupported_block");
  }
  const held = (originals: readonly string[]) => ({
    ...options,
    ...beside,
    approved,
    bytes: () => Promise.reject(new Error("the provider lost a file of an approved draft")),
    resumable: {
      contentId: originals.join(""),
      signer: organisation ?? toHex(session.deviceKeyId),
      uploads: Object.fromEntries(originals.map((one) => [one, { step: "held" as const }])),
      provider: { id, baseUrl: "" },
      manifest: null,
      story: null,
    },
  });
  const altText = content.altText !== null && { altText: content.altText };
  if (content.kind === "video") {
    const { recordingOriginal, recordingSize, durationMs, width, height } = content;
    if (
      recordingOriginal === null ||
      recordingSize === null ||
      durationMs === null ||
      width === null ||
      height === null ||
      // `publishVideoStory` states no other type for a poster.
      mediaType !== "image/jpeg"
    ) {
      return refused("unsupported_block");
    }
    return publishVideoStory({
      ...held([recordingOriginal, contentId]),
      video: {
        contentId: fromHex(recordingOriginal),
        size: recordingSize,
        width,
        height,
        durationMillis: durationMs,
        ...altText,
        poster: fromHex(contentId),
        posterSize: size,
      },
    });
  }
  return publishImageStory({
    ...held([contentId]),
    image: {
      contentId: fromHex(contentId),
      size,
      mediaType,
      // Only their ratio counts. The hub compared the file with it when it took the draft.
      width: 9,
      height: 16,
      aspectRatio: STORY_RATIO,
      ...altText,
    },
  });
}

/** Whether the hub found the manifest or the story too old, not the request (401). */
function isExpired(error: ApiError): boolean {
  return error instanceof ApiProblem && error.status === 422 && error.is("expired");
}

/**
 * Whether a refused publication proves that the hub never published the
 * story. A code this version does not know proves nothing. The hub answers a story it published from its record before every check
 * of the content and the manifest (stories module README, "Publishing").
 */
function provesUnpublished(error: ApiError, codes: readonly string[]): boolean {
  if (!(error instanceof ApiProblem) || ![400, 409, 422].includes(error.status)) return false;
  const code = knownCode(error, codes);
  return code !== null && code !== "story_deleted" && code !== "expired";
}
