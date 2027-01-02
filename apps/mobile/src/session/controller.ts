// The session of this device: which account it holds, in which state, and
// the client that signs for it. Screens read the state and call the actions
// here; they never touch keys or the client core.

import {
  type ApiClient,
  type ApiError,
  accountLists,
  type components,
  createApiClient,
  type FetchFunction,
  isApiError,
  ReadingPasses,
} from "@whitespace/api-client";
import type {
  Abandoned,
  AbandonOptions,
  AccountRecord,
  AppealState,
  AspectRatioCode,
  Clock,
  CommentPage,
  CommentReason,
  CommentState,
  CommentsFrom,
  CreateAccountResult,
  OwnComment as CryptoOwnComment,
  DownloadOptions,
  DraftBlock,
  DraftImage,
  ExportRequest,
  HubHints,
  ImageStoryOptions,
  ImageVersion,
  KeyFrom,
  MediaStoryRefusalCode,
  MediaStoryResult,
  MediaStoryResumable,
  MemoryPendingStore,
  Messages,
  OpenedKeyFile,
  OrganisationKeys,
  PartOfTerms,
  PasskeySignInResult,
  PendingPost,
  PostBlock,
  ProviderAddresses,
  ProviderGate,
  PublishOptions,
  PublishProgress,
  PublishResult,
  Restored,
  RootKey,
  SecretStore,
  Session,
  SharedDraftOf,
  ShownStory,
  SignedComment,
  SignedStory,
  SignInByApprovalResult,
  SignInResult,
  StoryWords,
  TermsRead,
  VerifiedImageContent,
  VerifiedPost,
  VerifiedStory,
  VerifiedTextContent,
  ViewerState,
  Voice,
  WhitespaceCrypto,
} from "@whitespace/crypto";
import type { Wish } from "@whitespace/crypto/feed";
import {
  type LoadObject,
  type RecordingFailure,
  type RecordingRead,
  recordingRead,
} from "@whitespace/crypto/feed";
import { ratioOf } from "@whitespace/crypto/image-ratio";
import type { PasskeyQuestion } from "@whitespace/crypto/passkey";
import type { AddDeviceAsks, Codes, NewDeviceAsks } from "../approval/approval";
import type { Area, Areas } from "../areas/areas";
import {
  collaborationsApi,
  type DraftRead,
  type DraftToRead,
  type OwnCollaborationsApi,
} from "../collaborations/api";
import { problemOfApproved, problemOfMediaStory, problemOfRetry } from "../compose/refusals";
import { type Device, type DeviceList, deviceOf, type Replacements } from "../devices/devices";
import { type DeviceEntries, type PublishedKind, readPublished } from "../devices/published";
import { answerOf, type ReplacementApi } from "../devices/replacement";
import type { Takeover } from "../devices/takeover";
import type { EmailApi } from "../email/email";
import type { KnownAddress } from "../email/known";
import {
  type DecodedImage,
  type ImageDecoder,
  type ImageFailure,
  type ImageRead,
  type PostImage,
  readImage,
} from "../images/read";
import { MINIMUM_AGE } from "../legal/routes";
import type { LegalText } from "../legal/useLegalText";
import { isPageId } from "../members/api";
import { PLACES_OFFERED, VOICES_OFFERED } from "../members/offered";
import { type MoneyApi, moneyApi } from "../money/api";
import type { SeenStorage } from "../notifications/seen";
import { type OrganisationsApi, organisationsApi } from "../organisations/api";
import { type SharedDraftsApi, type SharedFiles, sharedDraftsApi } from "../organisations/drafts";
import type { Payer } from "../page/advertising";
import type { KnownPasskey } from "../passkeys/known";
import {
  type KeyFileApi,
  type MadePasskey,
  type PasskeyApi,
  passkeyOf,
  requestOf,
  type WaySaved,
} from "../passkeys/passkeys";
import type { PasskeyWish } from "../passkeys/wish";
import type { Camera } from "../photos/camera";
import { type AvifEncoder, AvifPhotos } from "../photos/photoFile";
import { PUBLISH_TYPE } from "../photos/plan";
import {
  type FileBytes,
  type PhotoEncoder,
  type PhotoPrep,
  type PickedPhoto,
  type PreparedPhoto,
  preparePhoto,
} from "../photos/prepare";
import { type PostRecording, videoRatio } from "../player/read";
import {
  type OrganisationProjectsApi,
  type ProjectsApi,
  projectsApi,
  projectsOf,
} from "../projects/api";
import { NO_PUSH, type PushPlatform } from "../push/push";
import type { RecordingCopy, RecordingKit } from "../recordings/prepare";
import type { ImageGate, ReadImage, ReadPreview, RecordingWay, RelayImage } from "../state/images";
import type { Kept } from "../state/keptWords";
import type { PagePicture } from "../state/pictures";
import type { UploadedBy } from "../state/recording";
import { eraseStoryArchive } from "../state/storyArchive";
import type { OpenedStorage } from "../stories/opened";
import { isTopic, type Topic } from "../topics/topics";
import { type VoiceApi, voiceApi } from "../voice/api";
import { type WayBackApi, wayBackOf } from "../wayBack/api";
import {
  checkBundle,
  EXPORT_MEDIA_TYPE,
  type ExportFile,
  type ExportSummary,
  exportFileName,
} from "./accountExport";
import type { HubConfig } from "./config";
import { deviceName } from "./deviceName";
import type { AccountValue } from "./deviceValue";
import type { CryptoCore, SessionEnvironment, Unavailable } from "./environment-types";
import { NO_PASSKEYS, PasskeySetup, proveKeyFile } from "./passkeySetup";
import {
  collaborationRefusal,
  isCommentTextCode,
  isNamed,
  isOtherTab,
  isPostTextCode,
  mayBeDeleted,
  type PageKind,
  type Problem,
  problemOf,
  problemOfAddress,
  problemOfApproval,
  problemOfDeletion,
  problemOfEmail,
  problemOfExport,
  problemOfOpening,
  problemOfOwnKey,
  problemOfPasskey,
  problemOfSignIn,
  problemOfThrown,
  problemWith,
  searchProblemOf,
} from "./problems";
import type { Ended, GoneReason, OnboardingStep } from "./progress";
import { NotConfirmedError, type ScreenLock } from "./screenLock";
import { platformFetch, uncached } from "./transport";

export type OwnProfile = components["schemas"]["OwnProfileView"];
export type ProfileInput = components["schemas"]["ProfileInput"];
/** The account's own numbers, which only it may see. */
/** Who can see what an account publishes: `everybody`, or people who are `signed_in`. */
export type Readers = components["schemas"]["Readers"];
/** What readers find above the posts of a collection in Explore. */
export type Collection = components["schemas"]["CollectionView"];
/** A running collection in Explore with a post of the account, or of an organisation it acts for. */
export type OwnCollection = components["schemas"]["OwnCollection"];
export type OwnNumbers = components["schemas"]["CountsView"];

/** A profile as anyone sees it. */
export type PublicProfile = components["schemas"]["ProfileView"];

/** One block of a verified post, as the app shows it. */
export type PostPart =
  | { readonly kind: "text"; readonly text: string }
  /** An image, with what the signed manifest says of it and the hub's hints apart. */
  | { readonly kind: "image"; readonly image: PostImage }
  /** A video, or a recording of sound. */
  | { readonly kind: "recording"; readonly recording: PostRecording }
  /** One block, or several in a row, that this version cannot show (posts protocol section 8.2). */
  | { readonly kind: "unsupported" };

/** Where a post shows, by the ids of the pages: the hub's word, which its author set. */
export type PostPlaces = {
  readonly organisation: string | null;
  readonly project: string | null;
  readonly onTimeline: boolean;
};

/**
 * Where a request asks to show a post. `membersOnly` says that the app told the
 * person that only the members of the project see it there. The hub then refuses
 * a project that went public meanwhile.
 */
export type AskedPlaces = PostPlaces & { readonly membersOnly?: true };

const placesBody = ({ organisation, project, onTimeline, membersOnly }: AskedPlaces) => ({
  organisation,
  project,
  on_timeline: onTimeline,
  ...(membersOnly && { members_only: true }),
});

/** The pages of a new post, or null for one on its author's profile alone: a hub without pages takes no other. */
export const pagesOf = (places: AskedPlaces) =>
  onProfileAlone(places) ? null : placesBody(places);

/** Whether a post shows where every post did before there were pages. */
export const onProfileAlone = ({ organisation, project, onTimeline }: PostPlaces) =>
  organisation === null && project === null && onTimeline;

/** A post, after the client core verified it. `author` is the account id that signed it. */
export type Post =
  | {
      readonly id: string;
      readonly kind: "text";
      readonly author: string;
      /**
       * The day the account got a new key by email, for 90 days, or null: show it
       * (`page/cameBack.ts`). Nobody can prove that it is still the same person.
       */
      readonly cameBackAt: number | null;
      /** All of its blocks, in order. */
      readonly parts: readonly PostPart[];
      readonly language: string | null;
      /** Whether its author signed it as advertising (posts protocol section 13). */
      readonly paidPartnership: boolean;
      /** Set where the hub marked it as advertising that lacks that label, which no signature covers (section 13.1). */
      readonly markedAsAd?: true;
      /** Who paid for it, beside that label. The hub's word too. */
      readonly paidBy?: Payer;
      /** What it is about, by the hub's word, which no signature covers. Left out or null for no topic the app knows. */
      readonly topic?: Topic | null;
      /** The place it is about, as its topic by the hub's word. Left out or null for none. */
      readonly area?: Area | null;
      /** When the hub published it, in seconds since the Unix epoch. */
      readonly publishedAt: number;
      /** The project whose page it shows on, by the hub's word, which says it to everybody who reads the post. */
      readonly project?: string;
      /** Only of an own post, from the hub's list of those, which says it also of a page nobody reads now. */
      readonly places?: PostPlaces;
      /**
       * Who reads it, with `places`. Null while the hub has not said it of where the post shows now.
       * Of a post without `places` only "project": the account read it as a member of its project.
       */
      readonly readers?: components["schemas"]["PostReaders"] | null;
      /** Set for a highlight of its author, which no list of posts holds: the hub's word. */
      readonly highlight?: true;
    }
  /** A post that did not verify. The app shows that, and none of its content. */
  | { readonly id: string; readonly kind: "unverified" };

export type PostsPage = {
  readonly posts: readonly Post[];
  /** The cursor of the next page, or `null` after the last one. */
  readonly nextCursor: string | null;
};

/**
 * A statement of reasons about this account's content (moderation protocol
 * section 6), as the hub sent it. The API client does not check an answer
 * against the schema, so a newer hub's value of an enumerated member
 * arrives as it is: `statementText` checks each against the values it
 * has words for.
 */
export type Statement = components["schemas"]["Statement"];
/** A post or a story that waits for a person's check, by its id, and since when. */
export type HeldEntry = components["schemas"]["HeldEntry"];
export type Disclosure = components["schemas"]["Disclosure"];

/**
 * A report of a post, with `comment_id` of a comment under it, or with
 * `story_id` alone of a story, as `POST /moderation/reports` takes it
 * (moderation protocol section 1).
 */
export type NewReport = components["schemas"]["NewReport"];

/**
 * The hub's confirmation of a report: its id and when the hub received it.
 * `repeat` when the account reported the content in its open case before,
 * and the confirmation is that first report's.
 */
export type ReportReceipt = components["schemas"]["ReportReceived"] & { readonly repeat: boolean };

/** The hub's confirmation of a complaint: its id and when the hub received it. */
export type ComplaintReceived = components["schemas"]["ComplaintReceived"];
export type AppealReceived = components["schemas"]["AppealReceived"];
/** What the review decided of one of this account's comments, as the hub sent it. */
export type ReviewStatement = components["schemas"]["ReviewStatement"];

/** What the hub's answer to a complaint, signed or with a code, means. */
export function complaintOutcome(
  answer: { ok: true; data: ComplaintReceived } | { ok: false; error: ApiError },
): Outcome<ComplaintReceived> {
  if (!answer.ok) return { ok: false, problem: problemOf(answer.error, "complaint") };
  // The client does not check the answer against the schema; a day the page
  // cannot show is an answer it cannot read.
  const { complaint_id, received_at }: { complaint_id: unknown; received_at: unknown } =
    answer.data;
  return typeof complaint_id === "string" && Number.isSafeInteger(received_at)
    ? { ok: true, value: answer.data }
    : { ok: false, problem: { kind: "server" } };
}

export type StatementsPage = {
  /** The statements about posts, newest first. */
  readonly statements: readonly Statement[];
  /** The statements about comments on the same page, newest first. */
  readonly commentStatements: readonly Statement[];
  /** The statements about stories on the same page, newest first. */
  readonly storyStatements: readonly Statement[];
  /** The statements about this account's profile on the same page, newest first. */
  readonly profileStatements: readonly Statement[];
  /** The statements about the pages of this account's organisations on the same page, newest first. */
  readonly organisationStatements: readonly Statement[];
  /** The statements about the pages of this account's projects on the same page, newest first. */
  readonly projectStatements: readonly Statement[];
  /** The statements about what this account wrote in requests to work together on the same page, newest first. */
  readonly requestStatements: readonly Statement[];
  /** The comments of this account that the review did not publish, on the same page, newest first. */
  readonly reviewStatements: readonly ReviewStatement[];
  /** The warnings for messages this account sent on the same page, newest first. */
  readonly messageStatements: readonly Statement[];
  readonly nextCursor: string | null;
};

/**
 * One of this account's reports with the decision of its case (moderation
 * protocol section 7), as the hub sent it. As with `Statement`, a newer
 * hub's value arrives as it is, and `reportText` checks it.
 */
export type OwnReport =
  | components["schemas"]["OwnReport"]
  | components["schemas"]["OwnStoryReport"]
  | components["schemas"]["OwnProfileReport"]
  | components["schemas"]["OwnOrganisationReport"]
  | components["schemas"]["OwnProjectReport"]
  | components["schemas"]["OwnRequestReport"]
  | OwnMessagesReport;

/** Has the members of a report of a profile, so it says what else it is about. */
type OwnMessagesReport = components["schemas"]["OwnMessagesReport"] & {
  readonly about: "messages";
};

export type ReportsPage = {
  /** The reports of posts, newest first. */
  readonly reports: readonly OwnReport[];
  /** The reports of comments on the same page, newest first, each with `comment_id`. */
  readonly commentReports: readonly OwnReport[];
  /** The reports of stories on the same page, newest first, each with `story_id`. */
  readonly storyReports: readonly OwnReport[];
  /** The reports of profiles on the same page, newest first, each with `account`. */
  readonly profileReports: readonly OwnReport[];
  /** The reports of organisations on the same page, newest first, each with `organisation_id`. */
  readonly organisationReports: readonly OwnReport[];
  /** The reports of projects on the same page, newest first, each with `project_id`. */
  readonly projectReports: readonly OwnReport[];
  /** The reports of requests to work together on the same page, newest first. */
  readonly requestReports: readonly OwnReport[];
  /** The reports of messages on the same page, newest first, each with `account`, who sent them. */
  readonly messageReports: readonly OwnReport[];
  readonly nextCursor: string | null;
};

/** One of the account's notifications, as `GET /notifications/mine` lists it. */
export type Notification = components["schemas"]["Notification"];

export type NotificationsPage = {
  readonly notifications: readonly Notification[];
  readonly nextCursor: string | null;
};

/**
 * What names the decision a complaint contests (moderation protocol
 * section 8.1): the case of the author's statement, or the reporter's report.
 */
export type ComplaintAbout = { readonly case_id: string } | { readonly report_id: string };

/** One of this account's posts that a moderation decision withheld, verified on this device. */
export type WithheldPost = {
  readonly post: Post;
  /**
   * The hub's word, outside every signature: the content ids of the post's
   * media it delisted (moderation protocol section 5).
   */
  readonly delisted: readonly string[];
};

/**
 * One of this account's comments that a moderation decision withheld,
 * verified as the own comments are.
 */
export type WithheldComment =
  | { readonly kind: "text"; readonly text: string; readonly language: string | null }
  /** No device of the account signed it, or it is not the one asked for. */
  | { readonly kind: "unverified" };

/** A page of search results, as `GET /profiles/search` answers. */
/** The orders of a search of projects or posts. */
export type SearchOrder = "newest" | "oldest";

export type SearchPage = {
  readonly profiles: readonly PublicProfile[];
  readonly nextCursor: string | null;
};

/** The two lists of the follow graph, which only their own account may read. */
export type PeopleList = "followers" | "following";

/** One page of accounts, by id, newest first. */
export type AccountsPage = {
  readonly accounts: readonly string[];
  /** Which of them are organisations or projects. The others are people. */
  readonly pages?: ReadonlyMap<string, PageKind>;
  readonly nextCursor: string | null;
};

/**
 * One page of the accounts that like one of this account's posts, newest
 * like first, with how many accounts like it. Only the post's author can
 * read it.
 */
export type LikersPage = {
  /** The hub's total, which still counts a deleted liker until its erasure ran. */
  readonly total: number;
  readonly accounts: readonly string[];
  readonly nextCursor: string | null;
};

/**
 * A published comment under a post, after the client core verified it
 * against its writer's root key and the hub's signed record (comments
 * protocol section 9).
 */
export type PostComment = {
  readonly id: string;
  /** The account that signed it. */
  readonly writer: string;
  /**
   * The day the account got a new key by email, for 90 days, or null: show it
   * (`page/cameBack.ts`). Nobody can prove that it is still the same person.
   */
  readonly cameBackAt: number | null;
  readonly text: string;
  readonly language: string | null;
  /** When the hub received it, from its signed record, in seconds since the Unix epoch. */
  readonly receivedAt: number;
  /** The hub says that only the members of the project it was written in read it. */
  readonly membersOnly?: true;
};

/** One page of a post's published comments, oldest first, as the hub orders them. */
export type CommentsPage = {
  /** The comments that verified. */
  readonly comments: readonly PostComment[];
  /** Whether the page held comments that did not verify, which are left out. */
  readonly failed: boolean;
  readonly nextCursor: string | null;
  /**
   * The comment the post's author pinned, if it verified: on the first page of
   * the public list, whose pages hold it at its place too.
   */
  readonly pinned?: PostComment;
  /**
   * Whose new comments the post takes, on every page of the public list alike.
   * Left out for everyone's and on the hidden list.
   */
  readonly commentsFrom?: CommentsFrom;
};

/**
 * One of the account's own comments that is not published, as the hub
 * keeps it: the text this device signed, checked against this device's
 * key, and the hub's unsigned word on its review.
 */

export type OwnComment = {
  readonly id: string;
  readonly text: string;
  /** `unknown` for a state this build does not know, as a later hub may send. */
  readonly state: Exclude<CommentState, "published"> | "unknown";
  /**
   * Why the reviewer sent it back or held it; `null` in the other states
   * and for a reason this build does not know.
   */
  readonly reason: CommentReason | null;
  /**
   * Where the writer's appeal stands: `open`, `rejected`, `unknown` for
   * a value this build does not know, or `null` when no appeal was lodged.
   */
  readonly appeal: AppealState | "unknown" | null;
};

/**
 * The own comments under a post that are not published, from any device of
 * the account, and whether the hub listed any, under this post or another,
 * that did not verify against the account's root key on this device.
 */
export type OwnComments = {
  readonly comments: readonly OwnComment[];
  readonly failed: boolean;
};

/** The content of a text story. */
export type TextStoryContent = {
  readonly kind: "text";
  readonly text: string;
};

/** The content of an image story, with what the screen needs to fetch and frame the picture. */
export type ImageStoryContent = {
  readonly kind: "image";
  readonly image: PostImage;
  /** What its author laid over the picture. */
  readonly words: StoryWords | null;
};

/** The content of a video story, played as a video of a post is. */
export type VideoStoryContent = {
  readonly kind: "video";
  readonly recording: PostRecording;
  /** As over a picture. */
  readonly words: StoryWords | null;
  /**
   * What a post of the same video states beside, all but its size, which
   * `readVideoSize` asks the hub. `null` for a copy that this device keeps.
   */
  readonly signed: {
    /** The id of its manifest. */
    readonly manifest: string;
    readonly durationMillis: number;
    readonly width: number;
    readonly height: number;
  } | null;
};

/** What a verified story shows: a text card, one image or one video. */
export type StoryContent = TextStoryContent | ImageStoryContent | VideoStoryContent;

/**
 * A verified story of an account, after the client core checked it
 * against the account's root key and the hub's signed record (stories
 * protocol section 9).
 */
export type Story = {
  readonly id: string;
  readonly account: string;
  /**
   * The day the account got a new key by email, for 90 days, or null: show it
   * (`page/cameBack.ts`). Nobody can prove that it is still the same person.
   */
  readonly cameBackAt: number | null;
  readonly content: StoryContent;
  readonly language: string | null;
  /** Whether its author signed it as advertising (posts protocol section 13). */
  readonly paidPartnership: boolean;
  /** As for a post: the hub's mark beside it. */
  readonly markedAsAd?: true;
  readonly paidBy?: Payer;
  /** Whether it was taken off its project. Its author alone then reads it. */
  readonly takenOff?: true;
  /** The account it mentions, or `null`, also once the name was taken out. */
  readonly mentioned: string | null;
  /** When the hub published it, from its signed record, in seconds since the Unix epoch. */
  readonly publishedAt: number;
  /** When it ends: `publishedAt` plus 86400 seconds (section 8.1). */
  readonly expiresAt: number;
};

/** An account's live stories that verified, oldest first, and whether any did not. */
export type AccountStories = {
  readonly stories: readonly Story[];
  readonly failed: boolean;
  /** The ids of those of a kind this version cannot show, which their author's key signed. */
  readonly unsupported: readonly string[];
};

/**
 * The first reading of `AccountApi.storyTime` at which a verified story no
 * longer shows: its end less the protocol's clock skew of 300 seconds
 * (stories protocol sections 8.2 and 8.3).
 */
export function storyStopsAt(story: Story): number {
  return story.expiresAt - 300;
}

/** A comment signed on this device, or why the client core did not sign it. */
export type SignedOutcome =
  | { readonly ok: true; readonly comment: SignedComment }
  | { readonly ok: false; readonly problem: Problem };

/** One photo of a post the composer holds: the copy it publishes, and how the post shows it. */
export type ComposedPhoto = {
  /** The content id of the copy's bytes, hex. */
  readonly contentId: string;
  readonly size: number;
  readonly mediaType: string;
  readonly width: number;
  readonly height: number;
  readonly aspect: AspectRatioCode;
  /** As the person typed it: the session constructs it as it does the text. */
  readonly altText: string;
};

/**
 * A post as the composer holds it. Its blocks are the recording, the photos in their
 * order, then the text, if any is left after construction.
 */
export type ComposedPost = {
  /** As the person typed it. */
  readonly text: string;
  readonly language: string | null;
  readonly paidPartnership: boolean;
  readonly photos: readonly ComposedPhoto[];
  /** The video or the sound, which comes first in the post, or `null`. */
  readonly recording: ComposedRecording | null;
  /** Where it shows from its publication on. */
  readonly places: AskedPlaces;
  /** Whose comments it takes from its publication on. */
  readonly commentsFrom: CommentsFrom;
  /** What it is about from its publication on, or `null` for no topic. */
  readonly topic: Topic | null;
  /** The organisation it is by, or `null` for the person. */
  readonly organisation: string | null;
  /** Set for a highlight of the person, which stands on their profile alone. */
  readonly highlight?: true;
  /** The provider that holds the photos already, as those of a live story. */
  readonly heldAt?: string | null;
  /** The part of a collaboration it is a draft of, which nobody else reads. */
  readonly part?: PartOfTerms | null;
  /** The shared draft of `organisation` that it saves, or that a post made of it ends. */
  readonly shared?: SharedDraftOf | null;
  /** The request whose partnership it counts for. */
  readonly partnership?: string | null;
};

/** A video or a sound of a post as the composer holds it: its clean copy, described. */
export type ComposedRecording = Pick<RecordingCopy, "contentId" | "size" | "durationMillis"> & {
  /** A video's description or a sound's title, as the person typed it. */
  readonly words: string;
  /** A video's picture of exactly its size, or `null` for sound. */
  readonly poster: {
    readonly contentId: string;
    readonly size: number;
    readonly width: number;
    readonly height: number;
  } | null;
  /** The picture beside a sound, or `null` without one. */
  readonly cover: {
    readonly contentId: string;
    readonly size: number;
    /** As the person typed it. */
    readonly altText: string;
  } | null;
};

/** Why the client core does not take a post: its code, and the block at fault counted from 0. */
export type PostFault = { readonly code: string; readonly block: number | null };

export type PreparedPost =
  | { readonly ok: true; readonly pending: PendingPost }
  | { readonly ok: false; readonly fault: PostFault };

/** What a run of `publishPost` needs beyond what the session holds. */
export type PublishRun = Pick<
  PublishOptions,
  "pending" | "bytes" | "hasOther" | "save" | "signal" | "onProgress"
>;

/** What `abandonPost` needs beyond what the session holds. */
export type AbandonRun = Pick<AbandonOptions, "pending" | "save" | "signal">;

/**
 * The project in which a story is to show. `membersOnly` says what the person
 * read, as for `AskedPlaces`.
 */
export type AskedProject = { readonly id: string; readonly membersOnly: boolean };

const inProject = (asked: AskedProject | null) =>
  asked === null ? {} : { project: asked.id, membersOnly: asked.membersOnly };

/** What a run of a story needs beyond its photo or video and what the session holds. */
type MediaStoryRun = {
  /** What lies over the picture, as the person typed it, or nothing if that is empty after construction. */
  readonly words: StoryWords;
  readonly language: string | null;
  readonly paidPartnership: boolean;
  /** The account it mentions, or `null`. */
  readonly mention: string | null;
  /** The organisation it is by, or `null` for the person. */
  readonly organisation: string | null;
  /** The part of a collaboration it is a draft of, or `null` to publish it. */
  readonly part: PartOfTerms | null;
  /** The request whose partnership it counts for, or `null`. */
  readonly partnership: string | null;
  /** The project it shows in instead of on its account's page, or `null`. */
  readonly project: AskedProject | null;
  /** What the run before of the same story returned, or null for a new story. */
  readonly resumable: MediaStoryResumable | null;
  readonly signal: AbortSignal;
  readonly onProgress: (progress: PublishProgress) => void;
};

/** What a run of `publishImageStory` needs. */
export type ImageStoryRun = MediaStoryRun & {
  /** The copy to publish, in the 9:16 frame. */
  readonly photo: PreparedPhoto;
  /** As of `publishPost`. */
  readonly hasOther?: PublishOptions["hasOther"];
  /** As the person typed it, as in `ComposedPhoto`. */
  readonly altText: string;
};

/** What a run of `publishVideoStory` needs. */
export type VideoStoryRun = MediaStoryRun & {
  /** The video, in the 9:16 frame, with its description and its picture. */
  readonly recording: ComposedRecording;
  /** The bytes of the video or of its picture, by content id. */
  readonly bytes: PublishOptions["bytes"];
};

/**
 * How a run of a story with media ended: as the client core says, with a
 * refusal as the problem it means, or `aborted` as `signal` or the session ended it.
 */
export type MediaStoryOutcome =
  | Extract<MediaStoryResult, { kind: "published" | "submitted" | "retry" }>
  | {
      readonly kind: "refused";
      readonly problem: Problem;
      /** What the client core or the hub said, unless the session refused it. */
      readonly code?: MediaStoryRefusalCode;
      readonly resumable: MediaStoryResumable | null;
    }
  | { readonly kind: "aborted"; readonly resumable: MediaStoryResumable | null };

/** Picking photos and writing the copies a post or a story publishes, on a platform that can. */
export type PhotoKit = {
  /** The camera, where the platform gives the app one. */
  readonly camera?: Camera | undefined;
  /** The platform's picker, for one file with `multiple` false: the files chosen, in their order, or none. */
  pick(multiple?: boolean): Promise<readonly PickedPhoto[]>;
  /** The copy of a picked file in the frame `aspect`, or in the nearest one, its longer side at most `longSide` (`preparePhoto`). */
  prepare(source: FileBytes, aspect: AspectRatioCode | null, longSide?: number): Promise<PhotoPrep>;
  /** Writes the photos of posts, stories and messages as AVIF too, on a platform that can. */
  readonly avif?: AvifPhotos | undefined;
};

/** What an organisation publishes in its voice. */
export type Published = "post" | "story";

export type Outcome<T> =
  | { readonly ok: true; readonly value: T }
  | { readonly ok: false; readonly problem: Problem };

/** An account of the story row, or a project, with the id of its newest live story. */
export type StoryRowAccount = {
  readonly account: string;
  readonly newestStoryId: string;
  /** Whether `account` is a project's id. */
  readonly isProject?: true;
};

/** The computer an account connected for its photos, as the hub knows it. */
export type OwnNode = components["schemas"]["NodeView"];

/** The blocks of this account, or of an organisation it acts for. */
export interface BlocksApi {
  /** Whether it blocks `account`. */
  readBlock(account: string): Promise<Outcome<boolean>>;
  /** Blocks `account`, or lifts the block. Doing it twice changes nothing. */
  setBlock(account: string, on: boolean): Promise<Outcome<null>>;
  /** One page of the accounts it blocks, newest block first, of `limit` at most 100. */
  readBlocks(cursor: string | null, limit?: number): Promise<Outcome<AccountsPage>>;
}

/** What a signed-in screen can ask the hub, as this account. */
export interface AccountApi extends BlocksApi {
  readonly organisations: OrganisationsApi;
  /** Posting as one of them. */
  readonly voice: VoiceApi;
  readonly projects: ProjectsApi;
  /** The projects of `organisation`, for which this account acts in all of them or in those it was named for. */
  projectsOf(organisation: string): OrganisationProjectsApi;
  readonly collaborations: OwnCollaborationsApi;
  readonly sharedDrafts: SharedDraftsApi;
  readonly money: MoneyApi;
  /** The account id, 32 lowercase hex digits. */
  readonly account: string;
  /** The account's profile, or `null` if it has none yet. */
  readProfile(): Promise<Outcome<OwnProfile | null>>;
  saveProfile(input: ProfileInput): Promise<Outcome<OwnProfile>>;
  readOwnNumbers(): Promise<Outcome<OwnNumbers>>;
  /**
   * One page of the account's posts, newest first, or of those in the voice
   * of `organisation`, for its members. `null` for the first page.
   */
  readPosts(cursor: string | null, organisation?: string): Promise<Outcome<PostsPage>>;
  /**
   * One page of the statements of reasons about this account's content,
   * newest first, or with `organisation` of those about it that this member
   * of it may read. Signed.
   */
  readStatements(cursor: string | null, organisation?: string): Promise<Outcome<StatementsPage>>;
  /**
   * What of this account, or of `organisation` as far as this member may read
   * it, nobody else sees until a person checked it, the last one first. Signed.
   */
  readHeld(organisation?: string): Promise<Outcome<readonly HeldEntry[]>>;
  /**
   * What the hub gave authorities about this account, or about `organisation`
   * for its owners and admins, as far as it told them, the last one first. For
   * another member there is nothing. Signed.
   */
  readDisclosures(organisation?: string): Promise<Outcome<readonly Disclosure[]>>;
  /**
   * One of this account's posts that a moderation decision withheld,
   * verified as the own posts are, or `null` when the hub serves none: it
   * no longer holds the post, or, as an older hub, has no such route. An
   * id that is not a post id gets `null` without a request. One by
   * `organisation` is verified as the posts of others are. Signed.
   */
  readWithheldPost(postId: string, organisation?: string): Promise<Outcome<WithheldPost | null>>;
  /**
   * One of this account's comments that a moderation decision withheld, or
   * `null` when the hub serves none: the writer deleted it, or, as an
   * older hub, the hub has no such route. An id that is not a comment id
   * gets `null` without a request. Signed.
   */
  readWithheldComment(commentId: string): Promise<Outcome<WithheldComment | null>>;
  /**
   * One page of this account's reports with their decisions, newest first, or
   * with `organisation` of those of the organisation, for its owners and
   * admins. Signed.
   */
  readReports(cursor: string | null, organisation?: string): Promise<Outcome<ReportsPage>>;
  /**
   * One page of this account's notifications, newest first; with
   * `newerThan`, only those with a higher id. With `organisation`, those of
   * the organisation, for its editors, admins and owners. Signed.
   */
  readNotifications(
    query: { readonly cursor: string | null; readonly newerThan: number | null },
    organisation?: string,
  ): Promise<Outcome<NotificationsPage>>;
  /**
   * Lodges the account's complaint against the decision `about` names. The
   * hub answers a repeat with the first complaint, so sending the same
   * again after a lost answer changes nothing. With `organisation`, as an
   * owner or admin of it. Signed.
   */
  lodgeComplaint(
    about: ComplaintAbout,
    explanation: string,
    organisation?: string,
  ): Promise<Outcome<ComplaintReceived>>;
  /**
   * Reports a post, or a comment under it. The hub answers a repeat while
   * the case is open with the first report, so sending the same again
   * after a lost answer changes nothing. A post id or comment id that is
   * not one gets the answer of a post or comment that is gone without a
   * request. With `reporter`, an organisation, which reports a request to
   * work together and nothing else, the report is its own. Signed.
   */
  reportPost(report: NewReport, reporter?: string): Promise<Outcome<ReportReceipt>>;
  /** One page of another account's posts, newest first. */
  readPostsOf(account: string, cursor: string | null): Promise<Outcome<PostsPage>>;
  /**
   * The day another account got a new key by email, for 90 days, or null, also
   * while the hub does not answer. Its page says it in full.
   */
  readCameBack(account: string): Promise<number | null>;
  /** All highlights of an account, this one or another, newest first. */
  readHighlights(account: string): Promise<Outcome<readonly Post[]>>;
  /** One page of the posts of an organisation's or a project's page, each with its own author. */
  readPagePosts(page: string, cursor: string | null): Promise<Outcome<PostsPage>>;
  /**
   * One page of the posts of a project as its members read them, also while nobody else does.
   * With `membersOnly`, for a project that is not public, each says so. Signed.
   */
  readProjectPosts(
    project: string,
    cursor: string | null,
    membersOnly: boolean,
  ): Promise<Outcome<PostsPage>>;
  /** How many accounts follow an organisation or project this account is a member of. */
  readPageFollowers(page: string): Promise<Outcome<number>>;
  /**
   * One post, verified as the feed's posts are. An id that is not a post id
   * gets the answer of a post that is gone without a request. Unsigned, and
   * signed only once the hub serves everybody no such post: a member of a
   * private project reads its posts, and the hub does not learn who opens a
   * public one.
   */
  readPost(postId: string, signal: AbortSignal): Promise<Outcome<Post>>;
  /** One page of the explore sample, the same for everyone. Unsigned. */
  readExplore(cursor: string | null): Promise<Outcome<PostsPage>>;
  /** One page of everybody's posts with the topic, newest first. Unsigned. */
  readTopic(topic: Topic, cursor: string | null): Promise<Outcome<PostsPage>>;
  /** The places a post can be about, and the ids of those with posts. Unsigned. */
  readAreas(): Promise<Outcome<Areas>>;
  /** One page of everybody's posts about the place or one inside it, newest first. Unsigned. */
  readArea(area: string, cursor: string | null): Promise<Outcome<PostsPage>>;
  /** The running collections in Explore, the same for everyone. Unsigned. */
  readCollections(): Promise<Outcome<readonly Collection[]>>;
  /** One collection with all its posts, in the order the team gave them, and no next page. Unsigned. */
  readCollection(id: string): Promise<Outcome<PostsPage & { readonly meta: Collection }>>;
  /** One page of the following feed, newest first. */
  readFeed(cursor: string | null): Promise<Outcome<PostsPage>>;
  /**
   * One page of profiles matching `query`, in the order `sort` names.
   * Unsigned: the hub does not learn who searched.
   */
  searchProfiles(
    query: string,
    sort: "newest" | "handle",
    cursor: string | null,
    signal?: AbortSignal,
  ): Promise<Outcome<SearchPage>>;
  /**
   * One page of the posts with the words of `query`, by publication.
   * Unsigned: the hub does not learn who searched.
   */
  searchPosts(
    query: string,
    order: SearchOrder,
    cursor: string | null,
    signal: AbortSignal,
  ): Promise<Outcome<PostsPage>>;
  /** The profile with this handle, or `null` if the hub serves none. */
  readProfileByHandle(handle: string): Promise<Outcome<PublicProfile | null>>;
  /** The profile of this account, or `null` if the hub serves none. */
  readProfileOf(account: string): Promise<Outcome<PublicProfile | null>>;
  /**
   * What `readProfileOf` answers about each of `accounts`, read together. One
   * whose profile could not be read is missing.
   */
  readProfilesOf(accounts: readonly string[]): Promise<ReadonlyMap<string, PublicProfile | null>>;
  /** The same as somebody without an account reads it: this device signs nothing for it. */
  readonly unsigned: Pick<VisitorApi, "account" | "readProfileOf" | "readProfilesOf">;
  /** Whether the hub deleted this account. */
  readDeleted(account: string): Promise<Outcome<boolean>>;
  /** Whether this account follows `account`. */
  readFollow(account: string): Promise<Outcome<boolean>>;
  /**
   * Follows `account`, or stops following it. Doing it twice changes nothing.
   * `page` is the kind of page the person did it on, unless that of a person:
   * the device keeps the root key of an organisation.
   */
  setFollow(account: string, on: boolean, page?: PageKind): Promise<Outcome<null>>;
  /** The blocks of `organisation`, of which this account is an admin or owner. */
  blocksOf(organisation: string): BlocksApi;
  /** One page of one of the account's own lists. */
  readPeople(list: PeopleList, cursor: string | null): Promise<Outcome<AccountsPage>>;
  /** Removes `account` from the accounts that follow this one. */
  removeFollower(account: string): Promise<Outcome<null>>;
  /**
   * Whether this account likes each of 1 to 50 posts, by post id. The hub
   * answers `false` alike for a post it does not publish.
   */
  readLikes(postIds: readonly string[]): Promise<Outcome<ReadonlyMap<string, boolean>>>;
  /**
   * Likes a post, or takes the like back. Doing it twice changes nothing. A
   * post the hub no longer publishes is the problem `post_gone`.
   */
  setLike(postId: string, on: boolean): Promise<Outcome<null>>;
  /**
   * One page of the accounts that like one of this account's posts, or
   * `null` if the hub has no such post of this account: another account's,
   * deleted, or never published. An id that is not a post id, as in an
   * address typed by hand, gets `null` too, without a request.
   *
   * With `organisation`, the total of a post in its voice, for its members.
   * The hub then names no account, and there is no next page.
   */
  readLikers(
    postId: string,
    cursor: string | null,
    organisation?: string,
  ): Promise<Outcome<LikersPage | null>>;
  /** One page of the ids of the live stories this account likes. It names no story to the hub. */
  readLikedStories(
    cursor: string | null,
  ): Promise<Outcome<{ readonly ids: readonly string[]; readonly nextCursor: string | null }>>;
  /**
   * Likes a story, or takes the like back. Doing it twice changes nothing. A
   * story that ended, or that this account does not read, is the problem
   * `story_gone`.
   */
  setStoryLike(storyId: string, on: boolean): Promise<Outcome<null>>;
  /** `readLikers` of a live story; `null` also once it ended. */
  readStoryLikers(
    storyId: string,
    cursor: string | null,
    organisation?: string,
  ): Promise<Outcome<LikersPage | null>>;
  /**
   * Tells the hub that this device showed 1 to 50 posts or stories. The hub
   * adds to their numbers what counts and answers alike whatever did.
   */
  reportSeen(kind: SeenKind, ids: readonly string[]): Promise<Outcome<null>>;
  /**
   * How often one of this account's posts or stories was viewed, or `null`
   * if the hub has no such number for this account: the content is another
   * account's, deleted, or a story that ended. An id of another form gets
   * `null` without a request. With `organisation`, of what it published, and
   * `null` also for whoever is neither editor, admin nor owner there.
   */
  readOwnViews(kind: SeenKind, id: string, organisation?: string): Promise<Outcome<number | null>>;
  /**
   * One page of a post's published comments, each verified on this device,
   * or `null` if the hub publishes no such post. An id that is not a post
   * id gets `null` without a request. Unsigned, as the hub's route is: the
   * answer is the same for every reader. `asMember` signs it, and the hub adds
   * what was written while the post stood in a private project of the
   * account's. `signal` stops it.
   */
  readComments(
    postId: string,
    cursor: string | null,
    signal: AbortSignal,
    asMember?: boolean,
  ): Promise<Outcome<CommentsPage | null>>;
  /**
   * One page of the comments this account hid under its post `postId`,
   * verified as `readComments` verifies, or `null` if the hub has no such
   * post of this account. Signed, as the hub's route is. With
   * `organisation`, here and in the three calls below, for a post in its
   * voice, of which this account is an editor or above.
   */
  readHiddenComments(
    postId: string,
    cursor: string | null,
    signal: AbortSignal,
    organisation?: string,
  ): Promise<Outcome<CommentsPage | null>>;
  /**
   * Hides a published comment under one of this account's posts, or shows
   * a hidden one again. Doing it twice is safe. A comment the hub no
   * longer holds as published or hidden under such a post (deleted,
   * removed by a moderator) answers `"gone"`: nothing was hidden or shown,
   * and it is out of the list asked about either way.
   */
  setCommentHidden(
    commentId: string,
    hidden: boolean,
    organisation?: string,
  ): Promise<Outcome<"done" | "gone">>;
  /**
   * Pins a published comment under one of this account's posts, in place of
   * the one pinned before, or takes its pin away. Doing it twice is safe. A
   * comment the hub no longer publishes under such a post answers `"gone"`.
   */
  setCommentPinned(
    commentId: string,
    pinned: boolean,
    organisation?: string,
  ): Promise<Outcome<"done" | "gone">>;
  /**
   * Sets whose new comments one of this account's posts takes.
   * Doing it twice is safe. A post the hub no longer holds as this
   * account's answers `"gone"`.
   */
  setCommentsFrom(
    postId: string,
    from: CommentsFrom,
    organisation?: string,
  ): Promise<Outcome<"done" | "gone">>;
  /**
   * Signs a comment on the post `postId` with this device's key. The text
   * goes through the text construction of the posts protocol first, and
   * the client core runs the publish rule of the comments protocol
   * (section 8) before it signs.
   */
  signComment(postId: string, text: string, language: string | null): SignedOutcome;
  /**
   * Sends a signed comment and answers the state the hub keeps it in.
   * Sending the same signed comment again names the same comment, so a
   * retry after a lost answer makes no second one. With `replaces`, the
   * hub deletes that comment and takes this one in its place.
   */
  sendComment(comment: SignedComment, replaces?: string): Promise<Outcome<CommentState>>;
  /** Deletes one of the account's comments, in any state. Deleting it twice is safe. */
  deleteComment(commentId: string): Promise<Outcome<null>>;
  /**
   * Appeals a comment that the review did not publish to a moderator. The hub answers a
   * repeat with the first appeal, so sending the same again after a lost
   * answer changes nothing. A comment id that is not one gets `appeal_gone`
   * without a request. Signed.
   */
  appealComment(commentId: string): Promise<Outcome<AppealReceived>>;
  /**
   * The account's own comments under the post `postId`, or with null under
   * any post, that are not published, newest first. The hub lists them for every post at once,
   * so this reads each page of that list, up to `OWN_COMMENTS_PAGES`, and
   * keeps the ones asked for. A comment that no device of the account
   * signed is left out and sets `failed`.
   */
  readOwnComments(postId: string | null, signal?: AbortSignal): Promise<Outcome<OwnComments>>;
  /**
   * One of the account's comments if it is published, verified as the own
   * comments are. `null` for one that is gone, in another state or does not verify.
   */
  readPublishedComment(
    commentId: string,
    signal: AbortSignal,
  ): Promise<Outcome<Pick<OwnComment, "id" | "text"> | null>>;
  /**
   * The live stories of `account`, each verified on this device, with the
   * viewer state that verifies other accounts' posts. Unsigned, as the
   * hub's route is: it names only the account. The hub answers an account
   * it does not know with no stories. `signal` stops it.
   */
  readStories(account: string, signal: AbortSignal): Promise<Outcome<AccountStories>>;
  /**
   * The live stories in a project, of several accounts, each checked against
   * its own author. A `member` also reads those for the members alone, in a
   * signed request.
   */
  readProjectStories(
    project: string,
    member: boolean,
    signal: AbortSignal,
  ): Promise<Outcome<AccountStories>>;
  /**
   * Takes a story off a project, of which this account, or the `organisation`
   * it acts for there, is the owner or an admin. Its author still has it.
   * Doing it twice changes nothing.
   */
  takeStoryOff(
    storyId: string,
    project: string,
    organisation: string | null,
  ): Promise<Outcome<null>>;
  /**
   * The accounts and projects this account follows that have a live story, newest story
   * first, in the hub's order, each with the id of its newest story.
   * Signed. A hint: an account's stories show only after `readStories`
   * verified them.
   */
  readStoryRow(): Promise<Outcome<readonly StoryRowAccount[]>>;
  /**
   * The time a story's end is compared with (`storyStopsAt`): the greater of
   * the device clock and the floor of the viewer state that verified the
   * stories, which never goes back, so a clock set back does not show an
   * ended story again.
   */
  storyTime(): number;
  /**
   * Signs a text story of this account with this device's key, by the
   * device clock, or one of `organisation` with its voice key, as a post by
   * it is signed. The text goes through the text construction of the posts
   * protocol first, and the client core runs the hub's publish rule before
   * it signs. `mention` is the account it mentions.
   */
  signStory(
    text: string,
    language: string | null,
    paidPartnership: boolean,
    organisation: string | null,
    mention: string | null,
  ): Promise<Outcome<SignedStory>>;
  /**
   * Sends a signed story. Sending the same signed story again converges at
   * the hub, so a retry after a lost answer makes no second story. A story
   * the hub refused as `story_stale` is never published: sign anew. So is
   * one of `organisation` whose key it refused. With `part` it goes to the
   * other side of a collaboration as a draft, and nobody publishes it. With
   * `partnership` it counts for the one of that request. With `project` it
   * shows there and not on its account's page.
   */
  publishStory(
    story: SignedStory,
    organisation: string | null,
    signal: AbortSignal,
    part?: PartOfTerms | null,
    partnership?: string | null,
    project?: AskedProject | null,
  ): Promise<Outcome<null>>;
  /**
   * Advances a photo story with this device's key (`publishImageStory` of
   * `@whitespace/crypto`): upload, registration, publication. It never
   * waits. The description goes through the text construction first.
   */
  publishImageStory(run: ImageStoryRun): Promise<MediaStoryOutcome>;
  /** Advances a video story as `publishImageStory` does a photo story (`publishVideoStory`). */
  publishVideoStory(run: VideoStoryRun): Promise<MediaStoryOutcome>;
  /**
   * The size in bytes of the video `original` of this account's live story
   * with `manifest`. A new manifest of the same video states it, and no read
   * of a story does. Signed: the hub answers whoever made the manifest alone.
   */
  readVideoSize(manifest: string, original: string): Promise<Outcome<number>>;
  /**
   * Which member published a post or a story in the voice of `organisation`,
   * for its owners and admins, or `null` if it has none with this id or the
   * account may not know. `account` is `null` once the member deleted theirs.
   */
  readPublisher(
    what: Published,
    id: string,
    organisation: string,
  ): Promise<Outcome<{ readonly account: string | null } | null>>;
  /** Deletes a story by id, one of the account's or of `organisation`, as `deletePost` does. */
  deleteStory(storyId: string, organisation?: string): Promise<Outcome<null>>;
  /**
   * Takes this account's name out of a story that mentions it, for good.
   * Doing it twice changes nothing, and the hub answers alike for a story
   * that does not mention the account.
   */
  endStoryMention(storyId: string): Promise<Outcome<null>>;
  /**
   * The post the composer holds as a new pending post (`preparePost` of
   * `@whitespace/crypto`), or, given `from`, as the next value of that one
   * (`revisePost`), which keeps what `from` uploaded of the photos that
   * stay. The text and each alt text go through the text construction of
   * the posts protocol (section 9.1) first, and the client core then runs
   * every check `signPost` will run, so a fault shows before anything is
   * sent.
   */
  preparePost(post: ComposedPost, from: PendingPost | null): PreparedPost;
  /**
   * Advances a pending post with this device's key (`publishPost`):
   * uploads, registration, publication. Once the session has ended, it
   * sends nothing and answers `aborted`.
   */
  publishPost(run: PublishRun): Promise<PublishResult>;
  /**
   * Takes a video or a file of sound back that a draft uploaded, for
   * `organisation` or the account itself. The hub drops one that no post
   * names some hours later anyway, so nobody hears of a failure.
   */
  takeBackRecording(contentId: string, isSound: boolean, run: UploadedBy): void;
  /** Gives a pending post up at the hub (`abandonPost`). */
  abandonPost(run: AbandonRun): Promise<Abandoned>;
  /** The content id of a photo's bytes, hex (`contentIdText` of `@whitespace/crypto`). */
  contentIdOf(bytes: Uint8Array): string;
  /** A new store of one pending post in memory, for this tab (`MemoryPendingStore`). */
  pendingStore(): MemoryPendingStore;
  /** The ids of the stories this account opened on this device (`stories/opened.ts`). */
  openedStorage(): OpenedStorage;
  /**
   * The highest notification id this device showed the account
   * (`notifications/seen.ts`), with `organisation` in the list of that one.
   */
  seenStorage(organisation?: string): SeenStorage;
  /** Up to when this account has seen its feed on this device (`feed/rules.ts`). */
  feedSeenStorage(): AccountValue<number>;
  /** From whose own computers this device always loads photos (`state/nodeChoices.ts`). */
  nodeStorage(): AccountValue<readonly string[]>;
  /** How good photos and videos look on this device (`state/quality.ts`). */
  qualityStorage(): AccountValue<Wish>;
  /** Where this device keeps the account's own stories (`state/storyArchive.ts`). It writes nothing once the session ended. */
  archiveStore(): SecretStore;
  /** Draws a photo this device holds, where the platform shows images. */
  readonly decodeImage: ImageDecoder | undefined;
  /** Hands the person a file, where the platform can. */
  readonly saveFile: ((file: ExportFile) => Promise<unknown>) | undefined;
  /**
   * All device keys of the account from every page of the hub's list, which
   * nothing signs: this device's, then those that act, then those that
   * ended, newest first. The same answer says whether the terms changed.
   */
  readDevices(): Promise<Outcome<DeviceList>>;
  /**
   * What the account's device with the key id `device` published for the
   * account itself, newest first, without what is deleted or a moderator
   * removed. The stories are those that are live, at most 50 on one page.
   * What does not verify as signed by that device is left out, and `meta` says so.
   */
  readPublished(
    device: string,
    kind: PublishedKind,
    cursor: string | null,
  ): Promise<Outcome<DeviceEntries>>;
  /**
   * What the replacements of the recovery phrase say of this device,
   * verified. `kept`: when each one was signed that left it signed in.
   * `endedAt`: when the one was signed that signed it out, or `null`.
   * `recoveredAt`: when somebody came back into the account by mail, whose
   * key this device never takes, or `null`. `endedByWayBack`: that signed it
   * out, and nothing before.
   */
  readReplacements(): Promise<Outcome<Replacements>>;
  /** Replaces the recovery phrase. `ReplacementStore` alone calls all but `check` and `fresh`. */
  readonly replacement: ReplacementApi;
  /**
   * Whether this device still holds the key to the account itself, so that an
   * act takes `null` for it. Once it is gone, such an act answers `key_gone`.
   */
  readonly heldKey: {
    readonly isHere: () => boolean;
    readonly subscribe: (listener: () => void) => () => void;
  };
  /**
   * Signs another device out with what opens the key to the account, or
   * `null` for the key that this device holds: for good, with `null`, or while this device is new paused until the
   * time that this answers, and then for good.
   */
  blockDevice(device: string, from: KeyFrom | null): Promise<Outcome<number | null>>;
  /**
   * Lets a new device in from this one. Resolves why it did not, or `null`
   * once the new device has the answer, or the person left the page.
   */
  approveDevice(asks: AddDeviceAsks): Promise<Problem | null>;
  readonly passkeys: PasskeyApi;
  /** What asks who holds this phone, before an act with the root key that it holds itself. A browser has none. */
  readonly screenLock?: ScreenLock | undefined;
  readonly email: EmailApi;
  /**
   * Opens the conversations of this device. The first call loads the
   * messenger, on the web a script of its own; it fails if that does not
   * arrive within the time limit. `ConversationStore` alone calls it.
   */
  openMessages(): Promise<Pick<Messages, keyof Messages>>;
  /** Whether this device ever opened its conversations. Loads no messenger. */
  holdsMessages(): Promise<boolean>;
  /** When the hub got the newest backup of another device of the account, or `null`. Loads no messenger. */
  newestBackup(): Promise<Outcome<number | null>>;
  /** Brings back into `messages` what other devices backed up. */
  restoreMessages(
    messages: Pick<Messages, "backup">,
    rootKey: RootKey,
    signal: AbortSignal,
  ): Promise<Outcome<readonly Restored[]>>;
  /**
   * Runs `use` with the root key that `from` opens, and drops the key after.
   * With `from` `null` it is the one this device still holds. The problem says
   * why `from` opens none, or why `use` failed.
   */
  withRootKey<T>(from: KeyFrom | null, use: (rootKey: RootKey) => Promise<T>): Promise<Outcome<T>>;
  /** What the person dismissed on this device (`devices/devices.ts`). */
  dismissedStorage(): AccountValue<readonly string[]>;
  /** The passkeys that the person knows of on this device (`passkeys/known.ts`). */
  knownPasskeys(): AccountValue<readonly KnownPasskey[]>;
  /** The email address of the account that the person knows of on this device (`email/known.ts`). */
  knownAddress(): AccountValue<KnownAddress>;
  /** Whether this device waits for a passkey of its own (`passkeys/wish.ts`). */
  passkeyWish(): AccountValue<PasskeyWish>;
  /** The way back by mail into this account that ran when this device asked last (`devices/takeover.ts`). */
  takeoverStorage(): AccountValue<Takeover>;
  /** Asks the hub whether one runs. */
  readTakeover(): Promise<Outcome<Takeover | null>>;
  /** Stops it. It asks for no key to the account: whoever is robbed may have none at hand. */
  stopTakeover(): Promise<Outcome<null>>;
  /** What the hub can wake, and whether it wakes this device. */
  readPush(): Promise<Outcome<components["schemas"]["PushSettings"]>>;
  /** Registers a browser's `endpoint` for this device. `false`: the hub takes none of that service. */
  registerPush(target: components["schemas"]["NewPushTarget"]): Promise<Outcome<boolean>>;
  removePush(): Promise<Outcome<null>>;
  /** Chooses when the account's devices are told of news. Answers what the hub holds now. */
  chooseNews(news: components["schemas"]["News"]): Promise<Outcome<components["schemas"]["News"]>>;
  /** Chooses whether the account's devices are told of messages. Answers what the hub holds now. */
  chooseMessages(on: boolean): Promise<Outcome<boolean>>;
  /** Chooses the hours in which neither wakes the account's devices. Answers what the hub holds now. */
  chooseQuietHours(
    hours: components["schemas"]["QuietHours"],
  ): Promise<Outcome<components["schemas"]["QuietHours"]>>;
  /** What the person chose about pushes on this device (`push/push.ts`). */
  pushChoice(): AccountValue<string>;
  /** The words not sent, where this device keeps them (`state/keptWords.ts`). */
  keptWords(): AccountValue<Kept> | null;
  readonly push: PushPlatform;
  /**
   * Picking photos and writing their copies, where the platform can: the
   * web build. The native builds have neither yet, and offer text alone.
   */
  readonly photos?: PhotoKit;
  /** Picking a video or a sound and writing its copy, where the platform can and the build offers it. */
  readonly recordings?: RecordingKit;
  /**
   * Says where one of the account's posts shows from now on, and nowhere else,
   * or with `organisation` one in its voice. Doing it twice is safe.
   */
  placePost(postId: string, places: AskedPlaces, organisation?: string): Promise<Outcome<null>>;
  /**
   * Says what one of the account's posts is about, or with `organisation` one
   * in its voice. Doing it twice is safe.
   */
  setTopic(postId: string, topic: Topic | null, organisation?: string): Promise<Outcome<null>>;
  /** Says which place it is about, by its id, as `setTopic` its topic. */
  setArea(postId: string, area: string | null, organisation?: string): Promise<Outcome<null>>;
  /**
   * The collections in Explore that show a post of the account, and whether it
   * keeps all its posts out of them, or with `organisation` those of the organisation. Signed.
   */
  readOwnCollections(
    organisation?: string,
  ): Promise<
    Outcome<{ readonly keptOut: boolean; readonly collections: readonly OwnCollection[] }>
  >;
  /** Keeps all posts of the account out of collections, or lets the team choose them again. Doing it twice is safe. */
  keepAllOut(keptOut: boolean, organisation?: string): Promise<Outcome<null>>;
  /** Whether the account keeps one of its posts out of collections. Signed. */
  readKeptOut(postId: string): Promise<Outcome<boolean>>;
  /** The same as `keepAllOut` for one post. */
  keepOut(postId: string, keptOut: boolean, organisation?: string): Promise<Outcome<null>>;
  /** Takes somebody's post off a page the account owns or administers. Doing it twice is safe. */
  takeOffPage(postId: string, page: string): Promise<Outcome<null>>;
  /**
   * Deletes one of the account's posts, or with `organisation` one in its
   * voice, whoever published it. Deleting it twice is safe.
   */
  deletePost(postId: string, organisation?: string): Promise<Outcome<null>>;
  /**
   * Asks the hub for the account's export, checks it, and hands the file to
   * the platform to keep. The client core verifies and decrypts the sealed
   * answer (identity protocol section 10.9), then the bundle's own frame is
   * checked. Once the platform took the file, or the export failed or
   * stopped, the app wipes every copy it holds: the sealed answer and the
   * bundle here, and the client core wipes its own buffers of both before
   * it frees them. It cannot wipe what it does not hold: the browser's
   * buffers of the response, the Blob the download reads until its
   * address is revoked and the browser frees it, and memory of the
   * JavaScript engine that a copy passed through and that the engine has
   * not reused yet. Those last until they are reused or the tab closes.
   * `signal` stops it.
   */
  /** Who can see what the account publishes, as the hub holds it. Signed. */
  readReaders(): Promise<Outcome<Readers>>;
  /** Changes it, and answers what the hub then holds. Repeating it is safe. */
  setReaders(readers: Readers): Promise<Outcome<Readers>>;
  /**
   * One page of the account's usage per finished UTC day, newest first, or
   * with `organisation` of its usage, for its owners and admins. Signed.
   */
  readUsage(
    before: string | null,
    organisation?: string,
  ): Promise<Outcome<components["schemas"]["UsagePage"]>>;
  /** The hub, as a computer of the person's own must know it: its address and the key id of its root key. */
  readonly hub: { readonly address: string; readonly keyId: string };
  /**
   * The account's own computer for photos, or `null`. With `organisation`,
   * as in the next two, its computer: owners and admins read it, and owners
   * connect and disconnect it.
   */
  readNode(organisation?: string): Promise<Outcome<OwnNode | null>>;
  /** Sends the connect code. The hub checks the computer first, for up to 20 seconds. The same code again changes nothing. */
  connectNode(code: string, organisation?: string): Promise<Outcome<OwnNode>>;
  /** Ends uploads to the computer. Photos that lie there stay there. */
  disconnectNode(organisation?: string): Promise<Outcome<null>>;
  /** Saves the account's export in a file, or with `organisation` that one's, which only an owner gets. */
  exportAccount(
    signal?: AbortSignal,
    organisation?: string,
  ): Promise<Outcome<ExportSummary | null>>;
  /**
   * Downloads an image of a verified post from the providers its signed
   * manifest names and decodes it on this platform, only once its bytes
   * match the manifest. The image store is its one caller. `signal` stops
   * it, also while it waits for a provider's address. `gate` is waited for
   * before each provider is asked, and given back when the download moves
   * on from it (`ImageGate`). It hears whether the provider is a storage
   * node: an address on another host than the hub's is somebody else's
   * computer, so an operator's `WS_STORAGE_BASE_URL` must name the hub's.
   */
  readImage: ReadImage;
  /**
   * Reads the picture of a page for the screen, or `null` where the hub or
   * the decoder gives none. `PictureStore` alone calls it.
   */
  readPicture(picture: PagePicture, signal: AbortSignal): Promise<DecodedImage | null>;
  /** Shows `copy` as the picture of a page the account may edit, and answers its content id. Repeating it is safe. */
  setPicture(page: string, copy: PreparedPhoto): Promise<Outcome<string>>;
  /** Takes the picture off such a page. Doing it twice is safe. */
  removePicture(page: string): Promise<Outcome<null>>;
  /** Downloads an image as `readImage` does, through the hub's relay. The image store is its one caller. */
  relayImage: RelayImage;
  /**
   * Reads the hub's small preview of an image on somebody's own computer, or
   * `null` where the hub or the decoder gives none. The image store alone calls it.
   */
  readPreview: ReadPreview;
}

/**
 * What a person without an account can read: an account's page and a post
 * with its comments, verified by the same code as for an account and pinned
 * in memory only. Nothing here signs, and nothing is written to the device.
 */
export type VisitorApi = Pick<
  AccountApi,
  | "readProfileByHandle"
  | "readProfileOf"
  | "readProfilesOf"
  | "readDeleted"
  | "readPostsOf"
  | "readCameBack"
  | "readHighlights"
  | "readPost"
  | "readComments"
  | "readImage"
  | "relayImage"
  | "readPreview"
  | "readPicture"
> & { readonly account: null; readonly money: Pick<MoneyApi, "readRaised" | "readSupporters"> };

/** Whoever reads a public page. */
export type ReaderApi = AccountApi | VisitorApi;

type Busy = { readonly busy: boolean; readonly problem: Problem | null };

/**
 * The action a signed-in device runs: a sign-out or the account's
 * deletion. Both disable every other action, and each screen names the
 * one that runs.
 */
export type SignedInAction = "sign_out" | "delete";

export type SessionState =
  | { readonly status: "loading" }
  | { readonly status: "unavailable"; readonly reason: Unavailable }
  /**
   * The store did not answer when the app read the record, so the app does
   * not know whether this device holds an account. It never shows
   * onboarding then: a person could take a stored account for gone.
   */
  | ({ readonly status: "store_failed" } & Busy)
  /**
   * No account on this device. `busy` while a creation runs. `ended` says,
   * until the next start, that an account was here and how it left.
   */
  | ({
      readonly status: "none";
      readonly ended?: Ended;
      /** The sign-in with a passkey, from the first press on. Its page shows it, and `busy` holds, too. */
      readonly passkey?: { readonly problem: Problem | null };
    } & Busy)
  /**
   * A creation or a sign-in began and its outcome is not known. The keys are kept.
   * `attempts` says whether a request may have reached the hub. `record` is
   * the id of the stored record, as are the ones below: an action goes on
   * only while the record on disk still has it. `revision` is the version
   * of the record the screen describes: a resume in another tab writes a
   * new one before it sends, so starting over deletes only this version.
   */
  | ({
      readonly status: "pending";
      readonly record: string;
      readonly revision: number;
      readonly attempts: number;
      /** Whether it is a sign-in to an existing account, which loses nothing when it is given up. */
      readonly signIn: boolean;
    } & Busy)
  /**
   * The stored record does not read, or was made for another hub. `record`
   * is `null` when not even its id reads.
   */
  | ({
      readonly status: "damaged";
      readonly reason: "damaged" | "other_hub";
      readonly record: string | null;
    } & Busy)
  | {
      readonly status: "signed_in";
      readonly record: string;
      readonly account: string;
      /**
       * `recovery` once the account has its profile and while this device holds the
       * root key, until the person gave the account a passkey, kept the recovery
       * phrase or put both off.
       */
      readonly step: "recovery" | OnboardingStep;
      /** Whether this device still has the recovery phrase, which the person then has to write down. */
      readonly phraseDue: boolean;
      /**
       * The hub has a passkey or a key file that this device can check, as far as
       * this start knows, and nobody saw it open the account: this device keeps
       * the root key, and the next start asks for it.
       */
      readonly waySaved?: WaySaved;
      readonly api: AccountApi;
      /**
       * Whether the browser agreed to keep the site's storage: `null` until
       * it answers, or where it cannot say.
       */
      readonly storageKept: boolean | null;
      /** The action that runs, or `null`. */
      readonly busy: SignedInAction | null;
      readonly problem: Problem | null;
    }
  /**
   * This device signed out while it held the root key, which stays; the
   * device key is gone.
   * `gone` says why the sign-out ended on this device alone: the hub
   * answered that it deleted the account, or that it has no such account.
   * `null` for an ordinary sign-out the hub recorded.
   */
  | ({
      readonly status: "signed_out";
      readonly record: string;
      readonly account: string;
      readonly gone: GoneReason | null;
    } & Busy);

/** The environment once the client core has loaded. */
type Available = Omit<Extract<SessionEnvironment, { kind: "available" }>, "loadCore"> & {
  readonly core: CryptoCore;
  /** The media type codes of the smaller versions of photos that this device draws. */
  readonly versionTypes: readonly number[];
};

/** A passkey or a key file, as the person used it. */
type Used = Exclude<KeyFrom, string>;
/** What a sign-in does with it after that. */
type GoOn = (used: Used) => Promise<unknown>;

/**
 * The state machine of the session. One instance lives for the app's
 * lifetime, one per tab. `start` loads the client core and reads the stored
 * record. Every action reads the record again and goes on only if it is the
 * record the state names, in the state the action expects: the record on
 * disk, not this object, is the truth, and another tab can change it at any
 * time. Otherwise the action only reads the record and shows what it found.
 *
 * Each action that ran tells the other tabs through the environment's
 * channel, and each tab reads the record again when it hears that.
 *
 * Actions that run while another runs are ignored, so a double tap cannot
 * create two accounts or send two sign-outs. An action that comes while the
 * tab only reads the record after another tab's message waits for the read.
 */
export class SessionController {
  #state: SessionState = { status: "loading" };
  /** What the hub said since the app started, whoever was signed in. */
  readonly #hubSaid = { refusesAvif: false };
  readonly #listeners = new Set<() => void>();
  readonly #environment: SessionEnvironment;
  #crypto: WhitespaceCrypto | undefined;
  #ready: Available | undefined;
  #session: Session | undefined;
  #viewer: ViewerState | undefined;
  /**
   * Verifies other accounts' posts and the comments and stories read, and holds the own
   * root key first hand. In memory only: see `#verifyOthers`.
   */
  #othersPins: ViewerState | undefined;
  /** The reads of a person without an account, the same object for the controller's lifetime. */
  #visitor: VisitorApi | undefined;
  #running = false;
  /** The approval that began last. */
  #approval: Promise<void> | undefined;
  #wayBack: WayBackApi | null = null;
  /** Another tab wrote the record while an action ran here. */
  #stale = false;
  /** How the account left, as another tab said, until this tab acts, reads a record or shows it. */
  #told: Ended | undefined;
  /** The read of the record after another tab's message, while it runs. */
  #refreshing: Promise<void> | undefined;
  #started: Promise<void> | undefined;
  #stopListening: (() => void) | undefined;
  /**
   * The load of the client core, kept after its time ran out: on a slow
   * connection it still arrives. `timeouts` counts how often the time ran
   * out while the app waited for it.
   */
  #coreLoad: CoreLoad | undefined;
  /** `#start` runs. */
  #starting = false;
  #disposed = false;
  /** What the browser said about keeping the storage, for the record it was asked for. */
  #kept: { readonly record: string; readonly value: boolean | null } | undefined;
  /** The record whose recovery phrase the person put off, until the next start. */
  #putOff: string | undefined;
  /** What `passkeySetup` hands out, for the record it was made for. */
  #setup: { readonly record: string; readonly setup: PasskeySetup } | undefined;

  constructor(environment: SessionEnvironment) {
    this.#environment = environment;
  }

  getState = (): SessionState => this.#state;

  subscribe = (listener: () => void): (() => void) => {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  };

  #set(state: SessionState): void {
    const before = this.#state;
    // What this device remembers of the account goes when this tab's session
    // ends, however it ends: by its own sign-out or deletion,
    // or by another tab's, which this tab hears of later and may have
    // written after. From here on `live` is
    // false for the session, so nothing writes them back.
    if (
      before.status === "signed_in" &&
      !(state.status === "signed_in" && state.record === before.record)
    ) {
      this.#forget(before.account);
    }
    // However the account left, no push to this device has a reader any
    // more, and nobody the key of its conversations or of what it held for
    // organisations. The hub ends its own part with the sign-out or the
    // deletion. A start without a session comes here too, and erases what an
    // interrupted erasing left.
    if (before.status !== state.status && ["none", "signed_out"].includes(state.status)) {
      this.#ready?.push?.end().catch(() => {});
      this.#eraseSealed().catch(() => {});
    }
    this.#state = state;
    for (const listener of this.#listeners) listener();
  }

  /**
   * Erases what this device remembers of an account that leaves it: every
   * value kept beside the record but the onboarding progress, which can
   * hold why the account left.
   */
  #forget(account: string): void {
    this.#ready?.opened.clear(account);
    this.#ready?.seen.clear(account);
    this.#ready?.feedSeen.clear(account);
    this.#ready?.nodes.clear(account);
    this.#ready?.quality.clear(account);
    this.#ready?.dismissed.clear(account);
    this.#ready?.knownPasskeys.clear(account);
    this.#ready?.knownAddress.clear(account);
    this.#ready?.passkeyWish.clear(account);
    this.#ready?.takeover.clear(account);
    this.#ready?.pushChoice.clear(account);
    this.#ready?.kept?.clear(account);
    this.#ready?.removeRecordings?.().catch(() => {});
    this.#ready?.payment.clear(account);
  }

  /**
   * Erases the conversations, the keys of organisations and the kept stories of
   * every account that left. A tab can come to this late, when another one has signed in
   * again: they are that account's then, and nobody could bring them back.
   */
  async #eraseSealed(): Promise<void> {
    if (this.#ready === undefined) return;
    const { core, store, messages, archive } = this.#ready;
    const record = await core.readAccountRecord(store);
    if (record?.state === "finalized") return;
    await Promise.all([
      store.delete("organisation-keys"),
      messages.erase(),
      eraseStoryArchive(archive),
    ]);
  }

  /**
   * `store` for a call that can outlive its session. What it writes after the
   * end would bring back what the end erased, and no later end would come. So
   * it asks `signedIn` before the write, for a new account may own the place,
   * and after it, for the end may have come in between.
   */
  #whileSignedIn(store: SecretStore, signedIn: () => Promise<boolean>): SecretStore {
    return {
      get: (name) => store.get(name),
      set: (name, value) => store.set(name, value),
      delete: (name) => store.delete(name),
      replace: async (name, expected, next) => {
        const over = async () => {
          if (await signedIn()) return;
          await this.#eraseSealed();
          throw new Error("the session ended");
        };
        await over();
        const written = await store.replace(name, expected, next);
        await over();
        return written;
      },
    };
  }

  /** Loads the client core and reads the stored record. Safe to call more than once. */
  start(): Promise<void> {
    this.#started ??= this.#start();
    return this.#started;
  }

  async #start(): Promise<void> {
    const environment = this.#environment;
    if (environment.kind === "unavailable") {
      this.#set({ status: "unavailable", reason: environment.reason });
      return;
    }
    this.#starting = true;
    try {
      await this.#startAvailable(environment);
    } finally {
      this.#starting = false;
    }
  }

  async #startAvailable(environment: Extract<SessionEnvironment, { kind: "available" }>) {
    // The core is a chunk of its own, fetched over the network. A request
    // that hangs would keep the cover over every tab, so the wait has a
    // time limit. The load itself goes on after it: on a slow connection
    // the core still arrives, and starting it again would begin at zero.
    this.#coreLoad ??= {
      promise: (async () => {
        const drawsAvif = environment.drawsAvif?.().catch(() => false);
        const module = await environment.loadCore();
        const crypto = await module.loadCrypto();
        return { module, crypto, versionTypes: (await drawsAvif) ? [1, 4] : [1] };
      })(),
      timeouts: 0,
    };
    const load = this.#coreLoad;
    let core: CryptoCore;
    let versionTypes: readonly number[];
    try {
      const loaded = await withinTime(CORE_LOAD_LIMIT_MS, () => load.promise);
      core = loaded.module;
      this.#crypto = loaded.crypto;
      versionTypes = loaded.versionTypes;
    } catch (error: unknown) {
      if (error instanceof TimedOut) {
        load.timeouts += 1;
        this.#set({ status: "unavailable", reason: "core_slow" });
        // When the load ends while the tab still says so, the start goes on
        // by itself, or says that the load failed.
        const settled = () => this.#afterSlowLoad(load);
        load.promise.then(settled, settled);
        return;
      }
      // The environment already checked that WebAssembly exists, so this is
      // a load that failed, such as a chunk that did not arrive. The loader
      // forgets a failed chunk, so the next try imports it again.
      if (this.#coreLoad === load) this.#coreLoad = undefined;
      this.#set({ status: "unavailable", reason: "core_failed" });
      return;
    }
    try {
      // Fails with the module's own code for a key that is not a hub root key.
      this.#crypto.hubAudience(environment.hub.hubRootKey);
    } catch {
      this.#set({ status: "unavailable", reason: "no_hub" });
      return;
    }
    const { loadCore: _, ...rest } = environment;
    this.#ready = { ...rest, core, versionTypes };
    this.#stopListening = rest.channel?.listen(this.#heard);
    await this.#exclusive(
      async () => {
        await this.#settle({ resumePending: true });
      },
      { announce: true },
    );
  }

  /** Goes on with the start once a load whose time ran out has ended. */
  #afterSlowLoad(load: CoreLoad): void {
    const state = this.#state;
    if (this.#disposed || this.#starting || this.#coreLoad !== load) return;
    if (state.status !== "unavailable" || state.reason !== "core_slow") return;
    // The load has ended, so this start does not wait.
    this.#started = this.#start();
  }

  /** No signer and no reading passes: the hub answers as it does anybody. */
  #unsigned(env: Available): ApiClient {
    return createApiClient({ baseUrl: env.hub.baseUrl, fetch: uncached(env.fetch) });
  }

  /**
   * The reads of a person without an account, or `null` before the client
   * core is there. They answer only while the state is `none`.
   */
  visitorApi(): VisitorApi | null {
    const env = this.#ready;
    if (env === undefined || this.#crypto === undefined) return null;
    if (this.#visitor === undefined) {
      const api = this.#accountApi(env, this.#crypto, this.#unsigned(env), null);
      this.#visitor = {
        ...api,
        account: null,
        money: { readRaised: api.money.readRaised, readSupporters: api.money.readSupporters },
        readProfileByHandle: forVisitor(api.readProfileByHandle),
        readProfileOf: forVisitor(api.readProfileOf),
        readPostsOf: forVisitor(api.readPostsOf),
        readHighlights: forVisitor(api.readHighlights),
        readPost: forVisitor(api.readPost),
        readComments: forVisitor(api.readComments),
      };
    }
    return this.#visitor;
  }

  /**
   * Tries again after the client core did not load, or the store did not
   * answer. Does nothing in any other state.
   */
  retry(): Promise<void> {
    const state = this.#state;
    const environment = this.#environment;
    if (state.status === "unavailable" && state.reason === "core_slow") {
      if (this.#starting) return this.#started ?? Promise.resolve();
      // The first time it waits again for the same load: loading anew would
      // start the download from zero. Expo's loader keeps a request that
      // hangs, and a second import would wait for that same request, so
      // after the time ran out twice only a new page sends a new one.
      const load = this.#coreLoad;
      if (load !== undefined && load.timeouts >= 2 && environment.kind === "available") {
        if (environment.reload !== undefined) {
          environment.reload();
          return Promise.resolve();
        }
      }
      this.#set({ status: "loading" });
      this.#started = this.#start();
      return this.#started;
    }
    if (state.status === "unavailable" && state.reason === "core_failed") {
      // The loader forgets a chunk that failed, so a second import fetches
      // it again.
      this.#set({ status: "loading" });
      this.#started = this.#start();
      return this.#started;
    }
    return this.#action("store_failed", async () => {
      this.#markBusy();
      await this.#settle({ resumePending: true });
    });
  }

  /**
   * Creates an account: the root key, the device key and the registration
   * with the hub. `terms` is the text the person accepted, and is missing
   * only when the hub publishes none. `invitation` is the code they typed,
   * where the hub asks for one.
   */
  create(terms?: LegalText, invitation?: string): Promise<void> {
    return this.#action("none", async (env, crypto) => {
      this.#set({ status: "none", busy: true, problem: null });
      let result: CreateAccountResult;
      try {
        result = await env.core.createAccount(crypto, {
          ...this.#options(env),
          ...(terms && { terms: { text: terms, minimumAge: MINIMUM_AGE } }),
          ...(invitation !== undefined && { invitation }),
        });
      } catch (error: unknown) {
        // Another tab created a record first, or the store failed. The
        // record on disk decides what comes next.
        await this.#settle({ problem: raceOrProblem(error), resumePending: false });
        return;
      }
      // A viewer state left by an account that was removed holds nothing the
      // new one needs. It goes only once this call holds the record slot: a
      // tab that still showed "none" would otherwise delete the viewer state
      // of an account another tab had just made. A failed reservation wrote
      // no record, so it deletes nothing either.
      if (result.ok || result.step === "account") await forgetViewerState(env);
      await this.#afterCreation(env, crypto, result);
    });
  }

  /**
   * Signs in to an existing account with its recovery phrase.
   * Resolves why nothing was enrolled, for the screen that asked. Once the
   * enrolment is stored, its outcome is the state's, as after `create`.
   */
  async signIn(phrase: string): Promise<Problem | null> {
    let problem: Problem | null = null;
    await this.#action("none", async (env, crypto) => {
      let result: SignInResult;
      try {
        result = await env.core.signInWithPhrase(crypto, { ...this.#options(env), phrase });
      } catch (error: unknown) {
        problem = raceOrProblem(error);
        await this.#settle({ problem, resumePending: false });
        return;
      }
      if (!result.ok && result.step !== "account") {
        problem = problemOfSignIn(result);
        return;
      }
      // As in `create`: this call holds the record slot now.
      await forgetViewerState(env);
      await this.#afterCreation(env, crypto, result);
    });
    return problem;
  }

  /** The system's question for a passkey, or `undefined` where this device cannot use one. */
  passkeyQuestion(): PasskeyQuestion | undefined {
    return this.#ready?.passkeys?.question;
  }

  /** What asks who holds this phone, or `undefined` in a browser. */
  screenLock(): ScreenLock | undefined {
    return this.#ready?.screenLock;
  }

  /** Whether this device can use a passkey at all. */
  hasPasskeys(): boolean {
    return this.passkeyQuestion() !== undefined;
  }

  /**
   * Signs in to the account that a passkey opens. The system's sheet opens in
   * the same moment, so call it from a press. Why nobody was signed in goes to
   * the state's `passkey`. Once the enrolment is stored, it is as after `signIn`.
   * `goOn` then gets the passkey as it was used, so that one touch also brings
   * the messages back. What it holds is wiped once `goOn` is done.
   */
  signInWithPasskey(goOn?: GoOn): Promise<void> {
    return this.#signInBy(async ({ passkeys }) => {
      const used = await (passkeys?.open() ?? NO_PASSKEYS);
      return used.ok ? { ok: true, value: used } : { ok: false, problem: problemOfPasskey(used) };
    }, goOn);
  }

  /** Reads key files for a sign-in, or `undefined` where this device can choose none. */
  keyFile(): KeyFileApi | undefined {
    const [env, crypto] = [this.#ready, this.#crypto];
    return env && crypto && keyFileOf(env, crypto);
  }

  /** The way back by mail, or `null` while nothing is ready on this device. */
  wayBack(): WayBackApi | null {
    const [env, crypto] = [this.#ready, this.#crypto];
    if (this.#wayBack === null && env && crypto) {
      // The record that the last step stored decides what comes next.
      const enter = () => this.#action("none", () => this.#settle({ resumePending: false }));
      this.#wayBack = wayBackOf(env, crypto, this.#options(env), enter);
    }
    return this.#wayBack;
  }

  /**
   * `signInWithPasskey` with the key file that `choose` opens, straight from a
   * press. It ends the question for a passkey. If no file is chosen, nothing
   * happened.
   */
  async signInWithKeyFile(choose: KeyFileApi["open"], goOn?: GoOn): Promise<void> {
    this.leavePasskey();
    const chosen = await choose();
    if (!chosen.ok && chosen.problem.kind === "key_file" && chosen.problem.why === "dismissed") {
      return;
    }
    await spending(chosen.ok ? chosen.value : null, () => this.#signInBy(async () => chosen, goOn));
  }

  async #signInBy(take: (env: Available) => Promise<Outcome<Used>>, goOn?: GoOn): Promise<void> {
    const own: { used?: Used } = {};
    try {
      await this.#signInWith(take, (used) => {
        own.used = { ...used, secret: used.secret.slice() };
      });
      if (own.used !== undefined && this.#state.status === "signed_in") await goOn?.(own.used);
    } finally {
      own.used?.secret.fill(0);
    }
  }

  #signInWith(
    take: (env: Available) => Promise<Outcome<Used>>,
    opened: (used: Used) => void,
  ): Promise<void> {
    return this.#action("none", async (env, crypto) => {
      const { ended } = this.#state.status === "none" ? this.#state : {};
      const show = (busy: boolean, problem: Problem | null) => {
        // Nobody is told of a sign-in whose page they left.
        const isWatched = busy || (this.#state.status === "none" && this.#state.passkey);
        this.#set({
          ...{ status: "none", busy, problem: null },
          ...(isWatched && { passkey: { problem } }),
          ...(ended !== undefined && { ended }),
        });
      };
      show(true, null);
      let result: PasskeySignInResult;
      let from: Used;
      try {
        const used = await take(env);
        if (!used.ok) return show(false, used.problem);
        from = used.value;
        opened(from);
        result = await env.core.signInWithPasskey(crypto, {
          ...this.#options(env),
          passkey: from,
        });
      } catch (error: unknown) {
        const problem = raceOrProblem(error);
        await this.#settle({ problem, resumePending: false });
        if (problem !== null && this.#state.status === "none") show(false, problem);
        return;
      }
      if (!result.ok && result.step === "deleted") return show(false, problemOfSignIn(result));
      if (!result.ok && result.step !== "account") {
        return show(false, problemWith(from, problemOfOpening(result)));
      }
      // As in `create`: this call holds the record slot now.
      await forgetViewerState(env);
      await this.#afterCreation(env, crypto, result);
    });
  }

  /** Draws and reads the codes of an approval, once the client core is there. */
  codes(): Codes | null {
    return this.#crypto ?? null;
  }

  /**
   * Signs in with the help of a device that is signed in. Resolves why nobody
   * was, or `null` once the session has moved on or the person left the page.
   * One that ends counts until its last request is through, so another one
   * waits for it.
   */
  async signInByApproval({ onTrouble, ...asks }: NewDeviceAsks): Promise<Problem | null> {
    let problem: Problem | null = null;
    const before = this.#approval;
    this.#approval = (async () => {
      await before;
      if (asks.signal.aborted) return;
      await this.#action("none", async (env, crypto) => {
        const { ended } = this.#state.status === "none" ? this.#state : {};
        const rest = { status: "none", problem: null, ...(ended && { ended }) } as const;
        this.#set({ ...rest, busy: true });
        let result: SignInByApprovalResult;
        try {
          result = await env.core.signInByApproval(crypto, {
            ...this.#options(env),
            ...asks,
            onTrouble: (error) => onTrouble(error && problemOf(error)),
          });
        } catch (error: unknown) {
          problem = raceOrProblem(error);
          await this.#settle({ resumePending: false });
          return;
        }
        if (!result.ok) {
          problem = problemOfApproval(result, "new");
          return this.#set({ ...rest, busy: false });
        }
        // It got in without a passkey, so it may have none at hand.
        if (this.hasPasskeys()) env.passkeyWish.of(result.record.account).write("offer");
        // As in `create`: this call holds the record slot now.
        await forgetViewerState(env);
        await this.#afterCreation(env, crypto, result);
      });
    })();
    await this.#approval;
    return problem;
  }

  /**
   * The person left the page of the passkey, for the words or for the way
   * back. That ends a question that is still open, and the page says nothing
   * of this try when they come back.
   */
  leavePasskey(): void {
    this.passkeyQuestion()?.close();
    if (this.#state.status !== "none") return;
    const { passkey, ...rest } = this.#state;
    if (passkey !== undefined) this.#set(rest);
  }

  /** Sends the stored registration again, for a creation or a sign-in whose outcome is not known. */
  resume(): Promise<void> {
    return this.#action("pending", async (env, crypto) => {
      const state = this.#state;
      if (state.status !== "pending") return;
      this.#markBusy();
      const record = await this.#read(env);
      if (record === undefined) return;
      if (record?.id !== state.record || record.state !== "pending") {
        await this.#settle({ resumePending: false });
        return;
      }
      await this.#resume(env, crypto);
    });
  }

  /**
   * Deletes a creation whose outcome is not known, with its keys. If the
   * hub did create the account, nobody can use it afterwards. The screen
   * says so before it calls this.
   */
  discardPending(): Promise<void> {
    return this.#action("pending", async (env) => {
      const state = this.#state;
      if (state.status !== "pending") return;
      this.#markBusy();
      try {
        const record = await env.core.readAccountRecord(env.store);
        // Only the version of the creation the person saw. The screen told
        // them whether a request may have left; a resume in another tab
        // writes its attempt before it sends, and that new version is not
        // what they agreed to delete. The helper deletes only the revision
        // it is given, so a write between this read and the delete wins too.
        if (
          record !== null &&
          record.id === state.record &&
          record.state === "pending" &&
          record.revision === state.revision &&
          record.attempts === state.attempts
        ) {
          if (await env.core.discardPendingAccount(env.store, record)) {
            await forgetViewerState(env);
            env.progress.clear(record.account);
          }
        }
        await this.#settle({ resumePending: false });
      } catch (error: unknown) {
        await this.#settle({ problem: problemOfThrown(error), resumePending: false });
      }
    });
  }

  /**
   * Removes a record that does not read, or one made for another hub. The
   * screen asks first: a record can hold the only copy of an account's key.
   */
  removeDamaged(): Promise<void> {
    return this.#action("damaged", async (env, crypto) => {
      const state = this.#state;
      if (state.status !== "damaged") return;
      this.#markBusy();
      let snapshot: Uint8Array | null;
      try {
        snapshot = await env.store.get("account");
      } catch (error: unknown) {
        await this.#settle({ problem: problemOfThrown(error), resumePending: false });
        return;
      }
      try {
        if (snapshot !== null) {
          let removed: boolean;
          if (state.reason === "damaged") {
            // The helper deletes these bytes only if they fail its damage
            // check, so a sound record another tab wrote since stays.
            removed = await env.core.discardDamagedAccountRecord(
              crypto,
              env.store,
              env.hub.hubRootKey,
              snapshot,
            );
          } else {
            // A record of another hub reads, so the damage helper keeps it.
            // Delete exactly the bytes read, and only if they are the
            // record the person saw.
            const read = await recordIn(env.core, snapshot);
            removed =
              read !== null &&
              read.id === state.record &&
              (await env.store.replace("account", snapshot, null));
          }
          if (removed) {
            await forgetViewerState(env);
            // A record whose header still reads names its account. Of one
            // that does not read, the step and the other values stay; they
            // name an account no record holds, so nothing reads them again.
            const account = (await recordIn(env.core, snapshot))?.account;
            if (account !== undefined) {
              env.progress.clear(account);
              this.#forget(account);
              await env.core.forgetWayBack(env.store, account);
            }
          }
        }
        await this.#settle({ resumePending: false });
      } catch (error: unknown) {
        await this.#settle({ problem: problemOfThrown(error), resumePending: false });
      } finally {
        snapshot?.fill(0);
      }
    });
  }

  /**
   * The recovery phrase, word by word, while this device has it. The caller
   * keeps it only while its screen shows it.
   */
  async readPhrase(): Promise<Outcome<readonly string[]>> {
    const env = this.#ready;
    const crypto = this.#crypto;
    const state = this.#state;
    let rootKey: RootKey | null = null;
    try {
      if (
        env === undefined ||
        crypto === undefined ||
        (state.status !== "signed_in" && state.status !== "signed_out")
      ) {
        return { ok: false, problem: { kind: "unexpected" } };
      }
      rootKey = await heldRootKey(env, crypto);
      // Read after the key: another tab can have put another account's record there.
      const record = await env.core.readAccountRecord(env.store);
      if (rootKey === null || record?.id !== state.record) {
        // Another tab deleted the phrase or the record: the screen follows.
        this.#heard();
        return { ok: false, problem: { kind: "unexpected" } };
      }
      return { ok: true, value: rootKey.phrase().split(" ") };
    } catch (error: unknown) {
      return { ok: false, problem: problemOfThrown(error) };
    } finally {
      rootKey?.dispose();
    }
  }

  /**
   * Deletes the recovery phrase from this device, once the person showed
   * that they have it. A signed-in device keeps its session. A signed-out
   * one held nothing else, so its record goes. Resolves what went wrong.
   */
  async forgetPhrase(): Promise<Problem | null> {
    const state = this.#state;
    if (state.status !== "signed_in" && state.status !== "signed_out") {
      return { kind: "unexpected" };
    }
    let problem: Problem | null = null;
    await this.#action(state.status, async (env, crypto) => {
      try {
        const record = await env.core.readAccountRecord(env.store);
        const left =
          record?.id === state.record
            ? await env.core.forgetRootKey(crypto, env.store, record)
            : null;
        if (left === "removed") {
          env.progress.clear(state.account);
          await forgetViewerState(env);
          const gone = state.status === "signed_out" ? state.gone : null;
          await this.#settle({ ended: gone ?? "signed_out", resumePending: false });
        } else if (left === null) await this.#settle({ resumePending: false });
        else this.#phraseIs(false);
      } catch (error: unknown) {
        problem = problemOfThrown(error);
      }
    });
    return problem;
  }

  /**
   * The way to a passkey for the signed-in account, and the check of what the
   * hub has of it. `null` where this device holds no root key, or can use no
   * passkey and is still in its sign-up: only the settings add a key file. One
   * for the time the record is here, so what one press left is there for the next.
   */
  passkeySetup(): PasskeySetup | null {
    const env = this.#ready;
    const crypto = this.#crypto;
    const state = this.#state;
    if (state.status !== "signed_in" || !state.phraseDue) return null;
    if (env === undefined || crypto === undefined) return null;
    if (env.passkeys === undefined && env.progress.get(state.account) !== "done") return null;
    if (this.#setup?.record !== state.record) {
      const { api } = state;
      const setup = new PasskeySetup({
        core: env.core,
        crypto,
        settings: this.#options(env),
        passkeys: env.passkeys,
        oneTab: env.oneTab ?? (async () => () => {}),
        account: env.core.fromHex(state.account),
        handle: async () => {
          const read = await api.readProfile();
          return read.ok ? { ok: true, value: read.value?.handle ?? null } : read;
        },
        onListed: (way) => this.#wayIs(state.record, way),
        onStored: (openers) =>
          api
            .knownPasskeys()
            .write(openers.map(({ id, name }) => ({ id: env.core.toHex(id), name }))),
      });
      this.#setup = { record: state.record, setup };
    }
    return this.#setup.setup;
  }

  /** Follows `passkeySetup` once it says `saved` or `kept`. */
  passkeyDone(how: "saved" | "kept"): void {
    if (how === "saved") {
      this.putPhraseOff();
      return;
    }
    this.#setup = undefined;
    this.#phraseIs(false);
    this.#ready?.channel?.post();
  }

  /** The person goes on without the recovery phrase. The next start asks again. */
  putPhraseOff(): void {
    const state = this.#state;
    if (state.status !== "signed_in") return;
    this.#putOff = state.record;
    this.#set({ ...state, step: this.#stepOf(state.account) });
  }

  /** The step on the screen is over: the profile exists, or the person was asked for an address. */
  finishOnboarding(): void {
    const env = this.#ready;
    const state = this.#state;
    if (env === undefined || state.status !== "signed_in") return;
    if (state.step !== "profile" && state.step !== "address") return;
    const next = state.step === "profile" ? "address" : "done";
    env.progress.set(state.account, next);
    this.#set({ ...state, step: this.#stepAfter(state.record, state.phraseDue, next) });
  }

  /**
   * Signs this device out, as identity protocol section 9.2 says: the device
   * key signs a sign-out, the hub records it, and then the device deletes
   * its key. If only the recovery phrase has the root key, the record goes
   * with it and the welcome screen shows. Otherwise the root key stays.
   *
   * If the hub does not take the sign-out, the device stays signed in and
   * the screen shows why. A hub that answers 404 `unknown_account` or 410
   * `account_deleted` has no key left to revoke, so the device signs out
   * locally.
   *
   * `prepare` runs first, once the record checks out: the composer gives up
   * its pending post there, while the hub still accepts this device's
   * deletions. A problem it answers keeps the device signed in with it.
   */
  signOut(prepare?: () => Promise<Problem | null>): Promise<void> {
    return this.#action("signed_in", async (env) => {
      const state = this.#state;
      const session = this.#session;
      if (state.status !== "signed_in" || session === undefined) return;
      this.#set({ ...state, busy: "sign_out", problem: null });
      let record: AccountRecord | null;
      try {
        record = await env.core.readAccountRecord(env.store);
      } catch (error: unknown) {
        this.#set({ ...state, busy: null, problem: problemOfThrown(error) });
        return;
      }
      // Another tab can have signed this account out and made another one
      // since this tab loaded its session. Signing that one out would delete
      // a device key the hub still accepts.
      if (
        record === null ||
        record.state !== "finalized" ||
        record.id !== state.record ||
        record.account !== state.account
      ) {
        await this.#settle({ resumePending: false });
        return;
      }
      const unfinished =
        prepare === undefined
          ? null
          : await prepare().catch((): Problem => ({ kind: "unexpected" }));
      if (unfinished !== null) {
        this.#set({ ...state, busy: null, problem: unfinished });
        return;
      }
      let accepted: boolean;
      let gone: GoneReason | null = null;
      let problem: Problem | null = null;
      try {
        // Signing drops this handle's device key at once, so the handle is
        // released whatever the hub answers.
        const statement = session.signOut(env.core.unixSecondsFromMillis(this.#now()));
        this.#session = undefined;
        session.dispose();
        const hub = createApiClient({ baseUrl: env.hub.baseUrl, fetch: env.fetch });
        const answer = await hub.post("/identity/accounts/{account}/sign-outs", {
          path: { account: state.account },
          body: statement.body,
        });
        if (answer.ok) {
          accepted = true;
        } else {
          problem = problemOf(answer.error);
          const error = answer.error;
          if (error.kind === "problem" && error.status === 404 && error.is("unknown_account")) {
            gone = "unknown_account";
          } else if (
            error.kind === "problem" &&
            error.status === 410 &&
            error.is("account_deleted")
          ) {
            gone = "account_deleted";
          }
          accepted = gone !== null;
        }
      } catch (error: unknown) {
        accepted = false;
        problem = problemOfThrown(error);
      }
      if (!accepted) {
        // Still signed in. A new handle signs from here on.
        await this.#settle({ problem, resumePending: false });
        return;
      }
      let marked: AccountRecord | "removed" | null;
      try {
        marked = await env.core.markSignedOut(env.store, record);
        if (marked === "removed") {
          env.progress.clear(state.account);
          await forgetViewerState(env);
        }
      } catch (error: unknown) {
        await this.#settle({ problem: problemOfThrown(error), resumePending: false });
        return;
      }
      // The hub can take up to the request time limit to answer. By then
      // another tab can have signed this account out, removed it and made
      // another one, whose onboarding step must stay. `markSignedOut` then
      // finds another record and returns `null`.
      if (marked === null || marked === "removed") {
        await this.#settle({ ended: gone ?? "signed_out", resumePending: false });
        return;
      }
      // Onboarding is over for this account. The reason the hub gave is
      // kept beside it, so the signed-out screen still says it after a
      // reload: what it may promise depends on it.
      if (gone === null) env.progress.clear(state.account);
      else env.progress.setGone(state.account, gone);
      await this.#settle({ resumePending: false });
    });
  }

  /**
   * Deletes the signed-out account's record, with its root key, so a new
   * account can be made on this device. The screen asks first.
   */
  removeSignedOut(): Promise<void> {
    return this.#action("signed_out", async (env) => {
      const state = this.#state;
      if (state.status !== "signed_out") return;
      this.#markBusy();
      let snapshot: Uint8Array | null;
      try {
        snapshot = await env.store.get("account");
      } catch (error: unknown) {
        await this.#settle({ problem: problemOfThrown(error), resumePending: false });
        return;
      }
      try {
        // Only the signed-out record the person saw, byte for byte. Another
        // tab can have made a new account since; its key must stay.
        const read = snapshot === null ? null : await recordIn(env.core, snapshot);
        if (
          snapshot !== null &&
          read !== null &&
          read.id === state.record &&
          read.account === state.account &&
          read.state === "signed_out" &&
          (await env.store.replace("account", snapshot, null))
        ) {
          await forgetViewerState(env);
          env.progress.clear(state.account);
          // A copy of the root key stays there if the app ended in the last step of a way back.
          await env.core.forgetWayBack(env.store, state.account);
        }
        await this.#settle({ resumePending: false });
      } catch (error: unknown) {
        await this.#settle({ problem: problemOfThrown(error), resumePending: false });
      } finally {
        snapshot?.fill(0);
      }
    });
  }

  /**
   * Deletes the account at the hub, as identity protocol section 9.5 says:
   * the root key signs a deletion that names the hub, this device signs the
   * request, and the hub records it at once and for good. The root key comes
   * from `phrase`, or from this device while that still has it, and then
   * `phrase` is `null`.
   *
   * Once the hub took it, or its deletion status says that it deleted the
   * account, the record goes as after a sign-out. A device that still holds
   * the root key keeps it, signed out, with the hub's answer beside it as the
   * reason, until the person removes it: the signed-out screen then names the
   * deletion and not a sign-out. The other tabs hear it on the channel and
   * read the record.
   *
   * Any other answer leaves the device signed in, with the problem, and the
   * same account API, so the screens keep what they show. Nothing is sent
   * again by itself. A deletion is valid for 300 seconds after it is
   * signed, so a retry signs a new one; if the first one arrived, the hub
   * refuses the new one, whose device key it no longer knows, and the status
   * says so.
   */
  deleteAccount(from: KeyFrom | null = null): Promise<void> {
    return spending(from, () => this.#deleteAccount(from));
  }

  #deleteAccount(from: KeyFrom | null): Promise<void> {
    return this.#action("signed_in", async (env, crypto) => {
      const state = this.#state;
      const session = this.#session;
      if (state.status !== "signed_in" || session === undefined) return;
      this.#set({ ...state, busy: "delete", problem: null });
      const stay = (problem: Problem) => {
        const now = this.#state;
        if (now.status === "signed_in" && now.record === state.record) {
          this.#set({ ...now, busy: null, problem });
        }
      };
      let record: AccountRecord | null;
      try {
        record = await env.core.readAccountRecord(env.store);
      } catch (error: unknown) {
        stay(problemOfThrown(error));
        return;
      }
      // Another tab can have signed this account out and made another one.
      // The hub hands out account ids, so the record's own id is what says
      // that it is still the one this tab loaded.
      if (
        record === null ||
        record.state !== "finalized" ||
        record.id !== state.record ||
        record.account !== state.account
      ) {
        await this.#settle({ resumePending: false });
        return;
      }
      let rootKey: RootKey | null = null;
      try {
        if (from === null) {
          rootKey = await heldRootKey(env, crypto);
        } else {
          const opened = await env.core.openRootKeyFrom(crypto, this.#options(env), from);
          if (opened.ok) rootKey = opened.rootKey;
          else if (opened.step !== "not_signed_in") {
            stay(problemWith(from, problemOfOwnKey(opened)));
            return;
          }
        }
        if (rootKey === null) {
          await this.#settle({ resumePending: false });
          return;
        }
        const statement = rootKey.deleteAccount(
          env.core.fromHex(state.account),
          env.hub.hubRootKey,
          env.core.unixSecondsFromMillis(this.#now()),
        );
        const hub = this.#signing(env, session);
        const route = "/identity/accounts/{account}/deletion";
        const path = { account: state.account };
        const answer = await hub.post(route, { path, body: statement.body });
        if (!answer.ok) {
          const read = mayBeDeleted(answer.error) && (await hub.get(route, { path }));
          if (read === false || !read.ok) {
            stay(problemOfDeletion(answer.error));
            return;
          }
        }
      } catch (error: unknown) {
        stay(problemOfThrown(error));
        return;
      } finally {
        rootKey?.dispose();
      }
      let marked: AccountRecord | "removed" | null;
      try {
        marked = await env.core.markSignedOut(env.store, record);
        if (marked === "removed") {
          env.progress.clear(state.account);
          await forgetViewerState(env);
        }
      } catch (error: unknown) {
        await this.#settle({ problem: problemOfThrown(error), resumePending: false });
        return;
      }
      if (marked === null || marked === "removed") {
        await this.#settle({ ended: "deletion_accepted", resumePending: false });
        return;
      }
      env.progress.setGone(state.account, "deletion_accepted");
      await this.#settle({ resumePending: false });
    });
  }

  /** Releases the key handles and stops listening to other tabs, for tests and for a reload of the root. */
  dispose(): void {
    this.#disposed = true;
    this.#stopListening?.();
    this.#stopListening = undefined;
    this.#releaseKeys();
    this.#listeners.clear();
  }

  // The steps below run with the action lock held.

  #now(): number {
    const environment = this.#environment;
    return environment.kind === "available" && environment.now !== undefined
      ? environment.now()
      : Date.now();
  }

  /** The device clock, in the client core's seconds. */
  #clock(env: Available): Clock {
    return () => env.core.unixSecondsFromMillis(this.#now());
  }

  #options(env: Available) {
    // The client core calls this transport for the enrolment only
    // after it wrote the attempt to the record. Telling the other tabs right
    // then, and not only once the hub answered, lets a tab that shows
    // "nothing was sent" learn within a moment that something was.
    const send: FetchFunction = (input, init) => {
      if (isEnrolment(input)) env.channel?.post();
      return env.fetch(input, init);
    };
    return {
      baseUrl: env.hub.baseUrl,
      hubRootKey: env.hub.hubRootKey,
      store: env.store,
      fetch: send,
      allowCleartextSigning: env.hub.allowCleartextSigning,
      clock: this.#clock(env),
    };
  }

  #markBusy(): void {
    const state = this.#state;
    if ("busy" in state && state.status !== "signed_in") {
      this.#set({ ...state, busy: true, problem: null });
    }
  }

  /**
   * How far `account` got through onboarding. Without a stored step it is
   * at the profile, also after signing in: that step asks the hub whether
   * the account has one, and ends by itself if it does.
   */
  #stepOf(account: string): OnboardingStep {
    const stored = this.#ready?.progress.get(account) ?? null;
    if (stored !== null) return stored;
    this.#ready?.progress.set(account, "profile");
    return "profile";
  }

  /**
   * `step`, or before the app opens the one for a way back into the account.
   * It comes after the profile, because a passkey carries the handle.
   */
  #stepAfter(
    record: string,
    phraseDue: boolean,
    step: OnboardingStep,
  ): OnboardingStep | "recovery" {
    return step !== "profile" && phraseDue && this.#putOff !== record ? "recovery" : step;
  }

  /**
   * Reads the record. If the store fails, it moves to the state the store
   * leaves and returns `undefined`.
   */
  async #read(env: Available): Promise<AccountRecord | null | undefined> {
    try {
      return await env.core.readAccountRecord(env.store);
    } catch {
      await this.#settle({ resumePending: false });
      return undefined;
    }
  }

  async #resume(env: Available, crypto: WhitespaceCrypto): Promise<void> {
    this.#markBusy();
    let result: CreateAccountResult | null;
    try {
      result = await env.core.resumeAccount(crypto, this.#options(env));
    } catch (error: unknown) {
      await this.#settle({ problem: raceOrProblem(error), resumePending: false });
      return;
    }
    if (result === null) {
      await this.#settle({ resumePending: false });
      return;
    }
    await this.#afterCreation(env, crypto, result);
  }

  async #afterCreation(
    env: Available,
    crypto: WhitespaceCrypto,
    result: CreateAccountResult,
  ): Promise<void> {
    if (!result.ok) {
      // A failed reservation kept nothing: the person is back at the start.
      // A failed creation kept the record, which `#settle` reads as pending.
      const creation = result.step === "account" && result.record.rootKey === "held";
      const problem =
        result.step === "deleted"
          ? problemOfSignIn(result)
          : result.error.kind === "acknowledgement"
            ? problemOfThrown(result.error)
            : problemOf(
                result.error,
                result.step === "reservation" ? undefined : creation ? "creation" : "sign_in",
              );
      // The hub's refusal closed the reservation, so these keys can never
      // have an account, and the person reads the terms again or needs another
      // invitation. If another tab got the account first, the app goes on
      // with it.
      const closed =
        problem.kind === "terms_changed" ||
        (creation && problem.kind === "invitation" && problem.why === "over");
      if (closed && result.step === "account") {
        if (result.record.state !== "pending") {
          await this.#settle({ resumePending: false });
          return;
        }
        try {
          await env.core.discardPendingAccount(env.store, result.record);
        } catch (error: unknown) {
          await this.#settle({ problem: problemOfThrown(error), resumePending: false });
          return;
        }
      }
      await this.#settle({ problem, resumePending: false });
      return;
    }
    result.session.dispose();
    try {
      await env.core.finalizeAccount(crypto, env.store, env.hub.hubRootKey, result.record);
    } catch (error: unknown) {
      await this.#settle({ problem: problemOfThrown(error), resumePending: false });
      return;
    }
    await this.#settle({ resumePending: false });
  }

  /**
   * Reads the stored record and moves to the state it describes. An
   * acknowledged record is finalized here. A pending one is sent again if
   * `resumePending` is set, which happens once at start, so a creation that
   * was cut off finishes without the person doing anything.
   *
   * A read that fails leads to `store_failed`, never to `none`: the device
   * may hold an account the app could not read.
   */
  async #settle({
    problem = null,
    ended,
    resumePending,
  }: {
    problem?: Problem | null;
    /** How the account left, when this tab removed its record. */
    ended?: Ended;
    resumePending: boolean;
  }): Promise<void> {
    const env = this.#ready;
    const crypto = this.#crypto;
    if (env === undefined || crypto === undefined) return;
    // A visitor's page stays open under a creation that failed, and the
    // images it shows need the keys they were verified with.
    if (this.#state.status !== "none") this.#releaseKeys();
    let record: AccountRecord | null;
    try {
      record = await env.core.readAccountRecord(env.store);
    } catch (error: unknown) {
      if (isNamed(error, "AccountRecordDamagedError")) {
        this.#set({ status: "damaged", reason: "damaged", record: null, busy: false, problem });
      } else {
        this.#set({ status: "store_failed", busy: false, problem: problemOfThrown(error) });
      }
      return;
    }
    const told = this.#told;
    this.#told = undefined;
    if (record === null) {
      // An app that ended while it signed out left them.
      env.kept?.clear(null);
      // Another tab ended the session, if this one was signed in until now.
      // Its message can come after an earlier one already led here.
      const left = ended ?? told ?? (this.#state.status === "signed_in" ? "signed_out" : undefined);
      this.#set({
        status: "none",
        ...(left !== undefined && { ended: left }),
        busy: false,
        problem,
      });
      return;
    }
    this.#releaseKeys();
    switch (record.state) {
      case "pending":
        if (resumePending) {
          this.#set({
            status: "pending",
            record: record.id,
            revision: record.revision,
            attempts: record.attempts,
            signIn: record.rootKey !== "held",
            busy: true,
            problem: null,
          });
          await this.#resume(env, crypto);
          return;
        }
        this.#set({
          status: "pending",
          record: record.id,
          revision: record.revision,
          attempts: record.attempts,
          signIn: record.rootKey !== "held",
          busy: false,
          problem,
        });
        return;
      case "acknowledged":
        try {
          await env.core.finalizeAccount(crypto, env.store, env.hub.hubRootKey, record);
        } catch (error: unknown) {
          this.#fromLoadError(error, record, problem);
          return;
        }
        await this.#settle({ problem, resumePending: false });
        return;
      case "finalized":
        await this.#signIn(env, crypto, record, problem);
        return;
      case "signed_out":
        // As above.
        this.#forget(record.account);
        this.#set({
          status: "signed_out",
          record: record.id,
          account: record.account,
          gone: env.progress.gone(record.account),
          busy: false,
          problem,
        });
        // The record still holds the root key, maybe the only copy.
        if (this.#kept?.record !== record.id) void this.#askToKeep(env, record.id);
        return;
    }
  }

  /**
   * Reads the record after another tab wrote it, and settles only if it is
   * no longer the one the state names, so a screen that still shows the
   * truth keeps its state, its problem and its session.
   */
  async #refresh(): Promise<void> {
    const env = this.#ready;
    if (env === undefined) return;
    let record: AccountRecord | null;
    try {
      record = await env.core.readAccountRecord(env.store);
    } catch (error: unknown) {
      if (isNamed(error, "AccountRecordDamagedError") && this.#state.status === "damaged") return;
      await this.#settle({ resumePending: false });
      return;
    }
    if (record !== null) this.#told = undefined;
    if (!this.#shows(record)) await this.#settle({ resumePending: false });
    else if (record !== null) this.#phraseIs(isPhraseDue(record));
  }

  /** Follows the record. A phrase that is due again waits for the next start to ask. */
  #phraseIs(phraseDue: boolean): void {
    const state = this.#state;
    if (state.status !== "signed_in" || state.phraseDue === phraseDue) return;
    const step = state.step === "recovery" ? this.#stepOf(state.account) : state.step;
    const { waySaved: _, ...rest } = state;
    this.#set({ ...rest, step, phraseDue });
  }

  /** What the hub has of the account of `record`, while this device holds the root key. */
  #wayIs(record: string, way: WaySaved | null): void {
    const state = this.#state;
    if (state.status !== "signed_in" || state.record !== record || !state.phraseDue) return;
    const { waySaved = null, ...rest } = state;
    if (waySaved !== way) this.#set({ ...rest, ...(way !== null && { waySaved: way }) });
  }

  /** Whether the state still describes `record`. */
  #shows(record: AccountRecord | null): boolean {
    const state = this.#state;
    if (record === null)
      return state.status === "none" && state.ended === (this.#told ?? state.ended);
    switch (state.status) {
      case "pending":
        return (
          record.state === "pending" &&
          record.id === state.record &&
          record.revision === state.revision
        );
      case "damaged":
        return record.id === state.record;
      case "signed_in":
        return record.state === "finalized" && record.id === state.record;
      case "signed_out":
        return record.state === "signed_out" && record.id === state.record;
      default:
        return false;
    }
  }

  async #signIn(
    env: Available,
    crypto: WhitespaceCrypto,
    record: AccountRecord,
    problem: Problem | null,
  ): Promise<void> {
    let session: Session | null;
    try {
      session = await env.core.loadSession(crypto, env.store, env.hub.hubRootKey);
    } catch (error: unknown) {
      this.#fromLoadError(error, record, problem);
      return;
    }
    if (session === null) {
      // The record changed between the two reads.
      await this.#settle({ problem, resumePending: false });
      return;
    }
    this.#session = session;
    const client = this.#signing(env, session);
    const phraseDue = isPhraseDue(record);
    const step = this.#stepOf(record.account);
    const kept = this.#kept?.record === record.id ? this.#kept.value : null;
    this.#set({
      status: "signed_in",
      record: record.id,
      account: record.account,
      step: this.#stepAfter(record.id, phraseDue, step),
      phraseDue,
      api: this.#accountApi(env, crypto, client, record),
      storageKept: kept,
      busy: null,
      problem,
    });
    if (this.#kept?.record !== record.id) void this.#askToKeep(env, record.id);
  }

  /** A client whose requests `session`'s device key signs. */
  #signing(env: Available, session: Session): ApiClient {
    const client: ApiClient = createApiClient({
      baseUrl: env.hub.baseUrl,
      fetch: env.fetch,
      readingPasses: new ReadingPasses(() => client.get("/identity/reading-pass")),
      signer: session.signer(() => env.core.unixSecondsFromMillis(this.#now())),
      allowCleartextSigning: env.hub.allowCleartextSigning,
    });
    return client;
  }

  /**
   * Asks the platform once per record and start to keep the stored keys,
   * and puts its answer in the state. The record holds the device key, and
   * until the person kept the phrase maybe the only copy of the root key.
   */
  async #askToKeep(env: Available, record: string): Promise<void> {
    if (env.persist === undefined) return;
    this.#kept = { record, value: null };
    let value: boolean | null;
    try {
      value = await env.persist();
    } catch {
      value = null;
    }
    if (this.#kept?.record !== record) return;
    this.#kept = { record, value };
    const state = this.#state;
    if (state.status === "signed_in" && state.record === record && state.storageKept !== value) {
      this.#set({ ...state, storageKept: value });
    }
  }

  #fromLoadError(error: unknown, record: AccountRecord, problem: Problem | null): void {
    if (isNamed(error, "AccountRecordDamagedError")) {
      this.#set({ status: "damaged", reason: "damaged", record: record.id, busy: false, problem });
    } else if (isWrongHub(error)) {
      this.#set({
        status: "damaged",
        reason: "other_hub",
        record: record.id,
        busy: false,
        problem,
      });
    } else {
      this.#set({ status: "store_failed", busy: false, problem: problemOfThrown(error) });
    }
  }

  /** The API of the account of `record`, or with `null` the one whose reads `visitorApi` hands out. */
  #accountApi(
    env: Available,
    crypto: WhitespaceCrypto,
    hub: ApiClient,
    record: AccountRecord | null,
  ): AccountApi {
    // No account id is empty, so nothing a visitor reads counts as their own.
    const account = record?.account ?? "";
    const live = () => {
      const state = this.#state;
      if (record === null) return state.status === "none";
      return state.status === "signed_in" && state.record === record.id;
    };
    /**
     * Whether the store still holds the record this API belongs to, or none
     * for a visitor. Another
     * tab can replace it at any time, and this tab hears of it only later.
     * The viewer state's slot then belongs to the new account.
     */
    const stored = async () => {
      try {
        const current = await env.core.readAccountRecord(env.store);
        if (record === null) return current === null;
        return current?.id === record.id && current.state === "finalized";
      } catch {
        return false;
      }
    };
    /**
     * Verifies the account's own posts against the root key the store holds,
     * so the viewer state is built only while the store holds this
     * account's record.
     */
    const verifyOwn = async (page: PostsToVerify): Promise<Outcome<Post[]>> => {
      if (!live() || !(await stored())) {
        // Another tab changed the record: read it, as for its message.
        this.#heard();
        return { ok: false, problem: { kind: "unexpected" } };
      }
      try {
        const viewer = await this.#viewerFor(env, crypto, account);
        addCertificates(env.core, viewer, page);
        const posts = await env.core.checkWithPins(hub, viewer, undefined, (failed) =>
          verifyPage(env.core, viewer, mediaOf(viewer), account, page, failed),
        );
        // Not after the record left this tab or the store: the slot then
        // belongs to another account, or to none. Another tab can still
        // replace the record between this read and the save; the new
        // account's viewer state then holds one extra pin, of this
        // account's root key, which verifies none of its posts.
        if (live() && (await stored())) {
          await env.core.saveViewerState(env.store, viewer).catch(() => {});
        }
        return { ok: true, value: await withPayers(page, posts) };
      } catch (error: unknown) {
        return { ok: false, problem: problemOfThrown(error) };
      }
    };
    /**
     * The directory lookup of each viewer state, which asks once per
     * provider for as long as this API lives. A post's images take the
     * lookup of the state that verified the post: that state holds the hub
     * key certificates of the page that carried it, and the provider entry
     * verifies with them. The other state may hold none, as after a feed
     * page without posts, for which the hub sends no certificate. The API
     * client sends the directory read unsigned, so the hub cannot tell
     * which account asks where an image is kept (packages/crypto README,
     * "What an observer sees").
     */
    const lookups = new WeakMap<ViewerState, ProviderAddresses>();
    const lookupOf = (viewer: ViewerState): ProviderAddresses => {
      let lookup = lookups.get(viewer);
      if (lookup === undefined) {
        lookup = env.core.directoryAddresses(hub, viewer);
        lookups.set(viewer, lookup);
      }
      return lookup;
    };
    /** The viewer state that holds this device's root key for the account, for its own comments. */
    const ownPins = async (): Promise<ViewerState | null> => {
      if (!live()) return null;
      if (this.#othersPins !== undefined) return this.#othersPins;
      return this.#newOthersPins(env, crypto, hub, account, live, stored).catch(() => null);
    };
    const readProfileFrom =
      (client: ApiClient): AccountApi["readProfileOf"] =>
      async (other) => {
        if (!isAccountId(other)) return { ok: true, value: null };
        const answer = await client.get("/profiles/by-account/{account}", {
          path: { account: other },
        });
        if (answer.ok) return checkedProfile(answer.data, { account: other });
        if (answer.error.kind === "problem" && answer.error.is("profile_not_found")) {
          return { ok: true, value: null };
        }
        return { ok: false, problem: problemOf(answer.error) };
      };
    const readProfilesFrom =
      (client: ApiClient): AccountApi["readProfilesOf"] =>
      async (accounts) => {
        const read = new Map<string, PublicProfile | null>();
        for (const id of accounts) if (!isAccountId(id)) read.set(id, null);
        const lists = accountLists([...new Set(accounts)].filter(isAccountId));
        const readList = async (list: string[]) => {
          const answer = await client.get("/profiles/by-account", { query: { account: list } });
          // An answer of another shape names nobody.
          if (!answer.ok || typeof answer.data !== "object" || answer.data === null) return;
          const { profiles, not_found } = answer.data;
          if (!Array.isArray(profiles) || !Array.isArray(not_found)) return;
          for (const profile of profiles) {
            // One that is not of this list names nobody, and the others stay.
            const account = list.find((id) => checkedProfile(profile, { account: id }).ok);
            if (account !== undefined) read.set(account, profile);
          }
          for (const id of not_found) if (list.includes(id)) read.set(id, null);
        };
        await Promise.all(lists.map(readList));
        return read;
      };
    /** The root key that `from` opens and which passkey that was, or this device's own key for `null`. The caller disposes of it. */
    const openKey = async (
      from: KeyFrom | null,
    ): Promise<Outcome<{ readonly rootKey: RootKey; readonly opener: string | null }>> => {
      if (from === null) {
        const rootKey = await heldRootKey(env, crypto);
        if (rootKey !== null) return { ok: true, value: { rootKey, opener: null } };
        // Another tab needs it no more. `heldKey` says so once this one read the record.
        this.#heard();
        return { ok: false, problem: { kind: "passkey", why: "key_gone" } };
      }
      const opened = await env.core.openRootKeyFrom(crypto, this.#options(env), from);
      if (opened.ok) return { ok: true, value: opened };
      if (opened.step === "not_signed_in") throw new Error("no session");
      return { ok: false, problem: problemWith(from, problemOfOwnKey(opened)) };
    };
    /** `AccountApi.withRootKey`, and `use` learns which passkey `from` was. */
    const withRootKey = async <T>(
      from: KeyFrom | null,
      use: (rootKey: RootKey, opener: string | null) => Promise<T>,
    ): Promise<Outcome<T>> => {
      let rootKey: RootKey | null = null;
      try {
        const opened = await openKey(from);
        if (!opened.ok) return opened;
        rootKey = opened.value.rootKey;
        return { ok: true, value: await use(rootKey, opened.value.opener) };
      } catch (error: unknown) {
        return { ok: false, problem: problemOfThrown(error) };
      } finally {
        rootKey?.dispose();
      }
    };
    /** A passkey or a key file that was made here, as the client core puts it on a list. */
    const toAdd = (made: MadePasskey | OpenedKeyFile) => {
      const isFile = "name" in made;
      const passkey = { id: isFile ? null : made.id, secret: made.secret };
      return {
        passkey: { ...passkey, account: env.core.fromHex(account) },
        name: isFile ? made.name : deviceName(),
      };
    };
    /** What the hub said to a change of the passkeys, or to a request for one. */
    const answered = async (
      run: () => ReturnType<typeof env.core.sendOpeners>,
    ): Promise<Outcome<null>> => {
      try {
        const sent = await run();
        return sent.ok ? { ok: true, value: null } : { ok: false, problem: problemOfOwnKey(sent) };
      } catch (error: unknown) {
        return { ok: false, problem: problemOfThrown(error) };
      }
    };
    /** Verifies a page of other accounts' posts: the list of one account, or `null` for a mix. */
    const verifyOthers = async (
      page: PostsToVerify,
      list: string | null,
    ): Promise<Outcome<PostsPage>> => {
      const of = { own: account, list };
      const read = await this.#verifyOthers(
        env,
        crypto,
        hub,
        page,
        of,
        live,
        stored,
        mediaOf,
        learnKeys,
      );
      if (!read.ok) return read;
      return {
        ok: true,
        value: { ...read.value, posts: await withPayers(page, read.value.posts) },
      };
    };
    /** One page of the posts under the id of an account, organisation or project, all by `author` unless null. */
    const readPostsAt = async (
      id: string,
      cursor: string | null,
      author: string | null,
    ): Promise<Outcome<PostsPage>> => {
      if (!isAccountId(id)) return { ok: false, problem: { kind: "unexpected" } };
      const answer = await hub.get("/posts/by-account/{account}", {
        path: { account: id },
        query: cursor === null ? {} : { cursor },
      });
      if (!answer.ok) return { ok: false, problem: problemOf(answer.error) };
      return verifyOthers(answer.data, author);
    };
    /** The hub's answer for one post, as `readPost` asks. */
    const getPost = async (postId: string, signal: AbortSignal) => {
      const request = { path: { post_id: postId }, signal };
      const answer = await hub.get("/posts/{post_id}", request);
      if (answer.ok || account === "" || problemOf(answer.error).kind !== "post_gone") {
        return { answer, asMember: false };
      }
      return { answer: await hub.get("/posts/{post_id}/in-project", request), asMember: true };
    };
    const hubHost = new URL(env.hub.baseUrl).hostname;
    const elsewhere = (address: string) => new URL(address).hostname !== hubHost;
    /** The image store's `gate` for a download, told whether the provider is a storage node. */
    const gateOf =
      (gate: ImageGate): ProviderGate =>
      (provider, addresses, waiting) =>
        gate(provider, addresses.some(elsewhere), waiting);
    /**
     * How a download gets `original`, which the post or the story `shownBy`
     * shows, from the hub's relay. The relay's path is that of a provider
     * below the post, so the download checks its bytes as it checks a
     * provider's. What the hub does not give this reader, or knows nothing of,
     * is the answer of a provider with that status, and `refused` says so
     * afterwards. `isOff` says that the hub has no relay.
     */
    const relayOf: RelayOf = ({ id, inProject }, original) => {
      let off = false;
      let refused: RelayRefusal | null = null;
      const refusalOf = (error: ApiError) => {
        if (error.kind !== "problem") throw error;
        if (error.is("not_found")) refused = "missing";
        else if (error.is("sign_in_required")) refused = "signed_in_only";
        else throw error;
        return new Response(null, { status: error.status });
      };
      const fetch: NonNullable<DownloadOptions["fetch"]> = async (_, init) => {
        const request = {
          path: { post_or_story_id: id, object_id: original },
          ...(init.signal != null && { signal: init.signal }),
        };
        const answer = await hub.get(
          "/media/relay/{post_or_story_id}/v1/objects/{object_id}",
          request,
        );
        if (answer.ok) return answer.data;
        const { error } = answer;
        off = error.kind === "problem" && error.is("relay_off");
        if (!inProject || error.kind !== "problem" || !error.is("not_found")) {
          return refusalOf(error);
        }
        // Only a member reads what a private project shows, so this
        // request alone says who asks.
        const forMembers = await hub.get(
          "/media/relay-for-members/{post_or_story_id}/v1/objects/{object_id}",
          request,
        );
        return forMembers.ok ? forMembers.data : refusalOf(forMembers.error);
      };
      return {
        addresses: async () => [env.hub.baseUrl],
        fetch,
        isOff: () => off,
        refused: () => refused,
      };
    };
    /**
     * Reads the post of a video or a recording again and verifies what the
     * hub derived from `original`, for a person who presses play: the read
     * says what was taken down since, and brings the key standings that
     * hold now.
     */
    const openRecording: PostMedia["open"] = async (postId, original, signal, way) => {
      const failed = (failure: RecordingFailure) => ({ kind: "failed", failure }) as const;
      const { answer, asMember } = await getPost(postId, signal);
      if (!answer.ok) {
        const { kind } = problemOf(answer.error);
        if (kind === "sign_in_required") return failed("signed_in_only");
        return failed(kind === "post_gone" ? "removed" : "unreachable");
      }
      const view = answer.data;
      const derived = view.derivations?.find(({ source }) => source === original);
      if (view.delisted.includes(original) || (derived?.delisted.length ?? 0) > 0) {
        return failed("removed");
      }
      const page = await verifyOthers({ posts: [view], directory: view.directory }, null);
      const viewer = this.#othersPins;
      if (!page.ok || viewer === undefined || view.manifest == null || derived === undefined) {
        return failed("unreachable");
      }
      let objects: ReturnType<ViewerState["verifyDerivation"]>;
      try {
        const input = {
          record: env.core.fromBase64(view.publication),
          post: env.core.fromBase64(view.post),
          manifest: env.core.fromBase64(view.manifest),
          standings: view.directory.key_standings.map((one) => env.core.fromBase64(one)),
          requestedPost: env.core.fromHex(postId),
        };
        const envelope = env.core.fromBase64(derived.derivation);
        objects = viewer.verifyDerivation(input, original, envelope);
      } catch {
        return failed("altered");
      }
      const shownBy = { id: postId, inProject: asMember };
      return mediaOf(viewer).start(shownBy, { ...derived, objects }, signal, way);
    };
    /** Verifies what plays the video or the sound of a draft that members share, which nobody signed. */
    const verifyShared: SharedFiles["verify"] = async (organisation, file, playback) => {
      const { core } = env;
      const viewer = await ownPins();
      if (viewer === null) return "unreachable";
      const directory = { hub_key_certificates: playback.hub_key_certificates };
      addCertificates(core, viewer, { directory });
      const author = core.fromHex(organisation);
      await core.pinAccounts(hub, viewer, [organisation], undefined);
      if (!live() || this.#othersPins !== viewer) return "unreachable";
      const refused: Refused = new Map();
      const check = (failed: (author: string, error: unknown) => void) => {
        try {
          const receivedAt = core.unixSeconds(playback.manifest_received_at);
          const manifest = { envelope: core.fromBase64(playback.manifest), receivedAt };
          const standings = playback.key_standings.map((one) => core.fromBase64(one));
          const given = { manifest, standings, account: author };
          return viewer.verifySharedDerivation(
            given,
            file,
            core.fromBase64(playback.derivation.derivation),
          );
        } catch (error: unknown) {
          refused.set(organisation, viewer.rootKeyPin(author));
          failed(organisation, error);
          return null;
        }
      };
      let objects = await core.checkWithPins(hub, viewer, undefined, check);
      if (objects === null && (await learnKeys(viewer, refused))) objects = check(() => {});
      if (!live() || this.#othersPins !== viewer) return "unreachable";
      if (objects === null) return viewer.rootKeyPin(author) === null ? "unreachable" : "altered";
      const verified = { ...playback.derivation, objects };
      return (signal, way) => mediaOf(viewer).start(null, verified, signal, way);
    };
    const mediaOf = (viewer: ViewerState): PostMedia => ({
      addresses: lookupOf(viewer),
      versionTypes: env.versionTypes,
      open: openRecording,
      start: (shownBy, { objects, locations, peaks }, signal, way) => {
        const read = {
          crypto,
          addresses: lookupOf(viewer),
          way: { ...way, gate: gateOf(way.gate) },
          relay: shownBy && ((id: string) => relayOf(shownBy, id)),
          playback: { objects, locations: locations.map((location) => location.provider_id) },
        };
        return readRecording(env.core, read, signal, env.core.peaksOf(peaks));
      },
    });
    /**
     * A value of this device that a session which ended no longer writes,
     * so a late write cannot bring back what its end erased (`#set`).
     */
    const whileLive = <T>(stored: AccountValue<T>): AccountValue<T> => ({
      read: stored.read,
      write: (value) => live() && stored.write(value),
      clear: stored.clear,
    });
    /**
     * Runs a call that can store a change of the recovery phrase, a new root
     * key and a viewer state. `sends`: it can send the change too.
     */
    const replacing = async <T>(sends: boolean, run: (own: string) => Promise<T>) => {
      const session = this.#session;
      if (!live() || session === undefined || !(await stored())) {
        return answerOf({ ok: false, step: "not_signed_in" });
      }
      const own = env.core.toHex(session.deviceKeyId);
      try {
        return await run(own);
      } catch (error: unknown) {
        if (isNamed(error, "AccountRecordChangedError")) return { kind: "other_window" } as const;
        const problem = problemOfThrown(error);
        // The store can fail after the change was stored and sent. Without the
        // record nobody knows, and the old words may not count any more.
        const waits = await env.core.readAccountRecord(env.store).then(
          (record) => record?.replacing === true,
          () => sends,
        );
        return { kind: waits ? "waiting" : "problem", problem } as const;
      } finally {
        if (live()) {
          this.#viewer?.dispose();
          this.#viewer = undefined;
          env.channel?.post();
          this.#heard();
        }
      }
    };
    /** Runs `send`, or refuses words over the byte limit, for which it is `null`. */
    const publishMediaStory = async (
      run: MediaStoryRun,
      medium: "photo" | "video",
      send:
        | ((options: Omit<ImageStoryOptions, "image" | "bytes">) => Promise<MediaStoryResult>)
        | null,
    ): Promise<MediaStoryOutcome> => {
      const { language, paidPartnership, organisation, resumable, signal, onProgress } = run;
      const { mention, part, partnership, project } = run;
      const words = { ...run.words, text: constructText(run.words.text) };
      const session = this.#session;
      if (!live() || session === undefined || session.accountText !== account) {
        return { kind: "aborted", resumable };
      }
      if (send === null) {
        return { kind: "refused", problem: { kind: "story_text", code: "too_long" }, resumable };
      }
      const fault = words.text === "" ? null : crypto.storyWordsFault(words);
      if (fault !== null) {
        // The core refuses words over its byte limit as malformed.
        const code = isPostTextCode(fault) ? fault : "too_long";
        return { kind: "refused", problem: { kind: "story_words", code }, resumable };
      }
      try {
        const result = await send({
          crypto,
          session,
          client: hub,
          fetch: env.fetch,
          clock: this.#clock(env),
          voice,
          organisation,
          part,
          partnership,
          ...inProject(project),
          ...(language !== null && { language }),
          paidPartnership,
          ...(words.text !== "" && { words }),
          ...(mention !== null && { mention }),
          ...(resumable !== null && { resumable }),
          signal,
          onProgress,
        });
        if (result.kind !== "refused") return result;
        const held = result.resumable.story !== null;
        const { code } = result.refusal;
        return { ...result, code, problem: problemOfMediaStory(code, held, medium) };
      } catch {
        return { kind: "refused", problem: { kind: "unexpected" }, resumable };
      }
    };
    const organisationKeys = () => this.#organisationKeys(env, crypto, hub, account, live, stored);
    const pins = () => (live() ? this.#othersPins : undefined);
    /** The voice of an organisation, for one post or story. */
    const voice = async (organisation: string) =>
      (await organisationKeys())?.voice(organisation, pins) ?? null;
    const pages = organisationsApi(hub);
    const voices = voiceApi(organisationKeys, pages, hub, pins);
    // Whoever left an organisation keeps neither its root key nor its voice.
    const forgetting =
      (leave: (id: string) => Promise<Outcome<null>>) =>
      async (id: string): Promise<Outcome<null>> => {
        const left = await leave(id);
        if (left.ok) await voices.forget(id, "member");
        return left;
      };
    const organisations: OrganisationsApi = {
      ...pages,
      leave: forgetting(pages.leave),
      delete: async (id) => {
        const ended = await forgetting(pages.delete)(id);
        // A follow of it ended with it.
        if (ended.ok) await voices.forget(id, "follow");
        return ended;
      },
    };
    /**
     * Looks which root keys count, once `viewer` did not verify what `refused`
     * wrote. The device goes on by a root key that it keeps, whatever the hub
     * calls the account by now, until the person agrees to another. Of an
     * account that it knows no root key of, it can only believe the hub, also
     * that it is an organisation, whose root key can be a replaced one.
     */
    const learnKeys: LearnKeys = async (viewer, refused) => {
      // The hub names no organisation to a visitor.
      if (!VOICES_OFFERED || refused.size === 0 || account === "") return false;
      const pinned = (id: string) => viewer.rootKeyPin(env.core.fromHex(id));
      const looked = await voices.lookAtKept(refused.keys());
      // A device that cannot say what it keeps takes nothing by itself.
      const kept = looked.ok ? looked.value : refused;
      for (const id of refused.keys()) {
        if (!live()) return false;
        if (kept.has(id) || pinned(id) !== null) continue;
        if ((await pages.readFound(id)).ok && live()) {
          await env.core.pinFirstContact(hub, viewer, id);
        }
      }
      return live() && [...refused].some(([id, then]) => String(pinned(id)) !== String(then));
    };
    /**
     * What names the organisations with the ids `paid`, each read once. Without
     * the name of one the label says enough. A visitor reads no organisations.
     */
    const payersOf: PayersOf = async (paid) => {
      const payers = new Map<string, Payer>();
      if (!VOICES_OFFERED || account === "") return payers;
      const read = async (id: string) => {
        const page = await organisations.readFound(id);
        if (page.ok) payers.set(id, { id, name: page.value.name });
      };
      await Promise.all([...new Set(paid.filter(isAccountIdValue))].map(read));
      return payers;
    };
    /** `posts`, which are those of `page` in its order, each with who paid for it. */
    const withPayers = async (page: PostsToVerify, posts: readonly Post[]): Promise<Post[]> => {
      const payers = await payersOf(page.posts.map((view) => view.paid_by));
      return posts.map((post, at) => {
        const paidBy = payers.get(page.posts[at]?.paid_by ?? "");
        return post.kind === "text" && post.paidPartnership && paidBy ? { ...post, paidBy } : post;
      });
    };
    /** A picture that the hub sent, decoded, or `null` where this platform or a broken answer gives none. */
    const drawn = async (sent: Pick<Response, "arrayBuffer">, type: string) => {
      try {
        const bytes = new Uint8Array(await sent.arrayBuffer());
        return (await env.decodeImage?.(bytes, type)) ?? null;
      } catch {
        return null;
      }
    };
    const readThrough = (
      image: PostImage,
      signal: AbortSignal,
      way: Pick<DownloadOptions, "addresses" | "gate" | "fetch">,
    ): Promise<ImageRead> => {
      if (!live()) return Promise.resolve({ kind: "aborted" });
      return readImage(
        {
          download: async (shown, stop) => {
            const options = { ...way, signal: stop };
            const { open } = shown;
            if (open === undefined) {
              return env.core.downloadImage({ ...options, crypto, image: shown });
            }
            const viewer = await ownPins();
            if (viewer === null) return { ok: false, reason: "not_served", attempts: [] };
            return open({ ...options, addresses: lookupOf(viewer) });
          },
          decode: env.decodeImage,
          types: crypto.hubImageTypes(),
          hintsFit: env.core.hintsFit,
        },
        image,
        signal,
      );
    };
    const api: AccountApi = {
      organisations,
      voice: voices,
      projects: projectsApi(hub),
      projectsOf: (organisation) => projectsOf(hub, organisation),
      sharedDrafts: sharedDraftsApi(hub, {
        addresses: async () => {
          const viewer = await ownPins();
          if (viewer === null) return { ok: false, problem: { kind: "unexpected" } };
          const keys = await hub.get("/directory/hub-keys");
          if (!keys.ok) return { ok: false, problem: problemOf(keys.error) };
          const { certificates } = keys.data;
          addCertificates(env.core, viewer, { directory: { hub_key_certificates: certificates } });
          return { ok: true, value: lookupOf(viewer) };
        },
        verify: verifyShared,
      }),
      collaborations: collaborationsApi(hub, {
        readTerms: (request, organisation) =>
          this.#readTerms(env, crypto, hub, { account, request, organisation }, live, stored),
        verifyFigures: ({ draft, author, record }) => {
          const viewer = this.#othersPins;
          if (!live() || viewer === undefined) return null;
          const { core } = env;
          try {
            return viewer.verifyFigures(
              core.fromBase64(record),
              core.fromHex(draft),
              core.fromHex(author),
            );
          } catch {
            return null;
          }
        },
        readDraft: (draft, organisation) =>
          this.#readDraft({
            ...{ env, crypto, hub, live, stored, mediaOf, learnKeys },
            draft: { ...draft, account, organisation },
          }),
        publishStory: async (approved, organisation) => {
          const session = this.#session;
          if (!live() || session === undefined || session.accountText !== account) {
            return { ok: false, problem: { kind: "unexpected" } };
          }
          const signing = { crypto, session, client: hub, fetch: env.fetch, voice, organisation };
          const clock = this.#clock(env);
          try {
            const answer = await env.core.publishApprovedStory({ ...signing, clock, approved });
            switch (answer.kind) {
              case "published":
                return { ok: true, value: null };
              case "refused": {
                const { code } = answer.refusal;
                const medium = approved.content.kind === "video" ? "video" : "photo";
                return { ok: false, problem: problemOfApproved(code, medium) };
              }
              case "retry":
                return { ok: false, problem: problemOfRetry(answer.reason) };
              default:
                return { ok: false, problem: { kind: "unexpected" } };
            }
          } catch {
            return { ok: false, problem: { kind: "unexpected" } };
          }
        },
        signTerms: async (request, side, version, organisation) => {
          const session = this.#session;
          if (!live() || session === undefined || session.accountText !== account) {
            return { ok: false, problem: { kind: "unexpected" } };
          }
          try {
            const signedAt = this.#clock(env)();
            const signed = { client: hub, session, request, side, version, signedAt };
            const answer = await env.core.signTermsOf({
              ...signed,
              ...(organisation !== null && { organisation }),
            });
            return answer.ok
              ? { ok: true, value: null }
              : { ok: false, problem: problemOf(answer.error, "collaboration") };
          } catch {
            // Terms that nobody may sign, which the hub does not store.
            return { ok: false, problem: { kind: "unexpected" } };
          }
        },
      }),
      money: moneyApi(hub, whileLive(env.payment.of(account)), {
        versionOf: (text) => crypto.legalTextVersion(text),
        saveFile: env.saveFile,
      }),
      account,
      readProfile: async () => {
        const answer = await hub.get("/profiles/me");
        if (answer.ok) return { ok: true, value: answer.data };
        const error = answer.error;
        if (error.kind === "problem" && error.status === 404 && error.is("profile_not_found")) {
          return { ok: true, value: null };
        }
        return { ok: false, problem: problemOf(error, "signed") };
      },
      saveProfile: async (input) => {
        const answer = await hub.put("/profiles/me", { body: input });
        return answer.ok
          ? { ok: true, value: answer.data }
          : { ok: false, problem: problemOf(answer.error, "signed") };
      },
      readOwnNumbers: async () => {
        const answer = await hub.get("/social/me");
        return answer.ok
          ? { ok: true, value: answer.data }
          : { ok: false, problem: problemOf(answer.error, "signed") };
      },
      readPosts: async (cursor, organisation) => {
        const query = cursor === null ? {} : { cursor };
        if (organisation !== undefined) {
          const answer = await hub.get("/posts/own", { query: { organisation, ...query } });
          if (answer.ok) return verifyOthers(answer.data, organisation);
          const { error } = answer;
          return {
            ok: false,
            problem: lostRole(error) ? { kind: "voice", why: "posts" } : problemOf(error, "signed"),
          };
        }
        // The own list also holds the posts nobody else reads. A hub that
        // puts no posts on pages has none and answers with no list.
        const own = PLACES_OFFERED ? await hub.get("/posts/own", { query }) : null;
        const answer =
          own === null || (!own.ok && problemOf(own.error).kind === "page_gone")
            ? await hub.get("/posts/by-account/{account}", { path: { account }, query })
            : own;
        if (!answer.ok) return { ok: false, problem: problemOf(answer.error, "signed") };
        const posts = await verifyOwn(answer.data);
        return posts.ok
          ? { ok: true, value: { posts: posts.value, nextCursor: answer.data.next_cursor ?? null } }
          : posts;
      },
      readStatements: async (cursor, organisation) => {
        const answer = await hub.get("/moderation/statements", {
          query: {
            ...(organisation !== undefined && { organisation }),
            ...(cursor !== null && { cursor }),
          },
        });
        if (!answer.ok) {
          const { error } = answer;
          return {
            ok: false,
            problem: lostRole(error) ? DECISIONS_LOST : problemOf(error, "signed"),
          };
        }
        const {
          statements,
          comment_statements,
          story_statements,
          profile_statements,
          organisation_statements,
          project_statements,
          request_statements,
          review_statements,
          message_statements,
          next_cursor,
        } = answer.data;
        return {
          ok: true,
          value: {
            statements,
            commentStatements: comment_statements,
            // A hub from before one of these kinds sends no such list.
            storyStatements: story_statements ?? [],
            profileStatements: profile_statements ?? [],
            organisationStatements: organisation_statements ?? [],
            projectStatements: project_statements ?? [],
            requestStatements: request_statements ?? [],
            reviewStatements: review_statements ?? [],
            messageStatements: message_statements ?? [],
            nextCursor: next_cursor ?? null,
          },
        };
      },
      readHeld: async (organisation) => {
        const answer = await hub.get("/moderation/held", askedFor(organisation));
        return answer.ok
          ? { ok: true, value: answer.data.held }
          : { ok: false, problem: problemOf(answer.error, "signed") };
      },
      readDisclosures: async (organisation) => {
        const answer = await hub.get("/moderation/disclosures", askedFor(organisation));
        if (answer.ok) return { ok: true, value: answer.data.disclosures };
        const { error } = answer;
        // A hub from before this read has no such route.
        const absent =
          (error.kind === "problem" || error.kind === "response") && error.status === 404;
        return absent || (organisation !== undefined && lostRole(error))
          ? { ok: true, value: [] }
          : { ok: false, problem: problemOf(error, "signed") };
      },
      readReports: async (cursor, organisation) => {
        const answer = await hub.get("/moderation/reports", {
          query: {
            ...(organisation !== undefined && { organisation }),
            ...(cursor !== null && { cursor }),
          },
        });
        if (!answer.ok) {
          const { error } = answer;
          return {
            ok: false,
            problem: lostRole(error) ? REPORTS_LOST : problemOf(error, "signed"),
          };
        }
        const {
          reports,
          comment_reports,
          story_reports,
          profile_reports,
          organisation_reports,
          project_reports,
          request_reports,
          message_reports,
          next_cursor,
        } = answer.data;
        return {
          ok: true,
          value: {
            reports,
            commentReports: comment_reports,
            // As for the statements.
            storyReports: story_reports ?? [],
            profileReports: profile_reports ?? [],
            organisationReports: organisation_reports ?? [],
            projectReports: project_reports ?? [],
            requestReports: request_reports ?? [],
            messageReports: (message_reports ?? []).map((one) => ({ ...one, about: "messages" })),
            nextCursor: next_cursor ?? null,
          },
        };
      },
      readNotifications: async ({ cursor, newerThan }, organisation) => {
        const answer = await hub.get("/notifications/mine", {
          query: {
            ...(organisation !== undefined && { organisation }),
            ...(cursor !== null && { cursor }),
            ...(newerThan !== null && { newer_than: String(newerThan) }),
          },
        });
        if (!answer.ok) {
          const { error } = answer;
          return {
            ok: false,
            problem: lostRole(error)
              ? { kind: "voice", why: "notifications" }
              : problemOf(error, "signed"),
          };
        }
        const { notifications, next_cursor } = answer.data;
        return { ok: true, value: { notifications, nextCursor: next_cursor ?? null } };
      },
      lodgeComplaint: async (about, explanation, organisation) => {
        const answer = await hub.post("/moderation/complaints", {
          body: { ...about, explanation },
          ...(organisation !== undefined && { query: { organisation } }),
        });
        return !answer.ok && lostRole(answer.error)
          ? { ok: false, problem: DECISIONS_LOST }
          : complaintOutcome(answer);
      },
      reportPost: async (report, reporter) => {
        // Comment and story ids have the form of a post id (moderation protocol section 1).
        const story = report.story_id ?? null;
        const profile = report.account ?? null;
        const organisation = report.organisation_id ?? null;
        if (story !== null && !isPostId(story)) {
          return { ok: false, problem: { kind: "story_gone" } };
        }
        if (profile !== null && !isAccountId(profile)) {
          return { ok: false, problem: { kind: "profile_gone" } };
        }
        if (organisation !== null && !isPageId(organisation)) {
          return { ok: false, problem: { kind: "organisation_gone" } };
        }
        const project = report.project_id ?? null;
        if (project !== null && !isPageId(project)) {
          return { ok: false, problem: { kind: "project_gone" } };
        }
        const request = report.collaboration_request_id ?? null;
        if (request !== null && !isPageId(request)) {
          return { ok: false, problem: { kind: "request_gone" } };
        }
        const other = story ?? profile ?? organisation ?? project ?? request;
        if (other === null && !isPostId(report.post_id ?? "")) {
          return { ok: false, problem: { kind: "post_gone" } };
        }
        const comment = report.comment_id ?? null;
        if (comment !== null && !isPostId(comment)) {
          return { ok: false, problem: { kind: "comment_gone" } };
        }
        const answer = await hub.post("/moderation/reports", {
          body: report,
          ...askedFor(reporter),
        });
        if (!answer.ok) {
          const { error } = answer;
          const problem = problemOf(error, "report");
          if (reporter === undefined) return { ok: false, problem };
          if (lostRole(error)) return { ok: false, problem: REPORTS_LOST };
          return problem.kind === "reports_set_aside"
            ? { ok: false, problem: { kind: "voice", why: "reports_set_aside" } }
            : { ok: false, problem };
        }
        // As for a complaint: an answer without a day the page can show is unreadable.
        const { report_id, received_at }: { report_id: unknown; received_at: unknown } =
          answer.data;
        return typeof report_id === "string" && Number.isSafeInteger(received_at)
          ? { ok: true, value: { ...answer.data, repeat: answer.status === 200 } }
          : { ok: false, problem: { kind: "server" } };
      },
      readWithheldPost: async (postId, organisation) => {
        if (!isPostId(postId)) return { ok: true, value: null };
        const answer = await hub.get("/posts/withheld/{post_id}", {
          path: { post_id: postId },
          ...(organisation !== undefined && { query: { organisation } }),
        });
        if (!answer.ok) {
          const { error } = answer;
          const absent =
            (error.kind === "problem" || error.kind === "response") && error.status === 404;
          return absent
            ? { ok: true, value: null }
            : { ok: false, problem: problemOf(error, "signed") };
        }
        const page = { posts: [answer.data], directory: answer.data.directory };
        let posts: readonly Post[];
        if (organisation === undefined) {
          const verified = await verifyOwn(page);
          if (!verified.ok) return verified;
          posts = verified.value;
        } else {
          const verified = await verifyOthers(page, null);
          if (!verified.ok) return verified;
          posts = verified.value.posts;
        }
        // Only the post asked for stands for it.
        const post = posts.find((shown) => shown.id === postId) ?? {
          id: postId,
          kind: "unverified",
        };
        return { ok: true, value: { post, delisted: answer.data.delisted } };
      },
      readWithheldComment: async (commentId) => {
        // A comment id has the form of a post id (moderation protocol section 1).
        if (!isPostId(commentId)) return { ok: true, value: null };
        const viewer = await ownPins();
        if (viewer === null) return { ok: false, problem: { kind: "unexpected" } };
        const answer = await hub.get("/comments/withheld/{comment_id}", {
          path: { comment_id: commentId },
        });
        if (!answer.ok) {
          const { error } = answer;
          const absent =
            (error.kind === "problem" || error.kind === "response") && error.status === 404;
          return absent
            ? { ok: true, value: null }
            : { ok: false, problem: problemOf(error, "signed") };
        }
        if (!live() || this.#othersPins !== viewer) {
          return { ok: false, problem: { kind: "unexpected" } };
        }
        try {
          const { comments } = env.core.verifyOwnComments({
            viewer,
            account,
            directory: answer.data.directory,
            // Only the comment asked for stands for it.
            entries: [{ ...answer.data, comment_id: commentId }],
          });
          const [read] = comments;
          if (read === undefined) return { ok: true, value: { kind: "unverified" } };
          const { text, language } = read.comment;
          return { ok: true, value: { kind: "text", text, language } };
        } catch {
          // An answer without the shape of one shows nothing of the comment.
          return { ok: true, value: { kind: "unverified" } };
        }
      },
      readPostsOf: async (other, cursor) =>
        other === account ? api.readPosts(cursor) : readPostsAt(other, cursor, other),
      readCameBack: async (other) => {
        const viewer = await ownPins();
        if (viewer === null || !isAccountId(other)) return null;
        const at = await env.core.readCameBack(hub, viewer, other);
        return live() && this.#othersPins === viewer ? at : null;
      },
      readHighlights: async (other) => {
        if (!isAccountId(other)) return { ok: false, problem: { kind: "unexpected" } };
        const answer = await hub.get("/posts/highlights/{account}", { path: { account: other } });
        if (!answer.ok) return { ok: false, problem: problemOf(answer.error) };
        if (other === account) return verifyOwn(answer.data);
        const page = await verifyOthers(answer.data, other);
        return page.ok ? { ok: true, value: page.value.posts } : page;
      },
      readPagePosts: (page, cursor) => readPostsAt(page, cursor, null),
      readProjectPosts: async (project, cursor, membersOnly) => {
        const answer = await hub.get("/posts/by-project/{project}", {
          path: { project },
          query: cursor === null ? {} : { cursor },
        });
        if (!answer.ok) return { ok: false, problem: problemOf(answer.error, "signed") };
        const page = await verifyOthers(answer.data, null);
        if (!page.ok || !membersOnly) return page;
        return { ok: true, value: { ...page.value, posts: page.value.posts.map(ofMembers) } };
      },
      readPageFollowers: async (page) => {
        const answer = await hub.get("/social/pages/{page}", { path: { page } });
        if (!answer.ok) return { ok: false, problem: problemOf(answer.error, "signed") };
        return { ok: true, value: answer.data.follower_count };
      },
      readPost: async (postId, signal) => {
        if (!isPostId(postId)) return { ok: false, problem: { kind: "post_gone" } };
        const { answer, asMember } = await getPost(postId, signal);
        if (!answer.ok) return { ok: false, problem: problemOf(answer.error) };
        const { directory } = answer.data;
        const page = await verifyOthers({ posts: [answer.data], directory }, null);
        if (!page.ok) return page;
        // Only the post asked for stands for it.
        const post = page.value.posts.find((shown) => shown.id === postId);
        if (post === undefined) return { ok: true, value: { id: postId, kind: "unverified" } };
        return { ok: true, value: asMember ? ofMembers(post) : post };
      },
      readExplore: async (cursor) => {
        const answer = await hub.get("/posts/explore", {
          query: cursor === null ? {} : { cursor },
        });
        if (!answer.ok) return { ok: false, problem: problemOf(answer.error) };
        return verifyOthers(answer.data, null);
      },
      readTopic: async (topic, cursor) => {
        const answer = await hub.get("/posts/by-topic/{topic}", {
          path: { topic },
          query: cursor === null ? {} : { cursor },
        });
        if (!answer.ok) return { ok: false, problem: problemOf(answer.error) };
        return verifyOthers(answer.data, null);
      },
      readAreas: async () => {
        const answer = await hub.get("/posts/areas");
        return answer.ok
          ? { ok: true, value: answer.data }
          : { ok: false, problem: problemOf(answer.error) };
      },
      readArea: async (area, cursor) => {
        const answer = await hub.get("/posts/by-area/{area}", {
          path: { area },
          query: cursor === null ? {} : { cursor },
        });
        if (!answer.ok) return { ok: false, problem: problemOf(answer.error) };
        return verifyOthers(answer.data, null);
      },
      readCollections: async () => {
        const answer = await hub.get("/posts/collections");
        return answer.ok
          ? { ok: true, value: answer.data.collections }
          : { ok: false, problem: problemOf(answer.error) };
      },
      readCollection: async (id) => {
        const answer = await hub.get("/posts/collections/{id}", { path: { id } });
        if (!answer.ok) {
          const { error } = answer;
          const gone = error.kind === "problem" && error.is("collection_not_found");
          return { ok: false, problem: gone ? { kind: "collection_gone" } : problemOf(error) };
        }
        const { posts, directory, rule: _, ...meta } = answer.data;
        const page = await verifyOthers({ posts, directory }, null);
        return page.ok ? { ok: true, value: { ...page.value, meta } } : page;
      },
      readFeed: async (cursor) => {
        const answer = await hub.get("/posts/feed", {
          query: cursor === null ? {} : { cursor },
        });
        if (!answer.ok) return { ok: false, problem: problemOf(answer.error, "signed") };
        return verifyOthers(answer.data, null);
      },
      searchProfiles: async (query, sort, cursor, signal) => {
        const answer = await hub.get("/profiles/search", {
          query: { q: query, sort, ...(cursor !== null && { cursor }) },
          ...(signal !== undefined && { signal }),
        });
        if (!answer.ok) return { ok: false, problem: searchProblemOf(answer.error) };
        return checkedSearchPage(answer.data);
      },
      searchPosts: async (query, order, cursor, signal) => {
        const answer = await hub.get("/posts/search", {
          query: { q: query, sort: order, ...(cursor !== null && { cursor }) },
          signal,
        });
        if (!answer.ok) return { ok: false, problem: searchProblemOf(answer.error) };
        return verifyOthers(answer.data, null);
      },
      readProfileByHandle: async (handle) => {
        const answer = await hub.get("/profiles/{handle}", { path: { handle } });
        // Profiles are not signed: the hub's word, checked only against
        // what was asked, so one account's name cannot stand for another.
        if (answer.ok) return checkedProfile(answer.data, { handle });
        if (answer.error.kind === "problem" && answer.error.is("profile_not_found")) {
          return { ok: true, value: null };
        }
        return { ok: false, problem: problemOf(answer.error) };
      },
      readProfileOf: readProfileFrom(hub),
      readProfilesOf: readProfilesFrom(hub),
      unsigned: {
        account: null,
        readProfileOf: readProfileFrom(this.#unsigned(env)),
        readProfilesOf: readProfilesFrom(this.#unsigned(env)),
      },
      readDeleted: async (other) => {
        if (!isAccountId(other)) return { ok: false, problem: { kind: "unexpected" } };
        const answer = await hub.get("/identity/accounts/{account}/deletion", {
          path: { account: other },
        });
        if (answer.ok) return { ok: true, value: true };
        if (answer.error.kind === "problem" && answer.error.is("not_deleted")) {
          return { ok: true, value: false };
        }
        return { ok: false, problem: problemOf(answer.error) };
      },
      readFollow: async (other) => {
        if (!isAccountId(other)) return { ok: false, problem: { kind: "unexpected" } };
        const answer = await hub.get("/social/following/{account}", { path: { account: other } });
        if (!answer.ok) return { ok: false, problem: problemOf(answer.error, "signed") };
        const following: unknown = answer.data.following;
        return typeof following === "boolean"
          ? { ok: true, value: following }
          : { ok: false, problem: { kind: "unexpected" } };
      },
      setFollow: async (other, on, page) => {
        if (!isAccountId(other)) return { ok: false, problem: { kind: "unexpected" } };
        const options = { path: { account: other } };
        const answer = on
          ? await hub.put("/social/following/{account}", options)
          : await hub.delete("/social/following/{account}", options);
        if (!answer.ok) return { ok: false, problem: problemOf(answer.error, "signed") };
        if (VOICES_OFFERED) {
          if (!on) await voices.forget(other, "follow");
          // The person saw whose page they followed, and the hub says no kind here.
          else if (page === "organisation") await voices.keepFollow(other);
        }
        return { ok: true, value: null };
      },
      ...blocksApi(hub),
      blocksOf: (organisation) => blocksApi(hub, organisation),
      readPeople: async (list, cursor) => {
        const query = cursor === null ? {} : { cursor };
        const answer =
          list === "followers"
            ? await hub.get("/social/followers", { query })
            : await hub.get("/social/following", { query });
        if (!answer.ok) return { ok: false, problem: problemOf(answer.error, "signed") };
        return checkedAccounts(answer.data);
      },
      removeFollower: async (other) => {
        if (!isAccountId(other)) return { ok: false, problem: { kind: "unexpected" } };
        const answer = await hub.delete("/social/followers/{account}", {
          path: { account: other },
        });
        return answer.ok
          ? { ok: true, value: null }
          : { ok: false, problem: problemOf(answer.error, "signed") };
      },
      readLikes: async (postIds) => {
        if (postIds.length < 1 || postIds.length > MAX_LIKES_READ || !postIds.every(isPostId)) {
          return { ok: false, problem: { kind: "unexpected" } };
        }
        const answer = await hub.get("/social/post-likes", {
          query: { post_ids: postIds.join(",") },
        });
        if (!answer.ok) return { ok: false, problem: problemOf(answer.error, "signed") };
        // One entry per id asked, in the same order: anything else is not
        // an answer to this request.
        const entries: unknown = answer.data.likes;
        if (!Array.isArray(entries) || entries.length !== postIds.length) {
          return { ok: false, problem: { kind: "unexpected" } };
        }
        const marks = new Map<string, boolean>();
        const read = entries.map(
          (entry: { readonly post_id?: unknown; readonly liked?: unknown } | null) => entry,
        );
        for (const [index, entry] of read.entries()) {
          const id = postIds[index];
          if (id === undefined || entry?.post_id !== id || typeof entry.liked !== "boolean") {
            return { ok: false, problem: { kind: "unexpected" } };
          }
          marks.set(id, entry.liked);
        }
        return { ok: true, value: marks };
      },
      setLike: async (postId, on) => {
        if (!isPostId(postId)) return { ok: false, problem: { kind: "unexpected" } };
        const options = { path: { post_id: postId } };
        const answer = on
          ? await hub.put("/social/post-likes/{post_id}", options)
          : await hub.delete("/social/post-likes/{post_id}", options);
        return answer.ok
          ? { ok: true, value: null }
          : { ok: false, problem: problemOf(answer.error, "signed") };
      },
      readStories: (story, signal) =>
        this.#readStories(
          env,
          crypto,
          hub,
          { account, story, signal },
          live,
          stored,
          lookupOf,
          gateOf,
          relayOf,
          payersOf,
          learnKeys,
        ),
      readProjectStories: (project, member, signal) =>
        this.#readStories(
          env,
          crypto,
          hub,
          { account, story: project, member, signal },
          live,
          stored,
          lookupOf,
          gateOf,
          relayOf,
          payersOf,
          learnKeys,
        ),
      readStoryRow: async () => {
        const answer = await env.core.readFollowedStories({ client: hub });
        if (!answer.ok) return { ok: false, problem: problemOf(answer.error, "signed") };
        const accounts = answer.accounts.map(
          ({ account, newestStoryId, isProject }): StoryRowAccount => ({
            account,
            newestStoryId,
            ...(isProject && { isProject }),
          }),
        );
        // A story id is a content id, as a post id is (stories protocol section 5).
        return accounts.every(
          (entry) => isAccountId(entry.account) && isPostId(entry.newestStoryId),
        )
          ? { ok: true, value: accounts }
          : { ok: false, problem: { kind: "unexpected" } };
      },
      storyTime: () => {
        const time = this.#clock(env)();
        // The state is disposed once the session ended.
        const floor = (live() ? this.#othersPins?.clockFloor : undefined) ?? time;
        return Math.max(time, floor);
      },
      signStory: async (text, language, paidPartnership, organisation, mention) => {
        const session = this.#session;
        if (!live() || session === undefined || session.accountText !== account) {
          return { ok: false, problem: { kind: "unexpected" } };
        }
        const constructed = constructText(text);
        // As for a comment: past this the core refuses the text as malformed.
        if (new TextEncoder().encode(constructed).length > MAX_TEXT_BYTES) {
          return { ok: false, problem: { kind: "story_text", code: "too_long" } };
        }
        let spoken: Voice | null = null;
        try {
          if (organisation !== null) {
            spoken = await voice(organisation);
            if (spoken === null) return { ok: false, problem: { kind: "voice", why: "key" } };
          }
          const by = spoken ?? { session, createdAt: this.#clock(env)() };
          const story = by.session.signStory(constructed, {
            ...(language !== null && { language }),
            paidPartnership,
            ...(mention !== null && { mention }),
            createdAt: by.createdAt,
          });
          return { ok: true, value: story };
        } catch (error: unknown) {
          if (isApiError(error)) return { ok: false, problem: problemOf(error, "story") };
          const code = error instanceof Error && "code" in error ? String(error.code) : "";
          return {
            ok: false,
            problem: isPostTextCode(code) ? { kind: "story_text", code } : { kind: "unexpected" },
          };
        } finally {
          spoken?.session.dispose();
        }
      },
      publishStory: async (
        story,
        organisation,
        signal,
        part = null,
        partnership = null,
        project = null,
      ) => {
        const answer = await env.core.publishStory({
          ...{ client: hub, story, signal, part, organisation, partnership },
          ...inProject(project),
        });
        if (answer.ok) return { ok: true, value: null };
        const { error } = answer;
        const isAgreed = part !== null || partnership !== null;
        const code = isAgreed && error.kind === "problem" ? error.read().code : null;
        const refusal = code == null ? null : collaborationRefusal(code);
        if (refusal !== null) return { ok: false, problem: refusal };
        // The request is signed by the device, so its key is refused with a 401.
        const key = error.kind === "problem" && error.status === 403 && error.is("wrong_signer");
        return {
          ok: false,
          problem:
            key && organisation !== null
              ? { kind: "voice", why: "key" }
              : problemOf(error, "story"),
        };
      },
      publishImageStory: (run) => {
        const { photo, altText, hasOther } = run;
        const image = draftImage(env.core, { ...photo, altText });
        const bytes = async () => photo.blob;
        return publishMediaStory(
          run,
          "photo",
          image &&
            ((options) =>
              env.core.publishImageStory({
                ...options,
                image,
                bytes,
                ...(hasOther && { hasOther }),
              })),
        );
      },
      publishVideoStory: (run) => {
        const { recording, bytes } = run;
        const block = draftRecording(env.core, recording);
        const video = block?.kind === "video" ? block.video : null;
        return publishMediaStory(
          run,
          "video",
          video && ((options) => env.core.publishVideoStory({ ...options, video, bytes })),
        );
      },
      readVideoSize: async (manifest, original) => {
        const path = { manifest_id: manifest };
        const answer = await hub.get("/media/manifests/{manifest_id}", { path });
        if (!answer.ok) {
          const { error } = answer;
          const isOver = error.kind === "problem" && error.is("manifest_not_found");
          const problem = problemOf(error, "signed");
          return { ok: false, problem: isOver ? { kind: "highlight", why: "over" } : problem };
        }
        // The hub refuses a manifest with another size than its bytes have, so a wrong one publishes nothing.
        const size = answer.data.objects.find((one) => one.content_id === original)?.size;
        return Number.isSafeInteger(size) && size !== undefined
          ? { ok: true, value: size }
          : { ok: false, problem: { kind: "unexpected" } };
      },
      readPublisher: async (what, id, organisation) => {
        // Every id of a story has the form of one of a post.
        if (!isPostId(id) || !isAccountIdValue(organisation)) return { ok: true, value: null };
        const query = { organisation };
        const answer =
          what === "post"
            ? await hub.get("/posts/{post_id}/publisher", { path: { post_id: id }, query })
            : await hub.get("/stories/{story_id}/publisher", { path: { story_id: id }, query });
        if (!answer.ok) {
          const { error } = answer;
          const gone = error.kind === "problem" && error.status === 404;
          return gone
            ? { ok: true, value: null }
            : { ok: false, problem: problemOf(error, "signed") };
        }
        const by: unknown = answer.data.published_by ?? null;
        return by === null || isAccountIdValue(by)
          ? { ok: true, value: { account: by } }
          : { ok: false, problem: { kind: "unexpected" } };
      },
      deleteStory: async (storyId, organisation) =>
        deletedOf(
          await env.core.deleteStory({
            client: hub,
            storyId,
            ...(organisation !== undefined && { organisation }),
          }),
          "story_not_found",
        ),
      takeStoryOff: async (story_id, project, organisation) => {
        const answer = await hub.delete("/stories/{story_id}/pages/{project}", {
          path: { story_id, project },
          ...(organisation !== null && { query: { organisation } }),
        });
        return answer.ok
          ? { ok: true, value: null }
          : { ok: false, problem: problemOf(answer.error, "take_story_off") };
      },
      endStoryMention: async (storyId) => {
        const answer = await env.core.endStoryMention({ client: hub, storyId });
        return answer.ok
          ? { ok: true, value: null }
          : { ok: false, problem: problemOf(answer.error, "signed") };
      },
      readComments: async (postId, cursor, signal, asMember = false) => {
        if (!isPostId(postId)) return { ok: true, value: null };
        return this.#readComments(
          env,
          crypto,
          hub,
          { account, postId, cursor, signal, hidden: false, asMember },
          live,
          stored,
        );
      },
      readHiddenComments: async (postId, cursor, signal, organisation) => {
        if (!isPostId(postId)) return { ok: true, value: null };
        return this.#readComments(
          env,
          crypto,
          hub,
          { account, postId, cursor, signal, hidden: true, organisation },
          live,
          stored,
        );
      },
      setCommentHidden: async (commentId, hidden, organisation) =>
        onOwnPost(
          await env.core.setCommentHidden({
            client: hub,
            commentId,
            hidden,
            ...(organisation !== undefined && { organisation }),
          }),
          "comment_not_found",
        ),
      setCommentPinned: async (commentId, pinned, organisation) =>
        onOwnPost(
          await env.core.setCommentPinned({
            client: hub,
            commentId,
            pinned,
            ...(organisation !== undefined && { organisation }),
          }),
          "comment_not_found",
        ),
      setCommentsFrom: async (postId, from, organisation) =>
        onOwnPost(
          await env.core.setCommentsFrom({
            client: hub,
            postId,
            from,
            ...(organisation !== undefined && { organisation }),
          }),
          "post_not_found",
        ),
      signComment: (postId, text, language) => {
        const session = this.#session;
        if (!live() || session === undefined || session.accountText !== account) {
          return { ok: false, problem: { kind: "unexpected" } };
        }
        const constructed = constructText(text);
        // The format rule bounds a text to 65535 bytes of UTF-8; the core
        // would refuse it as malformed.
        if (new TextEncoder().encode(constructed).length > MAX_TEXT_BYTES) {
          return { ok: false, problem: { kind: "comment_text", code: "too_long" } };
        }
        try {
          const comment = session.signComment(env.core.fromHex(postId), constructed, {
            ...(language !== null && { language }),
            createdAt: this.#clock(env)(),
          });
          return { ok: true, comment };
        } catch (error: unknown) {
          const code = error instanceof Error && "code" in error ? String(error.code) : "";
          return {
            ok: false,
            problem: isCommentTextCode(code)
              ? { kind: "comment_text", code }
              : { kind: "unexpected" },
          };
        }
      },
      sendComment: async (comment, replaces) => {
        const answer = await env.core.sendComment({
          client: hub,
          comment,
          ...(replaces !== undefined && { replaces }),
        });
        return answer.ok
          ? { ok: true, value: answer.state }
          : { ok: false, problem: problemOf(answer.error, "comment") };
      },
      deleteComment: async (commentId) => {
        const answer = await env.core.deleteComment({ client: hub, commentId });
        if (answer.ok) return { ok: true, value: null };
        // No comment of this account has the id any more: it is gone, which
        // is what the person asked for.
        if (answer.error.kind === "problem" && answer.error.is("comment_not_found")) {
          return { ok: true, value: null };
        }
        return { ok: false, problem: problemOf(answer.error, "signed") };
      },
      appealComment: async (commentId) => {
        if (!isPostId(commentId)) return { ok: false, problem: { kind: "appeal_gone" } };
        const answer = await hub.post("/moderation/appeals", {
          body: { comment_id: commentId },
        });
        if (answer.ok) return { ok: true, value: answer.data };
        const { error } = answer;
        if (error.kind === "problem" && error.is("comment_not_found")) {
          return { ok: false, problem: { kind: "appeal_gone" } };
        }
        return { ok: false, problem: problemOf(error, "signed") };
      },
      readOwnComments: async (postId, signal) => {
        if (postId !== null && !isPostId(postId)) {
          return { ok: true, value: { comments: [], failed: false } };
        }
        const unexpected = { ok: false, problem: { kind: "unexpected" } } as const;
        const viewer = await ownPins();
        if (viewer === null) return unexpected;
        const own: OwnComment[] = [];
        let failed = false;
        let cursor: string | null = null;
        for (let pages = 0; ; pages += 1) {
          // A hub that never ends the list gets no more requests than this.
          if (pages === OWN_COMMENTS_PAGES) return { ok: false, problem: { kind: "server" } };
          let page: CommentPage<CryptoOwnComment>;
          try {
            page = await env.core.readOwnComments({
              client: hub,
              viewer,
              account,
              limit: OWN_COMMENTS_PAGE,
              ...(signal !== undefined && { signal }),
              ...(cursor !== null && { cursor }),
            });
          } catch {
            // The answer has not the shape of a page.
            return unexpected;
          }
          if (!page.ok) return { ok: false, problem: problemOf(page.error, "signed") };
          if (!live() || this.#othersPins !== viewer) return unexpected;
          failed ||= page.failed > 0;
          for (const { comment, state, reason, appeal } of page.comments) {
            const asked = postId === null || comment.postIdText === postId;
            if (!asked || state === "published") continue;
            own.push({
              id: comment.commentIdText,
              text: comment.text,
              // The state and the reason are the hub's unsigned word.
              state: isKnown(OWN_STATES, state) ? state : "unknown",
              reason: reason !== null && isKnown(REASONS, reason) ? reason : null,
              appeal: appeal === null ? null : isKnown(APPEAL_STATES, appeal) ? appeal : "unknown",
            });
          }
          cursor = page.nextCursor;
          if (cursor === null) return { ok: true, value: { comments: own, failed } };
        }
      },
      readPublishedComment: async (commentId, signal) => {
        const unexpected = { ok: false, problem: { kind: "unexpected" } } as const;
        const viewer = await ownPins();
        if (viewer === null) return unexpected;
        const path = { comment_id: commentId };
        const answer = await hub.get("/comments/{comment_id}", { path, signal });
        if (!answer.ok) {
          const { error } = answer;
          return error.kind === "problem" && error.is("comment_not_found")
            ? { ok: true, value: null }
            : { ok: false, problem: problemOf(error, "signed") };
        }
        if (answer.data.state !== "published") return { ok: true, value: null };
        if (!live() || this.#othersPins !== viewer) return unexpected;
        try {
          const { comments } = env.core.verifyOwnComments({
            viewer,
            account,
            directory: answer.data.directory ?? { hub_key_certificates: [], key_standings: [] },
            // Only the comment asked for stands for it.
            entries: [{ ...answer.data, comment_id: commentId }],
          });
          const [read] = comments;
          return { ok: true, value: read ? { id: commentId, text: read.comment.text } : null };
        } catch {
          // An answer without the shape of one shows nothing of the comment.
          return { ok: true, value: null };
        }
      },
      reportSeen: async (kind, ids) => {
        const answer = await hub.post(`/${kind}/views`, { body: { ids: [...ids] } });
        return answer.ok
          ? { ok: true, value: null }
          : { ok: false, problem: problemOf(answer.error, "signed") };
      },
      readOwnViews: async (kind, id, organisation) => {
        if (!isPostId(id)) return { ok: true, value: null };
        const answer = await hub.get(`/${kind}/views`, {
          query: { ids: id, ...(organisation !== undefined && { organisation }) },
        });
        if (!answer.ok && lostRole(answer.error)) return { ok: true, value: null };
        if (!answer.ok) return { ok: false, problem: problemOf(answer.error, "signed") };
        const counts: unknown = answer.data.counts;
        if (Array.isArray(counts) && counts.length === 0) return { ok: true, value: null };
        const only: { readonly id?: unknown; readonly views?: unknown } | null | undefined =
          Array.isArray(counts) && counts.length === 1 ? counts[0] : undefined;
        const views = only?.views;
        return only?.id === id &&
          typeof views === "number" &&
          Number.isSafeInteger(views) &&
          views >= 0
          ? { ok: true, value: views }
          : { ok: false, problem: { kind: "unexpected" } };
      },
      readLikers: async (postId, cursor, organisation) => {
        if (!isPostId(postId)) return { ok: true, value: null };
        const answer = await hub.get("/social/post-likes/{post_id}/likers", {
          path: { post_id: postId },
          query: { ...(cursor !== null && { cursor }), ...(organisation && { organisation }) },
        });
        if (!answer.ok) {
          const error = answer.error;
          // The same answer for a post that is gone, one that never was,
          // and another account's post: the caller cannot tell them apart.
          const gone = error.kind === "problem" && error.status === 404;
          if (gone && (error.is("post_not_found") || error.is("organisation_not_found"))) {
            return { ok: true, value: null };
          }
          return { ok: false, problem: problemOf(error, "signed") };
        }
        return checkedLikers(answer.data, answer.data.post_id === postId);
      },
      readLikedStories: async (cursor) => {
        const query = cursor === null ? {} : { cursor };
        const answer = await hub.get("/social/story-likes", { query });
        if (!answer.ok) return { ok: false, problem: problemOf(answer.error, "signed") };
        const { story_ids: ids, next_cursor: nextCursor = null } = answer.data;
        return Array.isArray(ids) && ids.every(isPostId)
          ? { ok: true, value: { ids, nextCursor } }
          : { ok: false, problem: { kind: "unexpected" } };
      },
      setStoryLike: async (storyId, on) => {
        if (!isPostId(storyId)) return { ok: false, problem: { kind: "unexpected" } };
        const options = { path: { story_id: storyId } };
        const answer = on
          ? await hub.put("/social/story-likes/{story_id}", options)
          : await hub.delete("/social/story-likes/{story_id}", options);
        return answer.ok
          ? { ok: true, value: null }
          : { ok: false, problem: problemOf(answer.error, "signed") };
      },
      readStoryLikers: async (storyId, cursor, organisation) => {
        if (!isPostId(storyId)) return { ok: true, value: null };
        const answer = await hub.get("/social/story-likes/{story_id}/likers", {
          path: { story_id: storyId },
          query: { ...(cursor !== null && { cursor }), ...(organisation && { organisation }) },
        });
        if (answer.ok) return checkedLikers(answer.data, answer.data.story_id === storyId);
        const { error } = answer;
        const outside = error.kind === "problem" && error.is("organisation_not_found");
        const problem = problemOf(error, "signed");
        return outside || problem.kind === "story_gone"
          ? { ok: true, value: null }
          : { ok: false, problem };
      },
      preparePost: (post, from) => {
        const blocks: DraftBlock[] = [];
        if (post.recording !== null) {
          const block = draftRecording(env.core, post.recording);
          if (block === null) return { ok: false, fault: { code: "too_long", block: 0 } };
          blocks.push(block);
        }
        for (const photo of post.photos) {
          const image = draftImage(env.core, photo);
          const block = blocks.length;
          if (image === null) return { ok: false, fault: { code: "too_long", block } };
          blocks.push({ kind: "image", image });
        }
        const text = constructText(post.text);
        // The format rule bounds a text to 65535 bytes of UTF-8 (posts
        // protocol section 9.5); the core would refuse it as malformed.
        if (new TextEncoder().encode(text).length > MAX_TEXT_BYTES) {
          return { ok: false, fault: { code: "too_long", block: blocks.length } };
        }
        if (text !== "") blocks.push({ kind: "text", text });
        const draft = {
          blocks,
          paidPartnership: post.paidPartnership,
          ...(post.language !== null && { language: post.language }),
          pages: pagesOf(post.places),
          comments: post.commentsFrom === "everyone" ? null : post.commentsFrom,
          topic: post.topic,
          organisation: post.organisation,
          highlight: post.highlight ?? false,
          heldAt: post.heldAt ?? null,
          part: post.part ?? null,
          shared: post.shared ?? null,
          partnership: post.partnership ?? null,
        };
        try {
          const prepared =
            from === null
              ? env.core.preparePost(crypto, draft)
              : env.core.revisePost(crypto, from, draft);
          if (prepared.ok) return prepared;
          const { fault } = prepared;
          return {
            ok: false,
            fault: { code: fault.code, block: "block" in fault ? fault.block : null },
          };
        } catch {
          return { ok: false, fault: { code: "unexpected", block: null } };
        }
      },
      publishPost: async (run) => {
        const session = this.#session;
        // The hub hands out account ids, so only the record says that the
        // session is still this API's.
        if (!live() || session === undefined || session.accountText !== account) {
          return { kind: "aborted", pending: run.pending };
        }
        return env.core.publishPost({
          ...run,
          crypto,
          session,
          client: hub,
          fetch: env.fetch,
          clock: this.#clock(env),
          voice,
        });
      },
      takeBackRecording: (contentId, isSound, run) => {
        void env.core.dropUpload(env.fetch, run, contentId);
        void hub.delete("/media/scans/{media_type}/{content_id}", {
          path: { media_type: isSound ? 20 : 16, content_id: contentId },
          ...askedFor(run.organisation ?? undefined),
        });
      },
      abandonPost: (run) => env.core.abandonPost({ ...run, client: hub, clock: this.#clock(env) }),
      contentIdOf: (bytes) => crypto.contentIdText(bytes),
      pendingStore: () => new env.core.MemoryPendingStore(),
      openedStorage: () => {
        const stored = env.opened.of(account);
        return { read: stored.read, write: (ids) => live() && stored.write(ids) };
      },
      seenStorage: (organisation) =>
        whileLive(
          organisation === undefined
            ? env.seen.of(account)
            : env.seen.ofOrganisation(account, organisation),
        ),
      feedSeenStorage: () => whileLive(env.feedSeen.of(account)),
      nodeStorage: () => whileLive(env.nodes.of(account)),
      qualityStorage: () => whileLive(env.quality.of(account)),
      archiveStore: () => this.#whileSignedIn(env.archive, async () => live() && (await stored())),
      decodeImage: env.decodeImage,
      saveFile: env.saveFile,
      readDevices: async () => {
        const session = this.#session;
        if (!live() || session === undefined) {
          return { ok: false, problem: { kind: "unexpected" } };
        }
        const own = env.core.toHex(session.deviceKeyId);
        const listed = await env.core.listDevices(hub, account, live);
        if (!listed.ok) {
          const problem: Problem =
            listed.error === null ? { kind: "server" } : problemOf(listed.error, "signed");
          return { ok: false, problem };
        }
        const devices = listed.devices.map(deviceOf(own));
        const group = (device: Device) => (device.own ? 0 : device.endedAt === null ? 1 : 2);
        devices.sort((a, b) => group(a) - group(b) || b.signedInAt - a.signedInAt);
        const { changedTerms, emailMark } = listed;
        return { ok: true, value: { devices, changedTerms, emailMark } };
      },
      readPublished: readPublished({
        ...{ hub, core: env.core, crypto, account, viewer: ownPins, verifyOwn },
      }),
      readReplacements: async () => {
        if (!live() || !(await stored())) return { ok: false, problem: { kind: "unexpected" } };
        const read = await env.core.readReplacements(crypto, this.#options(env));
        if (!read.ok) {
          const problem: Problem =
            read.step === "read" ? problemOf(read.error) : { kind: "unexpected" };
          return { ok: false, problem };
        }
        // The core stored a newer viewer state, which this one must not replace.
        const viewer = this.#viewer;
        if (live() && viewer !== undefined) {
          if (viewer.rootKeyChanges(env.core.fromHex(account)).length < read.changes) {
            this.#viewer = undefined;
            viewer.dispose();
          }
        }
        return { ok: true, value: read };
      },
      replacement: {
        prepare: () =>
          replacing(false, async (own) => {
            const ready = await env.core.prepareReplacement(crypto, this.#options(env));
            if (!ready.ok) return answerOf(ready);
            const held = (await env.core.readAccountRecord(env.store))?.rootKey === "held";
            const devices = ready.devices.map(deviceOf(own));
            return {
              kind: "ready",
              devices,
              passkeys: ready.openers.map(passkeyOf(env.core.toHex)),
              held,
            };
          }),
        check: async (phrase) => {
          const opened = await withRootKey(phrase, async () => null);
          return opened.ok ? null : opened.problem;
        },
        fresh: () => phraseOf(crypto.generateRootKey()),
        replace: async ({ from, fresh, keep, keepPasskeys, loseBackups }) => {
          const answer = await spending(from, () =>
            replacing(true, async () => {
              const held = from === null ? await heldRootKey(env, crypto) : null;
              const replaced = await env.core.replaceRootKey(crypto, {
                ...this.#options(env),
                from: from ?? (held === null ? "" : phraseOf(held)),
                newPhrase: fresh,
                keep: keep.map(({ id, signedInAt }) => ({ key_id: id, recorded_at: signedInAt })),
                keepOpeners: keepPasskeys.map(({ id }) => id),
                loseEarlierBackups: loseBackups === true,
              });
              return answerOf(replaced);
            }),
          );
          if (answer.kind === "problem") {
            return { ...answer, problem: problemWith(from, answer.problem) };
          }
          // A store that failed says nothing of the change.
          return answer.kind === "waiting" && fresh === null
            ? { ...answer, byPasskey: true }
            : answer;
        },
        reseal: async (from) => {
          const answer = await withRootKey(from, (rootKey) =>
            env.core.resealBackups(crypto, { ...this.#options(env), rootKey }),
          );
          if (!answer.ok) return answer;
          if (!answer.value.ok) return { problem: { kind: "unexpected" } };
          const { backups } = answer.value;
          return backups === null
            ? { problem: { kind: "server" } }
            : { behind: backups.behind > 0 };
        },
        resume: async () => {
          try {
            const record = await env.core.readAccountRecord(env.store);
            if (record?.replacing !== true) return null;
          } catch (error: unknown) {
            return { kind: "problem", problem: problemOfThrown(error) };
          }
          return replacing(true, async () => {
            const resumed = await env.core.resumeReplacement(crypto, this.#options(env));
            return resumed === null ? null : answerOf(resumed);
          });
        },
      },
      openMessages: async () => {
        const viewer = await ownPins();
        const session = this.#session;
        if (!live() || session === undefined || viewer === null) throw new Error("no session");
        const clock = this.#clock(env);
        const { fetch, messages: store } = env;
        const options = { crypto, client: hub, fetch, session, viewer, store, clock };
        return withinTime(CORE_LOAD_LIMIT_MS, () => env.core.Messages.open(options));
      },
      holdsMessages: async () => {
        const session = this.#session;
        if (!live() || session === undefined) return false;
        return (await env.messages.load(env.core.toHex(session.deviceKeyId))).size > 0;
      },
      newestBackup: async () => {
        const own = this.#session && env.core.toHex(this.#session.deviceKeyId);
        const answer = await hub.get("/media/backups");
        if (!answer.ok) return { ok: false, problem: problemOf(answer.error, "signed") };
        const others = answer.data.backups.filter((one) => one.device_key_id !== own);
        const newest = Math.max(...others.map((one) => one.written_at));
        return { ok: true, value: others.length === 0 ? null : newest };
      },
      restoreMessages: async ({ backup }, rootKey, signal) => {
        const viewer = await ownPins();
        if (viewer === null) throw new Error("no session");
        const restored = await backup.restore(rootKey, { addresses: lookupOf(viewer), signal });
        if (restored.ok) return { ok: true, value: restored.backups };
        return { ok: false, problem: problemOf(restored.error, "signed") };
      },
      withRootKey,
      heldKey: {
        isHere: () => live() && this.#state.status === "signed_in" && this.#state.phraseDue,
        subscribe: this.subscribe,
      },
      blockDevice: async (device, from) => {
        const answer = await spending(from, async () => {
          if (!live() || !(await stored())) return null;
          return withRootKey(from, (rootKey) =>
            env.core.blockDevice(crypto, { ...this.#options(env), device, rootKey }),
          );
        });
        if (answer === null) return { ok: false, problem: { kind: "unexpected" } };
        if (!answer.ok) return answer;
        const blocked = answer.value;
        if (blocked.ok) return { ok: true, value: "dueAt" in blocked ? blocked.dueAt : null };
        const problem: Problem =
          blocked.step === "revocation"
            ? problemOf(blocked.error, "signed")
            : { kind: "unexpected" };
        return { ok: false, problem };
      },
      approveDevice: async ({ askKey, onTrouble, ...asks }) => {
        if (!live() || !(await stored())) return { kind: "unexpected" };
        const openRootKey = async () => {
          for (let problem: Problem | null = null; ; ) {
            const key = await askKey(problem);
            if (key === null) return null;
            const opened = await spending(key.from, () => openKey(key.from)).catch(
              (error: unknown) => ({ ok: false, problem: problemOfThrown(error) }) as const,
            );
            if (opened.ok) return opened.value.rootKey;
            problem = opened.problem;
          }
        };
        try {
          const result = await env.core.approveDevice(crypto, {
            ...this.#options(env),
            ...asks,
            account: env.core.fromHex(account),
            openRootKey,
            onTrouble: (error) => onTrouble(error && problemOf(error)),
          });
          return result.ok ? null : problemOfApproval(result, "signed_in");
        } catch (error: unknown) {
          return problemOfThrown(error);
        }
      },
      screenLock: env.screenLock,
      passkeys: {
        offered: env.passkeys !== undefined,
        question: env.passkeys?.question,
        keyFile: keyFileOf(env, crypto),
        read: async () => {
          try {
            const read = await env.core.readOpeners(crypto, this.#options(env));
            if (!read.ok) return { ok: false, problem: problemOfOwnKey(read) };
            const passkeys = read.openers.map(passkeyOf(env.core.toHex));
            const session = this.#session;
            const own = session === undefined ? "" : env.core.toHex(session.deviceKeyId);
            const requests = read.requests.map(requestOf(env.core.toHex, own));
            const { list, holdsRootKey } = read;
            if (record !== null) {
              this.#wayIs(record.id, this.passkeySetup()?.wayIn(read.openers) ?? null);
            }
            return { ok: true, value: { passkeys, requests, list, holdsRootKey } };
          } catch (error: unknown) {
            return { ok: false, problem: problemOfThrown(error) };
          }
        },
        use: async (among) => {
          const ids = among?.flatMap(({ credentialId }) => credentialId ?? []);
          const used = await (env.passkeys?.open(ids) ?? NO_PASSKEYS);
          return used.ok
            ? { ok: true, value: used }
            : { ok: false, problem: problemOfPasskey(used) };
        },
        make: async (handle, known) => {
          const existing = known.flatMap(({ credentialId }) => credentialId ?? []);
          const to = { account: env.core.fromHex(account), name: handle, existing };
          const made = await (env.passkeys?.create(to) ?? NO_PASSKEYS);
          return made.ok
            ? { ok: true, value: made }
            : { ok: false, problem: problemOfPasskey(made) };
        },
        sign: async (from, { before, add, remove }) => {
          const signed = await spending(add && "secret" in add ? add : null, async () => {
            // Taken off by it, the last way in could go while another tab forgets the key.
            if (from === null && remove !== undefined) {
              return { ok: false, problem: { kind: "unexpected" } } as const;
            }
            return withRootKey(from, async (rootKey, openedBy) => {
              const options = this.#options(env);
              if (from === null) {
                // The page can be older than what other tabs and devices did.
                const read = await env.core.readOpeners(crypto, options);
                if (!read.ok) return read;
                if (read.list !== before || read.openers.some(({ opened }) => opened)) return null;
              }
              return env.core.signOpeners(crypto, {
                ...{ ...options, rootKey, openedBy, before },
                add: add === undefined ? null : "sent" in add ? add.sent : toAdd(add),
                remove: remove === undefined ? [] : [remove],
              });
            });
          });
          if (!signed.ok) return signed;
          const { value } = signed;
          if (value === null) {
            return { ok: false, problem: { kind: "passkey", why: "list_changed" } };
          }
          return value.ok
            ? { ok: true, value: value.list }
            : { ok: false, problem: problemWith(from, problemOfOwnKey(value)) };
        },
        send: (list) =>
          answered(() => env.core.sendOpeners(crypto, { ...this.#options(env), list })),
        prove: async (file) => {
          try {
            const settings = this.#options(env);
            const proven = await proveKeyFile({ core: env.core, crypto, settings }, file);
            if (proven.ok) this.passkeyDone("kept");
            // Another tab changed the record meanwhile: the screen follows.
            else if (isOtherTab(proven.problem)) this.#heard();
            return proven;
          } catch (error: unknown) {
            return { ok: false, problem: problemOfThrown(error) };
          }
        },
        request: (made) =>
          spending(made, () =>
            answered(() =>
              env.core.requestPasskey(crypto, { ...this.#options(env), ...toAdd(made) }),
            ),
          ),
        endRequest: (device) =>
          answered(() => env.core.endPasskeyRequest(crypto, { ...this.#options(env), device })),
      },
      email: {
        read: async () => {
          try {
            const read = await env.core.readAddress(crypto, this.#options(env));
            if (read.ok) return { ok: true, value: read };
            const closed =
              read.step === "read" &&
              read.error.kind === "problem" &&
              read.error.is("email_unavailable");
            return closed
              ? { ok: true, value: null }
              : { ok: false, problem: problemOfAddress(read) };
          } catch (error: unknown) {
            return { ok: false, problem: problemOfThrown(error) };
          }
        },
        sign: async (from, change) => {
          const signed = await withRootKey(from, async (rootKey) =>
            env.core.signAddress(crypto, { ...this.#options(env), rootKey, ...change }),
          );
          if (!signed.ok) return signed;
          const { value } = signed;
          return value.ok
            ? { ok: true, value: { ...value.signed, address: change.address } }
            : // The statement before is of a root key that no longer counts.
              { ok: false, problem: { kind: "email", why: "changed" } };
        },
        askCode: async (address, language) => {
          const asked = await hub.post("/identity/email/codes", { body: { address, language } });
          return asked.ok
            ? { ok: true, value: null }
            : { ok: false, problem: problemOfEmail(asked.error) };
        },
        send: async (signed, code) => {
          try {
            const options = { ...this.#options(env), signed, code };
            const sent = await env.core.sendAddress(crypto, options);
            return sent.ok
              ? { ok: true, value: null }
              : { ok: false, problem: problemOfAddress(sent) };
          } catch (error: unknown) {
            return { ok: false, problem: problemOfThrown(error) };
          }
        },
      },
      dismissedStorage: () => whileLive(env.dismissed.of(account)),
      knownPasskeys: () => whileLive(env.knownPasskeys.of(account)),
      knownAddress: () => whileLive(env.knownAddress.of(account)),
      passkeyWish: () => whileLive(env.passkeyWish.of(account)),
      takeoverStorage: () => whileLive(env.takeover.of(account)),
      readTakeover: async () => {
        const answer = await hub.get("/identity/accounts/{account}/recovery", {
          path: { account },
        });
        if (answer.ok) return { ok: true, value: answer.data };
        // Any other answer without one, such as an old hub's, says nothing.
        const { error } = answer;
        if (error.kind === "problem" && error.is("recovery_over")) return { ok: true, value: null };
        return { ok: false, problem: problemOf(error, "signed") };
      },
      stopTakeover: async () => {
        const answer = await hub.delete("/identity/accounts/{account}/recovery", {
          path: { account },
        });
        return answer.ok
          ? { ok: true, value: null }
          : { ok: false, problem: problemOf(answer.error, "signed") };
      },
      readPush: async () => {
        const answer = await hub.get("/notifications/push");
        return answer.ok
          ? { ok: true, value: answer.data }
          : { ok: false, problem: problemOf(answer.error, "signed") };
      },
      registerPush: async (target) => {
        const answer = await hub.put("/notifications/push", { body: target });
        if (answer.ok) return { ok: true, value: true };
        const error = answer.error;
        return error.kind === "problem" &&
          (error.is("push_address_refused") || error.is("push_kind_unavailable"))
          ? { ok: true, value: false }
          : { ok: false, problem: problemOf(error, "signed") };
      },
      removePush: async () => {
        const answer = await hub.delete("/notifications/push");
        return answer.ok
          ? { ok: true, value: null }
          : { ok: false, problem: problemOf(answer.error, "signed") };
      },
      chooseNews: async (news) => {
        const answer = await hub.put("/notifications/push/news", { body: news });
        return answer.ok
          ? { ok: true, value: answer.data }
          : { ok: false, problem: problemOf(answer.error, "signed") };
      },
      chooseMessages: async (on) => {
        const answer = await hub.put("/notifications/push/messages", { body: { on } });
        return answer.ok
          ? { ok: true, value: answer.data.on }
          : { ok: false, problem: problemOf(answer.error, "signed") };
      },
      chooseQuietHours: async (hours) => {
        const answer = await hub.put("/notifications/push/quiet-hours", { body: hours });
        return answer.ok
          ? { ok: true, value: answer.data }
          : { ok: false, problem: problemOf(answer.error, "signed") };
      },
      pushChoice: () => whileLive(env.pushChoice.of(account)),
      keptWords: () => (env.kept === undefined ? null : whileLive(env.kept.of(account))),
      push: env.push ?? NO_PUSH,
      placePost: async (postId, places, organisation) => {
        const answer = await hub.put("/posts/{post_id}/pages", {
          path: { post_id: postId },
          body: placesBody(places),
          ...(organisation !== undefined && { query: { organisation } }),
        });
        if (answer.ok) return { ok: true, value: null };
        const { error } = answer;
        const problem: Problem = lostRole(error)
          ? { kind: "voice", why: "place" }
          : problemOf(error, "place");
        return { ok: false, problem };
      },
      setTopic: async (postId, topic, organisation) => {
        const answer = await hub.put("/posts/{post_id}/topic", {
          path: { post_id: postId },
          body: { topic },
          ...(organisation !== undefined && { query: { organisation } }),
        });
        if (answer.ok) return { ok: true, value: null };
        const { error } = answer;
        const problem: Problem = lostRole(error)
          ? { kind: "voice", why: "topic" }
          : problemOf(error, "signed");
        return { ok: false, problem };
      },
      setArea: async (postId, area, organisation) => {
        const answer = await hub.put("/posts/{post_id}/area", {
          path: { post_id: postId },
          body: { area },
          ...(organisation !== undefined && { query: { organisation } }),
        });
        if (answer.ok) return { ok: true, value: null };
        const { error } = answer;
        const problem: Problem = lostRole(error)
          ? { kind: "voice", why: "area" }
          : problemOf(error, "signed");
        return { ok: false, problem };
      },
      readOwnCollections: async (organisation) => {
        const answer = await hub.get("/posts/collections/mine", {
          ...(organisation !== undefined && { query: { organisation } }),
        });
        if (!answer.ok) return { ok: false, problem: collectionsProblem(answer.error) };
        const { kept_out, collections } = answer.data;
        return { ok: true, value: { keptOut: kept_out, collections } };
      },
      keepAllOut: async (kept_out, organisation) => {
        const answer = await hub.put("/posts/collections/mine", {
          body: { kept_out },
          ...(organisation !== undefined && { query: { organisation } }),
        });
        return answer.ok
          ? { ok: true, value: null }
          : { ok: false, problem: collectionsProblem(answer.error) };
      },
      readKeptOut: async (postId) => {
        const answer = await hub.get("/posts/{post_id}/collections", { path: { post_id: postId } });
        return answer.ok
          ? { ok: true, value: answer.data.kept_out }
          : { ok: false, problem: collectionsProblem(answer.error) };
      },
      keepOut: async (postId, kept_out, organisation) => {
        const answer = await hub.put("/posts/{post_id}/collections", {
          path: { post_id: postId },
          body: { kept_out },
          ...(organisation !== undefined && { query: { organisation } }),
        });
        return answer.ok
          ? { ok: true, value: null }
          : { ok: false, problem: collectionsProblem(answer.error) };
      },
      takeOffPage: async (postId, page) => {
        const answer = await hub.delete("/posts/{post_id}/pages/{page}", {
          path: { post_id: postId, page },
        });
        return answer.ok
          ? { ok: true, value: null }
          : { ok: false, problem: problemOf(answer.error, "take_off") };
      },
      deletePost: async (postId, organisation) =>
        deletedOf(
          await hub.delete("/posts/{post_id}", {
            path: { post_id: postId },
            ...(organisation !== undefined && { query: { organisation } }),
          }),
          "post_not_found",
        ),
      readReaders: async () => readersOf(await hub.get("/identity/readers")),
      setReaders: async (readers) =>
        readersOf(await hub.put("/identity/readers", { body: { readers } })),
      readUsage: async (before, organisation) => {
        const answer = await hub.get("/costs/usage", {
          query: {
            ...(organisation !== undefined && { organisation }),
            ...(before !== null && { before }),
          },
        });
        if (!answer.ok) {
          const { error } = answer;
          return {
            ok: false,
            problem: lostRole(error) ? { kind: "voice", why: "usage" } : problemOf(error, "signed"),
          };
        }
        return { ok: true, value: answer.data };
      },
      hub: {
        address: env.hub.baseUrl,
        keyId: env.core.toHex(crypto.hubAudience(env.hub.hubRootKey)),
      },
      readNode: async (organisation) =>
        nodeAnswer(await hub.get("/media/nodes", askedFor(organisation)), ({ node }) => node),
      connectNode: async (code, organisation) =>
        nodeAnswer(
          await hub.post("/media/nodes", { body: { code }, ...askedFor(organisation) }),
          (node) => node,
          "node",
        ),
      disconnectNode: async (organisation) =>
        nodeAnswer(await hub.delete("/media/nodes", askedFor(organisation)), () => null),
      exportAccount: async (signal, organisation) => {
        const exported = organisation ?? account;
        const session = this.#session;
        const save = env.saveFile;
        // The hub hands out account ids, so only the record says that the
        // session is still this API's.
        if (!live() || session === undefined || session.accountText !== account) {
          return { ok: false, problem: { kind: "unexpected" } };
        }
        // Only a platform that can hand the person a file offers the export.
        if (save === undefined) return { ok: false, problem: { kind: "unexpected" } };
        let request: ExportRequest | undefined;
        let sealed: Uint8Array | undefined;
        let bundle: Uint8Array | undefined;
        try {
          request = crypto.createExportRequest(env.core.fromHex(exported), env.hub.hubRootKey);
          // The request id is the hash of the signature the request carries
          // (section 10.9), so this one request gets a signer that keeps it.
          let signature: string | undefined;
          // Section 10.9 takes the verification time when the answer starts
          // to arrive: the hub dates its header when the export starts.
          let answered = env.core.unixSecondsFromMillis(this.#now());
          const exporting = createApiClient({
            baseUrl: env.hub.baseUrl,
            fetch: async (input, init) => {
              const response = await env.fetch(input, init);
              answered = env.core.unixSecondsFromMillis(this.#now());
              return response;
            },
            signer: (input) => {
              signature = session.signRequest(input, env.core.unixSecondsFromMillis(this.#now()));
              return signature;
            },
            allowCleartextSigning: env.hub.allowCleartextSigning,
          });
          const answer = await exporting.post("/identity/accounts/{account}/export", {
            path: { account },
            body: request.body(),
            ...askedFor(organisation),
            ...(signal !== undefined && { signal }),
          });
          if (!answer.ok) {
            const { error } = answer;
            const lost = { kind: "voice", why: "export" } as const;
            return { ok: false, problem: lostRole(error) ? lost : problemOfExport(error) };
          }
          sealed = answer.data.bytes;
          if (sealed === undefined || signature === undefined) {
            return { ok: false, problem: { kind: "unexpected" } };
          }
          try {
            bundle = request.open(signature, sealed, answered);
          } catch {
            return { ok: false, problem: { kind: "export_failed" } };
          }
          const checked = checkBundle(bundle, {
            account: exported,
            hub: env.core.toHex(crypto.hubAudience(env.hub.hubRootKey)),
          });
          if (checked === null) return { ok: false, problem: { kind: "export_failed" } };
          // The person can have left the screen or the account meanwhile.
          if (!live() || signal?.aborted === true) {
            return { ok: false, problem: { kind: "unexpected" } };
          }
          const name = exportFileName(exported, checked.exportedAt);
          const saved = await save({ name, mediaType: EXPORT_MEDIA_TYPE, bytes: bundle });
          return { ok: true, value: saved === false ? null : { name, ...checked } };
        } catch (error: unknown) {
          return { ok: false, problem: problemOfThrown(error) };
        } finally {
          request?.dispose();
          sealed?.fill(0);
          bundle?.fill(0);
        }
      },
      ...(env.pickPhotos !== undefined &&
        env.encodePhoto !== undefined && {
          photos: {
            ...photoKit(env, env.pickPhotos, env.encodePhoto, this.#hubSaid, (bytes) =>
              crypto.contentIdText(bytes),
            ),
            camera: env.camera?.(account),
          },
        }),
      ...(env.recordings !== undefined && { recordings: env.recordings(crypto, account) }),
      readImage: (image, signal, gate) =>
        readThrough(image, signal, {
          addresses: image.addresses,
          gate: gateOf(gate),
          fetch: platformFetch,
        }),
      relayImage: async (image, provider, signal) => {
        const relay = relayOf(image.shownBy, image.original);
        const read = await readThrough({ ...image, locations: [provider] }, signal, relay);
        if (relay.isOff()) return null;
        return read.kind === "failed" && read.failure === "unreachable"
          ? { kind: "failed", failure: relay.refused() ?? "not_relayed" }
          : read;
      },
      readPreview: async ({ original, shownBy }, signal) => {
        if (!live() || env.decodeImage === undefined) return null;
        const request = { path: { post_or_story_id: shownBy.id, object_id: original }, signal };
        const open = await hub.get("/media/previews/{post_or_story_id}/{object_id}", request);
        if (open.ok) return drawn(open.data, "image/webp");
        const { error } = open;
        if (!shownBy.inProject || error.kind !== "problem" || !error.is("not_found")) return null;
        // As with the relay: this request alone says who asks.
        const forMembers = await hub.get(
          "/media/previews-for-members/{post_or_story_id}/{object_id}",
          request,
        );
        return forMembers.ok ? drawn(forMembers.data, "image/webp") : null;
      },
      readPicture: async ({ page, id, member }, signal) => {
        if (!live() || env.decodeImage === undefined) return null;
        const input = { path: { page, content_id: id }, signal };
        const answer = await (member === true
          ? hub.get("/media/member-pictures/{page}/{content_id}", input)
          : hub.get("/media/pictures/{page}/{content_id}", input));
        return answer.ok ? drawn(answer.data, PUBLISH_TYPE) : null;
      },
      setPicture: async (page, copy) => {
        const body = new Uint8Array(await copy.blob.arrayBuffer());
        const answer = await hub.put("/media/pictures/{page}", { path: { page }, body });
        return answer.ok
          ? { ok: true, value: answer.data.picture }
          : { ok: false, problem: problemOf(answer.error, "picture") };
      },
      removePicture: async (page) => {
        const answer = await hub.delete("/media/pictures/{page}", { path: { page } });
        return answer.ok
          ? { ok: true, value: null }
          : { ok: false, problem: problemOf(answer.error, "picture") };
      },
    };
    return api;
  }

  /**
   * Reads the draft `draft` that `author` submitted, with the viewer state of
   * other accounts, as the terms are read, and verifies what plays its videos
   * and sounds. `null` if the draft does not verify.
   */
  async #openDraft(
    {
      env,
      crypto,
      hub,
      draft: { account, request, draft, author, organisation },
      live,
      stored,
      learnKeys,
    }: DraftReading,
    signal?: AbortSignal,
  ) {
    const unexpected = { ok: false, problem: { kind: "unexpected" } } as const;
    const { core } = env;
    if (!live()) return unexpected;
    const viewer =
      this.#othersPins ?? (await this.#newOthersPins(env, crypto, hub, account, live, stored));
    if (viewer === null) return unexpected;
    const answer = await hub.get("/collaborations/requests/{id}/drafts/{draft}", {
      path: { id: request, draft },
      query: organisation === null ? {} : { organisation },
      ...(signal !== undefined && { signal }),
    });
    if (!answer.ok)
      return { ok: false, problem: problemOf(answer.error, "collaboration") } as const;
    const { post, story, mention, manifest, manifest_received_at: at } = answer.data;
    const { directory, submitted_at, delisted, derivations } = answer.data;
    const unverified = { ok: true, value: null } as const;
    const envelope = post ?? story;
    if (envelope == null) return unverified;
    addCertificates(core, viewer, { directory });
    if (author !== account) await core.pinAccounts(hub, viewer, [author], undefined);
    if (!live() || this.#othersPins !== viewer) return unexpected;
    const refused: Refused = new Map();
    const check = (failed: (author: string, error: unknown) => void) => {
      try {
        const signed = core.fromBase64(envelope);
        const requested = core.fromHex(draft);
        const media =
          manifest != null && at != null
            ? { envelope: core.fromBase64(manifest), receivedAt: core.unixSeconds(at) }
            : null;
        const given = {
          ...(media !== null && { manifest: media }),
          standings: directory.key_standings.map((one) => core.fromBase64(one)),
          account: core.fromHex(author),
          receivedAt: core.unixSeconds(submitted_at),
        };
        const input =
          post != null
            ? { ...given, post: signed, requestedPost: requested }
            : {
                ...{ ...given, story: signed, requestedStory: requested },
                ...(mention != null && { mention: core.fromBase64(mention) }),
              };
        const shows =
          "post" in input
            ? viewer.verifyDraft(input, "shown")
            : viewer.verifyStoryDraft(input, "shown");
        return { input, media, shows };
      } catch (error: unknown) {
        refused.set(author, viewer.rootKeyPin(core.fromHex(author)));
        failed(author, error);
        return null;
      }
    };
    let verified = await core.checkWithPins(hub, viewer, undefined, check);
    if (verified === null && (await learnKeys(viewer, refused))) verified = check(() => {});
    if (!live() || this.#othersPins !== viewer) return unexpected;
    if (verified === null) return unverified;
    const { input, media, shows } = verified;
    /** What plays the original of `block`, or why nothing does. */
    const playsOf = ({ recordingOriginal: original, imageOriginal: picture }: PostBlock) => {
      const derived = derivations.find(({ source }) => source === original);
      const isGone = [original, picture].some((one) => one !== null && delisted.includes(one));
      if (isGone || (derived?.delisted.length ?? 0) > 0) return "removed";
      if (original === null || derived === undefined || media === null) return "unreachable";
      try {
        const signed = core.fromBase64(derived.derivation);
        const objects = viewer.verifyDraftDerivation(
          { ...input, manifest: media },
          original,
          signed,
        );
        return { ...derived, objects };
      } catch {
        return "altered";
      }
    };
    const id = media && crypto.contentIdText(media.envelope);
    // Where the lease of the manifest is, and so each file of the draft.
    const provider = derivations[0]?.locations[0]?.provider_id;
    return {
      ok: true,
      value: { viewer, shows, envelope, delisted, manifest: id, playsOf, provider },
    } as const;
  }

  /**
   * What the draft shows. What no relay and no provider may show stands as
   * `unsupported`.
   */
  async #readDraft(reading: DraftReading): Promise<Outcome<DraftRead>> {
    const { env, mediaOf } = reading;
    const { core } = env;
    const { draft } = reading.draft;
    try {
      const opened = await this.#openDraft(reading);
      if (!opened.ok) return opened;
      if (opened.value === null) return { ok: true, value: { id: draft, kind: "unverified" } };
      const { viewer, shows, envelope, delisted, manifest, playsOf } = opened.value;
      const { addresses } = mediaOf(viewer);
      /** Reads the draft again for a person who presses play, as a post is read again. */
      const open: PostMedia["open"] = async (_, original, signal, way) => {
        const failed = (failure: RecordingFailure) => ({ kind: "failed", failure }) as const;
        const again = await this.#openDraft(reading, signal);
        if (!again.ok)
          return failed(again.problem.kind === "collaboration" ? "removed" : "unreachable");
        const now = again.value;
        const block =
          now && recordingsOf(now.shows).find((one) => one.recordingOriginal === original);
        if (!now || !block) return failed("altered");
        const plays = now.playsOf(block);
        if (typeof plays === "string") return failed(plays);
        return mediaOf(now.viewer).start({ id: draft, inProject: true }, plays, signal, way);
      };
      const plays = new Map(
        recordingsOf(shows).map((block) => [block.recordingOriginal, playsOf(block)]),
      );
      const playable = [...plays.values()].every((one) => typeof one !== "string");
      const signed = "storyIdText" in shows ? [shows.content] : shows.blocks;
      const blocks = signed.flatMap((block) => (block.kind === "text" ? [] : [block]));
      const { organisation } = reading.draft;
      const key = this.#session?.deviceKeyId;
      const provider = opened.value.provider ?? blocks.flatMap((block) => block.imageLocations)[0];
      const signer = organisation ?? (key && core.toHex(key));
      const held = provider && signer ? { provider, signer, blocks } : null;
      if ("storyIdText" in shows) {
        const { content, words, accountText: account } = shows;
        const kept = { addresses, shownBy: { id: draft, inProject: true } };
        let shown: StoryContent | null = null;
        if (content.kind === "video") {
          if (plays.get(content.recordingOriginal) !== "removed") {
            const picture = core.pictureOf(content);
            const recording = recordingOf(content, picture, () => [], delisted, kept, {
              account,
              read: (signal, way) => open(draft, content.recordingOriginal ?? "", signal, way),
            });
            shown = videoStory(words, content, manifest, recording);
          }
        } else if (content.kind === "text" || !delisted.includes(content.imageOriginal)) {
          shown = stillStory(shows, content, null, kept);
        }
        return {
          ok: true,
          value: { id: draft, kind: "story", content: shown, shows, playable, held },
        };
      }
      const parts = partsOf(core, shows, { display_hints: [], delisted }, () => [], {
        ...{ ...mediaOf(viewer), open },
        inProject: true,
      }).map((part): PostPart => {
        const hidden =
          (part.kind === "recording" && plays.get(part.recording.original) === "removed") ||
          (part.kind === "image" && delisted.includes(part.image.original));
        return hidden ? { kind: "unsupported" } : part;
      });
      return {
        ok: true,
        value: {
          id: shows.postIdText,
          kind: "text",
          author: shows.accountText,
          cameBackAt: shows.cameBackAt,
          parts,
          language: shows.language,
          paidPartnership: shows.paidPartnership,
          publishedAt: shows.publishedAt,
          envelope,
          playable,
          held,
        },
      };
    } catch {
      return { ok: false, problem: { kind: "unexpected" } };
    }
  }

  /** Reads the terms of a request with the viewer state of other accounts, as comments are read. */
  async #readTerms(
    env: Available,
    crypto: WhitespaceCrypto,
    hub: ApiClient,
    {
      account,
      request,
      organisation,
    }: { account: string; request: string; organisation: string | null },
    live: () => boolean,
    stored: () => Promise<boolean>,
  ): Promise<Outcome<TermsRead>> {
    const unexpected = { ok: false, problem: { kind: "unexpected" } } as const;
    if (!live()) return unexpected;
    try {
      const viewer =
        this.#othersPins ?? (await this.#newOthersPins(env, crypto, hub, account, live, stored));
      if (viewer === null) return unexpected;
      const reading = { client: hub, crypto, viewer, account, request };
      const answer = await env.core.readTermsOf({
        ...reading,
        ...(organisation !== null && { organisation }),
      });
      if (!answer.ok) return { ok: false, problem: problemOf(answer.error, "collaboration") };
      if (!live() || this.#othersPins !== viewer) return unexpected;
      return { ok: true, value: answer.read };
    } catch {
      return unexpected;
    }
  }

  /**
   * Reads a page of a post's comments with the viewer state of other
   * accounts, so a writer whose key the feed pinned verifies against that
   * pin, and no statement from the hub replaces it.
   */
  async #readComments(
    env: Available,
    crypto: WhitespaceCrypto,
    hub: ApiClient,
    { account, postId, cursor, signal, hidden, organisation, asMember = false }: CommentsRead,
    live: () => boolean,
    stored: () => Promise<boolean>,
  ): Promise<Outcome<CommentsPage | null>> {
    const unexpected = { ok: false, problem: { kind: "unexpected" } } as const;
    if (!live()) return unexpected;
    try {
      const viewer =
        this.#othersPins ?? (await this.#newOthersPins(env, crypto, hub, account, live, stored));
      if (viewer === null) return unexpected;
      const options = {
        client: hub,
        viewer,
        postId,
        signal,
        cameBack: "shown",
        ...(cursor !== null && { cursor }),
        ...(organisation !== undefined && { organisation }),
      } as const;
      const gone = (error: ApiError) =>
        error.kind === "problem" && error.status === 404 && error.is("post_not_found");
      const read = hidden ? env.core.readHiddenComments : env.core.readPostComments;
      let page = await read({ ...options, asMember });
      // Signed only then, for the reason `readPost` gives.
      if (!page.ok && !hidden && !asMember && account !== "" && gone(page.error)) {
        page = await env.core.readPostComments({ ...options, asMember: true });
      }
      if (!page.ok) {
        const { error } = page;
        if (gone(error)) return { ok: true, value: null };
        return { ok: false, problem: hidden ? commentsProblem(error) : problemOf(error) };
      }
      if (!live() || this.#othersPins !== viewer) return unexpected;
      const shown = ({ comment, membersOnly }: (typeof page.comments)[number]): PostComment[] =>
        // A published comment carries the hub's record; without its time
        // it counts as one that did not verify.
        comment.receivedAt === null
          ? []
          : [
              {
                id: comment.commentIdText,
                writer: comment.accountText,
                cameBackAt: comment.cameBackAt,
                text: comment.text,
                language: comment.language,
                receivedAt: comment.receivedAt,
                ...(membersOnly && { membersOnly }),
              },
            ];
      const comments = page.comments.flatMap(shown);
      const [pinned] = page.pinned === undefined ? [] : shown(page.pinned);
      return {
        ok: true,
        value: {
          comments,
          failed: page.failed > 0 || comments.length < page.comments.length,
          nextCursor: page.nextCursor,
          ...(pinned !== undefined && { pinned }),
          ...(page.commentsFrom !== undefined && { commentsFrom: page.commentsFrom }),
        },
      };
    } catch {
      return unexpected;
    }
  }

  /**
   * Reads an account's live stories with the viewer state of other
   * accounts, as `#readComments`, so the own account's stories verify only
   * against the device's root key.
   */
  async #readStories(
    env: Available,
    crypto: WhitespaceCrypto,
    hub: ApiClient,
    {
      account,
      story,
      member,
      signal,
    }: {
      account: string;
      /** Whose stories: an account, or with `member` a project. */
      story: string;
      member?: boolean;
      signal: AbortSignal;
    },
    live: () => boolean,
    stored: () => Promise<boolean>,
    lookupOf: (viewer: ViewerState) => ProviderAddresses,
    gateOf: (gate: ImageGate) => ProviderGate,
    relayOf: RelayOf,
    payersOf: PayersOf,
    learnKeys: LearnKeys,
  ): Promise<Outcome<AccountStories>> {
    const unexpected = { ok: false, problem: { kind: "unexpected" } } as const;
    if (!live() || !isAccountId(story)) return unexpected;
    try {
      const viewer =
        this.#othersPins ?? (await this.#newOthersPins(env, crypto, hub, account, live, stored));
      if (viewer === null) return unexpected;
      const refused: Refused = new Map();
      const reading = {
        client: hub,
        viewer,
        signal,
        cameBack: "shown",
        refused: (author: string, pinned: Uint8Array | null) => void refused.set(author, pinned),
      } as const;
      const read = () =>
        member === undefined
          ? env.core.readAccountStories({ ...reading, account: story })
          : env.core.readProjectStories({ ...reading, project: story, member });
      let list = await read();
      if (list.ok && (await learnKeys(viewer, refused))) list = await read();
      if (!list.ok) return { ok: false, problem: problemOf(list.error) };
      const payers = await payersOf(list.stories.map(({ paidBy }) => paidBy));
      if (!live() || this.#othersPins !== viewer) return unexpected;
      const addresses = lookupOf(viewer);
      const stories = list.stories
        .map((shown): Story => {
          const { content, words } = shown.story;
          // The list of an account names none that a project shows.
          // Only a member's reads are signed as one: the hub serves the
          // others to everybody, and need not learn who asks.
          const inProject = member === true;
          const kept = { addresses, shownBy: { id: shown.story.storyIdText, inProject } };
          const { displayHints: hints, playback } = shown;
          const paidBy = payers.get(shown.paidBy ?? "");
          let storyContent: StoryContent;
          if (content.kind === "video") {
            if (playback === null) throw new Error("a video without what to play");
            // Its read brought what plays, so nothing asks for the story again.
            const picture = env.core.pictureOf(content);
            const recording = recordingOf(
              content,
              picture && { ...picture, hub: hints },
              () => [],
              [],
              kept,
              {
                account: shown.story.accountText,
                read: (stop, way) => {
                  const relay = (id: string) => relayOf(kept.shownBy, id);
                  const ways = { way: { ...way, gate: gateOf(way.gate) }, relay };
                  return readRecording(env.core, { crypto, addresses, playback, ...ways }, stop);
                },
              },
            );
            const manifest = shown.manifest && crypto.contentIdText(shown.manifest);
            storyContent = videoStory(words, content, manifest, recording);
          } else {
            storyContent = stillStory(shown.story, content, hints, kept);
          }
          return {
            id: shown.story.storyIdText,
            account: shown.story.accountText,
            cameBackAt: shown.story.cameBackAt,
            content: storyContent,
            language: shown.story.language,
            paidPartnership: shown.story.paidPartnership,
            ...(shown.markedAsAd && { markedAsAd: true }),
            ...(shown.takenOff && { takenOff: true }),
            ...(shown.story.paidPartnership && paidBy && { paidBy }),
            mentioned: shown.story.mentioned,
            publishedAt: shown.story.publishedAt,
            expiresAt: shown.story.expiresAt,
          };
        })
        // The hub lists them newest first; a person reads them as they came.
        .reverse();
      return {
        ok: true,
        value: { stories, failed: list.failed > 0, unsupported: list.unsupported },
      };
    } catch {
      return unexpected;
    }
  }

  /** The keys of organisations on this device, or `null` once the session is over. */
  async #organisationKeys(
    env: Available,
    crypto: WhitespaceCrypto,
    hub: ApiClient,
    account: string,
    live: () => boolean,
    stored: () => Promise<boolean>,
  ): Promise<OrganisationKeys | null> {
    const session = this.#session;
    if (!live() || session === undefined || !(await stored())) return null;
    const store = this.#whileSignedIn(env.store, async () => live() && (await stored()));
    const viewer = async () =>
      this.#pinning(env, crypto, account, await env.core.loadRootPublicKey(crypto, env.store));
    const clock = this.#clock(env);
    const clientOf = (by: Session) => (by === session ? hub : this.#signing(env, by));
    const { hubRootKey } = env.hub;
    const options = { crypto, store, clientOf, session, hubRootKey, viewer, clock };
    return new env.core.OrganisationKeys(options);
  }

  /** A viewer state in memory that has pinned the own `rootKey`, if there is one. */
  #pinning(
    env: Available,
    crypto: WhitespaceCrypto,
    account: string,
    rootKey: Uint8Array | null,
  ): ViewerState {
    const made = crypto.createViewerState(env.hub.hubRootKey, this.#clock(env));
    try {
      if (rootKey !== null) made.pinOwnRootKey(env.core.fromHex(account), rootKey);
    } catch (error: unknown) {
      made.dispose();
      throw error;
    }
    return made;
  }

  /**
   * The viewer state of other accounts, made on the first read of posts,
   * comments or stories. It pins the own root key first hand, from this device's store,
   * before any read uses it, so a post or comment that claims the own
   * account never takes its key from the hub, whatever was read first. So it
   * does with the root keys that this device kept of the organisations which
   * the person follows or belongs to.
   * `null` once the session ended, or the store holds no record or another
   * account's, whose root key is not this account's. A visitor's state holds no
   * own key.
   */
  async #newOthersPins(
    env: Available,
    crypto: WhitespaceCrypto,
    hub: ApiClient,
    account: string,
    live: () => boolean,
    stored: () => Promise<boolean>,
  ): Promise<ViewerState | null> {
    const rootKey = await env.core.loadRootPublicKey(crypto, env.store);
    const keys = VOICES_OFFERED
      ? await this.#organisationKeys(env, crypto, hub, account, live, stored)
      : null;
    const kept = (await keys?.rootKeys()) ?? [];
    // Asked after the keys were read: another tab can replace the record at any time.
    if (!(await stored()) || !live()) return null;
    // Only a visitor, whose account id is empty, has no root key of their own to pin.
    if (rootKey === null && account !== "") return null;
    const made = this.#pinning(env, crypto, account, rootKey);
    for (const [id, key] of kept) {
      try {
        made.pinOwnRootKey(env.core.fromHex(id), key);
      } catch {
        // One that is no root key must not stop what everybody else wrote.
      }
    }
    // Two first reads at once keep the state of the one that ended first.
    this.#othersPins ??= made;
    if (this.#othersPins !== made) made.dispose();
    return this.#othersPins;
  }

  /**
   * Verifies a page of posts with a viewer state that lives in memory only.
   * It pins each author's root key from the hub's root key statement on
   * first use, and keeps the pin until the page closes. The stored viewer
   * state pins only this account's own key: storing a pin for every author
   * the person saw would keep a list of the accounts they looked at on the
   * device (principle 3 of the plan). Of the organisations that the person
   * follows or belongs to, `OrganisationKeys` keeps the root key. Once a post
   * of an organisation shows that it has another now, `learnKeys` looks which.
   *
   * The own account's root key never comes from the hub: the state pins it
   * first hand when it is made, so a post that claims the own account
   * verifies only against the device's key, and the own list goes through
   * `readPosts`.
   *
   * `list` is the account whose list the page is, or `null` for the feed,
   * whose posts name their own authors. A page that does not have the
   * shape of a post page, or that arrives after the session ended, is a
   * problem, never a thrown error.
   */
  async #verifyOthers(
    env: Available,
    crypto: WhitespaceCrypto,
    hub: ApiClient,
    page: PostsToVerify,
    { own, list }: { own: string; list: string | null },
    live: () => boolean,
    stored: () => Promise<boolean>,
    mediaOf: (viewer: ViewerState) => PostMedia,
    learnKeys: LearnKeys,
  ): Promise<Outcome<PostsPage>> {
    const unexpected = { ok: false, problem: { kind: "unexpected" } } as const;
    if (!live()) return unexpected;
    try {
      const viewer =
        this.#othersPins ?? (await this.#newOthersPins(env, crypto, hub, own, live, stored));
      if (viewer === null) return unexpected;
      addCertificates(env.core, viewer, page);
      const authors = new Set<string>();
      // An empty list verifies nothing, so it asks for no key.
      if (list !== null) {
        if (page.posts.length > 0) authors.add(list);
      } else {
        for (const view of page.posts) {
          const claimed = claimedAuthorOf(env.core, view.post);
          if (claimed !== null) authors.add(claimed);
        }
      }
      authors.delete(own);
      await env.core.pinAccounts(hub, viewer, authors, undefined);
      if (!live() || this.#othersPins !== viewer) return unexpected;
      const refused: Refused = new Map();
      const check = (failed: (author: string, error: unknown) => void) => {
        refused.clear();
        return verifyPage(env.core, viewer, mediaOf(viewer), list, page, (author, error) => {
          refused.set(author, viewer.rootKeyPin(env.core.fromHex(author)));
          failed(author, error);
        });
      };
      let posts = await env.core.checkWithPins(hub, viewer, undefined, check);
      if (await learnKeys(viewer, refused)) posts = check(() => {});
      if (!live() || this.#othersPins !== viewer) return unexpected;
      return { ok: true, value: { posts, nextCursor: page.next_cursor ?? null } };
    } catch {
      return unexpected;
    }
  }

  /**
   * The viewer state that verifies the account's posts. It pins the
   * account's own root key, which this device holds first hand, so no
   * statement from the hub decides which key signs for the account.
   */
  async #viewerFor(
    env: Available,
    crypto: WhitespaceCrypto,
    account: string,
  ): Promise<ViewerState> {
    if (this.#viewer !== undefined) return this.#viewer;
    let viewer: ViewerState | null = null;
    try {
      viewer = await env.core.loadViewerState(
        crypto,
        env.store,
        env.hub.hubRootKey,
        this.#clock(env),
      );
    } catch {
      // A stored state that does not load is replaced by a new one.
      viewer = null;
    }
    viewer ??= crypto.createViewerState(env.hub.hubRootKey, this.#clock(env));
    const accountBytes = env.core.fromHex(account);
    if (viewer.pinnedRootKey(accountBytes) === null) {
      const rootKey = await env.core.loadRootPublicKey(crypto, env.store);
      if (rootKey !== null) viewer.pinOwnRootKey(accountBytes, rootKey);
    }
    this.#viewer = viewer;
    return viewer;
  }

  #releaseKeys(): void {
    this.#session?.dispose();
    this.#session = undefined;
    this.#viewer?.dispose();
    this.#viewer = undefined;
    this.#othersPins?.dispose();
    this.#othersPins = undefined;
  }

  /** Another tab wrote the record. */
  #heard = (ended?: Ended): void => {
    // A message without a reason takes none back: any write sends one.
    if (ended !== undefined) this.#told = ended;
    if (this.#running) {
      this.#stale = true;
      return;
    }
    const refreshing = this.#exclusive(() => this.#refresh(), { announce: false });
    this.#refreshing = refreshing;
    void refreshing.finally(() => {
      if (this.#refreshing === refreshing) this.#refreshing = undefined;
    });
  };

  /**
   * Runs an action if the state is `from` and no other action runs.
   *
   * A tap that lands while this tab reads the record after another tab's
   * message waits for that read, instead of being dropped while its button
   * looks enabled. It goes on only if the read left the state the person
   * saw: if the record changed, so did what the button means, and the
   * screen now shows that.
   */
  async #action(
    from: SessionState["status"],
    run: (env: Available, crypto: WhitespaceCrypto) => Promise<void>,
  ): Promise<void> {
    const seen = this.#state;
    while (this.#refreshing !== undefined) {
      await this.#refreshing;
      if (this.#state !== seen) return;
    }
    const env = this.#ready;
    const crypto = this.#crypto;
    if (env === undefined || crypto === undefined || this.#state.status !== from) return;
    await this.#exclusive(() => run(env, crypto), { announce: true });
  }

  /**
   * Runs `run` unless something else runs. An action announces that it ran
   * to the other tabs; reading the record after another tab's message does
   * not, so two tabs never answer each other in a loop. A message that came
   * while `run` ran is handled after it.
   */
  async #exclusive(run: () => Promise<void>, { announce }: { announce: boolean }): Promise<void> {
    if (this.#running) return;
    this.#running = true;
    if (announce) this.#told = undefined;
    try {
      await run();
      while (this.#stale) {
        this.#stale = false;
        await this.#refresh();
      }
    } finally {
      this.#running = false;
      const state = this.#state;
      if (announce) this.#ready?.channel?.post(state.status === "none" ? state.ended : undefined);
    }
  }
}

/**
 * How long the app waits for the client core, or the messenger, to arrive and
 * compile, in milliseconds. Then it says that the app is still loading and
 * lifts the cover, or that the messages did not load; the load goes on.
 */
export const CORE_LOAD_LIMIT_MS = 15_000;

type LoadedCore = Pick<Available, "versionTypes"> & {
  readonly module: CryptoCore;
  readonly crypto: WhitespaceCrypto;
};

/** A load of the client core, and how often the wait for it ran out of time. */
type CoreLoad = { readonly promise: Promise<LoadedCore>; timeouts: number };

class TimedOut extends Error {
  override name = "TimedOut";
}

/**
 * Runs `act` with what the person used for it, and wipes the secret of a
 * passkey after that, also if the act ends before anything reads it.
 */
async function spending<T>(
  used: string | { readonly secret: Uint8Array } | null | undefined,
  act: () => Promise<T>,
): Promise<T> {
  try {
    return await act();
  } finally {
    if (typeof used === "object") used?.secret.fill(0);
  }
}

/** Key files, where `env` can save and choose a file. */
function keyFileOf(env: Available, crypto: WhitespaceCrypto): KeyFileApi | undefined {
  const { saveFile, pickSmallFile } = env;
  if (saveFile === undefined || pickSmallFile === undefined) return undefined;
  const unexpected = { ok: false, problem: { kind: "unexpected" } } as const;
  return {
    save: async (notice) => {
      const { opener, name, bytes } = env.core.newKeyFile(crypto, notice);
      try {
        const saved = await saveFile({ name, mediaType: "text/plain", bytes });
        return { ok: true, value: saved === false ? null : { opener, name } };
      } catch {
        return unexpected;
      } finally {
        bytes.fill(0);
      }
    },
    open: async () => {
      try {
        const bytes = await pickSmallFile(env.core.KEY_FILE_MAX_BYTES);
        if (bytes === null) return { ok: false, problem: { kind: "key_file", why: "dismissed" } };
        try {
          const opened = env.core.openKeyFile(crypto, bytes);
          return opened === null
            ? { ok: false, problem: { kind: "key_file", why: "no_key" } }
            : { ok: true, value: opened };
        } finally {
          bytes.fill(0);
        }
      } catch {
        return unexpected;
      }
    },
  };
}

/** Runs `run`, and fails with `TimedOut` if it takes longer than `limit` milliseconds. */
async function withinTime<T>(limit: number, run: () => Promise<T>): Promise<T> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const timeout = new Promise<never>((_, reject) => {
    timer = setTimeout(() => reject(new TimedOut()), limit);
  });
  try {
    return await Promise.race([run(), timeout]);
  } finally {
    clearTimeout(timer);
  }
}

/** Deletes the stored viewer state, which belongs to the account that was removed. */
async function forgetViewerState(env: Available): Promise<void> {
  await env.core.deleteViewerState(env.store).catch(() => {});
}

/**
 * The record in `bytes`, read with the client core's own parser, or `null`
 * if they do not read. The caller keeps `bytes`, so it can then replace
 * exactly what it checked.
 */
async function recordIn(core: CryptoCore, bytes: Uint8Array): Promise<AccountRecord | null> {
  const copy = new Uint8Array(bytes);
  const refuse = () => Promise.reject(new Error("read only"));
  const once: SecretStore = {
    get: async () => copy,
    set: refuse,
    delete: refuse,
    replace: refuse,
  };
  try {
    return await core.readAccountRecord(once);
  } catch {
    return null;
  } finally {
    copy.fill(0);
  }
}

/**
 * A lost race with another tab or call is no problem to report: the record
 * on disk shows what happened. Anything else is.
 */
function raceOrProblem(error: unknown): Problem | null {
  if (isNamed(error, "StoreOccupiedError") || isNamed(error, "AccountRecordChangedError")) {
    return null;
  }
  return problemOfThrown(error);
}

/** Whether `input` enrols this device, by a creation or by a sign-in, whatever the hub's base path. */
function isEnrolment(input: string): boolean {
  try {
    const { pathname } = new URL(input, "http://localhost");
    return /\/identity\/accounts(\/[0-9a-f]{32}\/certificates)?$/.test(pathname);
  } catch {
    return false;
  }
}

/** The blocks of the account that signs for `hub`, or of `organisation`. */
function blocksApi(hub: ApiClient, organisation?: string): BlocksApi {
  const acting = organisation === undefined ? {} : { organisation };
  const refused = (error: ApiError) => {
    const problem: Problem = lostRole(error)
      ? { kind: "voice", why: "blocks" }
      : problemOf(error, "signed");
    return { ok: false, problem } as const;
  };
  return {
    readBlock: async (account) => {
      if (!isAccountId(account)) return { ok: false, problem: { kind: "unexpected" } };
      const options = { path: { account }, query: acting };
      const answer = await hub.get("/social/blocks/{account}", options);
      if (!answer.ok) return refused(answer.error);
      const blocked: unknown = answer.data.blocked;
      return typeof blocked === "boolean"
        ? { ok: true, value: blocked }
        : { ok: false, problem: { kind: "unexpected" } };
    },
    setBlock: async (account, on) => {
      if (!isAccountId(account)) return { ok: false, problem: { kind: "unexpected" } };
      const options = { path: { account }, query: acting };
      const answer = on
        ? await hub.put("/social/blocks/{account}", options)
        : await hub.delete("/social/blocks/{account}", options);
      return answer.ok ? { ok: true, value: null } : refused(answer.error);
    },
    readBlocks: async (cursor, limit = 50) => {
      const query = { ...acting, ...(cursor !== null && { cursor }), limit };
      const answer = await hub.get("/social/blocks", { query });
      return answer.ok ? checkedAccounts(answer.data) : refused(answer.error);
    },
  };
}

/** The query with which a request is about `organisation` instead of the account. */
const askedFor = (organisation: string | undefined) =>
  organisation === undefined ? {} : { query: { organisation } };

/** Whether the account may not act for the organisation that the request named, or no longer. */
const lostRole = (error: ApiError) =>
  error.kind === "problem" && error.is("organisation_not_found");

/** Why the hub took no word of an author about the collections in Explore. */
const collectionsProblem = (error: ApiError): Problem =>
  lostRole(error) ? { kind: "voice", why: "collections" } : problemOf(error, "signed");

/** The account reads or contests the decisions about an organisation no more. */
const DECISIONS_LOST = { kind: "voice", why: "decisions" } as const;

/** The account neither reports for an organisation nor reads its reports any more. */
const REPORTS_LOST = { kind: "voice", why: "reports" } as const;

/** What a change under an own post came to: `"gone"` if the hub holds nothing it can change. */
function onOwnPost(
  answer: { readonly ok: true } | { readonly ok: false; readonly error: ApiError },
  gone: "comment_not_found" | "post_not_found",
): Outcome<"done" | "gone"> {
  if (answer.ok) return { ok: true, value: "done" };
  const { error } = answer;
  if (error.kind === "problem" && error.is(gone)) return { ok: true, value: "gone" };
  return { ok: false, problem: commentsProblem(error) };
}

/** Why the hub refused what only the author of a post does with its comments. */
const commentsProblem = (error: ApiError): Problem =>
  lostRole(error) ? { kind: "voice", why: "comments" } : problemOf(error, "signed");

/** What a deletion did. `gone` says that nothing has the id any more, which is what the person asked for. */
function deletedOf(
  answer: { readonly ok: true } | { readonly ok: false; readonly error: ApiError },
  gone: "post_not_found" | "story_not_found",
): Outcome<null> {
  if (answer.ok) return { ok: true, value: null };
  const { error } = answer;
  if (error.kind === "problem" && error.is(gone)) return { ok: true, value: null };
  return {
    ok: false,
    problem: lostRole(error) ? { kind: "voice", why: "delete" } : problemOf(error, "signed"),
  };
}

function readersOf(
  answer:
    | { readonly ok: true; readonly data: components["schemas"]["ReadersSetting"] }
    | { readonly ok: false; readonly error: ApiError },
): Outcome<Readers> {
  return answer.ok
    ? { ok: true, value: answer.data.readers }
    : { ok: false, problem: problemOf(answer.error, "signed") };
}

function nodeAnswer<T, V>(
  answer:
    | { readonly ok: true; readonly data: T }
    | { readonly ok: false; readonly error: ApiError },
  read: (data: T) => V,
  context?: "node",
): Outcome<V> {
  if (answer.ok) return { ok: true, value: read(answer.data) };
  const { error } = answer;
  if (lostRole(error)) return { ok: false, problem: { kind: "voice", why: "node" } };
  return error.kind === "problem" && error.is("device_too_new")
    ? { ok: false, problem: { kind: "node", code: "device_too_new" } }
    : { ok: false, problem: problemOf(error, context) };
}

/** Whether the person has to write the phrase down here, and no other is about to replace it. */
function isPhraseDue(record: AccountRecord): boolean {
  return record.rootKey === "held" && !record.replacing;
}

/**
 * The root key that this device still holds itself, for one act, or `null`
 * without one. Where the phone has a lock, its owner confirms first, and
 * nothing is read before: `NotConfirmedError` says that nobody did. A phone
 * without a lock cannot ask, and the page of the act says so (`LockNote`).
 * What seals the key for a passkey that was just made does not come this way,
 * because the sheet of that passkey asked.
 */
async function heldRootKey(env: Available, crypto: WhitespaceCrypto): Promise<RootKey | null> {
  const record = await env.core.readAccountRecord(env.store);
  if (record?.rootKey !== "held") return null;
  if ((await env.screenLock?.ask()) === "no") throw new NotConfirmedError();
  return env.core.loadRootKey(crypto, env.store);
}

/** The phrase of `rootKey`, which it wipes. */
function phraseOf(rootKey: RootKey): string {
  try {
    return rootKey.phrase();
  } finally {
    rootKey.dispose();
  }
}

function isWrongHub(error: unknown): boolean {
  return (
    error instanceof Error &&
    error.name === "CryptoError" &&
    "code" in error &&
    error.code === "wrong_hub"
  );
}

type PostPage = components["schemas"]["PostPage"];
/** How the media of a verified post are fetched. */
type PostMedia = {
  /** The media type codes of the smaller versions of photos that this device draws. */
  readonly versionTypes: readonly number[];
  /** The directory lookup of the viewer state that verified the post. */
  readonly addresses: ProviderAddresses;
  /** Reads what to play for the original `original` of the post `postId`. */
  readonly open: (
    postId: string,
    original: string,
    signal: AbortSignal,
    way: RecordingWay,
  ) => Promise<RecordingRead>;
  /** Reads what to play of a derivation with the `objects` that verified. */
  readonly start: (
    /** `null` for a draft that members share: the relay gives out what a post or a story shows. */
    shownBy: ShownBy | null,
    derived: Pick<Derivation, "locations" | "peaks"> & {
      readonly objects: ReturnType<ViewerState["verifyDerivation"]>;
    },
    signal: AbortSignal,
    way: RecordingWay,
  ) => Promise<RecordingRead>;
};

/** What it takes to read a draft of a part. */
type DraftReading = {
  readonly env: Available;
  readonly crypto: WhitespaceCrypto;
  readonly hub: ApiClient;
  readonly draft: DraftToRead & {
    readonly account: string;
    readonly organisation: string | null;
  };
  readonly live: () => boolean;
  readonly stored: () => Promise<boolean>;
  readonly mediaOf: (viewer: ViewerState) => PostMedia;
  readonly learnKeys: LearnKeys;
};

/** What the hub derived from a video or a sound, as it serves it. */
type Derivation = components["schemas"]["DerivationView"];

/** What shows a photo, a video or a sound, by whose rules the hub's relay gives it out. */
type ShownBy = NonNullable<PostImage["shownBy"]>;

/** Why the hub's relay gives this reader nothing: it has no such file for them, or wants them signed in. */
type RelayRefusal = Extract<ImageFailure, "missing" | "signed_in_only">;

/** How a download gets an object from the hub's relay, and afterwards whether the hub has none and what it refused. */
type RelayOf = (
  shownBy: ShownBy,
  original: string,
) => Pick<DownloadOptions, "addresses" | "fetch"> & {
  readonly isOff: () => boolean;
  readonly refused: () => RelayRefusal | null;
};

/** Whose posts or stories did not verify, with the root key that was pinned for them then. */
type Refused = Map<string, Uint8Array | null>;

/**
 * Looks which root key those of `refused` have, and answers whether `viewer`
 * goes by another now than when it refused them, also one that another read
 * learned meanwhile.
 */
type LearnKeys = (viewer: ViewerState, refused: Refused) => Promise<boolean>;

/** What names each of the organisations with these ids whose page can be read. */
type PayersOf = (
  paid: readonly (string | null | undefined)[],
) => Promise<ReadonlyMap<string, Payer>>;

/** Posts and the directory answers that verify them: a page, or one post as a page of one. */
type PostsToVerify = Pick<PostPage, "posts" | "directory"> & Partial<Pick<PostPage, "next_cursor">>;

/** Adds the page's hub key certificates to `viewer`. */
function addCertificates(
  core: CryptoCore,
  viewer: ViewerState,
  page: { readonly directory: Pick<PostPage["directory"], "hub_key_certificates"> },
): void {
  for (const certificate of page.directory.hub_key_certificates) {
    try {
      viewer.addHubKeyCertificate(core.fromBase64(certificate));
    } catch {
      // A certificate that does not verify adds nothing. The posts it would
      // have covered then fail on their own.
    }
  }
}

/**
 * Verifies each post of a page with the viewer state (posts protocol
 * section 11). Only what verifies is shown. A post that does not verify
 * stays in its place as `unverified`, so the order of the list stays the
 * hub's and nothing is hidden without a trace. `account` is the account
 * whose list the page is, or `null` for the feed, whose posts name their
 * own authors. `failed` hears why a post did not verify. Each image and
 * recording of a verified post keeps what it needs of `media`.
 */
function verifyPage(
  core: CryptoCore,
  viewer: ViewerState,
  media: PostMedia,
  account: string | null,
  page: PostsToVerify,
  failed: (author: string, error: unknown) => void,
): Post[] {
  const accountBytes = account === null ? undefined : core.fromHex(account);
  let standings: Uint8Array[] | undefined;
  return page.posts.map((view): Post => {
    try {
      // Decoded inside the check: standings that do not decode make the
      // posts unverified, not the page fail.
      standings ??= page.directory.key_standings.map((standing) => core.fromBase64(standing));
      const input = {
        record: core.fromBase64(view.publication),
        post: core.fromBase64(view.post),
        ...(view.manifest != null && { manifest: core.fromBase64(view.manifest) }),
        standings,
      };
      const of = accountBytes !== undefined && { requestedAccount: accountBytes };
      const post = viewer.verifyPost({ ...input, ...of }, "shown");
      const versionsOf = versionsIn(core, viewer, input, view, media.versionTypes);
      const parts = partsOf(core, post, view, versionsOf, {
        ...media,
        inProject: view.project != null,
      });
      return {
        id: post.postIdText,
        kind: "text",
        author: post.accountText,
        cameBackAt: post.cameBackAt,
        parts,
        language: post.language,
        paidPartnership: post.paidPartnership,
        publishedAt: post.publishedAt,
        ...(isTopic(view.topic) && { topic: view.topic }),
        ...(view.area != null && { area: view.area }),
        ...(view.project != null && { project: view.project }),
        ...(typeof view.on_timeline === "boolean" && {
          places: {
            organisation: view.organisation ?? null,
            project: view.project ?? null,
            onTimeline: view.on_timeline,
          },
          readers: view.readers ?? null,
        }),
        ...(view.highlight === true && { highlight: true }),
        ...(view.marked_as_ad === true && { markedAsAd: true }),
      };
    } catch (error: unknown) {
      const author = account ?? claimedAuthorOf(core, view.post);
      if (author !== null) failed(author, error);
      return { id: view.post_id, kind: "unverified" };
    }
  });
}

/**
 * What the blocks of the verified `post` show, in their order, with one mark
 * for those that follow each other and that this version cannot show.
 */
function partsOf(
  core: CryptoCore,
  post: VerifiedPost,
  { display_hints: hints, delisted }: Pick<PostPage["posts"][number], "display_hints" | "delisted">,
  versionsOf: ReturnType<typeof versionsIn>,
  media: PostMedia & { readonly inProject: boolean },
): PostPart[] {
  const images = core.imagesOf(post, hints);
  const kept = {
    addresses: media.addresses,
    shownBy: { id: post.postIdText, inProject: media.inProject },
  };
  const parts = post.blocks.map((block, index): PostPart => {
    if (block.kind === "text" && block.text !== null) return { kind: "text", text: block.text };
    if (block.kind === "video" || block.kind === "audio") {
      return {
        kind: "recording",
        recording: recordingOf(block, core.pictureOf(block, hints), versionsOf, delisted, kept, {
          account: post.accountText,
          read: (signal, way) =>
            media.open(post.postIdText, block.recordingOriginal ?? "", signal, way),
        }),
      };
    }
    if (block.kind !== "image") return { kind: "unsupported" };
    const image = images.find((shown) => shown.block === index);
    // An image block of a verified post names its original and ratio.
    if (image === undefined) throw new Error("an image block without its manifest entry");
    // Section 10.2: an image of a type this version does not know.
    if (image.mediaType === null) return { kind: "unsupported" };
    return {
      kind: "image",
      image: {
        account: post.accountText,
        original: image.original,
        size: image.size,
        mediaType: image.mediaType,
        locations: image.locations,
        ratio: ratioOf(image.aspectRatio),
        altText: image.altText ?? "",
        hints: image.hub,
        removed: delisted.includes(image.original),
        ...kept,
        versions: versionsOf(image.original),
      },
    };
  });
  return parts.filter(
    (part, i) => part.kind !== "unsupported" || parts[i - 1]?.kind !== "unsupported",
  );
}

/**
 * The smaller versions, of `versionTypes`, of an image of the post `view`, which verified from
 * `input`, by its original. None of them verifies in a post without media, and
 * an answer that does not decode names none: the originals show then.
 */
function versionsIn(
  core: CryptoCore,
  viewer: ViewerState,
  input: Omit<Parameters<ViewerState["verifyPost"]>[0], "requestedPost" | "requestedAccount">,
  view: PostsToVerify["posts"][number],
  versionTypes: PostMedia["versionTypes"],
): (original: string) => readonly ImageVersion[] {
  const { manifest } = input;
  const { image_versions: envelopes = [], post_id: id } = view;
  if (manifest === undefined || envelopes.length === 0) return () => [];
  try {
    const requested = { ...input, manifest, requestedPost: core.fromHex(id) };
    const verified = viewer.verifyImageVersions(requested, envelopes.map(core.fromBase64));
    const drawn = verified.filter(({ mediaType }) => versionTypes.includes(mediaType));
    return (original) => drawn.filter((version) => version.original === original);
  } catch {
    return () => [];
  }
}

/** What a story with a video shows, whose manifest has the id `manifest`. */
function videoStory(
  words: VerifiedStory["words"],
  { durationMs, width, height }: PostBlock,
  manifest: string | null,
  recording: PostRecording,
): StoryContent {
  if (manifest === null || durationMs === null || width === null || height === null)
    throw new Error("a video without its fields");
  const signed = { manifest, durationMillis: durationMs, width, height };
  return { kind: "video", recording, words, signed };
}

/** The videos and sounds of a draft that verified. */
function recordingsOf(shows: VerifiedPost | VerifiedStory): readonly PostBlock[] {
  if ("storyIdText" in shows) return shows.content.kind === "video" ? [shows.content] : [];
  return shows.blocks.filter(({ kind }) => kind === "video" || kind === "audio");
}

/** What a story shows that does not play, with the hub's hints for its picture. */
function stillStory(
  { accountText, words }: VerifiedStory,
  content: VerifiedTextContent | VerifiedImageContent,
  hints: HubHints | null,
  kept: Pick<PostImage, "addresses" | "shownBy">,
): StoryContent {
  if (content.kind === "text") return { kind: "text", text: content.text };
  return {
    kind: "image",
    words,
    image: {
      account: accountText,
      original: content.imageOriginal,
      size: content.imageSize,
      mediaType: content.imageMediaType,
      locations: content.imageLocations,
      ratio: ratioOf(content.aspectRatio),
      altText: content.altText ?? "",
      hints,
      ...kept,
    },
  };
}

/** A post that the account read as a member of its project, when nobody else does. */
const ofMembers = (post: Post): Post =>
  post.kind === "text" ? { ...post, readers: "project" } : post;

/** Reads what to play of `playback`, which verified, and says how to load it. */
async function readRecording(
  core: CryptoCore,
  {
    crypto,
    addresses,
    way,
    relay,
    playback,
  }: Pick<DownloadOptions, "crypto" | "addresses"> & {
    readonly way: Omit<RecordingWay, "gate"> & { readonly gate: ProviderGate };
    /** How a download gets the object of a content id from the hub's relay. */
    readonly relay: ((original: string) => ReturnType<RelayOf>) | null;
    readonly playback: NonNullable<ShownStory["playback"]>;
  },
  signal: AbortSignal,
  peaks: ReturnType<CryptoCore["peaksOf"]> = null,
): Promise<RecordingRead> {
  const load: LoadObject = async ({ contentId, size, locations: signed }, stop) => {
    // The hub signs no locations into a derivation and names them beside it.
    const locations = signed.length > 0 ? signed : playback.locations;
    const image = { original: contentId, size, mediaType: null, locations };
    let node: string | null = null;
    const gate: ProviderGate = async (provider, ...rest) => {
      const leave = await way.gate(provider, ...rest);
      if (leave === null && relay !== null && way.isRelayed(provider)) node = provider;
      return leave;
    };
    const direct = await core.downloadImage({ crypto, image, addresses, signal: stop, gate });
    if (direct.ok || node === null || relay === null || stop.aborted) return direct;
    const through = relay(contentId);
    const relayed = await core.downloadImage({
      ...{ crypto, signal: stop, ...through },
      image: { ...image, locations: [node] },
    });
    if (through.isOff()) {
      way.relayIsOff();
      return direct;
    }
    // What the hub refuses is no reason to go around it: it was deleted, or is for others.
    if (!relayed.ok && !stop.aborted && through.refused() === null) way.notRelayed(node);
    return relayed;
  };
  return recordingRead(
    await core.readPlayback(playback.objects, (object) => load(object, signal)),
    load,
    peaks,
  );
}

/** The video or the recording of `block`, which verified, with its picture. */
function recordingOf(
  block: PostBlock,
  picture: ReturnType<CryptoCore["pictureOf"]>,
  versionsOf: ReturnType<typeof versionsIn>,
  delisted: readonly string[],
  kept: Pick<PostImage, "addresses" | "shownBy">,
  open: Extract<PostRecording["open"], { readonly account: string }>,
): PostRecording {
  const { recordingOriginal: original, durationMs, width, height } = block;
  // A block of a verified post names its original and its length.
  if (original === null || durationMs === null) throw new Error("a recording without its fields");
  const video = width !== null && height !== null;
  const ratio = video ? videoRatio(width, height) : 1;
  const altText = block.altText ?? "";
  return {
    medium: video ? "video" : "sound",
    original,
    title: block.title ?? "",
    altText,
    picture:
      picture === null || delisted.includes(picture.original)
        ? null
        : {
            ...picture,
            account: open.account,
            ratio,
            altText,
            hints: picture.hub,
            ...kept,
            versions: versionsOf(picture.original),
          },
    ratio,
    seconds: durationMs / 1000,
    removed: delisted.includes(original),
    open,
  };
}

/**
 * The account a post envelope claims as its author: the account field of
 * the post (posts protocol section 7), which follows the 42 bytes of the
 * envelope header and the version byte. It is read before any check, only
 * to choose whose root key to fetch; the verification decides whether the
 * post is that account's. `null` for bytes that are not a post envelope.
 */
function claimedAuthorOf(core: CryptoCore, envelope: string): string | null {
  let bytes: Uint8Array;
  try {
    bytes = core.fromBase64(envelope);
  } catch {
    return null;
  }
  const magic = [0x77, 0x73, 0x73, 0x70];
  if (bytes.length < 59 || magic.some((byte, i) => bytes[i] !== byte) || bytes[5] !== 32) {
    return null;
  }
  return [...bytes.subarray(43, 59)].map((byte) => byte.toString(16).padStart(2, "0")).join("");
}

/** Whether `value` is an account id: 32 lowercase hex digits. */
export function isAccountId(value: string): boolean {
  return /^[0-9a-f]{32}$/.test(value);
}

function isAccountIdValue(value: unknown): value is string {
  return typeof value === "string" && isAccountId(value);
}

/**
 * A post id as the hub parses it: 66 lowercase hex digits that begin with
 * `01`, the one hash algorithm protocol version 1 knows (BLAKE3-256). The
 * hub refuses any other form.
 */
export function isPostId(value: string): boolean {
  return /^01[0-9a-f]{64}$/.test(value);
}

/** The largest page of `GET /comments/mine` (comments README), so a long list takes fewest requests. */
const OWN_COMMENTS_PAGE = 50;

/**
 * The most pages of `GET /comments/mine` one read of the own comments
 * takes, 1000 comments that are not published; a longer list is an error.
 */
export const OWN_COMMENTS_PAGES = 20;

/** The states of an own comment that is not published, which this build shows in words. */
const OWN_STATES: Record<Exclude<CommentState, "published">, true> = {
  waiting: true,
  rephrase: true,
  held: true,
  unreviewable: true,
  hidden: true,
};

/** The appeal values this build has words for. */
const APPEAL_STATES: Record<AppealState, true> = { open: true, rejected: true };

/** The reasons this build shows in words (comments protocol section 11.1). */
const REASONS: Record<CommentReason, true> = {
  personal_attack: true,
  mockery: true,
  demeaning_language: true,
  threat: true,
  sexual_remark: true,
};

function isKnown<K extends string>(known: Record<K, true>, value: string): value is K {
  return Object.hasOwn(known, value);
}

/** What the hub counts the views of. */
export type SeenKind = "posts" | "stories";

/** The most post ids one `GET /social/post-likes` may name (social README). */
export const MAX_LIKES_READ = 50;

/** A page of who likes a post or a story, if it is the answer about the one asked for. */
function checkedLikers(
  data: Parameters<typeof checkedAccounts>[0] & { readonly total?: unknown },
  asked: boolean,
): Outcome<LikersPage> {
  const page = checkedAccounts(data);
  const { total } = data;
  return asked && page.ok && typeof total === "number" && Number.isSafeInteger(total) && total >= 0
    ? { ok: true, value: { total, ...page.value } }
    : { ok: false, problem: { kind: "unexpected" } };
}

/** A page of accounts the hub served, if each entry names an account id. */
function checkedAccounts(page: {
  readonly accounts: unknown;
  readonly next_cursor?: string | null;
}): Outcome<AccountsPage> {
  const entries:
    | readonly ({ readonly account?: unknown; readonly kind?: unknown } | null)[]
    | null = Array.isArray(page.accounts) ? page.accounts : null;
  const accounts = entries?.map((entry) => entry?.account);
  if (entries === null || accounts === undefined || !accounts.every(isAccountIdValue)) {
    return { ok: false, problem: { kind: "unexpected" } };
  }
  const pages = new Map<string, PageKind>();
  accounts.forEach((account, at) => {
    const kind = entries[at]?.kind;
    if (kind === "organisation" || kind === "project") pages.set(account, kind);
  });
  return {
    ok: true,
    value: {
      accounts,
      ...(pages.size > 0 && { pages }),
      nextCursor: page.next_cursor ?? null,
    },
  };
}

/**
 * A search page the hub served, checked for a valid shape: an array of
 * profiles with valid account ids, string handles and string display
 * names, and a cursor that is a string or absent.
 */
function checkedSearchPage(page: unknown): Outcome<SearchPage> {
  const unexpected = { ok: false, problem: { kind: "unexpected" } } as const;
  if (typeof page !== "object" || page === null || !("profiles" in page)) return unexpected;
  const profiles: unknown = page.profiles;
  // The hub's largest page is 50 (`limit` of the profiles module).
  if (!Array.isArray(profiles) || profiles.length > 50) return unexpected;
  if (!profiles.every(isCheckedSearchProfile)) return unexpected;
  const cursor: unknown = "next_cursor" in page ? page.next_cursor : null;
  if (cursor !== undefined && cursor !== null && typeof cursor !== "string") return unexpected;
  return { ok: true, value: { profiles, nextCursor: typeof cursor === "string" ? cursor : null } };
}

function isCheckedSearchProfile(value: unknown): value is PublicProfile {
  return (
    typeof value === "object" &&
    value !== null &&
    "account" in value &&
    isAccountIdValue(value.account) &&
    "handle" in value &&
    typeof value.handle === "string" &&
    "display_name" in value &&
    typeof value.display_name === "string"
  );
}

/**
 * A profile the hub served for `asked`, if it is the one asked for. A
 * profile of another account or handle is `unexpected`, so a name can
 * never stand beside a post of another account.
 */
function checkedProfile(
  profile: PublicProfile,
  asked: { readonly account: string } | { readonly handle: string },
): Outcome<PublicProfile> {
  const value: unknown = profile;
  const matches =
    typeof value === "object" &&
    value !== null &&
    isAccountIdValue(profile.account) &&
    typeof profile.handle === "string" &&
    typeof profile.display_name === "string" &&
    ("account" in asked ? profile.account === asked.account : profile.handle === asked.handle);
  return matches ? { ok: true, value: profile } : { ok: false, problem: { kind: "unexpected" } };
}

/** The most bytes of UTF-8 one text block can hold (posts protocol section 9.5). */
const MAX_TEXT_BYTES = 65_535;

/**
 * A photo as the client core takes it, with its description constructed,
 * or null for one over the 65535 bytes of UTF-8 the format rule allows,
 * as for a text.
 */
function draftImage(core: CryptoCore, photo: ComposedPhoto): DraftImage | null {
  const altText = constructText(photo.altText);
  if (new TextEncoder().encode(altText).length > MAX_TEXT_BYTES) return null;
  return {
    contentId: core.fromHex(photo.contentId),
    size: photo.size,
    mediaType: photo.mediaType,
    width: photo.width,
    height: photo.height,
    aspectRatio: photo.aspect,
    ...(altText !== "" && { altText }),
  };
}

/** `recording` as a block to sign, or `null` for words over the byte limit. */
function draftRecording(core: CryptoCore, recording: ComposedRecording): DraftBlock | null {
  const { size, durationMillis, poster, cover } = recording;
  const words = constructText(recording.words);
  const altOfCover = constructText(cover?.altText ?? "");
  const over = (text: string) => new TextEncoder().encode(text).length > MAX_TEXT_BYTES;
  if (over(words) || over(altOfCover)) return null;
  const file = { contentId: core.fromHex(recording.contentId), size, durationMillis };
  if (poster === null) {
    const beside = cover && { contentId: core.fromHex(cover.contentId), size: cover.size };
    const picture = beside && { cover: { ...beside, altText: altOfCover } };
    return { kind: "sound", sound: { ...file, title: words, ...picture } };
  }
  const { width, height } = poster;
  const picture = { poster: core.fromHex(poster.contentId), posterSize: poster.size };
  const altText = words !== "" && { altText: words };
  return { kind: "video", video: { ...file, width, height, ...picture, ...altText } };
}

/** The platform's picker and encoders, with the content id of the client core. */
function photoKit(
  { encodeAvif }: { readonly encodeAvif?: AvifEncoder },
  pick: PhotoKit["pick"],
  encode: PhotoEncoder,
  hub: { refusesAvif: boolean },
  contentId: (bytes: Uint8Array) => string,
): PhotoKit {
  const tools = { encode, contentId };
  return {
    pick,
    avif: encodeAvif && new AvifPhotos(encodeAvif, contentId, hub),
    prepare: (source, aspect, longSide) => preparePhoto(source, aspect, tools, longSide),
  };
}

/**
 * The text construction of the posts protocol (sections 9.1 and 9.1.1),
 * which the composer applies before it signs: every line break becomes LF,
 * the text is put in NFC, spaces and line breaks at either end go, and a
 * run of empty lines becomes one. What the person typed keeps its meaning.
 */
export function constructText(text: string): string {
  return text
    .replace(/\r\n?|\u2028|\u2029/g, "\n")
    .normalize("NFC")
    .replace(/^[ \u00a0\u202f\n]+|[ \u00a0\u202f\n]+$/g, "")
    .replace(/\n{3,}/g, "\n\n");
}

export type { CommentsFrom, HubConfig };

/** `read` for a visitor: what they cannot read, they can once they have an account. */
function forVisitor<A extends readonly unknown[], T>(
  read: (...args: A) => Promise<Outcome<T>>,
): (...args: A) => Promise<Outcome<T>> {
  return async (...args) => {
    const answer = await read(...args);
    if (answer.ok || answer.problem.kind !== "sign_in_required") return answer;
    return { ok: false, problem: { kind: "signed_in_only" } };
  };
}

/** What `#readComments` reads: a page of the comments under `postId`, for `account`. */
type CommentsRead = {
  readonly account: string;
  readonly postId: string;
  readonly cursor: string | null;
  readonly signal: AbortSignal;
  /** The hidden comments, which only the post's author reads, in place of the published ones. */
  readonly hidden: boolean;
  /** The organisation whose post it is, for its editors and above. */
  readonly organisation?: string | undefined;
  readonly asMember?: boolean;
};
