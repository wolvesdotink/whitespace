// An account API in memory for screen and store tests: a small world of
// accounts, profiles, posts and follows that the API reads and changes,
// with a record of every request it got, as the hub would see it. A test
// can queue answers for the next calls of a method, such as a lost answer
// or a refusal, and steps for the next runs of `publishPost` and
// `abandonPost`. Posts here are already "verified": the flow test against
// the real hub covers signing and verification.

import type { ApiError } from "@whitespace/api-client";
import {
  type KeyFrom,
  type MediaStoryRefusalCode,
  type MediaStoryResumable,
  MemoryPendingStore,
  MemorySecretStore,
  type NewOpeners,
  type PartOfTerms,
  type PendingPost,
  type ProviderAddresses,
  type PublishResult,
  type Refusal,
  type RetryReason,
  type SecretStore,
  type SignedStory,
  type TermsRead,
  unixSecondsFromMillis,
} from "@whitespace/crypto";
import { type OpenedPasskey, passkeyQuestion } from "@whitespace/crypto/passkey";
import type { Area, Areas } from "../areas/areas";
import type {
  DraftRead,
  OwnCollaborationsApi,
  Partnership,
  PartsStand,
} from "../collaborations/api";
import {
  type Device,
  type DeviceList,
  type Replacements,
  storedDismissed,
} from "../devices/devices";
import { storedTakeover, type Takeover } from "../devices/takeover";
import type { EmailState, SignedChange } from "../email/email";
import { storedAddress } from "../email/known";
import { storedFeedSeen } from "../feed/rules";
import type { DecodedImage, ImageRead, PostImage } from "../images/read";
import type { LegalText } from "../legal/useLegalText";
import {
  type FundRecord,
  type GivenPayment,
  type MoneyApi,
  type MonthlySupport,
  type PartPayment,
  type Payouts,
  type ProjectSplit,
  type ProjectTerms,
  type Raised,
  type Raising,
  type ReceivedPayment,
  type ReceivedYear,
  type Receiving,
  type Supporter,
  storedPayment,
  type Terms,
} from "../money/api";
import { storedSeen } from "../notifications/seen";
import type { SharedDraftsApi } from "../organisations/drafts";
import { edits } from "../organisations/voiceMenu";
import { storedKnown } from "../passkeys/known";
import type {
  KeyFileApi,
  NewPasskey,
  Passkey,
  PasskeyList,
  PasskeyRequest,
} from "../passkeys/passkeys";
import { storedWish } from "../passkeys/wish";
import type { PostRecording } from "../player/read";
import { type News, NO_PUSH, type QuietHours, storedPushChoice } from "../push/push";
import type { RecordingKit } from "../recordings/prepare";
import { subjectOf } from "../reports/reports";
import { type ExportSummary, exportFileName } from "../session/accountExport";
import {
  type AccountApi,
  type AccountStories,
  type AccountsPage,
  type AppealReceived,
  type AskedProject,
  type BlocksApi,
  type Collection,
  type CommentsFrom,
  type CommentsPage,
  type ComplaintAbout,
  type ComplaintReceived,
  constructText,
  type Disclosure,
  type HeldEntry,
  type ImageStoryRun,
  isPostId,
  type LikersPage,
  type MediaStoryOutcome,
  type Notification,
  type Outcome,
  type OwnCollection,
  type OwnComment,
  type OwnComments,
  type OwnNode,
  type OwnProfile,
  type OwnReport,
  type PhotoKit,
  type Post,
  type PostComment,
  type PostPart,
  type PublicProfile,
  pagesOf,
  type Readers,
  type ReportsPage,
  type ReviewStatement,
  type SearchPage,
  type Statement,
  type StatementsPage,
  type Story,
  type StoryRowAccount,
  storyStopsAt,
  type VideoStoryRun,
  type WithheldComment,
  type WithheldPost,
} from "../session/controller";
import type { AccountValue } from "../session/deviceValue";
import type { PageKind, Problem } from "../session/problems";
import type { Kept } from "../state/keptWords";
import { storedNodes } from "../state/nodeChoices";
import type { Page } from "../state/pagedList";
import { storedQuality } from "../state/quality";
import { type KeyValue, storedOpened } from "../stories/opened";
import type { VoiceApi } from "../voice/api";
import { memoryCollaborations, type StoredRequests } from "./memoryCollaborations";
import { memorySharedDrafts, type StoredDrafts } from "./memoryDrafts";
import {
  memoryOrganisations,
  memoryProjects,
  type PagesMethod,
  type StoredOrganisation,
  type StoredProject,
} from "./memoryPages";
import { memoryStorage } from "./memoryStorage";
import { noRootKey } from "./noMessages";

export const OWN = "a".repeat(32);

const ofOrganisation = (id?: string) => (id === undefined ? "" : `?organisation=${id}`);

/** What a hub without a payment provider answers to every request about money. */
const OFF = { kind: "payment", code: "payments_off" } as const;
const CLOSED = { kind: "organisation", code: "voices_closed" } as const;

/** An organisation whose keys do not change. */
export const NOT_ASKED = {
  unfinished: false,
  replacing: false,
  asked: null,
  changing: false,
} as const;

/** A hub on which no organisation posts in its own name. */
const NO_VOICE: VoiceApi = {
  readOwnCode: async () => ({ ok: true, value: null }),
  readDecides: async () => ({ ok: true, value: false }),
  receiveAll: async () => {},
  keepFollow: async () => {},
  lookAgain: async () => ({ ok: true, value: undefined }),
  lookAtKept: async () => ({ ok: true, value: new Set() }),
  readReplaced: async () => ({ ok: true, value: { asked: null, last: null } }),
  readOpenQuestions: async () => ({ ok: true, value: [] }),
  forget: async () => {},
  read: async () => ({
    ok: true,
    value: { ...NOT_ASKED, held: [], damaged: [], exists: false },
  }),
  setUp: async () => refused(CLOSED),
  readDueSince: async () => refused(CLOSED),
  replace: async () => refused(CLOSED),
  readMembers: async () => refused(CLOSED),
  readNextCode: async () => refused(CLOSED),
  changeMainKey: async () => refused(CLOSED),
  readMainKeyChanges: async () => refused(CLOSED),
  agree: async () => refused(CLOSED),
  decline: async () => refused(CLOSED),
  confirm: async () => refused(CLOSED),
  share: async () => refused(CLOSED),
};

type Method = Exclude<
  | keyof AccountApi
  | keyof MoneyApi
  | keyof OwnCollaborationsApi
  | PagesMethod
  | `sharedDrafts.${keyof SharedDraftsApi}`
  | "readPasskeys"
  | "usePasskey"
  | "makePasskey"
  | "requestPasskey"
  | "signPasskeys"
  | "sendPasskeys"
  | "provePasskeys"
  | "readEmail"
  | "signEmail"
  | "askEmailCode"
  | "sendEmail",
  | "account"
  | "hub"
  | "money"
  | "underWay"
  | "versionOf"
  | "saveFile"
  | "organisations"
  | "projects"
  | "voice"
  | "passkeys"
  | "collaborations"
  | "sharedDrafts"
  | "of"
  | "photos"
  | "recordings"
  | "preparePost"
  | "publishPost"
  | "publishImageStory"
  | "publishVideoStory"
  | "abandonPost"
  | "contentIdOf"
  | "pendingStore"
  | "openedStorage"
  | "seenStorage"
  | "feedSeenStorage"
  | "nodeStorage"
  | "qualityStorage"
  | "archiveStore"
  | "decodeImage"
  | "signComment"
  | "signStory"
  | "storyTime"
>;

/** What a queued call answers: an outcome, or a promise the test settles itself. */
type Queued = Outcome<unknown> | Promise<Outcome<unknown>>;

/**
 * How the next run of `publishPost` ends. Without a step, or with
 * `published`, it uploads every copy the provider does not hold, signs the
 * post and the hub publishes it.
 *
 * - `stored_then_lost`: the hub publishes the post and its answer is lost:
 *   `retry` with the signed post.
 * - `retry`: a stop after the uploads, with its reason and wait: before
 *   the signing if no post is signed yet, otherwise after the post was sent.
 * - `refused`: a refusal with `code`, at `block` or the `objects`: of an
 *   upload before anything is sent with `at: "upload"`, of the manifest once
 *   every upload is held with `at: "registration"`, otherwise of the
 *   post, which then stays signed only if `signed`.
 * - `hang`: the run waits until its signal stops it: before any upload,
 *   with `at: "upload"` while the provider takes the first upload, or with
 *   `at: "uploaded"` once every upload is held, before the signing.
 * - a promise: the run waits for it, then ends as the step it gives.
 */
export type PublishStep =
  | { readonly kind: "published" }
  | { readonly kind: "stored_then_lost" }
  /** The hub deleted the manifest meanwhile. */
  | { readonly kind: "abandoned" }
  | { readonly kind: "retry"; readonly reason: RetryReason; readonly after: number | null }
  | {
      readonly kind: "refused";
      readonly code: Refusal["code"];
      readonly block?: number | null;
      readonly objects?: readonly string[];
      readonly at?: "upload" | "registration" | "post";
      readonly signed?: boolean;
    }
  | { readonly kind: "hang"; readonly at?: "upload" | "uploaded" };

/**
 * How the next run of a story with media ends. Without a step the hub
 * publishes the story. `signed` says whether the core still holds a signed
 * story: with it the run sent `PUT /stories/{id}`, without it the run
 * stopped before, or an answer proved that the hub published none. With
 * `stored`, the hub published the story and only the answer was lost. A
 * promise: the run waits for the step it gives.
 */
export type ImageStoryStep = { readonly signed: boolean; readonly stored?: boolean } & (
  | { readonly kind: "retry"; readonly reason: RetryReason; readonly after: number | null }
  | {
      readonly kind: "refused";
      readonly problem: Problem;
      readonly code?: MediaStoryRefusalCode;
    }
);

/**
 * How the next `abandonPost` ends. Without a step it answers as the hub
 * would: `published` if the hub has the signed post, otherwise `abandoned`.
 */
export type AbandonStep =
  | { readonly kind: "in_flight"; readonly after: number }
  /** `error` is what the hub answered; without it no answer came. */
  | { readonly kind: "retry"; readonly error?: ApiError }
  | { readonly kind: "device_not_accepted" };

export type World = {
  profiles: Map<string, PublicProfile>;
  /** When an account got a new key by email, as its page says it. */
  cameBack: Map<string, number>;
  /** Each account's posts, newest first, its highlights among them. */
  posts: Map<string, Post[]>;
  /** Accounts the own account follows, newest first. */
  following: string[];
  /** Accounts that follow the own account, newest first. */
  followers: string[];
  /** Accounts the own account blocks, newest first. */
  blocked: string[];
  /** Accounts each organisation blocks, newest first, by its id. */
  blockedBy: Map<string, string[]>;
  deleted: Set<string>;
  /**
   * What a download of an image answers, by content id: a read, or a
   * function of the download's signal. Without an entry the image arrives
   * at the size its hints state.
   */
  /** Whether the hub has a relay. Without it `NODE` asks nobody and shows nothing. */
  relay: boolean;
  /** The hub's previews of photos at `NODE`, by the original's id. One missing here has none. */
  previews: Map<string, Promise<DecodedImage>>;
  images: Map<string, ImageRead | ((signal: AbortSignal) => Promise<ImageRead>)>;
  /**
   * The accounts that like each post, newest like first, by post id. The
   * own account's likes are here too. A deleted account stays until its
   * erasure, as on the hub: the author's total counts it, its list does not.
   */
  likes: Map<string, string[]>;
  /** The same for stories, by story id. */
  storyLikes: Map<string, string[]>;
  /** How often the own posts and stories were viewed, by id; one missing here has no views yet. */
  views: Map<string, number>;
  /** Who published each post or story of an organisation, `null` for a deleted account. */
  publishers: Map<string, string | null>;
  /** The published comments under each post, oldest first, by post id, all verified. */
  comments: Map<string, PostComment[]>;
  /** The ids of the comments in `comments` that the post's author hid, which its list leaves out. */
  hiddenComments: Set<string>;
  /** The ids of the pinned comments, at most one of a post. */
  pinnedComments: Set<string>;
  /**
   * The own account's comments that are not published, newest first, by
   * post id. A comment sent here waits; a test moves it on.
   */
  ownComments: Map<string, OwnComment[]>;
  /** Whose new comments a post takes, by post id: everyone's if it is not here. */
  commentsFrom: Map<string, CommentsFrom>;
  /** Each account's live stories that verify, oldest first, by account. */
  stories: Map<string, Story[]>;
  /** The time `storyTime` answers, in seconds; the test moves it. */
  time: number;
  /** The statements of reasons about the own account's posts, comments and stories, newest first. */
  statements: Statement[];
  /** What the review decided of the own account's comments, all on the first page. */
  reviewStatements: readonly ReviewStatement[];
  /** The own posts a decision withheld, by post id; one missing here reads as gone. */
  withheld: Map<string, WithheldPost>;
  /** The own comments a decision withheld, by comment id; one missing here reads as gone. */
  withheldComments: Map<string, WithheldComment>;
  /** The own account's reports of posts, comments and stories with their decisions, newest first. */
  reports: OwnReport[];
  /** The own account's notifications, newest first. */
  notifications: Notification[];
  /** The devices of the own account, as the app orders them. */
  devices: Device[];
  /** Or `null` for a device that can use none. */
  passkeys: readonly Passkey[] | null;
  /** What devices of the account ask (`requestFrom`). */
  passkeyRequests: readonly PasskeyRequest[];
  /** The address of the account. `null`, as by default, on a hub that keeps none. */
  email: EmailState | null;
  /** Whether this device still holds the key to the account. */
  holdsRootKey: boolean;
  /** The way back by mail that runs. */
  takeover: Takeover | null;
  /** The versions of the terms, if the own account accepted none of them. */
  changedTerms: string[];
  /** What the replacements of the words say of this device. */
  replacements: Replacements;
  /** Every organisation on the hub, by id; the own account sees those it is a member of. */
  organisations: Map<string, StoredOrganisation>;
  /** The drafts that the members of each organisation share. */
  sharedDrafts: StoredDrafts;
  /** Every project, in the same way. */
  projects: Map<string, StoredProject>;
  /** The requests to work together of the own account, newest first. */
  collaborations: StoredRequests;
  /** The terms of its accepted requests, by the id of the request. */
  terms: Map<string, TermsRead>;
  /** Where their parts stand, by the id of the request. */
  parts: Map<string, PartsStand>;
  /** Where those that are partnerships stand, by the id of the request. */
  partnerships: Map<string, Partnership>;
  /** What their drafts show, by the id of the draft. */
  drafts: Map<string, DraftRead>;
  /** The running collections in Explore with the ids of their posts, those that opened last first. */
  collections: readonly (Collection & { readonly posts: readonly string[] })[];
  /** The running collections in Explore that show a post, by the account or organisation that wrote it. */
  ownCollections: Map<string, readonly OwnCollection[]>;
  /** The posts, accounts and organisations that keep out of collections. */
  keptOut: Set<string>;
};

/** What `read` answers about each of `accounts`, without those it fails for. */
async function readEach(
  accounts: readonly string[],
  read: AccountApi["readProfileOf"],
): Promise<Map<string, PublicProfile | null>> {
  const answers = new Map<string, PublicProfile | null>();
  for (const account of accounts) {
    const answer = await read(account);
    if (answer.ok) answers.set(account, answer.value);
  }
  return answers;
}

export function profileOf(
  account: string,
  handle: string,
  display_name: string,
  bio: string | null = null,
): PublicProfile {
  return { account, handle, display_name, bio, created_at: 1_800_000_000 };
}

type StoryToSign = Pick<
  Story,
  "account" | "content" | "language" | "paidPartnership" | "mentioned"
>;

type VerifiedPost = Extract<Post, { kind: "text" }>;

export function textPost(
  id: string,
  author: string,
  text: string,
  publishedAt: number,
): VerifiedPost {
  return imagePost(id, author, [text], publishedAt);
}

/** The key id of the hub root key the memory API names. */
/** What the hub answers to an appeal. */
const place = (id: string, within: string | null, en: string, de = en): Area => ({
  id,
  ...(within !== null && { within }),
  name: { en, de },
});

/** Some of the hub's places: Zürich twice, and a country with nothing inside. */
export const AREAS: Areas = {
  areas: [
    place("ch", null, "Switzerland", "Schweiz"),
    place("ch-zh", "ch", "Zürich (region)", "Zürich (Region)"),
    place("de", null, "Germany", "Deutschland"),
    place("de-sn", "de", "Saxony", "Sachsen"),
    place("jp", null, "Japan"),
    place("q1726", "de-by", "Munich", "München"),
    place("de-by", "de", "Bavaria", "Bayern"),
    place("q2079", "de-sn", "Leipzig"),
    place("q72", "ch-zh", "Zürich"),
  ],
  with_posts: ["de", "de-sn", "q2079"],
};

export const APPEAL_RECEIVED: AppealReceived = {
  case_id: "c".repeat(32),
  received_at: 1_800_086_400,
};

export const HUB_KEY_ID = "eb".repeat(32);

/** A computer that a test's account connected, and that is off. */
export const OWN_NODE: OwnNode = {
  provider_id: "84".repeat(32),
  base_url: "https://photos.example.com",
  connected_at: 1_800_000_000,
  answered_at: 1_800_100_000,
  answering: false,
  refused_until: null,
};

/** The provider id that `readImage` takes for a storage node, somebody's own computer. */
export const NODE = "e".repeat(64);

/** The directory lookup of every `photo`: the memory API's `readImage` does not ask it. */
const NOWHERE: ProviderAddresses = async () => [];

/**
 * An image of a verified post, with hints of its size. `original` names it;
 * two images with one content id are one image to the store.
 */
export function photo(original: string, ratio = 4 / 5, altText = "A photo."): PostImage {
  const height = 1000;
  return {
    account: "b".repeat(32),
    original,
    size: 4096,
    mediaType: "image/jpeg",
    locations: ["b".repeat(64)],
    ratio,
    altText,
    hints: {
      width: Math.round(height * ratio),
      height,
      blurhash: "LEHV6nWB2yk8pyo0adR*.7kCMdnj",
      dominantColour: "#6b7a5e",
      luminance: 420,
    },
    addresses: NOWHERE,
    shownBy: { id: "p", inProject: false },
  };
}

/** A video of a story or a post that verified, 9 by 16, with its poster. */
export function videoOf(original: string, altText = "", durationMillis = 5000): PostRecording {
  return {
    ...{ medium: "video", original, title: "", altText, ratio: 9 / 16 },
    ...{ picture: photo(`poster-${original}`, 9 / 16, altText), seconds: durationMillis / 1000 },
    ...{ removed: false, open: "" },
  };
}

/** The files of a block that are uploaded: a photo, a video and its poster, or a sound with its cover. */
function filesOf(block: PendingPost["blocks"][number]) {
  if (block.kind === "image") return [block.image];
  if (block.kind === "sound")
    return [block.sound, ...(block.sound.cover ? [block.sound.cover] : [])];
  if (block.kind !== "video") return [];
  const { video } = block;
  return [video, { contentId: video.poster, size: video.posterSize }];
}

/** A post with text, images, videos and parts this version cannot show, in this order. */
export function imagePost(
  id: string,
  author: string,
  parts: readonly (string | PostImage | Extract<PostPart, { kind: "recording" | "unsupported" }>)[],
  publishedAt: number,
): VerifiedPost {
  return {
    id,
    kind: "text",
    author,
    parts: parts.map((part) => {
      if (typeof part === "string") return { kind: "text", text: part };
      return "kind" in part ? part : { kind: "image", image: part };
    }),
    language: "en",
    cameBackAt: null,
    paidPartnership: false,
    publishedAt,
  };
}

const nameOf = (from: KeyFrom | null) => {
  if (from === null) return "the key it holds";
  if (typeof from === "string") return from;
  return "name" in from ? from.name : "a passkey";
};

/** What `device` asks: that the passkey `credentialId` opens the account. */
export const requestFrom = (
  { id, own, signedInAt }: Pick<Device, "id" | "own" | "signedInAt">,
  credentialId: Uint8Array,
): PasskeyRequest => ({
  ...{ id: `passkey of ${id}`, device: id, own, signedInAt, name: "Laptop" },
  sent: {
    ...{ device: id, recordedAt: unixSecondsFromMillis(signedInAt * 1000), request: "" },
    opener: { id: new Uint8Array(), credentialId, name: "Laptop", madeOn: 0 },
  },
});

/**
 * The API over a world. `pageSize` is how many items each page holds, so a
 * test can walk pages with few items.
 */
export function memoryApi(
  world: Partial<World> = {},
  options: {
    readonly pageSize?: number;
    readonly photos?: PhotoKit;
    readonly recordings?: RecordingKit;
    /**
     * The local storage of the opened stories, the remembered notification
     * id and the end of the feed; a new one in memory by default.
     */
    readonly storage?: KeyValue;
    /** What a phone keeps of the words not sent; nothing by default, as in a browser. */
    readonly kept?: AccountValue<Kept>;
    /** Where the device keeps the own stories; a new store in memory by default. */
    readonly archive?: SecretStore;
    readonly decodeImage?: AccountApi["decodeImage"];
    readonly saveFile?: AccountApi["saveFile"];
    readonly keyFile?: KeyFileApi;
  } = {},
) {
  const pageSize = options.pageSize ?? 20;
  const archive = options.archive ?? new MemorySecretStore();
  const opened = storedOpened(options.storage ?? memoryStorage());
  const seen = storedSeen(options.storage ?? memoryStorage());
  const feedSeen = storedFeedSeen(options.storage ?? memoryStorage());
  const nodes = storedNodes(options.storage ?? memoryStorage());
  const quality = storedQuality(options.storage ?? memoryStorage());
  const dismissed = storedDismissed(options.storage ?? memoryStorage());
  const knownPasskeys = storedKnown(options.storage ?? memoryStorage());
  const knownAddress = storedAddress(options.storage ?? memoryStorage());
  const passkeyWish = storedWish(options.storage ?? memoryStorage());
  const takeover = storedTakeover(options.storage ?? memoryStorage());
  const pushChoice = storedPushChoice(options.storage ?? memoryStorage());
  const payment = storedPayment(options.storage ?? memoryStorage());
  const state: World = {
    profiles: world.profiles ?? new Map(),
    cameBack: world.cameBack ?? new Map(),
    posts: world.posts ?? new Map(),
    following: world.following ?? [],
    followers: world.followers ?? [],
    blocked: world.blocked ?? [],
    blockedBy: world.blockedBy ?? new Map(),
    deleted: world.deleted ?? new Set(),
    publishers: world.publishers ?? new Map(),
    relay: world.relay ?? false,
    previews: world.previews ?? new Map(),
    images: world.images ?? new Map(),
    likes: world.likes ?? new Map(),
    storyLikes: world.storyLikes ?? new Map(),
    views: world.views ?? new Map(),
    comments: world.comments ?? new Map(),
    hiddenComments: world.hiddenComments ?? new Set(),
    pinnedComments: world.pinnedComments ?? new Set(),
    ownComments: world.ownComments ?? new Map(),
    commentsFrom: world.commentsFrom ?? new Map(),
    stories: world.stories ?? new Map(),
    time: world.time ?? 1_800_000_000,
    statements: world.statements ?? [],
    reviewStatements: world.reviewStatements ?? [],
    withheld: world.withheld ?? new Map(),
    withheldComments: world.withheldComments ?? new Map(),
    reports: world.reports ?? [],
    notifications: world.notifications ?? [],
    devices: world.devices ?? [],
    passkeys: world.passkeys ?? null,
    passkeyRequests: world.passkeyRequests ?? [],
    email: world.email ?? null,
    holdsRootKey: world.holdsRootKey ?? false,
    takeover: world.takeover ?? null,
    changedTerms: world.changedTerms ?? [],
    replacements: world.replacements ?? { kept: [], endedAt: null, recoveredAt: null },
    organisations: world.organisations ?? new Map(),
    sharedDrafts: world.sharedDrafts ?? new Map(),
    projects: world.projects ?? new Map(),
    collaborations: world.collaborations ?? { received: [], sent: [] },
    terms: world.terms ?? new Map(),
    parts: world.parts ?? new Map(),
    partnerships: world.partnerships ?? new Map(),
    drafts: world.drafts ?? new Map(),
    collections: world.collections ?? [],
    ownCollections: world.ownCollections ?? new Map(),
    keptOut: world.keptOut ?? new Set(),
  };
  /** The id of every comment the hub received, retries included, in order. */
  const sentComments: string[] = [];
  /** The `replaces` of each send, in order; `undefined` when none was given. */
  const sentReplaces: (string | undefined)[] = [];
  /** What each signed comment says, by its id. */
  const signedComments = new Map<string, { postId: string; text: string }>();
  /** The signal of each read of comments and of the post above them, in order. */
  const commentSignals: AbortSignal[] = [];
  /** What each signed story says, by its id. */
  const signedStories = new Map<string, StoryToSign>();
  /** Every run of `publishImageStory`, as the app asked for it, in order. */
  const imageStoryRuns: ImageStoryRun[] = [];
  /** The same of `publishVideoStory`. */
  const videoStoryRuns: VideoStoryRun[] = [];
  const imageStorySteps: (ImageStoryStep | undefined | Promise<ImageStoryStep | undefined>)[] = [];
  /** The signal of each read of stories, in order. */
  const storySignals: AbortSignal[] = [];
  /** The addresses of decoded images the app released, in order. */
  const released: string[] = [];
  /** Every request, as `METHOD /path`, in order. */
  const requests: string[] = [];
  /** The body of every complaint the hub received, retries included, in order. */
  const complaints: (ComplaintAbout & { explanation: string })[] = [];
  /** The post ids of every publication the hub received, retries included. */
  const publications: string[] = [];
  const queue: Partial<Record<Method, Queued[]>> = {};
  const publishSteps: (PublishStep | Promise<PublishStep>)[] = [];
  const abandonSteps: (AbandonStep | Promise<AbandonStep>)[] = [];
  const prepareAnswers: ReturnType<AccountApi["preparePost"]>[] = [];
  /** Every post the client core took, as it took it. */
  const prepared_: { blocks: PendingPost["blocks"]; language: string | null }[] = [];
  /** The bytes of every upload, retries included, in order. */
  const uploaded: { contentId: string; bytes: Uint8Array | Pick<Blob, "arrayBuffer"> }[] = [];
  /** The originals whose manifests an abandon deleted. */
  const released_: string[] = [];
  let readers: Readers = "everybody";
  let news: News = { when: "off" };
  let messagePushes = false;
  let quietHours: QuietHours = { when: "off" };
  let node: OwnNode | null = null;
  let signed = 0;
  let runs = 0;
  let abandons = 0;

  /** Post ids the account deleted: the hub never publishes them again. */
  const deletedPosts = new Set<string>();

  const queued = <T>(method: Method): Promise<Outcome<T>> | undefined => {
    const next = queue[method]?.shift();
    return next === undefined ? undefined : (Promise.resolve(next) as Promise<Outcome<T>>);
  };

  const sheet = passkeyQuestion(() => {});
  const keyListeners = new Set<() => void>();

  /** What a member of `organisation` reads of `likers`: how many, and not who. */
  const totalFor = (organisation: string, likers: readonly string[]) => {
    const { members = [] } = state.organisations.get(organisation) ?? {};
    const member = members.some(({ account }) => account === OWN);
    return member ? { total: likers.length, accounts: [], nextCursor: null } : null;
  };
  const page = <T>(items: readonly T[], cursor: string | null) => {
    const start = cursor === null ? 0 : Number(cursor);
    const end = start + pageSize;
    return {
      items: items.slice(start, end),
      nextCursor: end < items.length ? String(end) : null,
    };
  };

  const keep = (what: string, keptOut: boolean) =>
    keptOut ? state.keptOut.add(what) : state.keptOut.delete(what);

  const isHighlight = (post: Post) => post.kind === "text" && post.highlight === true;
  /** The posts of a list, which holds no highlight. */
  const listed = (account: string) =>
    (state.posts.get(account) ?? []).filter((post) => !isHighlight(post));

  /** The blocks of the account, or of the organisation `by`. */
  const blocksOf = (by?: string): BlocksApi => {
    const read = () => (by === undefined ? state.blocked : (state.blockedBy.get(by) ?? []));
    const acting = ofOrganisation(by);
    return {
      readBlock: async (account) => {
        requests.push(`GET /social/blocks/${account}${acting}`);
        const answer = queued<boolean>("readBlock");
        if (answer !== undefined) return answer;
        return { ok: true, value: !state.deleted.has(account) && read().includes(account) };
      },
      setBlock: async (account, on) => {
        requests.push(`${on ? "PUT" : "DELETE"} /social/blocks/${account}${acting}`);
        const answer = queued<null>("setBlock");
        if (answer !== undefined) return answer;
        if (on && state.deleted.has(account)) {
          return { ok: false, problem: { kind: "account_deleted" } };
        }
        const others = read().filter((other) => other !== account);
        const now = on ? [account, ...others] : others;
        if (by !== undefined) state.blockedBy.set(by, now);
        else {
          state.blocked = now;
          if (on) {
            state.following = state.following.filter((other) => other !== account);
            state.followers = state.followers.filter((other) => other !== account);
          }
        }
        return { ok: true, value: null };
      },
      readBlocks: async (cursor) => {
        requests.push(`GET /social/blocks${acting}`);
        const answer = queued<AccountsPage>("readBlocks");
        if (answer !== undefined) return answer;
        const live = read().filter((account) => !state.deleted.has(account));
        const { items, nextCursor } = page(live, cursor);
        return { ok: true, value: { accounts: items, nextCursor } };
      },
    };
  };

  /** The account that published the post, if the hub publishes it. */
  const authorOfPost = (postId: string) => {
    if (deletedPosts.has(postId)) return undefined;
    for (const [account, posts] of state.posts) {
      if (state.deleted.has(account)) continue;
      if (posts.some((post) => post.id === postId)) return account;
    }
    return undefined;
  };

  const feed = () =>
    state.following
      .flatMap(listed)
      .map(publicly)
      .sort((a, b) => publishedOf(b) - publishedOf(a));

  /** The id stands for the signed bytes: a text signed twice is two stories, as with a real signature. */
  const signStory = (story: StoryToSign): SignedStory => {
    const id = `story-${signedStories.size + 1}`;
    signedStories.set(id, story);
    return {
      envelope: new Uint8Array(),
      storyId: new Uint8Array(33),
      storyIdText: id,
      body: { story: id },
    };
  };
  /** As the hub publishes a signed story: once, also when it comes again. */
  /** On the page of `project`, or of its author. */
  const storeStory = (id: string, project: string | null) => {
    const story = signedStories.get(id);
    if (story === undefined) return;
    const page = project ?? story.account;
    const held = state.stories.get(page) ?? [];
    if (held.some((other) => other.id === id)) return;
    const at = state.time;
    state.stories.set(page, [
      ...held,
      { ...story, id, cameBackAt: null, publishedAt: at, expiresAt: at + 86400 },
    ]);
  };

  /** As the hub keeps a draft of a part: once, also when it comes again. */
  const storeDraft = ({ request, part }: PartOfTerms, id: string) => {
    const drafts = state.parts.get(request)?.parts[part]?.drafts;
    const times = { submitted_at: 1_800_000_000, answer_by: 1_800_259_200 };
    if (drafts?.some((held) => held.id === id) === false) drafts.unshift({ id, ...times });
  };
  /** A block of a photo as a post shows it, and nothing of another block. */
  const recordingPart = (
    block: Extract<PendingPost["blocks"][number], { kind: "video" | "sound" }>,
  ) => {
    const isSound = block.kind === "sound";
    const { contentId, durationMillis } = isSound ? block.sound : block.video;
    const altText = isSound ? block.sound.cover?.altText : block.video.altText;
    const film = videoOf(contentId, altText, durationMillis);
    const title = isSound ? block.sound.title : "";
    const sound = { ...film, medium: "sound", title, picture: null, ratio: 1 } as const;
    return { kind: "recording" as const, recording: isSound ? sound : film };
  };
  const partOf = (block: PendingPost["blocks"][number]) => {
    if (block.kind !== "image") return [];
    const { contentId, width, height, altText } = block.image;
    return [{ kind: "image" as const, image: photo(contentId, width / height, altText) }];
  };
  const submitted = ({ request, number, part }: PartOfTerms) =>
    `POST /collaborations/requests/${request}/drafts ${number}/${part}`;

  const into = (project: AskedProject | null) =>
    project === null ? "" : ` into ${project.id}${project.membersOnly ? " for members" : ""}`;

  /** The words the session signs into a story with media. */
  const laidOver = ({ words }: Pick<ImageStoryRun, "words">) => {
    const text = constructText(words.text);
    return text === "" ? null : { ...words, text };
  };

  /** A run of a story with media: it ends as the next step says. */
  const runStory = async (
    run: Omit<ImageStoryRun, "photo" | "altText" | "hasOther">,
    contentId: string,
    content: Story["content"],
  ): Promise<MediaStoryOutcome> => {
    const step = await imageStorySteps.shift();
    const { language, paidPartnership, mention, organisation, resumable: before } = run;
    const account = organisation ?? OWN;
    const held: MediaStoryResumable = {
      contentId,
      signer: "",
      uploads: { [contentId]: { step: "held" } },
      provider: null,
      manifest: null,
      story: null,
    };
    if (run.signal.aborted && step?.signed !== true) return { kind: "aborted", resumable: held };
    if (step !== undefined && !step.signed) return { ...step, resumable: held };
    // As the core: a story signed before goes out as it was signed.
    const story = before?.story ?? {
      signed: signStory({ account, content, language, paidPartnership, mentioned: mention }),
      createdAt: unixSecondsFromMillis(state.time * 1000),
    };
    if (run.signal.aborted) return { kind: "aborted", resumable: { ...held, story } };
    const id = story.signed.storyIdText;
    const { part, project } = run;
    requests.push(part === null ? `PUT /stories/${id}${into(project)}` : submitted(part));
    if (part !== null && step === undefined) {
      storeDraft(part, id);
      return { kind: "submitted", storyId: id, resumable: held };
    }
    if (step === undefined || step.stored === true) storeStory(id, project?.id ?? null);
    return step === undefined
      ? { kind: "published", storyId: id, publication: new Uint8Array() }
      : { ...step, resumable: { ...held, story } };
  };

  const imageOf = async (image: PostImage, signal: AbortSignal): Promise<ImageRead> => {
    const answer = state.images.get(image.original);
    if (typeof answer === "function") return answer(signal);
    if (answer !== undefined) return answer;
    const uri = `memory:${image.original}`;
    return {
      kind: "shown",
      image: {
        uri,
        width: image.hints?.width ?? 1,
        height: image.hints?.height ?? 1,
        bytes: image.size,
        read: async () => new ArrayBuffer(image.size),
        release: () => released.push(uri),
      },
      hintsFit: image.hints !== null,
    };
  };
  /** A post as the hub gives it to others: where else it shows and who reads it, only the author's own list says. */
  const publicly = (post: Post): Post => {
    if (post.kind !== "text" || post.places === undefined) return post;
    const { places, readers: _, ...rest } = post;
    return { ...rest, ...(places.project !== null && { project: places.project }) };
  };
  /** What everybody reads, newest first. */
  const everybodys = () =>
    [...state.posts.keys()]
      .flatMap(listed)
      .map(publicly)
      .filter((post) => post.kind === "text" && !state.deleted.has(post.author))
      .sort((a, b) => publishedOf(b) - publishedOf(a));
  const shared = memorySharedDrafts(state.sharedDrafts, { own: OWN, requests, queued });
  const api: AccountApi = {
    sharedDrafts: shared.api,
    organisations: memoryOrganisations(state.organisations, { own: OWN, requests, queued, page }),
    voice: NO_VOICE,
    projects: memoryProjects(state.projects, { own: OWN, requests, queued, page }),
    projectsOf: (organisation) =>
      memoryProjects(state.projects, {
        own: organisation,
        requests: {
          push: (request) => requests.push(`${request}${ofOrganisation(organisation)}`),
        },
        queued,
        page,
      }),
    collaborations: memoryCollaborations(state.collaborations, state, {
      own: OWN,
      requests,
      queued,
      page,
    }),
    money: {
      // A test queues what the hub answers, about the one or the other.
      receivingOf: () => api.money,
      splitOf: () => api.money,
      raisingOf: () => api.money,
      receivedBy: () => async () =>
        (await queued<Page<ReceivedPayment>>("receivedBy")) ?? { ok: true, value: page([], null) },
      readReceiving: async () =>
        (await queued<Receiving>("readReceiving")) ?? {
          ok: true,
          value: { state: "closed", countries: [], supporters: null },
        },
      readPayouts: async () =>
        (await queued<Payouts>("readPayouts")) ?? {
          ok: true,
          value: { next: null, enough: 2500, bank: null, payouts: [] },
        },
      startReceiving: async (country) => {
        requests.push(`POST /payments/onboarding ${country}`);
        return (await queued<string>("startReceiving")) ?? { ok: false, problem: OFF };
      },
      continueReceiving: async () => {
        requests.push("POST /payments/onboarding/link");
        return (await queued<string>("continueReceiving")) ?? { ok: false, problem: OFF };
      },
      readTerms: async (account) => {
        requests.push(`GET /payments/${account === null ? "platform" : `recipients/${account}`}`);
        return (await queued<Terms | null>("readTerms")) ?? { ok: true, value: null };
      },
      readProjectTerms: async (project) => {
        requests.push(`GET /payments/projects/${project}/terms`);
        return (await queued<ProjectTerms | null>("readProjectTerms")) ?? { ok: true, value: null };
      },
      readSplit: async () =>
        (await queued<ProjectSplit>("readSplit")) ?? { ok: false, problem: OFF },
      declareSplit: async (_, wish) => {
        requests.push(`PUT split ${JSON.stringify(wish)}`);
        return (await queued<ProjectSplit>("declareSplit")) ?? { ok: false, problem: OFF };
      },
      sayPurpose: async (_, purpose, replaces) => {
        requests.push(`PUT fund ${purpose} for ${replaces}`);
        return (await queued<FundRecord>("sayPurpose")) ?? { ok: false, problem: OFF };
      },
      addSpent: async (_, entry, { spent_on, amount, words }) => {
        requests.push(`PUT fund entry ${entry} ${spent_on} ${amount} ${words}`);
        return (await queued<FundRecord>("addSpent")) ?? { ok: false, problem: OFF };
      },
      takeSpentBack: async (_, entry) => {
        requests.push(`DELETE fund entry ${entry}`);
        return (await queued<FundRecord>("takeSpentBack")) ?? { ok: false, problem: OFF };
      },
      acceptShare: async (_, { share, of }) => {
        requests.push(`POST split ${share} of ${of}`);
        return (await queued<ProjectSplit>("acceptShare")) ?? { ok: false, problem: OFF };
      },
      pay: async ({ id, to, amount, visibility, terms, monthly, goal }) => {
        const rhythm = `${monthly ? "monthly" : "once"}${goal ? ` for ${goal}` : ""}`;
        const receiver =
          "project" in to ? `project ${to.project}` : "recipient" in to ? to.recipient : "platform";
        requests.push(
          `POST /payments/support ${id} ${receiver} ${amount} ${visibility} ${rhythm} ${terms}`,
        );
        payment.of(OWN).write(id);
        return (await queued<string>("pay")) ?? { ok: false, problem: OFF };
      },
      payPart: async (organisation, { request, version, index }) => {
        requests.push(
          `POST /payments/parts?organisation=${organisation} ${request} ${version} ${index ?? "month"}`,
        );
        return (await queued<string>("payPart")) ?? { ok: false, problem: OFF };
      },
      paidBy: () => async () =>
        (await queued<Page<PartPayment>>("paidBy")) ?? { ok: true, value: page([], null) },
      readPayment: async (id) => {
        requests.push(`GET /payments/support/${id}`);
        return (await queued<GivenPayment | null>("readPayment")) ?? { ok: true, value: null };
      },
      readGiven: async () =>
        (await queued<Page<GivenPayment>>("readGiven")) ?? { ok: true, value: page([], null) },
      readMonthly: async () =>
        (await queued<Page<MonthlySupport>>("readMonthly")) ?? { ok: true, value: page([], null) },
      stopMonthly: async (id) => {
        requests.push(`DELETE /payments/monthly/${id}`);
        return (await queued<MonthlySupport>("stopMonthly")) ?? { ok: false, problem: OFF };
      },
      readAgreed: async (id) => {
        requests.push(`GET /payments/monthly/${id}/terms`);
        return (await queued<LegalText>("readAgreed")) ?? { ok: false, problem: OFF };
      },
      agreeMonthly: async (id, terms) => {
        requests.push(`PUT /payments/monthly/${id}/terms ${terms}`);
        return (await queued<MonthlySupport>("agreeMonthly")) ?? { ok: false, problem: OFF };
      },
      readReceived: async () =>
        (await queued<Page<ReceivedPayment>>("readReceived")) ?? {
          ok: true,
          value: page([], null),
        },
      readYears: async () =>
        (await queued<readonly ReceivedYear[]>("readYears")) ?? { ok: true, value: [] },
      readRaising: async () =>
        (await queued<Raising>("readRaising")) ?? { ok: false, problem: OFF },
      raise: async (wish) => {
        requests.push(`PUT /payments/goal ${JSON.stringify(wish)}`);
        return (await queued<Raising>("raise")) ?? { ok: false, problem: OFF };
      },
      readRaised: async () =>
        (await queued<Raised | null>("readRaised")) ?? { ok: true, value: null },
      readSupporters: async () =>
        (await queued<Page<Supporter>>("readSupporters")) ?? { ok: true, value: page([], null) },
      showSupporters: async (account, shown) => {
        requests.push(`PUT /payments/supporters/${account} ${shown}`);
        return (await queued<unknown>("showSupporters")) ?? { ok: true, value: null };
      },
      leaveSupporters: async (account) => {
        requests.push(`DELETE /payments/supporters/${account}`);
        return (await queued<unknown>("leaveSupporters")) ?? { ok: true, value: null };
      },
      underWay: payment.of(OWN).read,
      versionOf: (text) => JSON.stringify(text),
    },
    account: OWN,
    openMessages: () => Promise.reject(new Error("no messenger")),
    holdsMessages: async () => false,
    newestBackup: async () => ({ ok: true, value: null }),
    restoreMessages: async () => ({ ok: true, value: [] }),
    withRootKey: noRootKey,
    heldKey: {
      isHere: () => state.holdsRootKey,
      subscribe: (listener) => {
        keyListeners.add(listener);
        return () => keyListeners.delete(listener);
      },
    },
    readProfile: async () =>
      (await queued<OwnProfile | null>("readProfile")) ?? { ok: true, value: null },
    saveProfile: async (input) => {
      requests.push(`PUT /profiles/me ${JSON.stringify(input)}`);
      return (
        (await queued<OwnProfile>("saveProfile")) ?? { ok: false, problem: { kind: "unexpected" } }
      );
    },
    readOwnNumbers: async () => ({
      ok: true,
      value: {
        follower_count: state.followers.length,
        following_count: state.following.length,
        following_limit: 5000,
      },
    }),
    readPublished: async () => ({ ok: true, value: { items: [], nextCursor: null } }),
    readPosts: async (cursor, organisation) => {
      requests.push(
        organisation === undefined
          ? `GET /posts/by-account/${OWN}`
          : `GET /posts/own${ofOrganisation(organisation)}`,
      );
      const answer = queued<{ posts: Post[]; nextCursor: string | null }>("readPosts");
      if (answer !== undefined) return answer;
      const { items, nextCursor } = page(listed(organisation ?? OWN), cursor);
      return { ok: true, value: { posts: items, nextCursor } };
    },
    readStatements: async (cursor, organisation) => {
      requests.push(`GET /moderation/statements${ofOrganisation(organisation)}`);
      const answer = queued<StatementsPage>("readStatements");
      if (answer !== undefined) return answer;
      // As the hub: one page of all, then split by what was removed.
      const { items, nextCursor } = page(state.statements, cursor);
      const of = (kind: string) => items.filter((statement) => statement.content.kind === kind);
      return {
        ok: true,
        value: {
          statements: of("post"),
          commentStatements: of("comment"),
          storyStatements: of("story"),
          profileStatements: of("profile"),
          organisationStatements: of("organisation"),
          projectStatements: of("project"),
          requestStatements: of("request"),
          reviewStatements:
            cursor === null && organisation === undefined ? state.reviewStatements : [],
          messageStatements: of("messages"),
          nextCursor,
        },
      };
    },
    readHeld: async (organisation) => {
      requests.push(`GET /moderation/held${ofOrganisation(organisation)}`);
      return queued<readonly HeldEntry[]>("readHeld") ?? { ok: true, value: [] };
    },
    readDisclosures: async (organisation) => {
      requests.push(`GET /moderation/disclosures${ofOrganisation(organisation)}`);
      return queued<readonly Disclosure[]>("readDisclosures") ?? { ok: true, value: [] };
    },
    readReports: async (cursor, organisation) => {
      requests.push(`GET /moderation/reports${ofOrganisation(organisation)}`);
      const answer = queued<ReportsPage>("readReports");
      if (answer !== undefined) return answer;
      // As the hub: one page of all, then split by what was reported.
      const { items, nextCursor } = page(state.reports, cursor);
      const of = (kind: string) => items.filter((report) => subjectOf(report).kind === kind);
      return {
        ok: true,
        value: {
          reports: of("post"),
          commentReports: of("comment"),
          storyReports: of("story"),
          profileReports: of("profile"),
          organisationReports: of("organisation"),
          projectReports: of("project"),
          requestReports: of("request"),
          messageReports: of("messages"),
          nextCursor,
        },
      };
    },
    readNotifications: async ({ cursor, newerThan }, organisation) => {
      const query = [
        ...(organisation === undefined ? [] : [`organisation=${organisation}`]),
        ...(newerThan === null ? [] : [`newer_than=${newerThan}`]),
      ].join("&");
      requests.push(`GET /notifications/mine${query && `?${query}`}`);
      const answer = queued<{ notifications: Notification[]; nextCursor: string | null }>(
        "readNotifications",
      );
      if (answer !== undefined) return answer;
      const newer = state.notifications.filter((n) => newerThan === null || n.id > newerThan);
      const { items, nextCursor } = page(newer, cursor);
      return { ok: true, value: { notifications: items, nextCursor } };
    },
    lodgeComplaint: async (about, explanation, organisation) => {
      requests.push(`POST /moderation/complaints${ofOrganisation(organisation)}`);
      complaints.push({ ...about, explanation });
      const answer = queued<ComplaintReceived>("lodgeComplaint");
      if (answer !== undefined) return answer;
      return { ok: true, value: { complaint_id: "c".repeat(32), received_at: state.time } };
    },
    reportPost: async (_, organisation) => {
      requests.push(`POST /moderation/reports${ofOrganisation(organisation)}`);
      return {
        ok: true,
        value: { report_id: "r".repeat(32), received_at: state.time, repeat: false },
      };
    },
    readWithheldPost: async (postId, organisation) => {
      requests.push(`GET /posts/withheld/${postId}${ofOrganisation(organisation)}`);
      const answer = queued<WithheldPost | null>("readWithheldPost");
      if (answer !== undefined) return answer;
      return { ok: true, value: state.withheld.get(postId) ?? null };
    },
    readWithheldComment: async (commentId) => {
      requests.push(`GET /comments/withheld/${commentId}`);
      const answer = queued<WithheldComment | null>("readWithheldComment");
      if (answer !== undefined) return answer;
      return { ok: true, value: state.withheldComments.get(commentId) ?? null };
    },
    readPostsOf: async (account, cursor) => {
      requests.push(`GET /posts/by-account/${account}`);
      const answer = queued<{ posts: Post[]; nextCursor: string | null }>("readPostsOf");
      if (answer !== undefined) return answer;
      const { items, nextCursor } = page(listed(account).map(publicly), cursor);
      return { ok: true, value: { posts: items, nextCursor } };
    },
    readCameBack: async (account) => {
      requests.push(`GET /directory/accounts/${account}/root-key`);
      return state.cameBack.get(account) ?? null;
    },
    readHighlights: async (account) => {
      requests.push(`GET /posts/highlights/${account}`);
      const answer = queued<readonly Post[]>("readHighlights");
      if (answer !== undefined) return answer;
      return {
        ok: true,
        value: (state.posts.get(account) ?? []).filter(isHighlight).map(publicly),
      };
    },
    readPagePosts: (page, cursor) => api.readPostsOf(page, cursor),
    readProjectPosts: async (project, cursor, membersOnly) => {
      requests.push(`GET /posts/by-project/${project}`);
      const { items, nextCursor } = page((state.posts.get(project) ?? []).map(publicly), cursor);
      const readers: "project" | null = membersOnly ? "project" : null;
      const posts = items.map((post) => (post.kind === "text" ? { ...post, readers } : post));
      return { ok: true, value: { posts, nextCursor } };
    },
    readPageFollowers: async (page) => {
      requests.push(`GET /social/pages/${page}`);
      return queued<number>("readPageFollowers") ?? { ok: true, value: state.followers.length };
    },
    readPost: async (postId, signal) => {
      commentSignals.push(signal);
      const post = [...state.posts.values()].flat().find((one) => one.id === postId);
      if (post === undefined) return { ok: false, problem: { kind: "post_gone" } };
      requests.push(`GET /posts/${postId}`);
      return { ok: true, value: publicly(post) };
    },
    readExplore: async (cursor) => {
      requests.push(`GET /posts/explore${cursor === null ? "" : `?cursor=${cursor}`}`);
      const answer = queued<{ posts: Post[]; nextCursor: string | null }>("readExplore");
      if (answer !== undefined) return answer;
      const { items, nextCursor } = page(everybodys(), cursor);
      return { ok: true, value: { posts: items, nextCursor } };
    },
    readTopic: async (topic, cursor) => {
      requests.push(`GET /posts/by-topic/${topic}${cursor === null ? "" : `?cursor=${cursor}`}`);
      const answer = queued<{ posts: Post[]; nextCursor: string | null }>("readTopic");
      if (answer !== undefined) return answer;
      const about = everybodys().filter((post) => post.kind === "text" && post.topic === topic);
      const { items, nextCursor } = page(about, cursor);
      return { ok: true, value: { posts: items, nextCursor } };
    },
    readAreas: async () => {
      requests.push("GET /posts/areas");
      const answer = queued<Areas>("readAreas");
      return answer ?? { ok: true, value: AREAS };
    },
    readArea: async (area, cursor) => {
      requests.push(`GET /posts/by-area/${area}${cursor === null ? "" : `?cursor=${cursor}`}`);
      const inside = (id: string | null | undefined): boolean =>
        id != null && (id === area || inside(AREAS.areas.find((one) => one.id === id)?.within));
      const about = everybodys().filter((post) => post.kind === "text" && inside(post.area?.id));
      const { items, nextCursor } = page(about, cursor);
      return { ok: true, value: { posts: items, nextCursor } };
    },
    readCollections: async () => {
      requests.push("GET /posts/collections");
      const answer = queued<readonly Collection[]>("readCollections");
      return answer ?? { ok: true, value: state.collections.map(({ posts: _, ...head }) => head) };
    },
    readCollection: async (id) => {
      requests.push(`GET /posts/collections/${id}`);
      const found = state.collections.find((collection) => collection.id === id);
      if (found === undefined) return { ok: false, problem: { kind: "collection_gone" } };
      const { posts: ids, ...meta } = found;
      const posts = ids.flatMap((id) => everybodys().filter((post) => post.id === id));
      return { ok: true, value: { posts, nextCursor: null, meta } };
    },
    readFeed: async (cursor) => {
      requests.push(`GET /posts/feed${cursor === null ? "" : `?cursor=${cursor}`}`);
      const answer = queued<{ posts: Post[]; nextCursor: string | null }>("readFeed");
      if (answer !== undefined) return answer;
      const { items, nextCursor } = page(feed(), cursor);
      return { ok: true, value: { posts: items, nextCursor } };
    },
    searchProfiles: async (query, sort, cursor) => {
      requests.push(
        `GET /profiles/search?q=${query}&sort=${sort}${cursor !== null ? `&cursor=${cursor}` : ""}`,
      );
      const answer = queued<SearchPage>("searchProfiles");
      if (answer !== undefined) return answer;
      const q = query.toLowerCase();
      const matches = [...state.profiles.values()]
        .filter((p) => !state.deleted.has(p.account))
        .filter(
          (p) =>
            p.handle.startsWith(q) ||
            q
              .split(/\s+/)
              .filter(Boolean)
              .every((word) =>
                p.display_name
                  .toLowerCase()
                  .split(/\s+/)
                  .some((w) => w.startsWith(word)),
              ),
        );
      if (sort === "handle") {
        matches.sort((a, b) => (a.handle < b.handle ? -1 : a.handle > b.handle ? 1 : 0));
      } else {
        matches.sort((a, b) => b.created_at - a.created_at);
      }
      const { items, nextCursor } = page(matches, cursor);
      return { ok: true, value: { profiles: items, nextCursor } };
    },
    searchPosts: async (query, order, cursor) => {
      requests.push(
        `GET /posts/search?q=${query}&sort=${order}${cursor === null ? "" : `&cursor=${cursor}`}`,
      );
      const answer = queued<{ posts: Post[]; nextCursor: string | null }>("searchPosts");
      if (answer !== undefined) return answer;
      const words = query.toLowerCase().split(/\s+/);
      const oldest = [...state.posts.values()]
        .flat()
        .filter((post) => {
          if (post.kind !== "text") return false;
          const text = post.parts.map((part) => (part.kind === "text" ? part.text : "")).join(" ");
          const held = text.toLowerCase().split(/\s+/);
          return words.every((word) => held.some((one) => one.startsWith(word)));
        })
        .map(publicly)
        .sort((a, b) => publishedOf(a) - publishedOf(b));
      const { items, nextCursor } = page(order === "oldest" ? oldest : oldest.reverse(), cursor);
      return { ok: true, value: { posts: items, nextCursor } };
    },
    readProfileByHandle: async (handle) => {
      requests.push(`GET /profiles/${handle}`);
      const answer = queued<PublicProfile | null>("readProfileByHandle");
      if (answer !== undefined) return answer;
      const found = [...state.profiles.values()].find((profile) => profile.handle === handle);
      return { ok: true, value: found ?? null };
    },
    readProfileOf: async (account) => {
      requests.push(`GET /profiles/by-account/${account}`);
      const answer = queued<PublicProfile | null>("readProfileOf");
      if (answer !== undefined) return answer;
      return { ok: true, value: state.profiles.get(account) ?? null };
    },
    // As one read for each, so that a test can queue and count them by account.
    readProfilesOf: (accounts) => readEach(accounts, api.readProfileOf),
    unsigned: {
      account: null,
      readProfileOf: async (account) => {
        requests.push(`unsigned GET /profiles/by-account/${account}`);
        return { ok: true, value: state.profiles.get(account) ?? null };
      },
      readProfilesOf: (accounts) => readEach(accounts, api.unsigned.readProfileOf),
    },
    readDeleted: async (account) => {
      requests.push(`GET /identity/accounts/${account}/deletion`);
      return { ok: true, value: state.deleted.has(account) };
    },
    readFollow: async (account) => {
      requests.push(`GET /social/following/${account}`);
      const answer = queued<boolean>("readFollow");
      if (answer !== undefined) return answer;
      return { ok: true, value: state.following.includes(account) };
    },
    setFollow: async (account, on) => {
      requests.push(`${on ? "PUT" : "DELETE"} /social/following/${account}`);
      const answer = queued<null>("setFollow");
      if (answer !== undefined) return answer;
      if (on && state.deleted.has(account)) {
        return { ok: false, problem: { kind: "account_deleted" } };
      }
      if (on && state.blocked.includes(account)) {
        return { ok: false, problem: { kind: "refused" } };
      }
      state.following = state.following.filter((other) => other !== account);
      if (on) state.following.unshift(account);
      return { ok: true, value: null };
    },
    ...blocksOf(),
    blocksOf,
    readPeople: async (list, cursor) => {
      requests.push(`GET /social/${list}`);
      const answer = queued<AccountsPage>("readPeople");
      if (answer !== undefined) return answer;
      const { items, nextCursor } = page(
        list === "followers" ? state.followers : state.following,
        cursor,
      );
      const pages = new Map<string, PageKind>();
      for (const id of items) {
        if (state.organisations.has(id)) pages.set(id, "organisation");
        else if (state.projects.has(id)) pages.set(id, "project");
      }
      return { ok: true, value: { accounts: items, pages, nextCursor } };
    },
    removeFollower: async (account) => {
      requests.push(`DELETE /social/followers/${account}`);
      const answer = queued<null>("removeFollower");
      if (answer !== undefined) return answer;
      state.followers = state.followers.filter((other) => other !== account);
      return { ok: true, value: null };
    },
    readLikes: async (postIds) => {
      requests.push(`GET /social/post-likes?post_ids=${postIds.join(",")}`);
      const answer = queued<ReadonlyMap<string, boolean>>("readLikes");
      if (answer !== undefined) return answer;
      return {
        ok: true,
        value: new Map(
          postIds.map((id) => [
            id,
            authorOfPost(id) !== undefined && (state.likes.get(id) ?? []).includes(OWN),
          ]),
        ),
      };
    },
    setLike: async (postId, on) => {
      requests.push(`${on ? "PUT" : "DELETE"} /social/post-likes/${postId}`);
      const answer = queued<null>("setLike");
      if (answer !== undefined) return answer;
      const others = (state.likes.get(postId) ?? []).filter((account) => account !== OWN);
      if (!on) {
        state.likes.set(postId, others);
        return { ok: true, value: null };
      }
      if (authorOfPost(postId) === undefined) return refused({ kind: "post_gone" });
      // A like given again keeps its place, as the hub's does.
      const before = state.likes.get(postId) ?? [];
      if (!before.includes(OWN)) state.likes.set(postId, [OWN, ...others]);
      return { ok: true, value: null };
    },
    reportSeen: async (kind, ids) => {
      requests.push(`POST /${kind}/views ${ids.join(",")}`);
      return queued<null>("reportSeen") ?? { ok: true, value: null };
    },
    readOwnViews: async (kind, id, organisation) => {
      if (!isPostId(id)) return { ok: true, value: null };
      requests.push(
        `GET /${kind}/views?ids=${id}${organisation === undefined ? "" : `&organisation=${organisation}`}`,
      );
      const answer = queued<number | null>("readOwnViews");
      if (answer !== undefined) return answer;
      const author = organisation ?? OWN;
      const { role = null } =
        state.organisations.get(author)?.members.find(({ account }) => account === OWN) ?? {};
      const own =
        (organisation === undefined || edits(role)) &&
        (kind === "posts"
          ? authorOfPost(id) === author
          : (state.stories.get(author) ?? []).some((story) => story.id === id));
      return { ok: true, value: own ? (state.views.get(id) ?? 0) : null };
    },
    readLikers: async (postId, cursor, organisation) => {
      // As the session's API: an id of another form is no post, unasked.
      if (!isPostId(postId)) return { ok: true, value: null };
      requests.push(`GET /social/post-likes/${postId}/likers${ofOrganisation(organisation)}`);
      const answer = queued<{ total: number; accounts: string[]; nextCursor: string | null }>(
        "readLikers",
      );
      if (answer !== undefined) return answer;
      if (authorOfPost(postId) !== (organisation ?? OWN)) return { ok: true, value: null };
      const all = state.likes.get(postId) ?? [];
      if (organisation !== undefined) {
        return { ok: true, value: totalFor(organisation, all) };
      }
      const { items, nextCursor } = page(
        all.filter((account) => !state.deleted.has(account)),
        cursor,
      );
      return { ok: true, value: { total: all.length, accounts: items, nextCursor } };
    },
    readLikedStories: async (cursor) => {
      requests.push("GET /social/story-likes");
      const answer = queued<{ ids: string[]; nextCursor: string | null }>("readLikedStories");
      if (answer !== undefined) return answer;
      const liked = [...state.storyLikes].filter(([, accounts]) => accounts.includes(OWN));
      const { items, nextCursor } = page(liked.map(([id]) => id).sort(), cursor);
      return { ok: true, value: { ids: items, nextCursor } };
    },
    setStoryLike: async (storyId, on) => {
      requests.push(`${on ? "PUT" : "DELETE"} /social/story-likes/${storyId}`);
      const answer = queued<null>("setStoryLike");
      if (answer !== undefined) return answer;
      const others = (state.storyLikes.get(storyId) ?? []).filter((account) => account !== OWN);
      state.storyLikes.set(storyId, on ? [OWN, ...others] : others);
      return { ok: true, value: null };
    },
    readStoryLikers: async (storyId, cursor, organisation) => {
      requests.push(`GET /social/story-likes/${storyId}/likers${ofOrganisation(organisation)}`);
      const answer = queued<LikersPage | null>("readStoryLikers");
      if (answer !== undefined) return answer;
      const by = state.stories.get(organisation ?? OWN) ?? [];
      if (!by.some(({ id }) => id === storyId)) return { ok: true, value: null };
      const all = state.storyLikes.get(storyId) ?? [];
      if (organisation !== undefined) return { ok: true, value: totalFor(organisation, all) };
      const { items, nextCursor } = page(all, cursor);
      return { ok: true, value: { total: all.length, accounts: items, nextCursor } };
    },
    readStories: async (account, signal) => {
      requests.push(`GET /stories/by-account/${account}`);
      storySignals.push(signal);
      const answer = queued<AccountStories>("readStories");
      if (answer !== undefined) return answer;
      // The client core leaves out a story that ended by the viewer's clock.
      const stories = (state.stories.get(account) ?? []).filter(
        (story) => state.time < storyStopsAt(story),
      );
      return { ok: true, value: { stories, failed: false, unsupported: [] } };
    },
    readProjectStories: async (project, member) => {
      requests.push(`GET /stories/${member ? "by-project" : "by-account"}/${project}`);
      const answer = queued<AccountStories>("readProjectStories");
      if (answer !== undefined) return answer;
      const stories = state.stories.get(project) ?? [];
      return { ok: true, value: { stories, failed: false, unsupported: [] } };
    },
    takeStoryOff: async (story, project, organisation) => {
      const acting = ofOrganisation(organisation ?? undefined);
      requests.push(`DELETE /stories/${story}/pages/${project}${acting}`);
      return queued<null>("takeStoryOff") ?? { ok: true, value: null };
    },
    readStoryRow: async () => {
      requests.push("GET /stories/following");
      const answer = queued<readonly StoryRowAccount[]>("readStoryRow");
      if (answer !== undefined) return answer;
      // Followed accounts with a live story, by their newest story.
      const row = state.following.flatMap((account) => {
        const live = (state.stories.get(account) ?? []).filter(
          (story) => state.time < storyStopsAt(story),
        );
        const newest = live.reduce<Story | undefined>(
          (last, story) =>
            last === undefined || story.publishedAt > last.publishedAt ? story : last,
          undefined,
        );
        return newest === undefined ? [] : [{ account, newest }];
      });
      row.sort((a, b) => b.newest.publishedAt - a.newest.publishedAt);
      return {
        ok: true,
        value: row.map(({ account, newest }) => ({ account, newestStoryId: newest.id })),
      };
    },
    storyTime: () => state.time,
    signStory: async (text, language, paidPartnership, organisation, mentioned) => ({
      ok: true,
      value: signStory({
        account: organisation ?? OWN,
        content: { kind: "text", text: constructText(text) },
        language,
        paidPartnership,
        mentioned,
      }),
    }),
    publishStory: async (signed, _, __, part = null, partnership = null, project = null) => {
      const id = signed.storyIdText;
      const counts = partnership === null ? "" : ` for ${partnership}`;
      const sent = `PUT /stories/${id}${counts}${into(project)}`;
      requests.push(part === null ? sent : submitted(part));
      // A queued refusal comes before the hub holds the story.
      const answer = await queued<null>("publishStory");
      if (answer?.ok === false) return answer;
      if (part === null) storeStory(id, project?.id ?? null);
      else storeDraft(part, id);
      return { ok: true, value: null };
    },
    publishImageStory: (run) => {
      imageStoryRuns.push(run);
      const { contentId, width, height } = run.photo;
      const image = photo(contentId, width / height, constructText(run.altText));
      return runStory(run, contentId, { kind: "image", image, words: laidOver(run) });
    },
    publishVideoStory: (run) => {
      videoStoryRuns.push(run);
      const { contentId, words, durationMillis } = run.recording;
      const recording = videoOf(contentId, constructText(words), durationMillis);
      const signed = { manifest: `of-${contentId}`, durationMillis, width: 1080, height: 1920 };
      return runStory(run, contentId, { kind: "video", recording, words: laidOver(run), signed });
    },
    readVideoSize: async (manifest, original) => {
      requests.push(`GET /media/manifests/${manifest}`);
      return queued<number>("readVideoSize") ?? { ok: true, value: original.length };
    },
    readPublisher: async (what, id, organisation) => {
      const path = what === "post" ? "posts" : "stories";
      requests.push(`GET /${path}/${id}/publisher${ofOrganisation(organisation)}`);
      const by = state.publishers.get(id);
      return { ok: true, value: by === undefined ? null : { account: by } };
    },
    deleteStory: async (storyId, organisation) => {
      requests.push(`DELETE /stories/${storyId}${ofOrganisation(organisation)}`);
      const answer = queued<null>("deleteStory");
      if (answer !== undefined) return answer;
      for (const [account, stories] of state.stories) {
        state.stories.set(
          account,
          stories.filter((story) => story.id !== storyId),
        );
      }
      return { ok: true, value: null };
    },
    endStoryMention: async (storyId) => {
      requests.push(`DELETE /stories/${storyId}/mention`);
      const answer = queued<null>("endStoryMention");
      if (answer !== undefined) return answer;
      for (const [account, stories] of state.stories) {
        const without = (story: Story) =>
          story.id === storyId && story.mentioned === OWN ? { ...story, mentioned: null } : story;
        state.stories.set(account, stories.map(without));
      }
      return { ok: true, value: null };
    },
    readComments: async (postId, cursor, signal, asMember = false) => {
      if (!isPostId(postId)) return { ok: true, value: null };
      requests.push(`GET /comments/by-post/${postId}${asMember ? "/in-project" : ""}`);
      commentSignals.push(signal);
      const answer = queued<CommentsPage | null>("readComments");
      if (answer !== undefined) return answer;
      if (authorOfPost(postId) === undefined) return { ok: true, value: null };
      const shown = (state.comments.get(postId) ?? []).filter(
        ({ id, membersOnly = false }) =>
          !state.hiddenComments.has(id) && (asMember || !membersOnly),
      );
      const { items, nextCursor } = page(shown, cursor);
      const commentsFrom = state.commentsFrom.get(postId);
      const pinned = shown.find(({ id }) => cursor === null && state.pinnedComments.has(id));
      return {
        ok: true,
        value: {
          comments: items,
          failed: false,
          nextCursor,
          ...(pinned !== undefined && { pinned }),
          ...(commentsFrom !== undefined && { commentsFrom }),
        },
      };
    },
    readHiddenComments: async (postId, cursor, _signal, organisation) => {
      requests.push(`GET /comments/by-post/${postId}/hidden${ofOrganisation(organisation)}`);
      const answer = queued<CommentsPage | null>("readHiddenComments");
      if (answer !== undefined) return answer;
      if (authorOfPost(postId) !== (organisation ?? OWN)) return { ok: true, value: null };
      const hidden = (state.comments.get(postId) ?? []).filter((comment) =>
        state.hiddenComments.has(comment.id),
      );
      const { items, nextCursor } = page(hidden, cursor);
      return { ok: true, value: { comments: items, failed: false, nextCursor } };
    },
    setCommentHidden: async (commentId, hidden, organisation) => {
      const path = `/comments/${commentId}/hidden${ofOrganisation(organisation)}`;
      requests.push(`${hidden ? "PUT" : "DELETE"} ${path}`);
      const answer = queued<"done" | "gone">("setCommentHidden");
      if (answer !== undefined) return answer;
      if (hidden) state.hiddenComments.add(commentId);
      else state.hiddenComments.delete(commentId);
      return { ok: true, value: "done" };
    },
    setCommentPinned: async (commentId, pinned, organisation) => {
      const path = `/comments/${commentId}/pinned${ofOrganisation(organisation)}`;
      requests.push(`${pinned ? "PUT" : "DELETE"} ${path}`);
      const answer = queued<"done" | "gone">("setCommentPinned");
      if (answer !== undefined) return answer;
      for (const comments of state.comments.values()) {
        if (!comments.some(({ id }) => id === commentId)) continue;
        for (const { id } of comments) state.pinnedComments.delete(id);
        if (pinned) state.pinnedComments.add(commentId);
      }
      return { ok: true, value: "done" };
    },
    setCommentsFrom: async (postId, from, organisation) => {
      const query = [
        ...(organisation === undefined ? [] : [`organisation=${organisation}`]),
        ...(from === "followers" ? ["except=followers"] : []),
      ].join("&");
      const method = from === "everyone" ? "DELETE" : "PUT";
      requests.push(`${method} /comments/by-post/${postId}/closed${query && `?${query}`}`);
      const answer = queued<"done" | "gone">("setCommentsFrom");
      if (answer !== undefined) return answer;
      if (authorOfPost(postId) !== (organisation ?? OWN)) return { ok: true, value: "gone" };
      if (from === "everyone") state.commentsFrom.delete(postId);
      else state.commentsFrom.set(postId, from);
      return { ok: true, value: "done" };
    },
    signComment: (postId, text) => {
      // The id stands for the signed bytes: the same text signed twice is
      // two comments, as with a real signature's creation time.
      const id = `comment-${signedComments.size + 1}`;
      signedComments.set(id, { postId, text: constructText(text) });
      return {
        ok: true,
        comment: {
          envelope: new Uint8Array(),
          commentId: new Uint8Array(33),
          commentIdText: id,
          body: { comment: id },
        },
      };
    },
    sendComment: async (signed, replaces) => {
      const id = signed.commentIdText;
      const { postId, text } = signedComments.get(id) ?? { postId: "", text: "" };
      requests.push(`PUT /comments/${id}`);
      sentComments.push(id);
      sentReplaces.push(replaces);
      // A queued refusal comes before the hub holds the comment.
      const answer = await queued<"waiting">("sendComment");
      if (answer?.ok === false) return answer;
      if (authorOfPost(postId) === undefined) return refused({ kind: "post_gone" });
      // As the hub: a comment it already holds is answered before closed.
      const own = state.ownComments.get(postId) ?? [];
      if (own.some((comment) => comment.id === id)) {
        return answer ?? { ok: true, value: "waiting" };
      }
      const from = state.commentsFrom.get(postId);
      if (from === "nobody") return refused({ kind: "comments_closed" });
      if (from === "followers" && authorOfPost(postId) !== OWN) {
        return refused({ kind: "followers_only" });
      }
      if (replaces !== undefined) {
        const found = own.find((c) => c.id === replaces);
        if (found === undefined) return refused({ kind: "not_replaceable" });
        if (found.state !== "rephrase" && found.state !== "unreviewable") {
          return refused({ kind: "not_replaceable" });
        }
        state.ownComments.set(
          postId,
          own.filter((c) => c.id !== replaces),
        );
      }
      const after = state.ownComments.get(postId) ?? [];
      state.ownComments.set(postId, [
        { id, text, state: "waiting", reason: null, appeal: null },
        ...after,
      ]);
      return answer ?? { ok: true, value: "waiting" };
    },
    deleteComment: async (commentId) => {
      requests.push(`DELETE /comments/${commentId}`);
      const answer = queued<null>("deleteComment");
      if (answer !== undefined) return answer;
      for (const [postId, own] of state.ownComments) {
        state.ownComments.set(
          postId,
          own.filter((comment) => comment.id !== commentId),
        );
      }
      for (const [postId, published] of state.comments) {
        state.comments.set(
          postId,
          published.filter((comment) => comment.id !== commentId),
        );
      }
      return { ok: true, value: null };
    },
    appealComment: async (commentId) => {
      requests.push(`POST /moderation/appeals`);
      const answer = queued<AppealReceived>("appealComment");
      if (answer !== undefined) return answer;
      for (const [postId, own] of state.ownComments) {
        state.ownComments.set(
          postId,
          own.map((c) => (c.id === commentId ? { ...c, appeal: "open" } : c)),
        );
      }
      return { ok: true, value: APPEAL_RECEIVED };
    },
    readOwnComments: async (postId) => {
      requests.push("GET /comments/mine");
      const answer = queued<OwnComments>("readOwnComments");
      if (answer !== undefined) return answer;
      return {
        ok: true,
        value: {
          comments: [
            ...(postId === null
              ? [...state.ownComments.values()].flat()
              : (state.ownComments.get(postId) ?? [])),
          ],
          failed: false,
        },
      };
    },
    readPublishedComment: async (commentId) => {
      requests.push(`GET /comments/${commentId}`);
      const answer = queued<Pick<OwnComment, "id" | "text"> | null>("readPublishedComment");
      if (answer !== undefined) return answer;
      const all = [...state.comments.values()].flat();
      const found = all.find(({ id }) => id === commentId && !state.hiddenComments.has(id));
      return { ok: true, value: found ? { id: found.id, text: found.text } : null };
    },
    preparePost: (post, from) => {
      if (from !== null && (from.abandoned || from.post !== null)) {
        return {
          ok: false,
          fault: { code: from.abandoned ? "abandoned" : "post_signed", block: null },
        };
      }
      const prepared = prepareAnswers.shift();
      if (prepared !== undefined) return prepared;
      const blocks: PendingPost["blocks"][number][] = post.photos.map((photo) => ({
        kind: "image",
        image: {
          contentId: photo.contentId,
          size: photo.size,
          mediaType: photo.mediaType,
          width: photo.width,
          height: photo.height,
          aspectRatio: photo.aspect,
          altText: constructText(photo.altText),
        },
      }));
      if (post.recording?.poster) {
        const { contentId, size, durationMillis, words, poster } = post.recording;
        const picture = { poster: poster.contentId, posterSize: poster.size };
        const { width, height } = poster;
        const file = { contentId, size, durationMillis, width, height, ...picture };
        blocks.push({ kind: "video", video: { ...file, altText: constructText(words) } });
      }
      if (post.recording?.poster === null) {
        const { contentId, size, durationMillis, words, cover } = post.recording;
        const file = { contentId, size, durationMillis, title: constructText(words) };
        blocks.push({ kind: "sound", sound: { ...file, ...(cover && { cover }) } });
      }
      const text = constructText(post.text);
      if (text !== "") blocks.push({ kind: "text", text });
      if (blocks.length === 0) return { ok: false, fault: { code: "empty", block: null } };
      prepared_.push({ blocks, language: post.language });
      const pending: PendingPost = {
        format: 1,
        revision: from === null ? 0 : from.revision + 1,
        abandoned: false,
        blocks,
        language: post.language,
        paidPartnership: post.paidPartnership,
        pages: pagesOf(post.places),
        comments: post.commentsFrom === "everyone" ? null : post.commentsFrom,
        topic: post.topic,
        highlight: post.highlight ?? false,
        organisation: post.organisation,
        part: post.part ?? null,
        shared: post.shared ?? null,
        partnership: post.partnership ?? null,
        provider: null,
        uploads: Object.fromEntries(
          blocks.flatMap(filesOf).map(({ contentId: id }) => {
            const begun = from?.uploads[id] ?? { step: "needs_grant", altered: 0 };
            return [id, post.heldAt ? { step: "held" } : begun];
          }),
        ),
        manifest: null,
        post: null,
        retired: [],
      };
      return { ok: true, pending };
    },
    publishPost: async (run) => {
      runs += 1;
      let pending = run.pending;
      const next = async (change: Partial<PendingPost>): Promise<boolean> => {
        const value = { ...pending, ...change, revision: pending.revision + 1 };
        if (!(await run.save(value))) return false;
        pending = value;
        return true;
      };
      if (pending.abandoned) return { kind: "abandoned", pending };
      if (!(await next({}))) return { kind: "superseded" };
      const step = await publishSteps.shift();
      if (step?.kind === "abandoned") {
        await next({ abandoned: true });
        return { kind: "abandoned" };
      }
      const aborted = (): PublishResult => ({ kind: "aborted", pending });
      const refusal = (code: Refusal["code"], objects: readonly string[], block: number | null) =>
        ({ kind: "refused", pending, refusal: { code, objects, block } }) as const;
      const hang = async (): Promise<PublishResult> => {
        const signal = run.signal;
        await new Promise<void>((settle) => {
          if (signal === undefined) return;
          if (signal.aborted) settle();
          signal.addEventListener("abort", () => settle(), { once: true });
        });
        return aborted();
      };
      if (step?.kind === "hang" && step.at === undefined) return hang();
      if (run.signal?.aborted) return aborted();
      if (step?.kind === "refused" && step.at === "upload") {
        return refusal(step.code, step.objects ?? [], step.block ?? null);
      }
      // Uploads: every original the provider does not hold yet. Progress
      // comes as the client core reports it: once at the start if one is
      // missing, then before and after each upload, counting the originals
      // the provider holds.
      const images = pending.blocks.flatMap(filesOf);
      const progress = (stage: "uploading" | "registering" | "publishing") => {
        const held = images.filter((image) => pending.uploads[image.contentId]?.step === "held");
        run.onProgress?.({
          stage,
          held: held.length,
          total: images.length,
          heldBytes: held.reduce((sum, image) => sum + image.size, 0),
          totalBytes: images.reduce((sum, image) => sum + image.size, 0),
        });
      };
      const isHeld = ({ contentId }: { contentId: string }) =>
        pending.uploads[contentId]?.step === "held";
      if (!images.every(isHeld)) progress("uploading");
      for (const image of images) {
        if (pending.uploads[image.contentId]?.step !== "held") {
          progress("uploading");
          requests.push(`POST /v1/uploads ${image.contentId}`);
          const bytes = await run.bytes(image.contentId);
          uploaded.push({ contentId: image.contentId, bytes });
          if (step?.kind === "hang" && step.at === "upload") return hang();
          if (run.signal?.aborted) return aborted();
          const uploads = { ...pending.uploads, [image.contentId]: { step: "held" as const } };
          if (!(await next({ uploads }))) return { kind: "superseded" };
          progress("uploading");
        }
      }
      if (step?.kind === "hang" && step.at === "uploaded") return hang();
      if (images.length > 0) progress("registering");
      if (step?.kind === "refused" && step.at === "registration") {
        const named = step.objects ?? [];
        // As the core: without another file the same one is tried again.
        return step.code !== "scan_failed" || named.some((id) => run.hasOther?.(id))
          ? refusal(step.code, named, null)
          : { kind: "retry", pending, reason: "unavailable", after: null };
      }
      // A stop before anything is signed: the uploads stay held.
      if (step?.kind === "retry" && pending.post === null) {
        return { kind: "retry", pending, reason: step.reason, after: step.after };
      }
      const { shared: draft, organisation: by } = pending;
      if (draft?.saves && by !== null) {
        progress("publishing");
        requests.push(
          `PUT /organisations/${by}/drafts/${draft.id} replaces ${draft.version} list ${draft.list}`,
        );
        if (step?.kind === "refused") return refusal(step.code, [], null);
        const parts = pending.blocks.flatMap((block): PostPart[] => {
          if (block.kind === "text") return [{ kind: "text", text: block.text }];
          return block.kind === "image" ? partOf(block) : [recordingPart(block)];
        });
        const saved = shared.save(by, draft, pending, parts);
        if (typeof saved === "string") return refusal(saved, [], null);
        if (step?.kind === "stored_then_lost")
          return { kind: "retry", pending, reason: "network", after: null };
        return { kind: "saved", pending, ...saved };
      }
      if (pending.post === null) {
        signed += 1;
        const id = `post-${signed}`;
        if (!(await next({ post: { envelope: id, id, sentAt: null } })))
          return { kind: "superseded" };
      }
      const post = pending.post;
      if (post === null) return aborted();
      progress("publishing");
      const pages = pending.pages === null ? "" : ` ${JSON.stringify(pending.pages)}`;
      const author = pending.organisation ?? OWN;
      const { part } = pending;
      if (part !== null) {
        requests.push(submitted(part));
        if (step?.kind === "refused") {
          if (!(await next({ post: null }))) return { kind: "superseded" };
          return refusal(step.code, step.objects ?? [], step.block ?? null);
        }
        storeDraft(part, post.id);
        if (step?.kind === "stored_then_lost")
          return { kind: "retry", pending, reason: "network", after: null };
        return { kind: "submitted", pending, postId: post.id };
      }
      requests.push(`PUT /posts/${post.id}${pages}${author === OWN ? "" : ` by ${author}`}`);
      publications.push(post.id);
      if (step?.kind === "retry") {
        return { kind: "retry", pending, reason: step.reason, after: step.after };
      }
      if (step?.kind === "refused") {
        // A refusal of the post proves the hub holds none, unless the step
        // says the post stays signed, as after a lost answer.
        if (step.signed !== true && !(await next({ post: null }))) return { kind: "superseded" };
        return refusal(step.code, step.objects ?? [], step.block ?? null);
      }
      const own = state.posts.get(author) ?? [];
      const isNew = !own.some((existing) => existing.id === post.id);
      const taken = isNew && draft && by !== null ? shared.refusal(by, draft) : null;
      if (taken !== null) {
        if (!(await next({ post: null }))) return { kind: "superseded" };
        return refusal(taken, [], null);
      }
      if (draft && by !== null) shared.end(by, draft.id);
      // As the hub: a deleted id is never published again, and the same
      // signed post sent again is answered with the first record.
      if (deletedPosts.has(post.id)) return refusal("post_deleted", [], null);
      if (isNew) {
        const newest = Math.max(1_800_000_000, ...own.map(publishedOf)) + 60;
        const parts = pending.blocks.flatMap((block): Parameters<typeof imagePost>[2] => {
          if (block.kind === "text") return [block.text];
          if (block.kind !== "image") return [recordingPart(block)];
          return partOf(block).map(({ image }) => image);
        });
        const { language, paidPartnership, topic, highlight } = pending;
        const stored = {
          ...imagePost(post.id, author, parts, newest),
          language,
          paidPartnership,
          topic,
          ...(highlight && { highlight }),
        };
        state.posts.set(author, [stored, ...own]);
        if (pending.comments !== null) state.commentsFrom.set(post.id, pending.comments);
      }
      if (step?.kind === "stored_then_lost") {
        await next({ post: { ...post, sentAt: 1_800_000_000 } });
        return { kind: "retry", pending, reason: "network", after: null };
      }
      return { kind: "published", pending, postId: post.id, publication: new Uint8Array(0) };
    },
    takeBackRecording: (contentId, isSound, { organisation }) => {
      const of = ofOrganisation(organisation ?? undefined);
      requests.push(`DELETE /media/scans/${isSound ? 20 : 16}/${contentId}${of}`);
    },
    abandonPost: async (run) => {
      abandons += 1;
      const pending = run.pending;
      const value: PendingPost = { ...pending, abandoned: true, revision: pending.revision + 1 };
      if (!(await run.save(value))) return { kind: "superseded" };
      const step = await abandonSteps.shift();
      switch (step?.kind) {
        case "in_flight":
          return { kind: "in_flight", pending: value, after: step.after };
        case "retry":
          return { kind: "retry", pending: value, error: step.error ?? null };
        case "device_not_accepted":
          return { kind: "device_not_accepted", pending: value };
        case undefined:
          break;
      }
      const post = pending.post;
      if (post !== null && authorOfPost(post.id) === OWN) {
        return { kind: "published", postId: post.id };
      }
      for (const block of pending.blocks) {
        if (block.kind === "image") released_.push(block.image.contentId);
      }
      return { kind: "abandoned" };
    },
    contentIdOf: (bytes) => `content-${bytes.length}`,
    pendingStore: () => new MemoryPendingStore(),
    openedStorage: () => opened.of(OWN),
    seenStorage: (organisation) =>
      organisation === undefined ? seen.of(OWN) : seen.ofOrganisation(OWN, organisation),
    feedSeenStorage: () => feedSeen.of(OWN),
    nodeStorage: () => nodes.of(OWN),
    qualityStorage: () => quality.of(OWN),
    archiveStore: () => archive,
    decodeImage: options.decodeImage,
    saveFile: options.saveFile,
    readDevices: async () => {
      requests.push("GET /identity/accounts/{account}/keys");
      const { changedTerms, email } = state;
      const emailMark = email?.consent ?? null;
      const value = { devices: [...state.devices], changedTerms, emailMark };
      return queued<DeviceList>("readDevices") ?? { ok: true, value };
    },
    readTakeover: async () =>
      queued<Takeover | null>("readTakeover") ?? { ok: true, value: state.takeover },
    stopTakeover: async () => {
      const refusal = await queued<null>("stopTakeover");
      if (refusal === undefined) state.takeover = null;
      return refusal ?? { ok: true, value: null };
    },
    readReplacements: async () =>
      queued<Replacements>("readReplacements") ?? { ok: true, value: state.replacements },
    email: {
      read: async () => queued<EmailState | null>("readEmail") ?? { ok: true, value: state.email },
      sign: async (from, { address }) => {
        const by = from === null ? "the key here" : typeof from === "string" ? from : nameOf(from);
        const what = address && `${address.text}${address.wayBack ? " for the way back" : ""}`;
        requests.push(`sign ${what} with ${by}`);
        const value = { consent: what ?? "none", salt: null, address };
        return queued<SignedChange>("signEmail") ?? { ok: true, value };
      },
      askCode: async (address, language) => {
        requests.push(`mail a code to ${address} in ${language}`);
        return queued<null>("askEmailCode") ?? { ok: true, value: null };
      },
      send: async ({ consent }, code) => {
        requests.push(`send ${consent} with ${code}`);
        const answer = queued<null>("sendEmail");
        if (answer !== undefined) return answer;
        const [text = "", back] = consent.split(" for the way back");
        const use = back === undefined ? "notices" : "way-back";
        const address =
          consent === "none" ? null : ({ text, language: "en", confirmedOn: 20_000, use } as const);
        state.email = { address, fits: true, consent, consentedOn: 20_000 };
        return { ok: true, value: null };
      },
    },
    // It pauses the device for a day, as a new device does.
    passkeys: {
      offered: world.passkeys !== undefined && world.passkeys !== null,
      question: sheet.question,
      keyFile: options.keyFile,
      read: async () =>
        queued<PasskeyList>("readPasskeys") ?? {
          ok: true,
          value: {
            ...{ passkeys: state.passkeys ?? [], requests: state.passkeyRequests },
            ...{ list: null, holdsRootKey: state.holdsRootKey },
          },
        },
      use: async (among) => {
        // As the system's: an empty list names none, so no sheet opens.
        if (among?.length === 0) return refused({ kind: "passkey", why: "dismissed" });
        const id = among?.[0]?.credentialId ?? new Uint8Array();
        const used = { ok: true, id, account: null, secret: new Uint8Array(32) } as const;
        const answer = await sheet.asking<Outcome<OpenedPasskey>>(
          async () => queued<OpenedPasskey>("usePasskey") ?? { ok: true, value: used },
        );
        return "reason" in answer ? refused({ kind: "passkey", why: answer.reason }) : answer;
      },
      make: async (handle, known) => {
        requests.push(`make a passkey for ${handle} beside ${known.map(({ id }) => id)}`);
        const value = { id: new Uint8Array([9]), secret: new Uint8Array(32) };
        const answer = await sheet.asking<Outcome<NewPasskey>>(
          async () => queued<NewPasskey>("makePasskey") ?? { ok: true, value },
        );
        return "reason" in answer ? refused({ kind: "passkey", why: answer.reason }) : answer;
      },
      // The list names what it changes, and `send` does that.
      sign: async (from, { add, remove }) => {
        const by = from === null ? "the key here" : typeof from === "string" ? from : nameOf(from);
        requests.push(`sign with ${by}`);
        const openers =
          add === undefined
            ? `remove ${remove}`
            : "sent" in add
              ? `add for ${add.device}`
              : "name" in add
                ? `add file ${add.opener}`
                : "add";
        return queued<NewOpeners>("signPasskeys") ?? { ok: true, value: { openers, shares: [] } };
      },
      send: async ({ openers }) => {
        requests.push(`send ${openers}`);
        const answer = queued<null>("sendPasskeys");
        if (answer !== undefined) return answer;
        const all = state.passkeys ?? [];
        const asks = state.passkeyRequests;
        const asked = asks.find(({ device }) => openers === `add for ${device}`);
        state.passkeyRequests = asks.filter((one) => one !== asked);
        const file = openers.startsWith("add file ") ? openers.slice(9) : null;
        const added: Passkey = {
          ...{ id: asked?.id ?? file ?? "new", name: asked?.name ?? "new" },
          credentialId:
            file === null ? (asked?.sent.opener.credentialId ?? new Uint8Array([9])) : null,
          ...{ madeAt: state.time, opened: false },
          ...{ takenAt: state.time, takenBy: state.devices.find(({ own }) => own)?.id ?? null },
        };
        state.passkeys =
          openers === "add" || file !== null || asked !== undefined
            ? [...all, added]
            : all.filter(({ id }) => openers !== `remove ${id}`);
        return { ok: true, value: null };
      },
      prove: async (file) => {
        file.secret.fill(0);
        requests.push(`prove ${file.name}`);
        const answer = queued<null>("provePasskeys");
        if (answer !== undefined) return answer;
        state.holdsRootKey = false;
        state.passkeys = (state.passkeys ?? []).map((one) =>
          one.id === file.opener ? { ...one, opened: true } : one,
        );
        return { ok: true, value: null };
      },
      request: async ({ id }) => {
        requests.push("ask for a passkey");
        const answer = queued<null>("requestPasskey");
        if (answer !== undefined) return answer;
        state.passkeyRequests = [requestFrom({ id: "own", own: true, signedInAt: state.time }, id)];
        return { ok: true, value: null };
      },
      endRequest: async (device) => {
        requests.push(`end what ${device} asks`);
        state.passkeyRequests = state.passkeyRequests.filter((one) => one.device !== device);
        return { ok: true, value: null };
      },
    },
    blockDevice: async (id, from) => {
      requests.push(`block ${id} with ${nameOf(from)}`);
      const refused = queued<number | null>("blockDevice");
      if (refused !== undefined) return refused;
      const until = state.time + 86_400;
      const blocked = (d: Device) => (d.id === id ? { ...d, pausedUntil: until } : d);
      state.devices = state.devices.map(blocked);
      state.passkeyRequests = state.passkeyRequests.filter((one) => one.device !== id);
      return { ok: true, value: until };
    },
    approveDevice: async () => null,
    // It replaces the words at once. The tests of the steps bring their own answers.
    replacement: {
      prepare: async () => ({
        ...{ kind: "ready", devices: state.devices, held: false },
        passkeys: state.passkeys ?? [],
      }),
      check: async () => null,
      fresh: () => "new ".repeat(24).trim(),
      replace: async () => ({ kind: "replaced", at: null }),
      resume: async () => null,
      reseal: async () => ({ behind: false }),
    },
    dismissedStorage: () => dismissed.of(OWN),
    knownPasskeys: () => knownPasskeys.of(OWN),
    knownAddress: () => knownAddress.of(OWN),
    passkeyWish: () => passkeyWish.of(OWN),
    takeoverStorage: () => takeover.of(OWN),
    // A hub that sends no push. The push tests bring their own.
    readPush: async () => ({
      ok: true,
      value: { kinds: [], news, messages: messagePushes, quiet_hours: quietHours },
    }),
    registerPush: async () => ({ ok: true, value: false }),
    removePush: async () => ({ ok: true, value: null }),
    chooseNews: async (wanted) => {
      requests.push(`PUT /notifications/push/news ${JSON.stringify(wanted)}`);
      const answer = queued<News>("chooseNews");
      if (answer !== undefined) return answer;
      news = wanted;
      return { ok: true, value: news };
    },
    chooseMessages: async (on) => {
      requests.push(`PUT /notifications/push/messages ${JSON.stringify({ on })}`);
      messagePushes = on;
      return { ok: true, value: on };
    },
    chooseQuietHours: async (hours) => {
      requests.push(`PUT /notifications/push/quiet-hours ${JSON.stringify(hours)}`);
      const answer = queued<QuietHours>("chooseQuietHours");
      if (answer !== undefined) return answer;
      quietHours = hours;
      return { ok: true, value: hours };
    },
    pushChoice: () => pushChoice.of(OWN),
    keptWords: () => options.kept ?? null,
    push: NO_PUSH,
    ...(options.photos !== undefined && { photos: options.photos }),
    ...(options.recordings !== undefined && { recordings: options.recordings }),
    placePost: async (postId, places, organisation) => {
      const query = ofOrganisation(organisation);
      requests.push(`PUT /posts/${postId}/pages${query} ${JSON.stringify(places)}`);
      const answer = queued<null>("placePost");
      if (answer !== undefined) return answer;
      const author = organisation ?? OWN;
      state.posts.set(
        author,
        (state.posts.get(author) ?? []).map((post) =>
          post.id === postId && post.kind === "text" ? { ...post, places } : post,
        ),
      );
      return { ok: true, value: null };
    },
    setTopic: async (postId, topic, organisation) => {
      requests.push(`PUT /posts/${postId}/topic${ofOrganisation(organisation)} ${topic}`);
      const answer = queued<null>("setTopic");
      if (answer !== undefined) return answer;
      const author = organisation ?? OWN;
      state.posts.set(
        author,
        (state.posts.get(author) ?? []).map((post) =>
          post.id === postId && post.kind === "text" ? { ...post, topic } : post,
        ),
      );
      return { ok: true, value: null };
    },
    setArea: async (postId, id, organisation) => {
      requests.push(`PUT /posts/${postId}/area${ofOrganisation(organisation)} ${id}`);
      const answer = queued<null>("setArea");
      if (answer !== undefined) return answer;
      const area = AREAS.areas.find((one) => one.id === id) ?? null;
      const author = organisation ?? OWN;
      state.posts.set(
        author,
        (state.posts.get(author) ?? []).map((post) =>
          post.id === postId && post.kind === "text" ? { ...post, area } : post,
        ),
      );
      return { ok: true, value: null };
    },
    readOwnCollections: async (organisation) => {
      requests.push(`GET /posts/collections/mine${ofOrganisation(organisation)}`);
      const answer = queued<{ keptOut: boolean; collections: readonly OwnCollection[] }>(
        "readOwnCollections",
      );
      if (answer !== undefined) return answer;
      const author = organisation ?? OWN;
      const keptOut = state.keptOut.has(author);
      const collections = (state.ownCollections.get(author) ?? []).filter(
        ({ post_id }) => !keptOut && !state.keptOut.has(post_id),
      );
      return { ok: true, value: { keptOut, collections } };
    },
    keepAllOut: async (keptOut, organisation) => {
      requests.push(`PUT /posts/collections/mine${ofOrganisation(organisation)} ${keptOut}`);
      const answer = queued<null>("keepAllOut");
      if (answer !== undefined) return answer;
      keep(organisation ?? OWN, keptOut);
      return { ok: true, value: null };
    },
    readKeptOut: async (postId) => {
      requests.push(`GET /posts/${postId}/collections`);
      const answer = queued<boolean>("readKeptOut");
      return answer ?? { ok: true, value: state.keptOut.has(postId) };
    },
    keepOut: async (postId, keptOut, organisation) => {
      requests.push(`PUT /posts/${postId}/collections${ofOrganisation(organisation)} ${keptOut}`);
      const answer = queued<null>("keepOut");
      if (answer !== undefined) return answer;
      keep(postId, keptOut);
      return { ok: true, value: null };
    },
    takeOffPage: async (postId, page) => {
      requests.push(`DELETE /posts/${postId}/pages/${page}`);
      const answer = queued<null>("takeOffPage");
      if (answer !== undefined) return answer;
      state.posts.set(
        page,
        (state.posts.get(page) ?? []).filter((post) => post.id !== postId),
      );
      return { ok: true, value: null };
    },
    deletePost: async (postId, organisation) => {
      requests.push(`DELETE /posts/${postId}${ofOrganisation(organisation)}`);
      const answer = queued<null>("deletePost");
      if (answer !== undefined) return answer;
      deletedPosts.add(postId);
      const author = organisation ?? OWN;
      state.posts.set(
        author,
        (state.posts.get(author) ?? []).filter((post) => post.id !== postId),
      );
      return { ok: true, value: null };
    },
    exportAccount: async (_signal, organisation) => {
      requests.push(`POST /identity/accounts/${OWN}/export${ofOrganisation(organisation)}`);
      const answer = queued<ExportSummary>("exportAccount");
      if (answer !== undefined) return answer;
      const exportedAt = 1_800_000_000;
      return {
        ok: true,
        value: { name: exportFileName(organisation ?? OWN, exportedAt), records: 7, exportedAt },
      };
    },
    readReaders: async () => {
      requests.push("GET /identity/readers");
      return (await queued<Readers>("readReaders")) ?? { ok: true, value: readers };
    },
    setReaders: async (wanted) => {
      requests.push(`PUT /identity/readers ${wanted}`);
      const answer = queued<Readers>("setReaders");
      if (answer !== undefined) return answer;
      readers = wanted;
      return { ok: true, value: readers };
    },
    hub: { address: "https://hub.example", keyId: HUB_KEY_ID },
    readNode: async (organisation) => {
      requests.push(`GET /media/nodes${ofOrganisation(organisation)}`);
      return (await queued<OwnNode | null>("readNode")) ?? { ok: true, value: node };
    },
    connectNode: async (_, organisation) => {
      requests.push(`POST /media/nodes${ofOrganisation(organisation)}`);
      const answer = await queued<OwnNode>("connectNode");
      if (answer?.ok) node = answer.value;
      return answer ?? { ok: false, problem: { kind: "node", code: "node_unreachable" } };
    },
    disconnectNode: async (organisation) => {
      requests.push(`DELETE /media/nodes${ofOrganisation(organisation)}`);
      const answer = await queued<null>("disconnectNode");
      if (answer?.ok !== false) node = null;
      return answer ?? { ok: true, value: null };
    },
    readUsage: async (before, organisation) => {
      requests.push(
        `GET /costs/usage${before === null ? ofOrganisation(organisation) : `?before=${before}`}`,
      );
      const answer = queued<{ days: never[]; next_before: null }>("readUsage");
      if (answer !== undefined) return answer;
      return { ok: true, value: { days: [], next_before: null } };
    },
    readImage: async (image, signal, gate) => {
      const [provider = ""] = image.locations;
      if (provider === NODE) {
        const giveBack = await gate(provider, true, signal);
        if (giveBack === null) return { kind: "failed", failure: "unreachable" };
        giveBack("answered");
      }
      requests.push(`GET /v1/objects/${image.original}`);
      return imageOf(image, signal);
    },
    relayImage: async (image, _provider, signal) => {
      if (!state.relay) return null;
      requests.push(`GET /media/relay/${image.shownBy.id}/v1/objects/${image.original}`);
      return imageOf(image, signal);
    },
    readPreview: async (image) => {
      requests.push(`GET /media/previews/${image.shownBy.id}/${image.original}`);
      return (await state.previews.get(image.original)) ?? null;
    },
    readPicture: async ({ page, id, member }) => {
      requests.push(`GET /media/${member ? "member-pictures" : "pictures"}/${page}/${id}`);
      const answer = queued<DecodedImage | null>("readPicture");
      if (answer !== undefined) {
        const read = await answer;
        return read.ok ? read.value : null;
      }
      const uri = `memory:${id}`;
      return { uri, width: 384, height: 384, bytes: 1, release: () => released.push(uri) };
    },
    setPicture: async (page, copy) => {
      requests.push(`PUT /media/pictures/${page} ${copy.width}x${copy.height}`);
      return queued<string>("setPicture") ?? { ok: true, value: copy.contentId };
    },
    removePicture: async (page) => {
      requests.push(`DELETE /media/pictures/${page}`);
      return queued<null>("removePicture") ?? { ok: true, value: null };
    },
  };

  return {
    api,
    world: state,
    requests,
    commentSignals,
    storySignals,
    sentComments,
    sentReplaces,
    complaints,
    publications,
    released,
    uploaded,
    /** The posts the client core took, in order. */
    prepared: prepared_,
    /** The originals whose uploads an abandon gave up. */
    givenUp: released_,
    /** How many runs of `publishPost` and calls of `abandonPost` came. */
    calls: () => ({ runs, abandons }),
    /** Answers the next calls of `method` with these outcomes, in order. */
    queue(method: Method, ...answers: Queued[]) {
      queue[method] = [...(queue[method] ?? []), ...answers];
    },
    /** Ends the next runs of `publishPost` with these steps, in order. */
    publishSteps(...steps: (PublishStep | Promise<PublishStep>)[]) {
      publishSteps.push(...steps);
    },
    imageStoryRuns,
    videoStoryRuns,
    /** Ends the next runs of a story with media with these steps, in order. */
    imageStorySteps(...steps: typeof imageStorySteps) {
      imageStorySteps.push(...steps);
    },
    /** Ends the next calls of `abandonPost` with these steps, in order. */
    abandonSteps(...steps: (AbandonStep | Promise<AbandonStep>)[]) {
      abandonSteps.push(...steps);
    },
    /** Answers the next `preparePost` with this, as the client core's check would. */
    prepareAnswer(answer: ReturnType<AccountApi["preparePost"]>) {
      prepareAnswers.push(answer);
    },
    /** Forgets the key to the account, as another tab does once a passkey opened it. */
    forgetKey() {
      state.holdsRootKey = false;
      for (const listener of keyListeners) listener();
    },
    /** How many requests matched `prefix`. */
    count(prefix: string) {
      return requests.filter((request) => request.startsWith(prefix)).length;
    },
  };
}

function publishedOf(post: Post): number {
  return post.kind === "text" ? post.publishedAt : 0;
}

/** A refusal, for `queue`. */
export function refused(problem: Problem): Outcome<never> {
  return { ok: false, problem };
}

/** A promise the test resolves later, for an answer that has not come yet. */
export function deferred<T>() {
  let resolve: (value: T) => void = () => {};
  const promise = new Promise<T>((settle) => {
    resolve = settle;
  });
  return { promise, resolve };
}
