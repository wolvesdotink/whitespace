// The typed API over the WebAssembly module of crates/ws-ffi.
//
// Each class here holds the module's object in a private field and gives
// out only bytes, strings, numbers and plain objects. Records the module
// returns (signed statements, posts, verified posts) are copied into frozen
// plain objects and the module's object is freed at once. Only the keys
// and the viewer state stay in WebAssembly memory, until `dispose()` or
// until the garbage collector frees them.

import type { components, SignatureInput, Signer } from "@whitespace/api-client";
import { fromBase64, fromHex, toHex } from "./bytes.ts";
import { CryptoError, call, type ErrorCode, errorCodes, isErrorCode } from "./errors.ts";
import type { Messenger } from "./generated/messenger.js";
import type * as wasm from "./generated/ws_ffi.js";
import { isNew } from "./newSecret.ts";

type Schemas = components["schemas"];
export type ReservationBody = Schemas["ReservationRequest"];
export type NewAccountBody = Schemas["NewAccount"];
export type NewCertificateBody = Schemas["NewCertificate"];
export type NewPostBody = Schemas["NewPost"];
/** What a draft that the members of an organisation share holds, as the hub keeps it. */
export type SharedDraftContent = Schemas["DraftContent"];
export type NewCommentBody = Schemas["NewComment"];
export type NewStoryBody = Schemas["NewStory"];
export type NewManifestBody = Schemas["NewManifest"];
export type NewRevocationBody = Schemas["NewRevocation"];
export type NewSignOutBody = Schemas["NewSignOut"];
export type NewAccountDeletionBody = Schemas["NewAccountDeletion"];
export type NewExportBody = Schemas["NewExport"];
export type NewBackupKeyBody = Schemas["NewBackupKey"];

/** The conversations of a device, for `Messages` alone. crates/ws-ffi/src/messenger.rs says what each call does. */
export type { Messenger };

/** @internal Opens the messenger of a session from its rows. `loadMessenger` gives it. */
export type OpenMessenger = (
  session: wasm.Session,
  names: string[],
  values: Uint8Array[],
  now: bigint,
) => Messenger;

/** Arguments of the module. wasm-bindgen takes plain arrays as bytes too, which nothing here passes. */
export type Given<A> = {
  [I in keyof A]: Exclude<A[I], number[]>;
};
type Calls<T> = {
  readonly [K in keyof T]: T[K] extends (...given: infer A) => infer R
    ? (...given: Given<A>) => R
    : T[K];
};

/**
 * What this file uses of the module: the WebAssembly one of the web, or the
 * native one of the phone builds (nativeModule.ts).
 */
export type Module = Calls<
  Pick<
    typeof wasm,
    | "contentId"
    | "contentIdText"
    | "sha256Text"
    | "postIdText"
    | "readTerms"
    | "hubAudience"
    | "checkPostDraft"
    | "storyWordsFault"
    | "mediaTypeCode"
    | "mediaTypeMime"
    | "hubImageTypes"
    | "hubImageMaxBytes"
    | "errorCodes"
    | "readApprovalCode"
    | "drawCode"
    | "readCode"
  >
> & {
  readonly RootKey: Calls<Pick<typeof wasm.RootKey, "generate" | "restore" | "fromPhrase">>;
  /** What `RootKey.fromPhrase` throws. */
  readonly PhraseFault: Pick<typeof wasm.PhraseFault, "prototype"> & {
    [Symbol.hasInstance](value: unknown): boolean;
  };
  readonly Session: Calls<Pick<typeof wasm.Session, "generate" | "restore">>;
  readonly OrganisationKey: Calls<
    Pick<typeof wasm.OrganisationKey, "generateRoot" | "generateVoice">
  >;
  readonly Opener: Calls<Pick<typeof wasm.Opener, "fromSecret">>;
  readonly OpenerList: Calls<Pick<typeof wasm.OpenerList, "none">>;
  readonly RecoveryConsent: Calls<Pick<typeof wasm.RecoveryConsent, "none">>;
  readonly NewDevice: Calls<Pick<typeof wasm.NewDevice, "show" | "scan">>;
  readonly OfferedDevice: Calls<Pick<typeof wasm.OfferedDevice, "fromCode">>;
  readonly ShownApproval: Calls<Pick<typeof wasm.ShownApproval, "show">>;
  readonly StaffKey: Calls<Pick<typeof wasm.StaffKey, "generate" | "restore">>;
  readonly ExportRequest: Calls<Pick<typeof wasm.ExportRequest, "generate">>;
  readonly ViewerState: Calls<Pick<typeof wasm.ViewerState, "restore">> &
    (new (
      hubRootKey: Uint8Array,
    ) => wasm.ViewerState);
  readonly ObjectCheck: new (contentId: Uint8Array, size: number) => wasm.ObjectCheck;
  readonly PostDraft: new (
    language: string | null | undefined,
    paidPartnership: boolean,
  ) => wasm.PostDraft;
  readonly StoryDraft: new (
    language: string | null | undefined,
    paidPartnership: boolean,
  ) => wasm.StoryDraft;
};

declare const unixSecondsBrand: unique symbol;

/**
 * Whole seconds since the Unix epoch. A plain number does not fit where this
 * type is asked for: make one with `unixSeconds` or `unixSecondsFromMillis`,
 * so a reading of `Date.now()` in milliseconds cannot pass for seconds.
 */
export type UnixSeconds = number & { readonly [unixSecondsBrand]: true };

/**
 * The latest time the TypeScript cryptographic API and WebAssembly adapter
 * accept is 9999-12-31T23:59:59Z. Every reading
 * of `Date.now()` since 1978 is above it, so milliseconds given as seconds
 * fail instead of being signed.
 */
export const maxUnixSeconds = 253_402_300_799;

/**
 * Checks that `value` is whole seconds from 0 to `maxUnixSeconds` and marks
 * it as such. Values outside that range and values that are not numbers fail with `invalid_input`.
 */
export function unixSeconds(value: number): UnixSeconds {
  if (
    typeof value !== "number" ||
    !Number.isInteger(value) ||
    value < 0 ||
    value > maxUnixSeconds
  ) {
    throw new CryptoError("invalid_input");
  }
  return value as UnixSeconds;
}

/** Milliseconds since the Unix epoch, such as `Date.now()`, rounded down to seconds. */
export function unixSecondsFromMillis(millis: number): UnixSeconds {
  if (!Number.isFinite(millis)) throw new CryptoError("invalid_input");
  return unixSeconds(Math.floor(millis / 1000));
}

/**
 * Reads a clock in whole seconds since the Unix epoch. The functions that
 * sign take the time as an argument, so a caller that corrects its device
 * clock against the hub's `Date` header (identity protocol section 13)
 * passes the corrected time.
 */
export type Clock = () => UnixSeconds;

/** The device clock, rounded down to whole seconds. */
export const systemClock: Clock = () => unixSecondsFromMillis(Date.now());

/**
 * Checks that `text` is well-formed UTF-16 before it goes to the module. The
 * glue encodes strings with `TextEncoder`, which would turn a lone surrogate
 * into U+FFFD, so the module would sign another text than the caller gave.
 */
function wellFormed(text: string): string {
  if (typeof text !== "string") throw new CryptoError("invalid_input");
  for (let i = 0; i < text.length; i++) {
    const unit = text.charCodeAt(i);
    if (unit >= 0xd800 && unit <= 0xdbff) {
      const next = text.charCodeAt(i + 1);
      if (!(next >= 0xdc00 && next <= 0xdfff)) throw new CryptoError("invalid_input");
      i++;
    } else if (unit >= 0xdc00 && unit <= 0xdfff) {
      throw new CryptoError("invalid_input");
    }
  }
  return text;
}

/**
 * A plain copy of `value` in the JavaScript heap. A plain copy avoids
 * caller-supplied conversions in the generated glue.
 */
function plainCopy(value: Uint8Array): Uint8Array {
  if (!(value instanceof Uint8Array)) throw new CryptoError("invalid_input");
  return new Uint8Array(value);
}

/** Runs `use` with a plain copy of the secret `stored` and wipes the copy. */
function withSecret<T>(stored: Uint8Array, use: (copy: Uint8Array) => T): T {
  const copy = plainCopy(stored);
  try {
    return use(copy);
  } finally {
    copy.fill(0);
  }
}

const inspect = Symbol.for("nodejs.util.inspect.custom");

// Only this module can make the classes below, so every instance holds an
// object of the loaded module.
const token = Symbol("ws-ffi");

function check(given: symbol): void {
  if (given !== token) throw new TypeError("use loadCrypto() to make this object");
}

function parse<T>(json: string, keys: readonly (keyof T & string)[]): T {
  const value: unknown = JSON.parse(json);
  if (typeof value !== "object" || value === null) throw new TypeError("not an object");
  for (const key of keys) {
    if (typeof (value as Record<string, unknown>)[key] !== "string") {
      throw new TypeError(`missing ${key}`);
    }
  }
  return Object.freeze(value as T);
}

/** An envelope and the JSON body of the route that takes it. */
export interface SignedStatement<B> {
  readonly envelope: Uint8Array;
  readonly body: B;
}

/** The key that the devices of an account seal their backups to. */
export interface HeldBackupKey {
  readonly key: Uint8Array;
  /** The place of its statement among those of the same root key. */
  readonly number: number;
}

/** A signed post and the body of `PUT /posts/{post_id}`. */
export interface SignedPost {
  readonly envelope: Uint8Array;
  /** 33 bytes. */
  readonly postId: Uint8Array;
  /** 66 lowercase hex digits, the `{post_id}` of the route. */
  readonly postIdText: string;
  readonly body: NewPostBody;
}

/**
 * A signed comment and the body of `PUT /comments/{comment_id}`. A comment
 * in place of one sent back names it in the body's `replaces`, outside the
 * signed bytes, so the same signed comment serves either way.
 */
export interface SignedComment {
  readonly envelope: Uint8Array;
  /** 33 bytes. */
  readonly commentId: Uint8Array;
  /** 66 lowercase hex digits, the `{comment_id}` of the route. */
  readonly commentIdText: string;
  readonly body: NewCommentBody;
}

/**
 * A comment that passed its checks: every check of comments protocol
 * section 9 for a published one (`ViewerState.verifyComment`), or of section
 * 9.1 for one of the viewer's own (`ViewerState.verifyOwnComment`).
 */
export interface VerifiedComment {
  readonly commentIdText: string;
  readonly postIdText: string;
  readonly accountText: string;
  readonly signerKeyId: Uint8Array;
  /** What the writer's device says. */
  readonly createdAt: UnixSeconds;
  /** When the hub first received it, from its signed record; `null` for one of the viewer's own. */
  readonly receivedAt: UnixSeconds | null;
  readonly language: string | null;
  readonly text: string;
  /**
   * The date of the way back by mail that gave the account its root key, while
   * readers have to be told of it, or `null`. Show it wherever you show this:
   * nobody can prove that it is still the same person (directory protocol
   * section 8.8).
   */
  readonly cameBackAt: UnixSeconds | null;
}

/** What `ViewerState.verifyComment` checks. */
export interface CommentToVerify {
  /** The comment record, decoded. */
  readonly record: Uint8Array;
  /** The comment envelope, decoded. */
  readonly comment: Uint8Array;
  /** The key standing answers the hub served beside the page. */
  readonly standings: readonly Uint8Array[];
  /** The post id whose comments the viewer asked for, 33 bytes. */
  readonly requestedPost: Uint8Array;
}

/** What `ViewerState.verifyOwnComment` checks. */
export interface OwnCommentToVerify {
  /** The comment envelope, decoded. */
  readonly comment: Uint8Array;
  /** The key standing answers the hub served beside the comment. */
  readonly standings: readonly Uint8Array[];
  /** The viewer's own account, 16 bytes. */
  readonly account: Uint8Array;
  /** When the hub says it received the comment, outside every signature. */
  readonly receivedAt: UnixSeconds;
}

/** One of the two sides of the terms of a collaboration. */
export type TermsSide = "first" | "second";

/** One part of the terms: a post or a story that a side delivers. */
export interface TermsPart {
  readonly kind: "post" | "story";
  readonly by: TermsSide;
  /** The last day on which it goes live, in days since 1970-01-01, in UTC. */
  readonly lastDay: number;
  /** What it shows. */
  readonly shows: string;
  /** What `payment.payer` pays for it, in euro cents, or `null` without a price. */
  readonly price: number | null;
}

/** One version of the terms of a collaboration (collaborations protocol section 5). */
export interface CollaborationTerms {
  /** 66 lowercase hex digits. */
  readonly termsIdText: string;
  /** The id of the request the terms follow, 32 lowercase hex digits. */
  readonly requestText: string;
  readonly number: number;
  /** The account id of each side, 32 lowercase hex digits. */
  readonly accounts: Readonly<Record<TermsSide, string>>;
  /** Who owns the project. */
  readonly owner: TermsSide;
  /** In how many days the other side answers a draft. */
  readonly answerDays: number;
  /** How often it may ask for changes. */
  readonly changeRounds: number;
  /**
   * How many days a part that is a post stays public at least, from its
   * publication. It says nothing about a story.
   */
  readonly publicDays: number;
  /** Whether the side that delivers a part shares its likes and views. */
  readonly sharesFigures: boolean;
  readonly title: string;
  /** What else they agree on, may be empty. */
  readonly agreed: string;
  readonly parts: readonly TermsPart[];
  /**
   * Who pays for the parts with a price, or for each month of a partnership,
   * and the platform's commission in hundredths of a percent of each price or
   * fee, rounded down to a whole cent. `null` if nobody pays.
   */
  readonly payment: { readonly payer: TermsSide; readonly commissionRate: number } | null;
  /**
   * What makes the terms a partnership, `null` for agreed parts: its fee for a
   * month in euro cents, and the last day on which a month begins, if it has
   * one. `parts` then are what each month owes, and their `lastDay` says
   * nothing.
   */
  readonly monthly: { readonly fee: number; readonly lastStart: number | null } | null;
}

/** What the checks of a draft share. The times are the hub's word. */
interface GivenDraft {
  readonly receivedAt: UnixSeconds;
  /** The media manifest of a draft with media, decoded. */
  readonly manifest?: { readonly envelope: Uint8Array; readonly receivedAt: UnixSeconds };
  /** Key standing answers for the device keys that signed both. */
  readonly standings: readonly Uint8Array[];
  /** The side that delivers the part, 16 bytes. */
  readonly account: Uint8Array;
}

/** What `ViewerState.verifyDraft` checks. */
export interface DraftToVerify extends GivenDraft {
  /** The post envelope, decoded. */
  readonly post: Uint8Array;
  readonly requestedPost: Uint8Array;
}

/** What `ViewerState.verifyStoryDraft` checks. */
export interface StoryDraftToVerify extends GivenDraft {
  /** The story envelope, decoded. */
  readonly story: Uint8Array;
  readonly requestedStory: Uint8Array;
  /** What the hub serves to name the account it mentions, decoded. */
  readonly mention?: Uint8Array;
}

/** The likes and views of a part of a collaboration, as the hub signed them. */
export interface VerifiedFigures {
  readonly likes: number;
  readonly views: number;
  /** When the hub took both numbers, by its clock. */
  readonly takenAt: UnixSeconds;
}

/** What `ViewerState.verifyTerms` checks. */
export interface TermsToVerify {
  /** The envelope with the signature, decoded. */
  readonly signature: Uint8Array;
  /** The key standing answers the hub served beside it. */
  readonly standings: readonly Uint8Array[];
  /** The person who signed, 16 bytes: the side itself, or the member the hub names for an organisation. */
  readonly account: Uint8Array;
  /** The exact bytes of the terms the app shows. */
  readonly terms: Uint8Array;
  readonly side: TermsSide;
  /** When the hub says it received the signature. */
  readonly receivedAt: UnixSeconds;
}

/** A side's signature that passed the checks of collaborations protocol section 8. */
export interface VerifiedTermsSignature {
  /** What the device of the person says. */
  readonly signedAt: UnixSeconds;
  /**
   * Whether the person is the side. If not, refuse the signature for a side
   * that is a person. If so, refuse it for an organisation, whose own account
   * never signs. For an organisation only the hub says that the person may
   * sign, so show who signed.
   */
  readonly forItself: boolean;
  /**
   * The date of the way back by mail that gave the account its root key, while
   * readers have to be told of it, or `null`. Show it wherever you show this:
   * nobody can prove that it is still the same person (directory protocol
   * section 8.8).
   */
  readonly cameBackAt: UnixSeconds | null;
}

/** Where the words of a story stand on its picture, by their code (stories protocol section 7.5). */
const wordsPlaces = { top: 1, middle: 2, bottom: 3 } as const;

/** Words on the picture of a story. */
export interface StoryWords {
  readonly place: keyof typeof wordsPlaces;
  /** Plain text, 1 to 120 grapheme clusters. */
  readonly text: string;
}

/** What a person adds to a story beside its content. */
export interface StoryDraft {
  readonly language?: string;
  readonly paidPartnership?: boolean;
  /** A text story takes none. */
  readonly words?: StoryWords;
  /**
   * The account it mentions, hex. The signed story does not name it: the body
   * for the hub holds the name beside the story, so the hub can forget it.
   */
  readonly mention?: string;
  /**
   * Whether it is the draft of a part of a collaboration, which the other side
   * approves. Then the manifest of its photo or video is one of `signManifest`,
   * which lasts, so no hub publishes it. A text story has no manifest that tells
   * a draft from a story that runs.
   */
  readonly forApproval?: boolean;
}

/** A signed story and the body of `PUT /stories/{story_id}`. */
export interface SignedStory {
  readonly envelope: Uint8Array;
  /** 33 bytes. */
  readonly storyId: Uint8Array;
  /** 66 lowercase hex digits, the `{story_id}` of the route. */
  readonly storyIdText: string;
  readonly body: NewStoryBody;
}

/** What a verified text story shows. */
export interface VerifiedTextContent {
  readonly kind: "text";
  readonly text: string;
}

/** What a verified image story shows. */
export interface VerifiedImageContent {
  readonly kind: "image";
  /** The manifest id, 66 lowercase hex digits. */
  readonly manifestIdText: string;
  /** The content id of the original, 66 hex digits. */
  readonly imageOriginal: string;
  /** The aspect ratio code (4 for 9:16). */
  readonly aspectRatio: number;
  /** The alt text, if the creator set one. */
  readonly altText: string | null;
  /** The original's size in bytes, from the verified manifest. */
  readonly imageSize: number;
  /**
   * The MIME type of the original, from the verified manifest, or null
   * for one this version does not know.
   */
  readonly imageMediaType: string | null;
  /** The provider ids (hex) the manifest names as the original's locations. */
  readonly imageLocations: readonly string[];
}

/** What a verified video story shows, as the video block of a post. */
export type VerifiedVideoContent = PostBlock & { readonly kind: "video" };

/** The content of a verified story: a text card, one image, or one video. */
export type VerifiedStoryContent =
  | VerifiedTextContent
  | VerifiedImageContent
  | VerifiedVideoContent;

/**
 * A story that passed every check of stories protocol section 9. It ends
 * at `expiresAt`: stop showing it once the greater of the clock and the
 * viewer's `clockFloor`, plus 300 seconds, reaches that time (section 8),
 * or verify it again. The floor keeps a clock that was set back from
 * showing an ended story.
 */
export interface VerifiedStory {
  readonly storyIdText: string;
  readonly accountText: string;
  /** What the creator's device says. */
  readonly createdAt: UnixSeconds;
  /** From the hub's signed record, as is `publishedAt`. */
  readonly receivedAt: UnixSeconds;
  readonly publishedAt: UnixSeconds;
  /**
   * When the story ends: `publishedAt` plus 86400 seconds. Sooner for an
   * image or a video whose manifest stops verifying while the story would still show:
   * then 300 seconds after that moment, so that a viewer who stops 300
   * seconds before the end stops with the manifest.
   */
  readonly expiresAt: UnixSeconds;
  readonly language: string | null;
  readonly paidPartnership: boolean;
  /** What the story shows. */
  readonly content: VerifiedStoryContent;
  /** The words on its picture. */
  readonly words: StoryWords | null;
  /** The account it mentions, hex, if the hub gave the name with it. */
  readonly mentioned: string | null;
  /**
   * Whether it was signed with a mention. When `mentioned` is null all the
   * same, the name is gone: tell a moderator, and nobody else.
   */
  readonly hasMention: boolean;
  /**
   * The date of the way back by mail that gave the account its root key, while
   * readers have to be told of it, or `null`. Show it wherever you show this:
   * nobody can prove that it is still the same person (directory protocol
   * section 8.8).
   */
  readonly cameBackAt: UnixSeconds | null;
}

/** What `ViewerState.verifyStory` checks. */
export interface StoryToVerify {
  /** The publication record, decoded. */
  readonly record: Uint8Array;
  /** The story envelope, decoded. */
  readonly story: Uint8Array;
  /** The manifest envelope, for a story with media. */
  readonly manifest?: Uint8Array;
  /** The key standing answers the hub served beside the list. */
  readonly standings: readonly Uint8Array[];
  /** The account whose stories the viewer asked for, 16 bytes. */
  readonly requestedAccount: Uint8Array;
  /** What the hub served to name the account it mentions, decoded. */
  readonly mention?: Uint8Array;
}

/** A signed media manifest and the body of `PUT /media/manifests/{manifest_id}`. */
export interface SignedManifest {
  readonly envelope: Uint8Array;
  /** 33 bytes. */
  readonly manifestId: Uint8Array;
  /** 66 lowercase hex digits, the `{manifest_id}` of the route. */
  readonly manifestIdText: string;
  readonly body: NewManifestBody;
}

/**
 * The aspect ratio codes of posts protocol section 7.3: 1 is 1:1, 2 is 4:5,
 * 3 is 3:4, 4 is 9:16, 5 is 4:3, 6 is 16:9.
 */
export type AspectRatioCode = 1 | 2 | 3 | 4 | 5 | 6;

/** One image of a post to sign: the original described, and how the post shows it. */
export interface DraftImage {
  /** The content id of the original's bytes, 33 bytes, from `contentId`. */
  readonly contentId: Uint8Array;
  /** The original's size in bytes. */
  readonly size: number;
  /** The MIME type, such as `image/jpeg`. The hub accepts those of `hubImageTypes`. */
  readonly mediaType: string;
  /** Pixel width as the image is shown, after its orientation. */
  readonly width: number;
  /** Pixel height as the image is shown, after its orientation. */
  readonly height: number;
  /** The block's ratio. It must match the pixel size by posts section 10.5. */
  readonly aspectRatio: AspectRatioCode;
  /** The alt text, if any. */
  readonly altText?: string;
}

/** One video of a post to sign: its clean copy, as `copyVideo` describes it, and its poster. */
export interface DraftVideo {
  /** The content id of the clean copy, 33 bytes. */
  readonly contentId: Uint8Array;
  readonly size: number;
  readonly width: number;
  readonly height: number;
  readonly durationMillis: number;
  readonly altText?: string;
  /** The content id of the poster, 33 bytes: a JPEG of exactly `width` by `height` pixels. */
  readonly poster: Uint8Array;
  readonly posterSize: number;
}

/** One file of sound of a post to sign: its clean copy, as `copySound` describes it, and its title. */
export interface DraftSound {
  /** The content id of the clean copy, 33 bytes. */
  readonly contentId: Uint8Array;
  readonly size: number;
  readonly durationMillis: number;
  readonly title: string;
  readonly cover?: DraftCover;
}

/** The cover of a file of sound: a JPEG of any shape, which viewers show as a square. */
export interface DraftCover {
  /** The content id, 33 bytes. */
  readonly contentId: Uint8Array;
  readonly size: number;
  readonly altText: string;
}

/** One block of a post to sign. */
export type DraftBlock =
  | { readonly kind: "text"; readonly text: string }
  | { readonly kind: "image"; readonly image: DraftImage }
  | { readonly kind: "video"; readonly video: DraftVideo }
  | { readonly kind: "sound"; readonly sound: DraftSound };

/** What a person means to publish. Texts are in NFC and trimmed. */
export interface PostDraft {
  readonly blocks: readonly DraftBlock[];
  /** A lowercase BCP 47 tag. */
  readonly language?: string;
  /** Whether the post carries the paid-partnership label (posts protocol section 13). */
  readonly paidPartnership?: boolean;
}

/** Why a draft cannot be published: the code and the block at fault, from 0. */
export interface DraftFault {
  readonly code: ErrorCode;
  readonly block: number | null;
}

/** Why a text is not a recovery phrase. It never holds the text. */
export type PhraseFault =
  /** The word at `position`, from 1, is not in the word list. It is the first such word. */
  | { readonly kind: "wrong_word"; readonly position: number }
  /** There are not 24 words. Those before the 25th are all in the list. */
  | { readonly kind: "wrong_count" }
  /** 24 words of the list, of which at least one is wrong or in a wrong place. */
  | { readonly kind: "wrong_checksum" };

/** What `WhitespaceCrypto.readPhrase` found. The caller disposes of the root key. */
export type PhraseReading =
  | { readonly ok: true; readonly rootKey: RootKey }
  | { readonly ok: false; readonly fault: PhraseFault };

/** One block of a verified post. */
export interface PostBlock {
  readonly kind: "text" | "image" | "video" | "audio" | "unsupported";
  readonly typeCode: number;
  readonly text: string | null;
  /**
   * The content id, hex, of the original of an image, of a video's poster
   * or of a recording's cover. The other `image` fields are of the same one.
   */
  readonly imageOriginal: string | null;
  readonly aspectRatio: number | null;
  /** The description of an image, of a whole video or of a recording's cover. */
  readonly altText: string | null;
  /** The size in bytes of an image's original, from the verified manifest. */
  readonly imageSize: number | null;
  /**
   * The MIME type of an image's original, from the verified manifest, or
   * null for a type this version does not know.
   */
  readonly imageMediaType: string | null;
  /**
   * The provider ids, hex, the verified manifest names as the original's
   * locations, in its order. Empty for other blocks.
   */
  readonly imageLocations: readonly string[];
  /** The content id of a video's or a recording's original, hex. */
  readonly recordingOriginal: string | null;
  /** The size in bytes of that original, from the verified manifest. */
  readonly recordingSize: number | null;
  /** How long a video or a recording plays, as its creator signed it. */
  readonly durationMs: number | null;
  /** The size a video is shown at. */
  readonly width: number | null;
  readonly height: number | null;
  /** The title of a recording. */
  readonly title: string | null;
}

/** One object a player may load, from a derivation the hub signed. */
export interface DerivedObject {
  /** The content id, hex. */
  readonly contentId: string;
  readonly size: number;
  /** Whether it is a playlist, and no segment. */
  readonly playlist: boolean;
  /** The provider ids to fetch it from, hex, in order. Empty where the hub names them beside the derivation. */
  readonly locations: readonly string[];
}

/** A smaller version of an image of a post, from a derivation the hub signed. */
export interface ImageVersion {
  /** The content id of the image it was made of, hex: `imageOriginal` of a block. */
  readonly original: string;
  /** The content id, hex. */
  readonly contentId: string;
  readonly size: number;
  /** The media type code to decode it as. */
  readonly mediaType: number;
  readonly width: number;
  readonly height: number;
  /** As in `DerivedObject`. */
  readonly locations: readonly string[];
}

/** A post that passed the checks of posts protocol section 11. */
export interface VerifiedPost {
  readonly postId: Uint8Array;
  readonly postIdText: string;
  readonly account: Uint8Array;
  readonly accountText: string;
  readonly signerKeyId: Uint8Array;
  /** What the creator's device says. */
  readonly createdAt: UnixSeconds;
  /** When the hub first received the post. */
  readonly receivedAt: UnixSeconds;
  /** When the hub published the post. */
  readonly publishedAt: UnixSeconds;
  readonly language: string | null;
  readonly paidPartnership: boolean;
  /** The manifest id of a post with images, hex. */
  readonly manifestIdText: string | null;
  readonly blocks: readonly PostBlock[];
  /**
   * The date of the way back by mail that gave the account its root key, while
   * readers have to be told of it, or `null`. Show it wherever you show this:
   * nobody can prove that it is still the same person (directory protocol
   * section 8.8).
   */
  readonly cameBackAt: UnixSeconds | null;
}

/** What `ViewerState.verifyPost` checks. */
export interface PostToVerify {
  /** The publication record, as `GET /posts/{post_id}` returns it, decoded. */
  readonly record: Uint8Array;
  /** The post envelope, decoded. */
  readonly post: Uint8Array;
  /** The media manifest, for a post with images. */
  readonly manifest?: Uint8Array;
  /** Key standing answers for the signing device key. */
  readonly standings: readonly Uint8Array[];
  /** The post id the viewer asked for, if it asked for one. */
  readonly requestedPost?: Uint8Array;
  /** The account the viewer asked for, if it asked for one. */
  readonly requestedAccount?: Uint8Array;
}

function statement<B>(
  made: wasm.SignedStatement,
  keys: readonly (keyof B & string)[],
): SignedStatement<B> {
  try {
    return Object.freeze({ envelope: made.envelope, body: parse<B>(made.body, keys) });
  } finally {
    made.free();
  }
}

function signedPost(made: wasm.SignedPost): SignedPost {
  try {
    return Object.freeze({
      envelope: made.envelope,
      postId: made.postId,
      postIdText: made.postIdText,
      body: parse<NewPostBody>(made.body, ["post"]),
    });
  } finally {
    made.free();
  }
}

function signedComment(made: wasm.SignedComment): SignedComment {
  try {
    return Object.freeze({
      envelope: made.envelope,
      commentId: made.commentId,
      commentIdText: made.commentIdText,
      body: parse<NewCommentBody>(made.body, ["comment"]),
    });
  } finally {
    made.free();
  }
}

/** What the client core verified, without the mark that `ViewerState` puts on it. */
type Unmarked<T> = Omit<T, "cameBackAt">;

function verifiedComment(made: wasm.VerifiedComment): Unmarked<VerifiedComment> {
  try {
    const receivedAt = made.receivedAt;
    return Object.freeze({
      commentIdText: made.commentIdText,
      postIdText: made.postIdText,
      accountText: made.accountText,
      signerKeyId: made.signerKeyId,
      createdAt: unixSeconds(made.createdAt),
      receivedAt: receivedAt === undefined ? null : unixSeconds(receivedAt),
      language: made.language ?? null,
      text: made.text,
    });
  } finally {
    made.free();
  }
}

const sideCodes = { first: 1, second: 2 } as const;

/** The code of a side. A value that is none becomes 0, which the module refuses. */
function sideCode(side: TermsSide): number {
  return sideCodes[side] ?? 0;
}

function sideOf(code: number): TermsSide {
  return code === sideCodes.first ? "first" : "second";
}

function collaborationTerms(made: wasm.CollaborationTerms): CollaborationTerms {
  try {
    const parts = made.parts.map((part): TermsPart => {
      const { kind, by, lastDay, shows, price } = part;
      part.free();
      return Object.freeze({
        kind: kind === 1 ? "post" : "story",
        by: sideOf(by),
        lastDay,
        shows,
        price: price ?? null,
      });
    });
    const { payer, commissionRate, monthlyFee, lastStart } = made;
    return Object.freeze({
      termsIdText: made.termsIdText,
      requestText: made.requestText,
      number: made.number,
      accounts: Object.freeze({ first: made.firstText, second: made.secondText }),
      owner: sideOf(made.owner),
      answerDays: made.answerDays,
      changeRounds: made.changeRounds,
      publicDays: made.publicDays,
      sharesFigures: made.sharesFigures,
      title: made.title,
      agreed: made.agreed,
      parts: Object.freeze(parts),
      payment:
        payer === undefined || commissionRate === undefined
          ? null
          : Object.freeze({ payer: sideOf(payer), commissionRate }),
      monthly:
        monthlyFee === undefined
          ? null
          : Object.freeze({ fee: monthlyFee, lastStart: lastStart ?? null }),
    });
  } finally {
    made.free();
  }
}

function signedStory(made: wasm.SignedStory): SignedStory {
  try {
    return Object.freeze({
      envelope: made.envelope,
      storyId: made.storyId,
      storyIdText: made.storyIdText,
      body: parse<NewStoryBody>(made.body, ["story"]),
    });
  } finally {
    made.free();
  }
}

function derivedObjects(made: readonly wasm.DerivedObject[]): readonly DerivedObject[] {
  return Object.freeze(
    made.map((object) => {
      const { contentId, size, playlist, locations } = object;
      object.free();
      return Object.freeze({ contentId, size, playlist, locations: Object.freeze(locations) });
    }),
  );
}

function storyWords(code: number | undefined, text: string | undefined): StoryWords | null {
  if (code === undefined || text === undefined) return null;
  for (const place of ["top", "middle", "bottom"] as const) {
    if (wordsPlaces[place] === code) return Object.freeze({ place, text });
  }
  throw new CryptoError("unexpected");
}

function verifiedStory(module: Module, made: wasm.VerifiedStory): Unmarked<VerifiedStory> {
  try {
    let content: VerifiedStoryContent;
    if (made.video !== undefined) {
      content = Object.freeze({ ...postBlock(module, made.video), kind: "video" as const });
    } else if (made.kind === "image") {
      const manifestIdText = made.manifestIdText;
      const imageOriginal = made.imageOriginal;
      const aspectRatio = made.aspectRatio;
      const mediaTypeCode = made.imageMediaType;
      const imageSize = made.imageSize;
      if (
        manifestIdText === undefined ||
        imageOriginal === undefined ||
        aspectRatio === undefined ||
        mediaTypeCode === undefined ||
        imageSize === undefined
      ) {
        throw new CryptoError("unexpected");
      }
      content = Object.freeze({
        kind: "image" as const,
        manifestIdText,
        imageOriginal,
        aspectRatio,
        altText: made.altText ?? null,
        imageSize,
        imageMediaType: module.mediaTypeMime(mediaTypeCode) ?? null,
        imageLocations: Object.freeze([...made.imageLocations]),
      });
    } else {
      content = Object.freeze({ kind: "text" as const, text: made.text });
    }
    return Object.freeze({
      storyIdText: made.storyIdText,
      accountText: made.accountText,
      createdAt: unixSeconds(made.createdAt),
      receivedAt: unixSeconds(made.receivedAt),
      publishedAt: unixSeconds(made.publishedAt),
      expiresAt: unixSeconds(made.expiresAt),
      language: made.language ?? null,
      paidPartnership: made.paidPartnership,
      content,
      words: storyWords(made.wordsPlace, made.wordsText),
      mentioned: made.mentionedText ?? null,
      hasMention: made.hasMention,
    });
  } finally {
    made.free();
  }
}

function signedManifest(made: wasm.SignedManifest): SignedManifest {
  try {
    return Object.freeze({
      envelope: made.envelope,
      manifestId: made.manifestId,
      manifestIdText: made.manifestIdText,
      body: parse<NewManifestBody>(made.body, ["manifest"]),
    });
  } finally {
    made.free();
  }
}

/** A whole number of bytes a JavaScript number holds exactly. */
function byteCount(value: number): number {
  if (typeof value !== "number" || !Number.isSafeInteger(value) || value < 0) {
    throw new CryptoError("invalid_input");
  }
  return value;
}

/** A count of pixels or milliseconds the module takes: a whole number below 2^32. */
function pixels(value: number): number {
  if (typeof value !== "number" || !Number.isInteger(value) || value < 0 || value > 0xffffffff) {
    throw new CryptoError("invalid_input");
  }
  return value;
}

/** Builds the module's draft. The caller frees it. */
function moduleDraft(module: Module, draft: PostDraft): wasm.PostDraft {
  const language = draft.language === undefined ? undefined : wellFormed(draft.language);
  const made = new module.PostDraft(language, draft.paidPartnership ?? false);
  try {
    for (const block of draft.blocks) {
      switch (block.kind) {
        case "text":
          made.addText(wellFormed(block.text));
          break;
        case "image": {
          const args = imageArgs(module, block.image);
          call(() =>
            made.addImage(
              args.contentId,
              args.size,
              args.mediaTypeCode,
              args.width,
              args.height,
              args.ratio,
              args.altText,
            ),
          );
          break;
        }
        case "video": {
          const { video } = block;
          made.addVideo(
            plainCopy(video.contentId),
            byteCount(video.size),
            pixels(video.width),
            pixels(video.height),
            pixels(video.durationMillis),
            wellFormed(video.altText ?? ""),
            plainCopy(video.poster),
            byteCount(video.posterSize),
          );
          break;
        }
        case "sound": {
          const { sound } = block;
          made.addSound(
            plainCopy(sound.contentId),
            byteCount(sound.size),
            pixels(sound.durationMillis),
            wellFormed(sound.title),
            sound.cover && plainCopy(sound.cover.contentId),
            byteCount(sound.cover?.size ?? 0),
            wellFormed(sound.cover?.altText ?? ""),
          );
          break;
        }
      }
    }
    return made;
  } catch (error) {
    made.free();
    throw error;
  }
}

/** The fields of `image` as the WASM adapter takes them. */
function imageArgs(module: Module, image: DraftImage) {
  // A MIME type the protocol does not name is not an image type.
  const code = module.mediaTypeCode(wellFormed(image.mediaType)) ?? 0xffff;
  const ratio = image.aspectRatio;
  if (!Number.isInteger(ratio) || ratio < 0 || ratio > 255) {
    throw new CryptoError("invalid_input");
  }
  return {
    contentId: plainCopy(image.contentId),
    size: byteCount(image.size),
    mediaTypeCode: code,
    width: pixels(image.width),
    height: pixels(image.height),
    ratio,
    altText: wellFormed(image.altText ?? ""),
  };
}

/** Runs `use` with the module's draft of `draft`, then frees it. */
function withDraft<T>(module: Module, draft: PostDraft, use: (made: wasm.PostDraft) => T): T {
  const made = moduleDraft(module, draft);
  try {
    return use(made);
  } finally {
    made.free();
  }
}

/** Runs `use` with the module's draft of `draft`, then frees it. */
function withStoryDraft<T>(
  module: Module,
  draft: StoryDraft,
  use: (made: wasm.StoryDraft) => T,
): T {
  const { language, words, mention } = draft;
  const tag = language === undefined ? undefined : wellFormed(language);
  const made = new module.StoryDraft(tag, draft.paidPartnership ?? false);
  try {
    if (words !== undefined) made.setWords(wordsPlaces[words.place], wellFormed(words.text));
    if (mention !== undefined) made.setMention(fromHex(mention));
    if (draft.forApproval === true) made.setForApproval();
    return use(made);
  } finally {
    made.free();
  }
}

function blockKind(kind: string): PostBlock["kind"] {
  switch (kind) {
    case "text":
    case "image":
    case "video":
    case "audio":
      return kind;
    default:
      return "unsupported";
  }
}

/** What the module says of one block. Frees it. */
function postBlock(module: Module, block: wasm.PostBlock): PostBlock {
  try {
    const mediaType = block.imageMediaType;
    return Object.freeze({
      kind: blockKind(block.kind),
      typeCode: block.typeCode,
      text: block.text ?? null,
      imageOriginal: block.imageOriginal ?? null,
      aspectRatio: block.aspectRatio ?? null,
      altText: block.altText ?? null,
      imageSize: block.imageSize ?? null,
      imageMediaType: mediaType === undefined ? null : (module.mediaTypeMime(mediaType) ?? null),
      imageLocations: Object.freeze([...block.imageLocations]),
      recordingOriginal: block.recordingOriginal ?? null,
      recordingSize: block.recordingSize ?? null,
      durationMs: block.durationMs ?? null,
      width: block.width ?? null,
      height: block.height ?? null,
      title: block.title ?? null,
    });
  } finally {
    block.free();
  }
}

function verifiedPost(module: Module, made: wasm.VerifiedPost): Unmarked<VerifiedPost> {
  try {
    const blocks = made.blocks.map((block) => postBlock(module, block));
    return Object.freeze({
      postId: made.postId,
      postIdText: made.postIdText,
      account: made.account,
      accountText: made.accountText,
      signerKeyId: made.signerKeyId,
      // The module refuses times past `maxUnixSeconds`, and this checks
      // again before the brand is given.
      createdAt: unixSeconds(made.createdAt),
      receivedAt: unixSeconds(made.receivedAt),
      publishedAt: unixSeconds(made.publishedAt),
      language: made.language ?? null,
      paidPartnership: made.paidPartnership,
      manifestIdText: made.manifestIdText ?? null,
      blocks: Object.freeze(blocks),
    });
  } finally {
    made.free();
  }
}

/** What `RootKey.change` signs. */
export interface RootKeyChange {
  readonly account: Uint8Array;
  readonly hubRootKey: Uint8Array;
  /** The root key that takes over. It signs the change too. */
  readonly newRootKey: RootKey;
  /** The envelope of the account's change before this one, or `null`. */
  readonly previous: Uint8Array | null;
  /** The key ids of the devices that go on, at least one. */
  readonly keep: readonly Uint8Array[];
  /**
   * The key ids of the devices that end but whose earlier posts stay valid.
   * Nothing that a device in neither list signed verifies any more.
   */
  readonly end: readonly Uint8Array[];
  readonly signedAt: UnixSeconds;
}

/**
 * What `RootKey.replaceLost` signs: a `RootKeyChange` of an organisation, with
 * its voice keys for devices, that the lost root key does not sign.
 */
export interface RootKeyReplacement extends Omit<RootKeyChange, "newRootKey"> {
  /** The encoded root key that was lost. */
  readonly oldRootKey: Uint8Array;
}

/** What `RootKey.recover` signs, for a person who lost the root key and every device. */
export interface RootKeyRecovery extends Omit<RootKeyReplacement, "keep" | "end"> {
  /** The key ids of all devices that no earlier change ended. */
  readonly end: readonly Uint8Array[];
  /** The last consent of the lost root key, as the hub gave it out. */
  readonly consent: Uint8Array;
}

/** What `RootKey.signRecoveryConsent` made, for the hub. */
export interface NewRecoveryConsent {
  readonly envelope: Uint8Array;
  /**
   * For the hub and for nobody else. `null` without an address. The caller
   * wipes it with `fill(0)` once the hub has it.
   */
  readonly salt: Uint8Array | null;
}

/**
 * An account root key. It reserves the account, certifies device keys and
 * revokes them. Its secret stays in WebAssembly memory: the only ways out are
 * `exportForDeviceStorage` and `phrase`.
 */
export class RootKey {
  #key: wasm.RootKey;

  /** @internal */
  constructor(given: symbol, key: wasm.RootKey) {
    check(given);
    this.#key = key;
  }

  /** The encoded ML-DSA-87 verifying key. */
  get verifyingKey(): Uint8Array {
    return call(() => this.#key.verifyingKey());
  }

  /** The key id, 32 bytes. */
  get keyId(): Uint8Array {
    return call(() => this.#key.keyId());
  }

  /**
   * The secret key in its stored form, for the device's key storage. Only
   * this call and `phrase` give out the secret. Wipe the array with
   * `fill(0)` once it is stored.
   */
  exportForDeviceStorage(): Uint8Array {
    return call(() => this.#key.exportForDeviceStorage());
  }

  /**
   * The recovery phrase of this key: 24 words with one space between them
   * (identity protocol section 6.1). Whoever has these words has the
   * account. Show them to the account holder and put them nowhere else: a
   * JavaScript string cannot be wiped.
   */
  phrase(): string {
    const bytes = call(() => this.#key.phrase());
    try {
      return new TextDecoder().decode(bytes);
    } finally {
      bytes.fill(0);
    }
  }

  /** The body of `POST /identity/reservations`. */
  reservationBody(): ReservationBody {
    return parse<ReservationBody>(
      call(() => this.#key.reservationBody()),
      ["root_key"],
    );
  }

  /** Certifies `deviceKey` (from `Session.deviceKey`) for `account`. */
  certifyDevice(account: Uint8Array, deviceKey: Uint8Array, issuedAt: UnixSeconds): Uint8Array {
    const time = unixSeconds(issuedAt);
    return call(() => this.#key.certifyDevice(account, deviceKey, time));
  }

  /** Revokes a device key. The result is the body of `POST .../revocations`. */
  revokeDevice(
    account: Uint8Array,
    deviceKeyId: Uint8Array,
    signedAt: UnixSeconds,
  ): SignedStatement<NewRevocationBody> {
    const time = unixSeconds(signedAt);
    const made = call(() => this.#key.revokeDevice(account, deviceKeyId, time));
    return statement<NewRevocationBody>(made, ["revocation"]);
  }

  /**
   * Signs, with this root key and `newRootKey`, that `newRootKey` takes over
   * `account` (identity protocol section 9.6). Returns the envelope.
   */
  change(input: RootKeyChange): Uint8Array {
    const time = unixSeconds(input.signedAt);
    return call(() =>
      this.#key.change(
        input.account,
        input.hubRootKey,
        input.newRootKey.#key,
        input.previous ?? undefined,
        [...input.keep],
        [...input.end],
        time,
      ),
    );
  }

  /**
   * Signs, with this root key alone, that it takes the place of the lost one
   * of an organisation (identity protocol section 20.6). Returns the envelope.
   */
  replaceLost(input: RootKeyReplacement): Uint8Array {
    const time = unixSeconds(input.signedAt);
    return call(() =>
      this.#key.replaceLost(
        input.account,
        input.hubRootKey,
        input.oldRootKey,
        input.previous ?? undefined,
        [...input.keep],
        [...input.end],
        time,
      ),
    );
  }

  /**
   * Signs which mail address the account has, after `before`, or with `null`
   * that it has none (identity protocol section 23.1). `text` is the address as
   * the person typed it, and `wayBack` says whether somebody who reads its mail
   * may give the account a new root key. A new root key signs one too, with the
   * consent of the old one as `before`.
   */
  signRecoveryConsent(input: {
    readonly before: RecoveryConsent;
    readonly address: { readonly text: string; readonly wayBack: boolean } | null;
    readonly signedAt: UnixSeconds;
  }): NewRecoveryConsent {
    const { before, address } = input;
    const text = address === null ? undefined : wellFormed(address.text);
    const time = unixSeconds(input.signedAt);
    const made = before.use((consent) =>
      this.#key.signRecoveryConsent(consent, text, address?.wayBack ?? false, time),
    );
    return freed(made, ({ envelope, salt }) => Object.freeze({ envelope, salt: salt ?? null }));
  }

  /**
   * Signs, with this new root key, that it takes over the account of a person
   * who lost the old one (identity protocol section 23.2). Returns the
   * envelope. A consent that does not allow it fails here: with `malformed` if
   * the way back is off, and with `wrong_signer` if another root key signed it.
   */
  recover(input: RootKeyRecovery): Uint8Array {
    const time = unixSeconds(input.signedAt);
    return call(() =>
      this.#key.recover(
        input.account,
        input.hubRootKey,
        input.oldRootKey,
        input.previous ?? undefined,
        [...input.end],
        input.consent,
        time,
      ),
    );
  }

  /**
   * Asks the hub whose root key is `hubRootKey` to delete `account`. The
   * result is the body of `POST /identity/accounts/{account}/deletion`. The
   * hub takes it only within 300 seconds of `signedAt`, so sign anew for
   * each attempt.
   */
  deleteAccount(
    account: Uint8Array,
    hubRootKey: Uint8Array,
    signedAt: UnixSeconds,
  ): SignedStatement<NewAccountDeletionBody> {
    const time = unixSeconds(signedAt);
    const made = call(() => this.#key.deleteAccount(account, hubRootKey, time));
    return statement<NewAccountDeletionBody>(made, ["deletion"]);
  }

  /**
   * The public half of the key pair that opens the account's backups, which
   * the recovery phrase gives (messaging protocol section 11.2).
   */
  get backupKey(): Uint8Array {
    return call(() => this.#key.backupKey());
  }

  /**
   * Signs that the devices of `account` seal their backups to `backupKey`.
   * `number` is 1 for the first statement of this root key, and one more than
   * that of the last one after it. The result is the body of
   * `PUT /identity/backup-key`.
   */
  signBackupKey(
    account: Uint8Array,
    number: number,
    signedAt: UnixSeconds,
  ): SignedStatement<NewBackupKeyBody> {
    const time = unixSeconds(signedAt);
    const made = call(() => this.#key.signBackupKey(account, number, time));
    return statement<NewBackupKeyBody>(made, ["statement"]);
  }

  /**
   * The keys that open the backups of `account`, whose root key this is:
   * `backupKey` and those of the root keys before it. `earlier` is what the hub
   * keeps sealed of them, or `null`. If it does not open, this throws
   * (`bad_signature`, `wrong_signer`, `wrong_account`), and the call with
   * `null` still gives this root key's own.
   */
  backupKeys(account: Uint8Array, earlier: Uint8Array | null): BackupKeys {
    return new BackupKeys(
      token,
      call(() => this.#key.backupKeys(account, earlier)),
    );
  }

  /**
   * Signs the list of openers that follows `before` (identity protocol section
   * 21.4): those of it that `keep` names by id, and `add`. Seals this root key
   * to each opener whose copy the hub does not have: to `add`, and to every one
   * if `before` is of another root key. So the same call adds an opener,
   * removes one, and takes those that stay along to a new root key.
   *
   * Call it only because the person changes something, after they saw every
   * opener of `before`. An `add` that was made for another root key fails with
   * `opener_mismatch`.
   */
  signOpeners(input: {
    readonly before: OpenerList;
    readonly keep: readonly Uint8Array[];
    readonly add: OpenerEntry | null;
    readonly signedAt: UnixSeconds;
  }): SignedOpenerList {
    const { before, add } = input;
    const keep = [...input.keep];
    const time = unixSeconds(input.signedAt);
    const made = before.use((list) =>
      add === null
        ? this.#key.signOpeners(list, keep, time)
        : add.use((entry) => this.#key.signOpenersWith(list, keep, entry, time)),
    );
    try {
      return Object.freeze({
        envelope: made.envelope,
        shares: made.shares.map((sealed) =>
          freed(sealed, ({ id, share }) => Object.freeze({ id, share })),
        ),
      });
    } finally {
      made.free();
    }
  }

  /**
   * @internal For `OfferedDevice.approve` and `BackupKeys.sealFor`.
   */
  use<T>(run: (key: wasm.RootKey) => T): T {
    return call(() => run(this.#key));
  }

  /**
   * @internal Opens the index of a backup and checks that `deviceKey`, a key
   * that acts or acted for `account`, signed it. The result is for
   * `Messenger.readIndex`. An index sealed to the key of another phrase fails
   * with `bad_signature`.
   */
  openBackup(
    sealed: Uint8Array,
    deviceKey: Uint8Array,
    account: Uint8Array,
    now: UnixSeconds,
  ): Uint8Array {
    const time = unixSeconds(now);
    return call(() => this.#key.openBackup(sealed, deviceKey, account, time));
  }

  /** Disposal frees the underlying handle, after which operations that require it fail. */
  dispose(): void {
    this.#key.free();
  }

  toJSON(): { readonly type: "RootKey"; readonly keyId: string } {
    return { type: "RootKey", keyId: toHex(this.keyId) };
  }

  [inspect](): string {
    return `RootKey { keyId: ${toHex(this.keyId)} }`;
  }
}

/**
 * A staff member's key (staff protocol section 1). It signs staff requests
 * and nothing else: it has no `signer()` for `createApiClient`, only
 * `staffSigner`, whose result only `StaffClient` takes. Its secret stays in
 * WebAssembly memory: the only way out is `exportForDeviceStorage`.
 */
export class StaffKey {
  #key: wasm.StaffKey;

  /** @internal */
  constructor(given: symbol, key: wasm.StaffKey) {
    check(given);
    this.#key = key;
  }

  /**
   * The verifying key as an owner sends it in `POST /staff/members` or puts
   * it into `WS_STAFF_FIRST_OWNER_KEY`: base64url without padding.
   */
  get verifyingKeyText(): string {
    return call(() => this.#key.verifyingKeyText());
  }

  /** The key id, 32 bytes. */
  get keyId(): Uint8Array {
    return call(() => this.#key.keyId());
  }

  /**
   * The secret key in its stored form, for the device's key storage. This is
   * the one call that gives out secret bytes. Wipe the array with `fill(0)`
   * once it is stored.
   */
  exportForDeviceStorage(): Uint8Array {
    return call(() => this.#key.exportForDeviceStorage());
  }

  /**
   * A signer for the staff member `staffId` (32 lowercase hex digits, which
   * the hub answered at enrolment) at the hub whose encoded ML-DSA-87 root
   * key is `hubRootKey`. It reads `clock` once per request. The key must
   * stay alive as long as the signer is used.
   */
  staffSigner(options: {
    readonly hubRootKey: Uint8Array;
    readonly staffId: string;
    readonly clock?: Clock;
  }): StaffSigner {
    const hub = plainCopy(options.hubRootKey);
    const { staffId, clock = systemClock } = options;
    if (typeof staffId !== "string" || !/^[0-9a-f]{32}$/.test(staffId)) {
      throw new CryptoError("invalid_input");
    }
    const staff = fromHex(staffId);
    return new StaffSigner(token, (input) => {
      const method = wellFormed(input.method);
      const path = wellFormed(input.path);
      const rawQuery = wellFormed(input.rawQuery);
      const time = unixSeconds(clock());
      return call(() =>
        this.#key.signRequest(hub, staff, method, path, rawQuery, input.body, time),
      );
    });
  }

  /** Disposal frees the underlying handle, after which operations that require it fail. */
  dispose(): void {
    this.#key.free();
  }

  toJSON(): { readonly type: "StaffKey"; readonly keyId: string } {
    return { type: "StaffKey", keyId: toHex(this.keyId) };
  }

  [inspect](): string {
    return `StaffKey { keyId: ${toHex(this.keyId)} }`;
  }
}

/**
 * Signs staff requests for one staff member at one hub. It is an object with
 * a private field, not a `Signer` function, so `createApiClient` does not
 * take it and no account operation can be signed with it; `StaffClient`
 * takes only this, so no account's `Session.signer()` reaches a staff route.
 */
export class StaffSigner {
  readonly #sign: (input: SignatureInput) => string;

  /** @internal */
  constructor(given: symbol, sign: (input: SignatureInput) => string) {
    check(given);
    this.#sign = sign;
  }

  /** The value of the `Whitespace-Signature` header for one staff request. */
  sign(input: SignatureInput): string {
    return this.#sign(input);
  }
}

/**
 * A locally generated device key fixed to one account and to the audience
 * derived from the configured hub root key. It signs requests, posts and its
 * own sign-out, and builds enrolment bodies from verified certificates.
 */
export class Session {
  #session: wasm.Session;
  #module: Module;

  /** @internal */
  constructor(given: symbol, session: wasm.Session, module: Module) {
    check(given);
    this.#session = session;
    this.#module = module;
  }

  /** The account id, 16 bytes. */
  get account(): Uint8Array {
    return call(() => this.#session.account());
  }

  /** The account id, 32 lowercase hex digits. */
  get accountText(): string {
    return call(() => this.#session.accountText());
  }

  /** The audience of signed requests: the key id of the hub root key. */
  get audience(): Uint8Array {
    return call(() => this.#session.audience());
  }

  /** The encoded ML-DSA-65 device verifying key, for `RootKey.certifyDevice`. */
  get deviceKey(): Uint8Array {
    return call(() => this.#session.deviceKey());
  }

  get deviceKeyId(): Uint8Array {
    return call(() => this.#session.deviceKeyId());
  }

  /** @internal The conversations of this device, from the rows of its `MessageStore`. */
  openMessenger(
    open: OpenMessenger,
    rows: ReadonlyMap<string, Uint8Array>,
    deviceTime: UnixSeconds,
  ): Messenger {
    const [names, values] = [[...rows.keys()], [...rows.values()]];
    return call(() => open(this.#session, names, values, BigInt(deviceTime)));
  }

  /**
   * The receiving key of this device (identity protocol section 20.3), the
   * envelope for `PUT /identity/receiving-key`. It comes from the device key,
   * so it is the same on every call.
   */
  receivingKey(issuedAt: UnixSeconds): Uint8Array {
    const time = unixSeconds(issuedAt);
    return call(() => this.#session.receivingKey(time));
  }

  /**
   * Opens a share of a key of `organisation` that is sealed to this device
   * (identity protocol section 20.4). `expected` is the root key pinned for
   * the organisation, or a voice key that this root key certified. A share
   * sealed to another device fails with `bad_signature`, one of another key
   * with `wrong_signer`.
   */
  openShare(organisation: Uint8Array, expected: Uint8Array, share: Uint8Array): OrganisationKey {
    return new OrganisationKey(
      token,
      call(() => this.#session.openShare(organisation, expected, share)),
      this.#module,
    );
  }

  /**
   * Asks the other devices of the account to add `opener`, for a device that
   * has no opener at hand (identity protocol section 21.6). Returns the
   * envelope. It adds nothing by itself.
   */
  requestOpener(opener: OpenerEntry, signedAt: UnixSeconds): Uint8Array {
    const time = unixSeconds(signedAt);
    return opener.use((entry) => this.#session.requestOpener(entry, time));
  }

  /** @internal For the calls of an `OrganisationKey` that take the device. */
  use<T>(run: (session: wasm.Session) => T): T {
    return call(() => run(this.#session));
  }

  /** True after a successful `signOut`: this handle's device key is gone. */
  get isSignedOut(): boolean {
    return call(() => this.#session.isSignedOut());
  }

  /**
   * The secret device key in its stored form, with the account and the hub.
   * Wipe the array with `fill(0)` once it is stored.
   */
  exportForDeviceStorage(): Uint8Array {
    return call(() => this.#session.exportForDeviceStorage());
  }

  /** The value of the `Whitespace-Signature` header for one request. */
  signRequest(input: SignatureInput, deviceTime: UnixSeconds): string {
    const method = wellFormed(input.method);
    const path = wellFormed(input.path);
    const rawQuery = wellFormed(input.rawQuery);
    const time = unixSeconds(deviceTime);
    return call(() => this.#session.signRequest(method, path, rawQuery, input.body, time));
  }

  /**
   * A signer for `createApiClient`. The signer reads `clock` once each time
   * it is invoked. The session must stay alive as long as the client uses
   * it.
   */
  signer(clock: Clock = systemClock): Signer {
    return (input) => this.signRequest(input, clock());
  }

  /**
   * The body of `POST /identity/accounts`, for the first device. It checks
   * the certificate first: signed by `rootKey`, for this account and this
   * device key.
   */
  createAccountBody(
    certificate: Uint8Array,
    rootKey: Uint8Array,
    deviceTime: UnixSeconds,
  ): NewAccountBody {
    return parse<NewAccountBody>(
      call(() => this.#session.createAccountBody(certificate, rootKey, unixSeconds(deviceTime))),
      ["account", "certificate"],
    );
  }

  /** The body of `POST /identity/accounts/{account}/certificates`. */
  addDeviceBody(
    certificate: Uint8Array,
    rootKey: Uint8Array,
    deviceTime: UnixSeconds,
  ): NewCertificateBody {
    return parse<NewCertificateBody>(
      call(() => this.#session.addDeviceBody(certificate, rootKey, unixSeconds(deviceTime))),
      ["certificate"],
    );
  }

  /**
   * Signs the media manifest of the draft's originals, each at the provider
   * `provider` (32 bytes): the hub's hosted provider, from a grant. The
   * draft's checks run first. Sign once per draft and keep the result: a
   * resent registration and `signPost` need the same bytes.
   */
  signManifest(draft: PostDraft, provider: Uint8Array, createdAt: UnixSeconds): SignedManifest {
    const time = unixSeconds(createdAt);
    const id = plainCopy(provider);
    return withDraft(this.#module, draft, (made) =>
      signedManifest(call(() => this.#session.signManifest(made, id, time))),
    );
  }

  /**
   * Signs the post of `draft`, the one way to sign a post. A draft with
   * originals needs `manifest`, the envelope `signManifest` of this session
   * returned for the same originals; a draft of text alone takes none. The
   * draft's checks run first, then those of the manifest. Text with a lone
   * surrogate fails with `invalid_input`.
   */
  signPost(
    draft: PostDraft,
    options: { readonly manifest?: Uint8Array; readonly createdAt: UnixSeconds },
  ): SignedPost {
    const time = unixSeconds(options.createdAt);
    const manifest = options.manifest === undefined ? undefined : plainCopy(options.manifest);
    return withDraft(this.#module, draft, (made) =>
      signedPost(call(() => this.#session.signPost(made, manifest, time))),
    );
  }

  /**
   * Signs a comment on the post `postId` (33 bytes), after the hub's
   * publish rule of comments protocol section 8. Keep the result until the
   * hub answers: a resend must carry the same bytes, which name the same
   * comment. Text with a lone surrogate fails with `invalid_input`.
   */
  signComment(
    postId: Uint8Array,
    text: string,
    options: { readonly language?: string; readonly createdAt: UnixSeconds },
  ): SignedComment {
    const time = unixSeconds(options.createdAt);
    const post = plainCopy(postId);
    const words = wellFormed(text);
    const language = options.language === undefined ? undefined : wellFormed(options.language);
    return signedComment(call(() => this.#session.signComment(post, words, language, time)));
  }

  /**
   * Signs the terms of a collaboration for `side` and returns the envelope.
   * `terms` are the bytes that `WhitespaceCrypto.readTerms` read for the
   * screen on which the person agrees. Terms that nobody may sign fail with
   * the codes of collaborations protocol section 6.
   */
  signTerms(
    terms: Uint8Array,
    side: TermsSide,
    options: { readonly signedAt: UnixSeconds },
  ): Uint8Array {
    const time = unixSeconds(options.signedAt);
    const bytes = plainCopy(terms);
    return call(() => this.#session.signTerms(bytes, sideCode(side), time));
  }

  /**
   * Signs the manifest of one original for an image story at `provider`
   * (32 bytes). The manifest expires at `createdAt` plus 86400 seconds.
   * Sign once per story attempt and pass the result to `signImageStory`.
   */
  signStoryManifest(
    image: DraftImage,
    provider: Uint8Array,
    createdAt: UnixSeconds,
  ): SignedManifest {
    const time = unixSeconds(createdAt);
    const id = plainCopy(provider);
    const args = imageArgs(this.#module, image);
    return signedManifest(
      call(() =>
        this.#session.signStoryManifest(
          args.contentId,
          args.size,
          args.mediaTypeCode,
          args.width,
          args.height,
          args.ratio,
          args.altText,
          id,
          time,
        ),
      ),
    );
  }

  /**
   * Signs an image story that names the manifest and its original. The
   * manifest must be from `signStoryManifest` of this session. The hub's
   * publish rule runs first, so a text the hub would refuse is not signed.
   */
  signImageStory(
    image: DraftImage,
    manifest: Uint8Array,
    options: StoryDraft & { readonly createdAt: UnixSeconds },
  ): SignedStory {
    const time = unixSeconds(options.createdAt);
    const bytes = plainCopy(manifest);
    const args = imageArgs(this.#module, image);
    return withStoryDraft(this.#module, options, (draft) =>
      signedStory(
        call(() =>
          this.#session.signImageStory(
            args.contentId,
            args.size,
            args.mediaTypeCode,
            args.width,
            args.height,
            args.ratio,
            args.altText,
            bytes,
            draft,
            time,
          ),
        ),
      ),
    );
  }

  /**
   * Signs the manifest of a video and its poster for a video story at
   * `provider`, as `signStoryManifest` does for an image.
   */
  signVideoStoryManifest(
    video: DraftVideo,
    provider: Uint8Array,
    createdAt: UnixSeconds,
  ): SignedManifest {
    const time = unixSeconds(createdAt);
    const id = plainCopy(provider);
    return withDraft(this.#module, { blocks: [{ kind: "video", video }] }, (draft) =>
      signedManifest(call(() => this.#session.signVideoStoryManifest(draft, id, time))),
    );
  }

  /**
   * Signs a video story that names `manifest`, which must be from
   * `signVideoStoryManifest` of this session, as `signImageStory` does for
   * an image.
   */
  signVideoStory(
    video: DraftVideo,
    manifest: Uint8Array,
    options: Parameters<Session["signImageStory"]>[2],
  ): SignedStory {
    const time = unixSeconds(options.createdAt);
    const bytes = plainCopy(manifest);
    return withDraft(this.#module, { blocks: [{ kind: "video", video }] }, (content) =>
      withStoryDraft(this.#module, options, (draft) =>
        signedStory(call(() => this.#session.signVideoStory(content, bytes, draft, time))),
      ),
    );
  }

  /**
   * Signs a text story, after the hub's publish rule. The hub publishes it
   * only while its clock is less than 300 seconds past `createdAt`, so
   * sign when sending, keep the result for a resend after a lost answer,
   * and sign anew after an `expired` refusal. Text with a lone surrogate
   * fails with `invalid_input`.
   */
  signStory(text: string, options: StoryDraft & { readonly createdAt: UnixSeconds }): SignedStory {
    const time = unixSeconds(options.createdAt);
    const words = wellFormed(text);
    return withStoryDraft(this.#module, options, (draft) =>
      signedStory(call(() => this.#session.signStory(words, draft, time))),
    );
  }

  /**
   * @internal Signs an index that `Messenger.writeIndex` made, and seals it to
   * the key of `ViewerState.backupKey`.
   */
  sealBackup(index: Uint8Array, backupKey: Uint8Array): Uint8Array {
    return call(() => this.#session.sealBackup(index, backupKey));
  }

  /**
   * Signs the sign-out statement. The result is the body of
   * `POST /identity/accounts/{account}/sign-outs`.
   *
   * `Session.signOut` signs the statement and immediately drops this
   * handle's device key. After the hub accepts the statement,
   * `markSignedOut` can remove the stored device key from a finalized
   * record while retaining the root key. Other in-memory handles require
   * their own disposal.
   */
  signOut(deviceTime: UnixSeconds): SignedStatement<NewSignOutBody> {
    const time = unixSeconds(deviceTime);
    const made = call(() => this.#session.signOut(time));
    return statement<NewSignOutBody>(made, ["sign_out"]);
  }

  /** Disposal frees the underlying handle, after which operations that require it fail. */
  dispose(): void {
    this.#session.free();
  }

  toJSON(): { readonly type: "Session"; readonly account: string; readonly deviceKeyId: string } {
    return { type: "Session", account: this.accountText, deviceKeyId: toHex(this.deviceKeyId) };
  }

  [inspect](): string {
    return `Session { account: ${this.accountText}, deviceKeyId: ${toHex(this.deviceKeyId)} }`;
  }
}

/**
 * The root key or the voice key of an organisation (identity protocol section
 * 20.1). It gives its secret out only as a share that one device opens. A
 * `RootKey` and a `Session` have no such call, so a person's own keys cannot be
 * shared by mistake. But `rootKey()` and `session()` return ordinary handles,
 * whose `exportForDeviceStorage` and `phrase` give out the organisation's key.
 * An app must neither store nor show those.
 */
export class OrganisationKey {
  #key: wasm.OrganisationKey;
  #module: Module;

  /** @internal */
  constructor(given: symbol, key: wasm.OrganisationKey, module: Module) {
    check(given);
    this.#key = key;
    this.#module = module;
  }

  /** The encoded verifying key. */
  get verifyingKey(): Uint8Array {
    return call(() => this.#key.verifyingKey());
  }

  /** The key id, 32 bytes. */
  get keyId(): Uint8Array {
    return call(() => this.#key.keyId());
  }

  /**
   * The root key, to certify and revoke voice keys. Never store or show what it
   * exports. A voice key fails with `wrong_key_kind`.
   */
  rootKey(): RootKey {
    return new RootKey(
      token,
      call(() => this.#key.rootKey()),
    );
  }

  /**
   * A session that acts for the organisation with its voice key, on the hub of
   * `device`. Never store what it exports. A root key fails with
   * `wrong_key_kind`.
   */
  session(device: Session): Session {
    return new Session(
      token,
      device.use((own) => this.#key.session(own)),
      this.#module,
    );
  }

  /**
   * The key as a share that only `device` opens, for the device's storage. The
   * hub takes the same bytes as the share of this device.
   */
  shareWithSelf(device: Session): Uint8Array {
    return device.use((own) => this.#key.shareWithSelf(own));
  }

  /**
   * The key as a share for one device of `account` (identity protocol section
   * 20.4). A person must have confirmed whose account it is. Fails unless the
   * root key that `viewer` pinned for the account certified the device of
   * `standing`, nothing revoked it, and it signed `receivingKey`.
   */
  shareWith(input: {
    readonly viewer: ViewerState;
    readonly account: Uint8Array;
    readonly standing: Uint8Array;
    readonly receivingKey: Uint8Array;
  }): Uint8Array {
    const { account, standing, receivingKey } = input;
    return input.viewer.use((state, now) =>
      this.#key.shareWith(state, account, standing, receivingKey, now),
    );
  }

  /** Disposal frees the underlying handle, after which operations that require it fail. */
  dispose(): void {
    this.#key.free();
  }

  toJSON(): { readonly type: "OrganisationKey"; readonly keyId: string } {
    return { type: "OrganisationKey", keyId: toHex(this.keyId) };
  }

  [inspect](): string {
    return `OrganisationKey { keyId: ${toHex(this.keyId)} }`;
  }
}

/** An opener as a person reads it in the list. */
export interface OpenerInfo {
  /** The `id` of its `Opener`. */
  readonly id: Uint8Array;
  /** The credential id of a passkey, or `null` for a key file. */
  readonly credentialId: Uint8Array | null;
  /** The name that whoever made it chose. Show it as such. */
  readonly name: string;
  /** The day it was made, by that device's clock, in days since 1970 in UTC. */
  readonly madeOn: number;
}

/** The copy of the root key for the opener `id`, which only this opener opens. */
export interface SealedToOpener {
  readonly id: Uint8Array;
  readonly share: Uint8Array;
}

/** A new list of openers, with the copies that the hub does not have yet. */
export interface SignedOpenerList {
  readonly envelope: Uint8Array;
  readonly shares: readonly SealedToOpener[];
}

/** An account that an opener opened on a device that knew nothing of it. */
export interface OpenedAccount {
  readonly account: Uint8Array;
  /** To certify this device's key. Never store or show what it exports. */
  readonly rootKey: RootKey;
  readonly openers: OpenerList;
}

/** What `read` takes out of `made`, which it frees. */
function freed<M extends { free(): void }, T>(made: M, read: (made: M) => T): T {
  try {
    return read(made);
  } finally {
    made.free();
  }
}

const openerInfo = (made: wasm.OpenerInfo): OpenerInfo =>
  freed(made, ({ id, credentialId, name, madeOn }) =>
    Object.freeze({ id, credentialId: credentialId ?? null, name, madeOn }),
  );

/**
 * The keys that open every backup of an account, from `RootKey.backupKeys`.
 * They have no stored form. Make them for the act that needs them, and dispose
 * of them with the root key.
 */
export class BackupKeys {
  #keys: wasm.BackupKeys;

  /** @internal */
  constructor(given: symbol, keys: wasm.BackupKeys) {
    check(given);
    this.#keys = keys;
  }

  /**
   * All of them, sealed for `next`, which is about to take the place of the root
   * key they came from: `earlier_backups` in the body of the root key change.
   */
  sealFor(next: RootKey): Uint8Array {
    return next.use((key) => this.#keys.sealFor(key));
  }

  /** @internal Opens an index as `RootKey.openBackup` does, whichever of the keys it is sealed to. */
  open(sealed: Uint8Array, deviceKey: Uint8Array, now: UnixSeconds): Uint8Array {
    const time = unixSeconds(now);
    return call(() => this.#keys.open(sealed, deviceKey, time));
  }

  /** @internal Seals an index that `open` opens to `backupKey`. The device's signature stays. */
  reseal(
    sealed: Uint8Array,
    deviceKey: Uint8Array,
    now: UnixSeconds,
    backupKey: Uint8Array,
  ): Uint8Array {
    const time = unixSeconds(now);
    return call(() => this.#keys.reseal(sealed, deviceKey, time, backupKey));
  }

  /** Disposal wipes the keys, after which every call fails. */
  dispose(): void {
    this.#keys.free();
  }

  toJSON(): { readonly type: "BackupKeys" } {
    return { type: "BackupKeys" };
  }

  [inspect](): string {
    return "BackupKeys";
  }
}

/**
 * What the holder of a passkey or a key file has in hand (identity protocol
 * section 21.1). It opens the account and has no stored form: make one for the
 * act that needs it, and dispose of it.
 */
export class Opener {
  #opener: wasm.Opener;
  /** Made of the secret that came with the creation of a passkey. */
  #isNew: boolean;

  /** @internal */
  constructor(given: symbol, opener: wasm.Opener, isNew: boolean) {
    check(given);
    this.#opener = opener;
    this.#isNew = isNew;
  }

  /** Names the opener, and says nothing of its secret. A device that signs in asks the hub with it. */
  get id(): Uint8Array {
    return call(() => this.#opener.id());
  }

  /**
   * The entry of this opener for the list of `account`. `rootKey` is the root
   * key that is to sign the list: the one this device pinned, or the new one
   * that is about to take its place. `name` has 1 to 64 bytes of UTF-8.
   */
  entry(input: {
    readonly account: Uint8Array;
    readonly hubRootKey: Uint8Array;
    readonly rootKey: Uint8Array;
    /** The credential id of the passkey, or `null` for a key file. */
    readonly credentialId: Uint8Array | null;
    readonly name: string;
    readonly madeAt: UnixSeconds;
  }): OpenerEntry {
    const { account, hubRootKey, rootKey, credentialId } = input;
    const name = wellFormed(input.name);
    const time = unixSeconds(input.madeAt);
    return new OpenerEntry(
      token,
      call(() => this.#opener.entry(account, hubRootKey, rootKey, credentialId, name, time)),
    );
  }

  /**
   * Opens the copy of the root key that is sealed to this opener, on a device
   * that pinned `rootKey` for `account`. A device that signs in calls
   * `ViewerState.signIn`. A copy for another opener fails with
   * `bad_signature`, one of another root key with `wrong_signer`.
   *
   * An opener with the secret of `Passkeys.create` fails with `invalid_input`:
   * only one from `Passkeys.open` shows that the passkey opens the copy.
   */
  openShare(account: Uint8Array, rootKey: Uint8Array, share: Uint8Array): RootKey {
    return new RootKey(
      token,
      this.use((opener) => opener.openShare(account, rootKey, share)),
    );
  }

  /** @internal For `ViewerState.signIn`, too. */
  use<T>(run: (opener: wasm.Opener) => T): T {
    if (this.#isNew) throw new CryptoError("invalid_input");
    return call(() => run(this.#opener));
  }

  /** Disposal wipes the secret, after which operations that require it fail. */
  dispose(): void {
    this.#opener.free();
  }

  toJSON(): { readonly type: "Opener"; readonly id: string } {
    return { type: "Opener", id: toHex(this.id) };
  }

  [inspect](): string {
    return `Opener { id: ${toHex(this.id)} }`;
  }
}

/**
 * An opener that is to come into the list of its account, from `Opener.entry`
 * or from another device that asks (`ViewerState.verifyOpenerRequest`).
 */
export class OpenerEntry {
  #entry: wasm.OpenerEntry;

  /** @internal */
  constructor(given: symbol, entry: wasm.OpenerEntry) {
    check(given);
    this.#entry = entry;
  }

  get info(): OpenerInfo {
    return openerInfo(call(() => this.#entry.info()));
  }

  /** @internal */
  use<T>(run: (entry: wasm.OpenerEntry) => T): T {
    return call(() => run(this.#entry));
  }

  dispose(): void {
    this.#entry.free();
  }
}

/** The verified list of an account's openers, or that it has none yet. */
export class OpenerList {
  #list: wasm.OpenerList;

  /** @internal */
  constructor(given: symbol, list: wasm.OpenerList) {
    check(given);
    this.#list = list;
  }

  /** All of them. The person has to see each one before a list that follows is signed. */
  get openers(): readonly OpenerInfo[] {
    return call(() => this.#list.openers()).map(openerInfo);
  }

  /** What to keep as the newest list this device has seen, or `null` if there is none yet. */
  get envelope(): Uint8Array | null {
    return call(() => this.#list.envelope()) ?? null;
  }

  /** @internal */
  use<T>(run: (list: wasm.OpenerList) => T): T {
    return call(() => run(this.#list));
  }

  dispose(): void {
    this.#list.free();
  }
}

/** What the root key of an account says of its mail address, or that it said nothing yet. */
export class RecoveryConsent {
  #consent: wasm.RecoveryConsent;

  /** @internal */
  constructor(given: symbol, consent: wasm.RecoveryConsent) {
    check(given);
    this.#consent = consent;
  }

  /**
   * `none` without an address, `notices` if the hub only writes to it, and
   * `way-back` if somebody who reads its mail may give the account a new root
   * key.
   */
  get address(): "none" | "notices" | "way-back" {
    if (!call(() => this.#consent.hasAddress())) return "none";
    return call(() => this.#consent.wayBack()) ? "way-back" : "notices";
  }

  /** Whether it is about the address `text`, which the hub gave out with `salt`. */
  isFor(text: string, salt: Uint8Array): boolean {
    const address = wellFormed(text);
    return call(() => this.#consent.isFor(address, salt));
  }

  /** What to keep as the newest this device has seen, or `null` if there is none yet. */
  get envelope(): Uint8Array | null {
    return call(() => this.#consent.envelope()) ?? null;
  }

  /** @internal */
  use<T>(run: (consent: wasm.RecoveryConsent) => T): T {
    return call(() => run(this.#consent));
  }

  dispose(): void {
    this.#consent.free();
  }
}

/**
 * The way back of a person that this device has not taken yet, from
 * `ViewerState.recovery`: a new root key that the holder of the one before did
 * not sign. Nobody can prove that it is the same person.
 */
export class Recovery {
  #recovery: wasm.Recovery;
  /** @internal */
  readonly account: Uint8Array;

  /** @internal */
  constructor(given: symbol, recovery: wasm.Recovery, account: Uint8Array) {
    check(given);
    this.#recovery = recovery;
    this.account = account;
  }

  /** The encoded root key that took over. */
  get rootKey(): Uint8Array {
    return call(() => this.#recovery.rootKey());
  }

  /** When it took over. Whoever made it wrote this, so it can lie before the real time. */
  get recoveredAt(): UnixSeconds {
    return unixSeconds(call(() => this.#recovery.recoveredAt()));
  }

  /** @internal */
  use<T>(run: (recovery: wasm.Recovery) => T): T {
    return call(() => run(this.#recovery));
  }

  dispose(): void {
    this.#recovery.free();
  }
}

/** How long readers are told of a way back: 90 days (directory protocol section 8.8). */
export const MARK_SECONDS = 90 * 86_400;

/** The root key that a person's way back by mail gave their account. */
export interface WayBack {
  readonly rootKey: Uint8Array;
  /** When it took over, as whoever made it wrote. */
  readonly at: UnixSeconds;
}

/** The most pixels of a picture that `readCode` looks at: `MAX_PIXELS` of `crates/ws-qr`. */
const MAX_CODE_PIXELS = 2 ** 22;

/** What the QR code between two devices says before anybody opens its box. */
export interface ApprovalCode {
  /** The box at the hub, as the paths of `/identity/approval-boxes` name it. */
  readonly boxName: string;
  /** Whether a new device shows the code. Otherwise one that is signed in does. */
  readonly shownByNewDevice: boolean;
}

/** A new device that somebody let in. The hub does not know it yet. */
export interface ApprovedDevice {
  /**
   * The account that the device is in. Whoever photographed the code can answer
   * with an account of theirs: show the person whose it is, and ask.
   */
  readonly account: Uint8Array;
  /** The root key that signed the certificate. Compare it with that of the key directory. */
  readonly rootKey: Uint8Array;
  /** For `Session.addDeviceBody`. */
  readonly certificate: Uint8Array;
  readonly session: Session;
}

/**
 * A device that wants in (identity protocol section 22), from
 * `WhitespaceCrypto.newDevice` or `scannedApproval`. It holds the keys it made
 * and has no stored form: a device that gives up disposes of it.
 */
export class NewDevice {
  #device: wasm.NewDevice;
  #module: Module;

  /** @internal */
  constructor(given: symbol, device: wasm.NewDevice, module: Module) {
    check(given);
    this.#device = device;
    this.#module = module;
  }

  /** The text of the QR code. Whoever reads it can take part, so it goes nowhere but on the screen. */
  code(): string {
    return call(() => this.#device.code());
  }

  get boxName(): string {
    return call(() => this.#device.boxName());
  }

  /** The first message for the box. */
  get offer(): Uint8Array {
    return call(() => this.#device.offer());
  }

  /**
   * The six digits that the person types on the other device, if this one
   * scanned the code. `nonce` is the second message in the box. One that
   * somebody else put there fails with `hash_mismatch`.
   */
  digits(nonce: Uint8Array): string {
    return call(() => this.#device.digits(nonce));
  }

  /**
   * Opens the last message in the box. One for another device fails with
   * `bad_signature`, and any one with `hash_mismatch` if this device scanned
   * the code and `digits` did not read the nonce yet.
   */
  openAnswer(answer: Uint8Array, now: UnixSeconds): ApprovedDevice {
    const time = unixSeconds(now);
    return freed(
      call(() => this.#device.openAnswer(answer, time)),
      (approved) =>
        Object.freeze({
          account: approved.account(),
          rootKey: approved.rootKey(),
          certificate: approved.certificate(),
          session: new Session(token, approved.session(), this.#module),
        }),
    );
  }

  dispose(): void {
    this.#device.free();
  }

  toJSON(): { readonly type: "NewDevice" } {
    return { type: "NewDevice" };
  }

  [inspect](): string {
    return "NewDevice {}";
  }
}

/**
 * On the device that is signed in: the new device that stands before the
 * person, from `WhitespaceCrypto.offeredDevice` or `UnconfirmedDevice.confirm`.
 */
export class OfferedDevice {
  #device: wasm.OfferedDevice;

  /** @internal */
  constructor(given: symbol, device: wasm.OfferedDevice) {
    check(given);
    this.#device = device;
  }

  /**
   * The last message for the box: it lets the device into `account`, for good
   * and with everything. Call it only after the person was asked and said yes.
   */
  approve(rootKey: RootKey, account: Uint8Array, issuedAt: UnixSeconds): Uint8Array {
    const time = unixSeconds(issuedAt);
    return rootKey.use((key) => this.#device.approve(key, account, time));
  }

  dispose(): void {
    this.#device.free();
  }

  toJSON(): { readonly type: "OfferedDevice" } {
    return { type: "OfferedDevice" };
  }

  [inspect](): string {
    return "OfferedDevice {}";
  }
}

/** A device that is signed in and shows the code itself, for a computer without a camera. */
export class ShownApproval {
  #approval: wasm.ShownApproval;
  #clock: Clock;

  /** @internal */
  constructor(given: symbol, approval: wasm.ShownApproval, clock: Clock) {
    check(given);
    this.#approval = approval;
    this.#clock = clock;
  }

  /** The text of the QR code. Whoever reads it can take part, so it goes nowhere but on the screen. */
  code(): string {
    return call(() => this.#approval.code());
  }

  get boxName(): string {
    return call(() => this.#approval.boxName());
  }

  /**
   * Takes the first message in the box, once. Any later call fails with
   * `expired`, and so does the first after ten minutes. Then a new code is
   * needed.
   */
  takeOffer(offer: Uint8Array): UnconfirmedDevice {
    const time = unixSeconds(this.#clock());
    return new UnconfirmedDevice(
      token,
      call(() => this.#approval.takeOffer(offer, time)),
    );
  }

  dispose(): void {
    this.#approval.free();
  }

  toJSON(): { readonly type: "ShownApproval" } {
    return { type: "ShownApproval" };
  }

  [inspect](): string {
    return "ShownApproval {}";
  }
}

/** The one device that answered to a `ShownApproval`, which may be that of somebody who photographed the code. */
export class UnconfirmedDevice {
  #device: wasm.UnconfirmedDevice;

  /** @internal */
  constructor(given: symbol, device: wasm.UnconfirmedDevice) {
    check(given);
    this.#device = device;
  }

  /** The second message for the box. The new device shows its digits once it has this. */
  get nonce(): Uint8Array {
    return call(() => this.#device.nonce());
  }

  /** The device before the person, for the six digits they read on it. Others fail with `hash_mismatch`. */
  confirm(digits: string): OfferedDevice {
    return new OfferedDevice(
      token,
      call(() => this.#device.confirm(digits)),
    );
  }

  dispose(): void {
    this.#device.free();
  }

  toJSON(): { readonly type: "UnconfirmedDevice" } {
    return { type: "UnconfirmedDevice" };
  }

  [inspect](): string {
    return "UnconfirmedDevice {}";
  }
}

/**
 * What one viewer knows of the key directory of one hub: hub keys, pinned
 * root keys, revocations and a time floor. Store it with
 * `exportForDeviceStorage` and restore it only from storage this device
 * trusts (directory protocol section 10.4).
 *
 * The viewer reads its configured clock once per time-dependent operation.
 * Restore reads it once to load the stored state, and reading `clockFloor`
 * or exporting the state leaves the floor unchanged. No method takes a
 * time, so a call cannot pass another clock by mistake. The state uses the
 * greater of each reading and its floor, so a clock set back cannot make an
 * old answer look fresh.
 */
export class ViewerState {
  #state: wasm.ViewerState;
  #clock: Clock;
  #module: Module;
  /** Its pins come from this device's storage. */
  #restored: boolean;
  /** The accounts (hex) that `pinOwnRootKey` pinned. */
  #kept = new Set<string>();
  /** When a way back replaced a pin of an account (hex) that this state had. */
  #learned = new Map<string, UnixSeconds>();

  /** @internal */
  constructor(
    given: symbol,
    state: wasm.ViewerState,
    clock: Clock,
    module: Module,
    restored: boolean,
  ) {
    check(given);
    this.#restored = restored;
    this.#state = state;
    this.#clock = clock;
    this.#module = module;
  }

  #now(): UnixSeconds {
    return unixSeconds(this.#clock());
  }

  /** @internal For `OrganisationKey.shareWith`. */
  use<T>(run: (state: wasm.ViewerState, now: UnixSeconds) => T): T {
    const now = this.#now();
    return call(() => run(this.#state, now));
  }

  exportForDeviceStorage(): Uint8Array {
    return call(() => this.#state.exportForDeviceStorage());
  }

  /**
   * @internal Verifies the key standings of `account`, for `Messenger.learn`.
   * Fails with `root_key_recovered` for one that came back by mail
   * (`wayBackOf`), unless the caller asks the person about it before it uses
   * a device of these.
   */
  keyStandings(account: Uint8Array, standings: readonly Uint8Array[], cameBack?: "asked"): string {
    if (cameBack === undefined && this.wayBackOf(account) !== null)
      throw new CryptoError("root_key_recovered");
    const now = BigInt(this.#now());
    return call(() => this.#state.keyStandings(account, [...standings], now));
  }

  /** The directory time floor. A restored state's floor fits `UnixSeconds`. */
  get clockFloor(): UnixSeconds {
    return unixSeconds(call(() => this.#state.clockFloor()));
  }

  addHubKeyCertificate(envelope: Uint8Array): void {
    const now = this.#now();
    call(() => this.#state.addHubKeyCertificate(envelope, now));
  }

  /**
   * Pins the root key of `account` from a root key statement, or follows
   * `changes`, the root key changes the hub served with it, from the pin
   * (directory protocol section 8.6). Without them, a statement that names
   * another root key than the pinned one fails with `root_key_changed`, and
   * with a replacement of a lost key that the pin does not have, it fails with
   * `root_key_replaced`, and with a person's way back by mail with
   * `root_key_recovered`, for which `recovery` is. Returns when the hub signed
   * the statement.
   */
  pinRootKey(
    account: Uint8Array,
    envelope: Uint8Array,
    changes: readonly Uint8Array[],
  ): UnixSeconds {
    const now = this.#now();
    return unixSeconds(call(() => this.#state.pinRootKey(account, envelope, [...changes], now)));
  }

  /**
   * As `pinRootKey`, and takes a replacement of a lost root key that leads to
   * `agreed` (directory protocol section 8.7). Only for an organisation.
   *
   * `agreed` is the root key whose code the person compared with the website,
   * kept from when they were asked. `statedRootKey` of the same `envelope`
   * agrees without asking: pass it only where this device never kept a pin of
   * the organisation. A statement that names another root key fails with
   * `root_key_replaced`.
   */
  pinReplacedRootKey(
    account: Uint8Array,
    envelope: Uint8Array,
    changes: readonly Uint8Array[],
    agreed: Uint8Array,
  ): UnixSeconds {
    const now = this.#now();
    return unixSeconds(
      call(() => this.#state.pinReplacedRootKey(account, envelope, [...changes], agreed, now)),
    );
  }

  /** The root key that a root key statement of `account` names, to show its code. Pins nothing. */
  statedRootKey(account: Uint8Array, envelope: Uint8Array): Uint8Array {
    const now = this.#now();
    return call(() => this.#state.statedRootKey(account, envelope, now));
  }

  /**
   * When the pinned chain last replaced a lost root key, or `null`. Whoever
   * made the replacement chose this time, so it can lie before the real one.
   */
  lostKeyReplacedAt(account: Uint8Array): UnixSeconds | null {
    const at = call(() => this.#state.lostKeyReplacedAt(account));
    return at === undefined ? null : unixSeconds(at);
  }

  /**
   * The way back by mail in what the hub served for `account`, if `pinRootKey`
   * fails with `root_key_recovered` for it. `null` if nobody has to be told.
   * Pins nothing. Tell the person first, and then call `takeRecovery`
   * (directory protocol section 8.8).
   */
  recovery(
    account: Uint8Array,
    envelope: Uint8Array,
    changes: readonly Uint8Array[],
  ): Recovery | null {
    const now = this.#now();
    const found = call(() => this.#state.recovery(account, envelope, [...changes], now));
    return found === undefined ? null : new Recovery(token, found, account.slice());
  }

  /**
   * Pins the root key of `recovery`. For a caller that does not say it shows
   * `cameBackAt` it does not count: see `verifyPost`. In a conversation only
   * after the person said yes. Returns when the hub signed the statement.
   */
  takeRecovery(recovery: Recovery): UnixSeconds {
    const now = this.#now();
    const { account } = recovery;
    const isNews = this.rootKeyPin(account) !== null;
    const answeredAt = recovery.use((found) => this.#state.takeRecovery(found, now));
    if (isNews) this.#learned.set(toHex(account), unixSeconds(Math.max(now, this.clockFloor)));
    return unixSeconds(answeredAt);
  }

  /**
   * Whether this device knows the root key of `account` first hand or kept it:
   * the own one, and those of the organisations that the person follows or
   * belongs to. No read of theirs takes a way back by itself.
   */
  keeps(account: Uint8Array): boolean {
    return this.#restored || this.#kept.has(toHex(account));
  }

  /**
   * The way back that led to the pinned root key of `account`, however long
   * ago, or `null`: for a conversation, which asks before a new device gets
   * in, also where a post took the root key already. `null` for an account
   * that this device `keeps`.
   */
  wayBackOf(account: Uint8Array): WayBack | null {
    if (this.keeps(account)) return null;
    const at = this.recoveredAt(account);
    const rootKey = this.rootKeyPin(account);
    return at === null || rootKey === null ? null : Object.freeze({ rootKey, at });
  }

  /**
   * The date of that way back while readers have to be told of it: for 90 days
   * from the later of it and of when this state learned that a root key it had
   * pinned gave way. What `verifyPost` and the others return carries it.
   */
  cameBackAt(account: Uint8Array): UnixSeconds | null {
    const at = this.wayBackOf(account)?.at ?? null;
    if (at === null) return null;
    const from = Math.max(at, this.#learned.get(toHex(account)) ?? 0);
    return Math.max(this.#now(), this.clockFloor) < from + MARK_SECONDS ? at : null;
  }

  /**
   * `cameBackAt` of the account that signed what a caller verified. Only one
   * that says it shows that date gets what a person signed who came back by
   * mail, however long ago. For all others it fails with `root_key_recovered`,
   * also where another read pinned the root key.
   */
  #markOf(account: Uint8Array, cameBack: "shown" | undefined): UnixSeconds | null {
    if (cameBack !== "shown" && this.wayBackOf(account) !== null)
      throw new CryptoError("root_key_recovered");
    return this.cameBackAt(account);
  }

  #marked<T extends { readonly accountText: string }>(
    verified: T,
    cameBack: "shown" | undefined,
  ): T & { readonly cameBackAt: UnixSeconds | null } {
    const cameBackAt = this.#markOf(fromHex(verified.accountText), cameBack);
    return Object.freeze({ ...verified, cameBackAt });
  }

  /**
   * When the last way back by mail in the pinned chain was signed, or `null`.
   * Whoever made it chose this time, and it can lie before the real one. The 90
   * days of the mark count from the later of it and of when this device took
   * the pin (directory protocol section 8.8): `cameBackAt` counts them.
   */
  recoveredAt(account: Uint8Array): UnixSeconds | null {
    const at = call(() => this.#state.recoveredAt(account));
    return at === undefined ? null : unixSeconds(at);
  }

  /**
   * Verifies what the pinned root key of `account` says of its mail address.
   * `newest` is the `envelope` of the newest consent that this device has seen,
   * or `null`: an older one of the same root key fails with `broken_chain`.
   */
  verifyRecoveryConsent(
    account: Uint8Array,
    envelope: Uint8Array,
    newest: Uint8Array | null,
  ): RecoveryConsent {
    const now = this.#now();
    return new RecoveryConsent(
      token,
      call(() => this.#state.verifyRecoveryConsent(account, envelope, newest, now)),
    );
  }

  /** Pins the viewer's own root key, which it knows first hand. */
  pinOwnRootKey(account: Uint8Array, rootKey: Uint8Array): void {
    call(() => this.#state.pinOwnRootKey(account, rootKey));
    this.#kept.add(toHex(account));
  }

  /**
   * The key that the devices of `account` seal their backups to, from a
   * statement that its pinned root key signed (messaging protocol section
   * 11.2). `held` is the one this device kept, which counts as none once the
   * root key was replaced. Fails with `wrong_signer` for a statement of a
   * replaced root key, and with `broken_chain` for one older than `held`.
   */
  backupKey(account: Uint8Array, statement: Uint8Array, held: Uint8Array | null): HeldBackupKey {
    const now = this.#now();
    const made = call(() => this.#state.backupKey(account, statement, held, now));
    try {
      return Object.freeze({ key: made.key, number: made.number });
    } finally {
      made.free();
    }
  }

  /**
   * Signs in with `opener` on a device that knows nothing of the account
   * (identity protocol section 21.5). The rest is what the hub answered to
   * `opener.id`: the sealed copy, the list of openers, the root key statement
   * and the root key changes, oldest first. Pins the root key.
   *
   * It throws if the answer does not fit the opener. Then nothing is pinned,
   * and the device stops: it sends nothing more and offers no way to go on.
   */
  signIn(input: {
    readonly opener: Opener;
    readonly share: Uint8Array;
    readonly openers: Uint8Array;
    readonly statement: Uint8Array;
    readonly changes: readonly Uint8Array[];
  }): OpenedAccount {
    const { share, openers, statement } = input;
    const changes = [...input.changes];
    const now = this.#now();
    const made = input.opener.use((opener) =>
      this.#state.signIn(opener, share, openers, statement, changes, now),
    );
    return freed(made, (opened) =>
      Object.freeze({
        account: opened.account(),
        rootKey: new RootKey(token, opened.rootKey()),
        openers: new OpenerList(token, opened.openers()),
      }),
    );
  }

  /**
   * Verifies the list of the openers of `account` with its pinned root key.
   * `newest` is the `envelope` of the newest list that this device has seen, or
   * `null`: an older one of the same root key fails with `broken_chain`.
   */
  verifyOpeners(account: Uint8Array, envelope: Uint8Array, newest: Uint8Array | null): OpenerList {
    const now = this.#now();
    return new OpenerList(
      token,
      call(() => this.#state.verifyOpeners(account, envelope, newest, now)),
    );
  }

  /**
   * Verifies that the device of `standing` asks for an opener of `account`
   * (identity protocol section 21.6). Show the person what it asks for, and
   * sign a list with it only after their consent.
   */
  verifyOpenerRequest(account: Uint8Array, standing: Uint8Array, request: Uint8Array): OpenerEntry {
    const now = this.#now();
    return new OpenerEntry(
      token,
      call(() => this.#state.verifyOpenerRequest(account, standing, request, now)),
    );
  }

  /**
   * The root key that says which devices act for `account`, or `null` without
   * a pin and for a person who came back by mail: `wayBackOf` gives that one,
   * with the date to show.
   */
  pinnedRootKey(account: Uint8Array): Uint8Array | null {
    return this.wayBackOf(account) === null ? this.rootKeyPin(account) : null;
  }

  /** @internal The pin of `account`, whatever led to it: to see whether there is one, or another. */
  rootKeyPin(account: Uint8Array): Uint8Array | null {
    return call(() => this.#state.pinnedRootKey(account)) ?? null;
  }

  /**
   * The root key changes that lead to the pinned root key, as this state
   * verified them, oldest first. Empty without a pin.
   */
  rootKeyChanges(account: Uint8Array): Uint8Array[] {
    return call(() => this.#state.rootKeyChanges(account));
  }

  /** When the change that replaced `rootKey` was signed, or `null` if the pin shows none. */
  rootKeyReplacedAt(account: Uint8Array, rootKey: Uint8Array): UnixSeconds | null {
    const at = call(() => this.#state.rootKeyReplacedAt(account, rootKey));
    return at === undefined ? null : unixSeconds(at);
  }

  /**
   * When each root key change was signed that lists the device `deviceKeyId`
   * as going on, or with `ended` as ended, oldest first.
   */
  rootKeyChangesNaming(
    account: Uint8Array,
    deviceKeyId: Uint8Array,
    ended: boolean,
  ): UnixSeconds[] {
    const at = call(() => this.#state.rootKeyChangesNaming(account, deviceKeyId, ended));
    return Array.from(at, unixSeconds);
  }

  /**
   * Checks a key standing answer and keeps any revocation it carries.
   * Returns when the hub recorded the key's certificate, or `null` if the
   * answer does not say that `deviceKeyId` acts for `account`, or the state
   * knows from another one that it was revoked.
   */
  verifyStanding(
    account: Uint8Array,
    deviceKeyId: Uint8Array,
    envelope: Uint8Array,
  ): UnixSeconds | null {
    const now = this.#now();
    const at = call(() => this.#state.verifyStanding(account, deviceKeyId, envelope, now));
    return at === undefined ? null : unixSeconds(at);
  }

  knowsRevocation(account: Uint8Array, deviceKeyId: Uint8Array): boolean {
    return call(() => this.#state.knowsRevocation(account, deviceKeyId));
  }

  /**
   * Verifies a published post (posts protocol section 11). As in each check
   * below, only a caller that shows `cameBackAt` says so with `cameBack`.
   */
  verifyPost(input: PostToVerify, cameBack?: "shown"): VerifiedPost {
    const now = this.#now();
    const made = call(() =>
      this.#state.verifyPost(
        input.record,
        input.post,
        input.manifest,
        [...input.standings],
        input.requestedPost,
        input.requestedAccount,
        now,
      ),
    );
    return this.#marked(verifiedPost(this.#module, made), cameBack);
  }

  /**
   * Verifies the derivation the hub signed for `original`, hex, a video or a
   * recording of the post of `input` (storage protocol section 9.2), and
   * returns the playlists and segments a player may load for it.
   */
  verifyDerivation(
    input: Required<Omit<PostToVerify, "requestedAccount">>,
    original: string,
    derivation: Uint8Array,
  ): readonly DerivedObject[] {
    const now = this.#now();
    const made = call(() =>
      this.#state.verifyDerivation(
        input.record,
        input.post,
        input.manifest,
        [...input.standings],
        input.requestedPost,
        fromHex(original),
        derivation,
        now,
      ),
    );
    return derivedObjects(made);
  }

  /**
   * Verifies the derivations the hub signed for the images of the post of
   * `input`, and returns the smaller versions they list (storage protocol
   * section 9.4). One that does not check out gives none, so its image shows
   * as its original.
   */
  verifyImageVersions(
    input: Required<Omit<PostToVerify, "requestedAccount">>,
    derivations: readonly Uint8Array[],
  ): readonly ImageVersion[] {
    const now = this.#now();
    const made = call(() =>
      this.#state.verifyImageVersions(
        input.record,
        input.post,
        input.manifest,
        [...input.standings],
        input.requestedPost,
        [...derivations],
        now,
      ),
    );
    return Object.freeze(
      made.map((version) => {
        const { original, contentId, size, mediaType, width, height } = version;
        const locations = Object.freeze(version.locations);
        version.free();
        return Object.freeze({ original, contentId, size, mediaType, width, height, locations });
      }),
    );
  }

  /** Verifies a published comment (comments protocol section 9). */
  verifyComment(input: CommentToVerify, cameBack?: "shown"): VerifiedComment {
    const now = this.#now();
    const made = call(() =>
      this.#state.verifyComment(
        input.record,
        input.comment,
        [...input.standings],
        input.requestedPost,
        now,
      ),
    );
    return this.#marked(verifiedComment(made), cameBack);
  }

  /**
   * Verifies a comment of the viewer's own account, which the hub serves
   * without a record, whichever device of the account signed it (comments
   * protocol section 9.1). Pin the account's root key with `pinOwnRootKey`
   * first: under one the hub stated, the hub could make a comment its own.
   */
  verifyOwnComment(input: OwnCommentToVerify): VerifiedComment {
    const receivedAt = unixSeconds(input.receivedAt);
    const now = this.#now();
    const made = call(() =>
      this.#state.verifyOwnComment(
        input.comment,
        [...input.standings],
        input.account,
        receivedAt,
        now,
      ),
    );
    return this.#marked(verifiedComment(made), undefined);
  }

  /**
   * Verifies the draft of a part of a collaboration (collaborations protocol
   * section 10). Nobody published it, so `receivedAt` and `publishedAt` of the
   * result are both the time the hub says it came. Pin the root key of
   * `account` first.
   */
  verifyDraft(input: DraftToVerify, cameBack?: "shown"): VerifiedPost {
    const receivedAt = unixSeconds(input.receivedAt);
    const manifestAt = input.manifest && unixSeconds(input.manifest.receivedAt);
    const now = this.#now();
    const made = call(() =>
      this.#state.verifyDraft(
        input.post,
        input.manifest?.envelope,
        manifestAt,
        [...input.standings],
        input.requestedPost,
        input.account,
        receivedAt,
        now,
      ),
    );
    return this.#marked(verifiedPost(this.#module, made), cameBack);
  }

  /**
   * As `verifyDraft` for a part that is a story. All three times of the result
   * are the time the hub says it came: nobody published it, so it has no end.
   */
  verifyStoryDraft(input: StoryDraftToVerify, cameBack?: "shown"): VerifiedStory {
    const receivedAt = unixSeconds(input.receivedAt);
    const manifestAt = input.manifest && unixSeconds(input.manifest.receivedAt);
    const now = this.#now();
    const made = call(() =>
      this.#state.verifyStoryDraft(
        input.story,
        input.manifest?.envelope,
        manifestAt,
        [...input.standings],
        input.requestedStory,
        input.account,
        input.mention,
        receivedAt,
        now,
      ),
    );
    return this.#marked(verifiedStory(this.#module, made), cameBack);
  }

  /**
   * Verifies the derivation the hub signed for `original`, hex, a video or a
   * recording of the draft of `input`, as `verifyDerivation` does for a post.
   */
  verifyDraftDerivation(
    input: (DraftToVerify | StoryDraftToVerify) & Required<Pick<GivenDraft, "manifest">>,
    original: string,
    derivation: Uint8Array,
  ): readonly DerivedObject[] {
    const isStory = "story" in input;
    const receivedAt = unixSeconds(input.receivedAt);
    const manifestAt = unixSeconds(input.manifest.receivedAt);
    const now = this.#now();
    const made = call(() =>
      this.#state.verifyDraftDerivation(
        isStory ? input.story : input.post,
        isStory,
        input.manifest.envelope,
        manifestAt,
        [...input.standings],
        isStory ? input.requestedStory : input.requestedPost,
        input.account,
        receivedAt,
        fromHex(original),
        derivation,
        now,
      ),
    );
    return derivedObjects(made);
  }

  /**
   * Verifies the derivation the hub signed for `original`, hex, the video or,
   * with `isSound`, the recording of a draft that the members of the
   * organisation `account` share. Nobody signed that draft, so this verifies
   * its upload list alone: that the organisation listed the file. Which of its
   * files the draft shows is the hub's word (storage protocol section 9.2).
   * Pin the root key of `account` first. Fails with `root_key_recovered` for one
   * that came back by mail, as no organisation does.
   */
  verifySharedDerivation(
    input: Required<Pick<GivenDraft, "manifest" | "standings" | "account">>,
    { original, isSound }: { readonly original: string; readonly isSound: boolean },
    derivation: Uint8Array,
  ): readonly DerivedObject[] {
    if (this.wayBackOf(input.account) !== null) throw new CryptoError("root_key_recovered");
    const manifestAt = unixSeconds(input.manifest.receivedAt);
    const now = this.#now();
    const made = call(() =>
      this.#state.verifySharedDerivation(
        input.manifest.envelope,
        manifestAt,
        [...input.standings],
        input.account,
        fromHex(original),
        isSound,
        derivation,
        now,
      ),
    );
    return derivedObjects(made);
  }

  /**
   * Verifies the signature of one side under the terms the app shows
   * (collaborations protocol section 8). Pin the root key of `account` first.
   */
  verifyTerms(input: TermsToVerify, cameBack?: "shown"): VerifiedTermsSignature {
    const receivedAt = unixSeconds(input.receivedAt);
    const now = this.#now();
    const made = call(() =>
      this.#state.verifyTerms(
        input.signature,
        [...input.standings],
        input.account,
        input.terms,
        sideCode(input.side),
        receivedAt,
        now,
      ),
    );
    try {
      const signature = { signedAt: unixSeconds(made.signedAt), forItself: made.forItself };
      return Object.freeze({ ...signature, cameBackAt: this.#markOf(input.account, cameBack) });
    } finally {
      made.free();
    }
  }

  /**
   * Verifies the likes and views of `draft`, 33 bytes, the id of the draft that
   * went live, of `account`, 16 bytes, the side that delivered the part
   * (collaborations protocol section 11).
   */
  verifyFigures(record: Uint8Array, draft: Uint8Array, account: Uint8Array): VerifiedFigures {
    const now = this.#now();
    const made = call(() => this.#state.verifyFigures(record, draft, account, now));
    try {
      const { likes, views, takenAt } = made;
      return Object.freeze({ likes, views, takenAt: unixSeconds(takenAt) });
    } finally {
      made.free();
    }
  }

  /**
   * Verifies one story of an account's list (stories protocol section 9),
   * and that it has not ended by this viewer's floor.
   */
  verifyStory(input: StoryToVerify, cameBack?: "shown"): VerifiedStory {
    const now = this.#now();
    const manifest = input.manifest === undefined ? undefined : plainCopy(input.manifest);
    const made = call(() =>
      this.#state.verifyStory(
        input.record,
        input.story,
        manifest,
        [...input.standings],
        input.requestedAccount,
        input.mention === undefined ? undefined : plainCopy(input.mention),
        now,
      ),
    );
    return this.#marked(verifiedStory(this.#module, made), cameBack);
  }

  /**
   * Verifies the story `requestedStory` that a moderation case names, for
   * its moderator: as `verifyStory`, but also after the story's end, with
   * the record's publication time in place of the clock for the end and the
   * manifest's times (moderation protocol section 3.2). Never show a
   * reader what this returns: it may have ended.
   */
  verifyStoryForCase(
    input: StoryToVerify & { readonly requestedStory: Uint8Array },
    cameBack?: "shown",
  ): VerifiedStory {
    const now = this.#now();
    const manifest = input.manifest === undefined ? undefined : plainCopy(input.manifest);
    const made = call(() =>
      this.#state.verifyStoryForCase(
        input.record,
        input.story,
        manifest,
        [...input.standings],
        input.requestedStory,
        input.requestedAccount,
        input.mention === undefined ? undefined : plainCopy(input.mention),
        now,
      ),
    );
    return this.#marked(verifiedStory(this.#module, made), cameBack);
  }

  /**
   * Verifies the derivation the hub signed for the video of the story of
   * `input`, as `verifyDerivation` does for a post. With `forCase` it takes
   * the story as `verifyStoryForCase` does, for its moderator alone.
   */
  verifyStoryDerivation(
    input: Required<Omit<StoryToVerify, "mention">> & { readonly requestedStory: Uint8Array },
    derivation: Uint8Array,
    forCase: boolean,
  ): readonly DerivedObject[] {
    const now = this.#now();
    const made = call(() =>
      this.#state.verifyStoryDerivation(
        input.record,
        input.story,
        input.manifest,
        [...input.standings],
        input.requestedStory,
        input.requestedAccount,
        derivation,
        now,
        forCase,
      ),
    );
    return derivedObjects(made);
  }

  /**
   * Verifies the provider entry `envelope` (from
   * `GET /directory/providers/{provider_id}`) for the provider `provider`,
   * 32 bytes, with the hub directory key this state learned (directory
   * protocol section 11.5). Returns the provider's base URLs in order of
   * preference.
   */
  verifyProviderEntry(provider: Uint8Array, envelope: Uint8Array): readonly string[] {
    const now = this.#now();
    return Object.freeze(call(() => this.#state.verifyProviderEntry(provider, envelope, now)));
  }

  /** Disposal frees the underlying handle, after which operations that require it fail. */
  dispose(): void {
    this.#state.free();
  }

  toJSON(): { readonly type: "ViewerState"; readonly clockFloor: UnixSeconds } {
    return { type: "ViewerState", clockFloor: this.clockFloor };
  }
}

/**
 * Checks bytes as they arrive against a content id and size. Feed them in
 * order with `update`, then call `finish` once. Show, store or pass on
 * nothing of the bytes before `finish` returns. `update` fails with
 * `size_mismatch` as soon as more bytes arrived than declared.
 */
export class ObjectCheck {
  #check: wasm.ObjectCheck;

  /** @internal */
  constructor(given: symbol, handle: wasm.ObjectCheck) {
    check(given);
    this.#check = handle;
  }

  update(data: Uint8Array): void {
    call(() => this.#check.update(data));
  }

  /** Bytes accepted so far. */
  get received(): number {
    return call(() => this.#check.received);
  }

  /** Checks size and hash: `size_mismatch` or `hash_mismatch` if they differ. */
  finish(): void {
    call(() => this.#check.finish());
  }

  /** Disposal frees the underlying handle. */
  dispose(): void {
    this.#check.free();
  }
}

/**
 * The key pair of one account export (identity protocol section 10.9). Its
 * public half goes into the request body; its private half stays in
 * WebAssembly memory and opens the hub's answer once.
 */
export class ExportRequest {
  #request: wasm.ExportRequest;

  /** @internal */
  constructor(given: symbol, request: wasm.ExportRequest) {
    check(given);
    this.#request = request;
  }

  /** The body of `POST /identity/accounts/{account}/export`. */
  body(): NewExportBody {
    return parse<NewExportBody>(
      call(() => this.#request.body()),
      ["recipient_key"],
    );
  }

  /**
   * Opens the hub's whole answer and returns the bundle. `signature` is the
   * `Whitespace-Signature` header of the request that sent `body()`, and
   * `verificationTime` the device clock when the answer began to arrive.
   * The first call drops the private key, so a second one fails with
   * `invalid_input` whatever the first did. The bundle's own end line and
   * record count are the caller's to check. The client core wipes its own
   * copies of the answer and the bundle before it frees them, also when
   * the opening fails; `sealed` and the returned bundle are the caller's
   * to wipe.
   */
  open(signature: string, sealed: Uint8Array, verificationTime: UnixSeconds): Uint8Array {
    const header = wellFormed(signature);
    const time = unixSeconds(verificationTime);
    return call(() => this.#request.open(header, sealed, time));
  }

  /** Disposal frees the key pair, after which `open` fails. */
  dispose(): void {
    this.#request.free();
  }

  toJSON(): { readonly type: "ExportRequest" } {
    return { type: "ExportRequest" };
  }

  [inspect](): string {
    return "ExportRequest {}";
  }
}

function isPhraseFault(module: Module, thrown: unknown): thrown is wasm.PhraseFault {
  return thrown instanceof module.PhraseFault;
}

/** The loaded client core. Get it from `loadCrypto()`. */
export class WhitespaceCrypto {
  #module: Module;
  /** @internal The module as the browser compiled it, for a worker of its own. `null` on a phone. */
  readonly compiled: WebAssembly.Module | null;

  /** @internal */
  constructor(given: symbol, module: Module, compiled: WebAssembly.Module | null) {
    check(given);
    this.#module = module;
    this.compiled = compiled;
  }

  /** Generates a root key from the platform's secure random source. */
  generateRootKey(): RootKey {
    return new RootKey(
      token,
      call(() => this.#module.RootKey.generate()),
    );
  }

  /** Loads a root key from `RootKey.exportForDeviceStorage`. The array is not changed. */
  restoreRootKey(stored: Uint8Array): RootKey {
    // The module wipes the copy it gets, and this wipes the plain copy.
    return new RootKey(
      token,
      withSecret(stored, (copy) => call(() => this.#module.RootKey.restore(copy))),
    );
  }

  /**
   * Reads a recovery phrase as a person typed it (identity protocol section
   * 6.1): the root key, or the first fault. It sends nothing, and any
   * well-formed phrase gives a root key, also one made for a wallet, so
   * whether the key is the account's is for `signInWithPhrase` to check.
   */
  readPhrase(phrase: string): PhraseReading {
    try {
      const key = this.#module.RootKey.fromPhrase(phrase);
      return { ok: true, rootKey: new RootKey(token, key) };
    } catch (thrown: unknown) {
      if (!isPhraseFault(this.#module, thrown)) throw new CryptoError("unexpected");
      const { kind, position } = thrown;
      thrown.free();
      if (position !== undefined) return { ok: false, fault: { kind: "wrong_word", position } };
      if (kind !== "wrong_count" && kind !== "wrong_checksum") throw new CryptoError("unexpected");
      return { ok: false, fault: { kind } };
    }
  }

  /**
   * Generates a device key for `account` on the hub whose encoded ML-DSA-87
   * root key is `hubRootKey`.
   */
  generateSession(account: Uint8Array, hubRootKey: Uint8Array): Session {
    return new Session(
      token,
      call(() => this.#module.Session.generate(account, hubRootKey)),
      this.#module,
    );
  }

  /**
   * Loads a session from `Session.exportForDeviceStorage`. Fails with
   * `wrong_hub` if it was made for another hub. The array is not changed.
   */
  restoreSession(stored: Uint8Array, hubRootKey: Uint8Array): Session {
    // The module takes the public hub key first, so the secret is the last
    // argument the glue copies in.
    const hub = plainCopy(hubRootKey);
    return new Session(
      token,
      withSecret(stored, (copy) => call(() => this.#module.Session.restore(hub, copy))),
      this.#module,
    );
  }

  /** Generates a root key for `organisation` from the platform's secure random source. */
  generateOrganisationRootKey(organisation: Uint8Array): OrganisationKey {
    return new OrganisationKey(
      token,
      call(() => this.#module.OrganisationKey.generateRoot(organisation)),
      this.#module,
    );
  }

  /** Generates a voice key for `organisation` from the platform's secure random source. */
  generateVoiceKey(organisation: Uint8Array): OrganisationKey {
    return new OrganisationKey(
      token,
      call(() => this.#module.OrganisationKey.generateVoice(organisation)),
      this.#module,
    );
  }

  /**
   * The opener with these 32 secret bytes: what a passkey computed, or what a
   * key file holds. The array is not changed: wipe it with `fill(0)`.
   */
  opener(secret: Uint8Array): Opener {
    return new Opener(
      token,
      withSecret(secret, (copy) => call(() => this.#module.Opener.fromSecret(copy))),
      isNew(secret),
    );
  }

  /** The list of an account that has no openers yet, for the first `RootKey.signOpeners`. */
  noOpeners(account: Uint8Array, hubRootKey: Uint8Array): OpenerList {
    return new OpenerList(
      token,
      call(() => this.#module.OpenerList.none(account, hubRootKey)),
    );
  }

  /** Of an account that never gave an address, for the first `RootKey.signRecoveryConsent`. */
  noRecoveryConsent(account: Uint8Array, hubRootKey: Uint8Array): RecoveryConsent {
    return new RecoveryConsent(
      token,
      call(() => this.#module.RecoveryConsent.none(account, hubRootKey)),
    );
  }

  /** A device that wants in and shows the code itself. */
  newDevice(hubRootKey: Uint8Array): NewDevice {
    return new NewDevice(
      token,
      call(() => this.#module.NewDevice.show(hubRootKey)),
      this.#module,
    );
  }

  /** A device that wants in and scanned `code` from one that is signed in. */
  scannedApproval(code: string, hubRootKey: Uint8Array): NewDevice {
    return new NewDevice(
      token,
      call(() => this.#module.NewDevice.scan(wellFormed(code), hubRootKey)),
      this.#module,
    );
  }

  /**
   * On a device that is signed in: the new device that shows `code`, from the
   * first message in its box. An offer of any other device fails with
   * `hash_mismatch`.
   */
  offeredDevice(code: string, offer: Uint8Array, hubRootKey: Uint8Array): OfferedDevice {
    return new OfferedDevice(
      token,
      call(() => this.#module.OfferedDevice.fromCode(wellFormed(code), offer, hubRootKey)),
    );
  }

  /**
   * On a device that is signed in and has no camera: a code for the new device
   * to scan. It counts for ten minutes by `clock`, which is read now and when an
   * offer is taken.
   */
  showApproval(hubRootKey: Uint8Array, clock: Clock = systemClock): ShownApproval {
    const time = unixSeconds(clock());
    return new ShownApproval(
      token,
      call(() => this.#module.ShownApproval.show(hubRootKey, time)),
      clock,
    );
  }

  /** Reads the text of a scanned code. `malformed` if it is no approval code. */
  readApprovalCode(text: string): ApprovalCode {
    return freed(
      call(() => this.#module.readApprovalCode(wellFormed(text))),
      ({ boxName, shownByNewDevice }) => Object.freeze({ boxName, shownByNewDevice }),
    );
  }

  /**
   * The QR code of an approval code: 41 rows of 41 modules, 1 for a dark one.
   * Show it dark on light, with four light modules around it. `invalid_input`
   * for a text that the code cannot hold.
   */
  drawCode(text: string): Uint8Array {
    return call(() => this.#module.drawCode(wellFormed(text)));
  }

  /**
   * The text of such a QR code in the picture of a camera, or `null`. `luma` is
   * the brightness of each pixel, row by row. It reads no other QR code, and no
   * picture of another size than `width` times `height` or of more than
   * 4,194,304 pixels.
   */
  readCode(luma: Uint8Array, width: number, height: number): string | null {
    // Before the call, which copies the picture into memory that never shrinks,
    // and cuts off what a side is more than a whole number.
    const whole = [width, height].every((side) => Number.isSafeInteger(side) && side > 0);
    const sized = luma instanceof Uint8Array && luma.length === width * height;
    if (!whole || !sized || luma.length > MAX_CODE_PIXELS) return null;
    return call(() => this.#module.readCode(luma, width, height)) ?? null;
  }

  /** Generates a staff key from the platform's secure random source. */
  generateStaffKey(): StaffKey {
    return new StaffKey(
      token,
      call(() => this.#module.StaffKey.generate()),
    );
  }

  /** Loads a staff key from `StaffKey.exportForDeviceStorage`. The array is not changed. */
  restoreStaffKey(stored: Uint8Array): StaffKey {
    return new StaffKey(
      token,
      withSecret(stored, (copy) => call(() => this.#module.StaffKey.restore(copy))),
    );
  }

  /**
   * The key id of the staff key whose text is `verifyingKeyText`, 64
   * lowercase hex digits, as `GET /staff/members` lists it: the BLAKE3 hash
   * of the encoded key (staff protocol section 1). A content id is the
   * hash's one-byte tag followed by that hash (storage section 5).
   */
  staffKeyIdText(verifyingKeyText: string): string {
    return toHex(this.contentId(fromBase64(verifyingKeyText)).subarray(1));
  }

  /**
   * An empty viewer state for the hub `hubRootKey`. `clock` defaults to
   * `systemClock`. The viewer reads its configured clock once per
   * time-dependent operation. Restore reads it once to load the stored
   * state, and reading `clockFloor` or exporting the state leaves the floor
   * unchanged.
   */
  createViewerState(hubRootKey: Uint8Array, clock: Clock = systemClock): ViewerState {
    return new ViewerState(
      token,
      call(() => new this.#module.ViewerState(hubRootKey)),
      clock,
      this.#module,
      false,
    );
  }

  /**
   * Loads a viewer state from `ViewerState.exportForDeviceStorage`. Only pass
   * bytes from storage this device trusts. `clock` defaults to
   * `systemClock`. The viewer reads its configured clock once per
   * time-dependent operation. Restore reads it once to load the stored
   * state, and reading `clockFloor` or exporting the state leaves the floor
   * unchanged. A stored floor past `maxUnixSeconds` fails with
   * `invalid_input`.
   */
  restoreViewerState(
    hubRootKey: Uint8Array,
    stored: Uint8Array,
    clock: Clock = systemClock,
  ): ViewerState {
    const now = unixSeconds(clock());
    return new ViewerState(
      token,
      call(() => this.#module.ViewerState.restore(hubRootKey, stored, now)),
      clock,
      this.#module,
      true,
    );
  }

  /**
   * A new key pair for one export of `account` from the hub whose root key
   * is `hubRootKey`. Make one for every export request.
   */
  createExportRequest(account: Uint8Array, hubRootKey: Uint8Array): ExportRequest {
    return new ExportRequest(
      token,
      call(() => this.#module.ExportRequest.generate(account, hubRootKey)),
    );
  }

  /** The content id of `data`, 33 bytes. */
  contentId(data: Uint8Array): Uint8Array {
    return call(() => this.#module.contentId(data));
  }

  /** The content id of `data`, 66 lowercase hex digits. */
  contentIdText(data: Uint8Array): string {
    return call(() => this.#module.contentIdText(data));
  }

  /** The SHA-256 of `data`, 64 lowercase hex digits. */
  sha256Text(data: Uint8Array): string {
    return call(() => this.#module.sha256Text(data));
  }

  /**
   * The version of a legal text, by which the hub knows what a person agreed
   * to: the SHA-256 of the whole answer that brought the text. The hub writes
   * compact JSON, so writing the parsed text again gives the same bytes.
   */
  legalTextVersion(text: object): string {
    return this.sha256Text(new TextEncoder().encode(JSON.stringify(text)));
  }

  /** The post id of a post envelope, 66 lowercase hex digits. */
  postIdText(envelope: Uint8Array): string {
    return call(() => this.#module.postIdText(envelope));
  }

  /**
   * Reads one version of the terms of a collaboration from its exact bytes.
   * An app shows these fields, and nothing else the hub says about them.
   */
  readTerms(terms: Uint8Array): CollaborationTerms {
    return collaborationTerms(call(() => this.#module.readTerms(terms)));
  }

  /** The audience of the hub whose root key is `hubRootKey`. */
  hubAudience(hubRootKey: Uint8Array): Uint8Array {
    return call(() => this.#module.hubAudience(hubRootKey));
  }

  /**
   * The first fault of `draft`, or null if it can be signed: the checks of
   * `Session.signManifest` and `Session.signPost` without a key, so an app
   * learns them before it uploads anything. See `checkPostDraft` in
   * `crates/ws-ffi/src/media.rs` for the order.
   */
  checkPostDraft(draft: PostDraft): DraftFault | null {
    return withDraft(this.#module, draft, (made) => {
      const fault = this.#module.checkPostDraft(made);
      if (fault === undefined) return null;
      try {
        const code = fault.code;
        return Object.freeze({
          code: isErrorCode(code) ? code : "unexpected",
          block: fault.block ?? null,
        });
      } finally {
        fault.free();
      }
    });
  }

  /** The media type code of storage protocol section 7.1 for a MIME type, or null. */
  mediaTypeCode(mime: string): number | null {
    return this.#module.mediaTypeCode(wellFormed(mime)) ?? null;
  }

  /** The MIME types the hub accepts for an original. */
  hubImageTypes(): readonly string[] {
    const types = this.#module.hubImageTypes();
    return Object.freeze(
      [...types].flatMap((code) => {
        const mime = this.#module.mediaTypeMime(code);
        return mime === undefined ? [] : [mime];
      }),
    );
  }

  /**
   * Why no story can carry `words`, or null if one can, for before anything is
   * uploaded: the hub's rule for them, and no lone surrogate.
   */
  storyWordsFault(words: StoryWords): ErrorCode | null {
    const text = wellFormed(words.text);
    const code = this.#module.storyWordsFault(wordsPlaces[words.place], text);
    if (code === undefined) return null;
    return isErrorCode(code) ? code : "unexpected";
  }

  /**
   * The largest original, in bytes, the hub accepts: `checkPostDraft`
   * refuses a larger one with `over_limit`, and `downloadImage` fetches
   * none.
   */
  get hubImageMaxBytes(): number {
    return this.#module.hubImageMaxBytes();
  }

  /**
   * A check of downloaded bytes against the content id (33 bytes) and size
   * a verified manifest names (storage protocol section 8.6).
   */
  objectCheck(contentId: Uint8Array, size: number): ObjectCheck {
    const id = plainCopy(contentId);
    const bytes = byteCount(size);
    return new ObjectCheck(
      token,
      call(() => new this.#module.ObjectCheck(id, bytes)),
    );
  }

  /** The error codes the module knows, to check against `errorCodes`. */
  moduleErrorCodes(): readonly string[] {
    return this.#module.errorCodes();
  }
}

/** @internal Makes the one `WhitespaceCrypto` of a loaded module. */
export function wrapModule(module: Module, compiled: WebAssembly.Module | null): WhitespaceCrypto {
  const codes = module.errorCodes();
  const same =
    codes.length === errorCodes.length &&
    codes.every((code, i) => code === (errorCodes[i] satisfies ErrorCode | undefined));
  if (!same) throw new Error("the module does not match this package");
  return new WhitespaceCrypto(token, module, compiled);
}
