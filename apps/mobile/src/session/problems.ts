// Turns what went wrong into something a person can read. Screens show a
// problem through its message id and never a raw code, status or stack.

import {
  ACCOUNT_CLOSED,
  ACCOUNT_SUSPENDED,
  type ApiError,
  type CollaborationProblemCode,
  DEVICE_PAUSED,
  type MediaProblemCode,
  type OrganisationProblemCode,
  type PaymentProblemCode,
  type ProjectProblemCode,
} from "@whitespace/api-client";
import type {
  KeyFrom,
  NotApproved,
  NotOpened,
  NotOwn,
  OpenerEnds,
  OpenRootKeyResult,
  PhraseFault,
  SignInResult,
} from "@whitespace/crypto";
import type { PasskeyFailure } from "@whitespace/crypto/passkey";
import type { MessageId } from "@whitespace/i18n";
import { Platform } from "react-native";
import type { PhotoFault } from "../compose/refusals";

/** A profile field the hub can refuse, by its name in the request body. */
export type ProfileField = "handle" | "display_name" | "bio" | "links" | "title" | "legal_notice";

/** The rules of a profile field that the hub reports by code. */
export const FIELD_CODES = [
  "too_short",
  "too_long",
  "invalid_characters",
  "check_mark",
  "invalid_format",
  "too_many_line_breaks",
  "cluster_too_long",
  "handle_reserved",
  "handle_taken",
  "handle_held",
  "handle_change_too_soon",
  "handle_removed",
  "value_removed",
] as const;

export type FieldCode = (typeof FIELD_CODES)[number];

/**
 * The refusals of a post's text: the publish rule of the posts protocol
 * (sections 9.1 and 9.5), from the client core before it signs or from the
 * hub (422).
 */
export const POST_TEXT_CODES = [
  "too_long",
  "invalid_characters",
  "not_normalized",
  "invalid_format",
  "cluster_too_long",
  "unsupported_block",
] as const;

export type PostTextCode = (typeof POST_TEXT_CODES)[number];

/**
 * The refusals of a comment's text: the publish rule of the comments
 * protocol (section 8), from the client core before it signs or from the
 * hub (422).
 */
const COMMENT_TEXT_CODES = [
  "too_long",
  "invalid_characters",
  "not_normalized",
  "invalid_format",
  "cluster_too_long",
] as const;

export type CommentTextCode = (typeof COMMENT_TEXT_CODES)[number];

export function isCommentTextCode(code: string): code is CommentTextCode {
  return COMMENT_TEXT_CODES.some((known) => known === code);
}

/** A member of a report the hub can refuse, by the pointer of `invalid_report`. */
export type ReportField = "messages" | "explanation" | "good_faith" | "name" | "email";

const REPORT_FIELDS: Readonly<Record<string, ReportField>> = {
  "/explanation": "explanation",
  "/good_faith": "good_faith",
  "/name": "name",
  "/email": "email",
};

/**
 * The refusals about members and invitations the app has words for, by the
 * code the organisations and the projects module share, and two the app
 * finds itself: a handle no one has, and a member who is gone by the time
 * their role changes.
 */
const MEMBER_MESSAGES = {
  name_too_short: "profileForm.error.nameEmpty",
  name_too_long: "profileForm.error.nameTooLong",
  name_bad_characters: "profileForm.error.nameCharacters",
  name_check_mark: "profileForm.error.checkMark",
  description_too_long: "organisations.error.descriptionTooLong",
  description_bad_characters: "organisations.error.descriptionCharacters",
  too_many_line_breaks: "organisations.error.descriptionLineBreaks",
  invalid_links: "links.error",
  forbidden: "organisations.error.role",
  invalid_role: "organisations.error.role",
  cannot_invite_account: "organisations.error.cannotInvite",
  already_a_member: "organisations.error.alreadyMember",
  invitation_limit_reached: "organisations.error.invitationLimit",
  invitation_not_found: "organisations.error.invitationGone",
  words_changed: "organisations.error.wordsChanged",
  unknown_handle: "organisations.error.unknownHandle",
  member_not_found: "organisations.error.memberGone",
} as const satisfies Partial<
  Record<
    (OrganisationProblemCode & ProjectProblemCode) | "unknown_handle" | "member_not_found",
    MessageId
  >
>;
/** The codes of the identity module that a request for an organisation can meet. */
const IDENTITY_CODES = [
  "device_too_new",
  "organisation_not_found",
  "not_approved",
  "voice_key_replaced",
  "not_a_recipient",
  "root_key_changes_over",
] as const;
/** The refusals of each of the two modules, with the words that name what it is about. */
const PAGE_MESSAGES = {
  organisation: {
    ...MEMBER_MESSAGES,
    organisation_limit_reached: "organisations.error.limit",
    not_found: "organisations.error.gone",
    last_owner: "organisations.error.lastOwner",
    invalid_legal_entity: "organisations.error.legalEntity",
    invalid_legal_address: "organisations.error.legalAddress",
    invalid_legal_contact: "organisations.error.legalContact",
    invalid_website: "organisations.error.website",
    legal_notice_missing: "organisations.error.noticeMissing",
    website_missing: "organisations.error.websiteMissing",
    website_changed: "organisations.error.websiteChanged",
    website_held: "organisations.error.websiteHeld",
    website_unproven: "organisations.error.websiteUnproven",
    website_too_new: "organisations.error.websiteTooNew",
    website_unreachable: "organisations.error.websiteUnreachable",
    website_redirects: "organisations.error.websiteRedirects",
    website_file_missing: "organisations.error.fileMissing",
    website_file_too_large: "organisations.error.fileTooLarge",
    website_file_wrong: "organisations.error.fileWrong",
    website_check_busy: "organisations.error.checkBusy",
    voices_closed: "organisations.error.voicesClosed",
    invalid_draft: "organisations.error.draftInvalid",
    draft_not_found: "organisations.error.draftGone",
    draft_changed: "organisations.error.draftChanged",
    draft_limit_reached: "organisations.error.draftLimit",
    draft_photos_missing: "organisations.error.draftPhotos",
    // The identity module's, which this one passes on or which answers itself
    // for an organisation.
    device_too_new: "organisations.error.deviceTooNew",
    organisation_not_found: "organisations.error.role",
    not_approved: "organisations.error.voiceApproval",
    voice_key_replaced: "organisations.error.voiceRenewed",
    not_a_recipient: "organisations.error.voiceDevice",
    root_key_changes_over: "organisations.error.keyChangesOver",
    // The app's own: see `share` in voice/api.ts.
    other_code: "organisations.error.voiceCode",
  } as const satisfies Partial<
    Record<
      | OrganisationProblemCode
      | keyof typeof MEMBER_MESSAGES
      | (typeof IDENTITY_CODES)[number]
      | "other_code",
      MessageId
    >
  >,
  project: {
    ...MEMBER_MESSAGES,
    project_limit_reached: "projects.error.limit",
    not_found: "projects.error.gone",
    last_owner: "projects.error.lastOwner",
    project_archived: "projects.error.archived",
    projects_closed: "projects.error.closed",
    project_public: "projects.error.public",
    part_open: "projects.error.partOpen",
    page_not_public: "projects.error.notPublic",
    entry_limit_reached: "projects.error.entryLimit",
    // The hub also answers it for a member who cannot become the owner.
    member_not_found: "projects.error.memberGone",
    not_a_member: "projects.error.notNamed",
    named_limit_reached: "projects.error.namedLimit",
    // The identity module's, which this one passes on.
    device_too_new: "projects.error.deviceTooNew",
    organisation_not_found: "projects.error.role",
    // The app's own: see `addSpent` in money/api.ts.
    day_ahead: "money.fund.dayAhead",
  } as const satisfies Partial<
    Record<
      | ProjectProblemCode
      | keyof typeof MEMBER_MESSAGES
      | "day_ahead"
      | "device_too_new"
      | "organisation_not_found",
      MessageId
    >
  >,
};

/** Why the hub did not take a picture. The app writes the file, so a person can only choose another one. */
const PICTURE_MESSAGES = {
  picture_removed: "picture.error.removed",
  delisted: "picture.error.removed",
  not_found: "picture.error.page",
  hosted_storage_off: "picture.error.off",
  picture_dimensions: "picture.error.file",
} as const satisfies Partial<Record<MediaProblemCode, MessageId>>;

/**
 * What the hub says of a connect code, `POST /media/nodes`, with the words
 * that say what to do next. Every way a code can be no code reads the same.
 */
const NODE_MESSAGES = {
  malformed: "computer.error.code",
  over_limit: "computer.error.code",
  unknown_version: "computer.error.code",
  unknown_critical_extension: "computer.error.code",
  unsupported_algorithm: "computer.error.code",
  wrong_structure_type: "computer.error.code",
  wrong_signer: "computer.error.code",
  bad_signature: "computer.error.code",
  wrong_account: "computer.error.account",
  wrong_audience: "computer.error.hub",
  expired: "computer.error.expired",
  not_yet_valid: "computer.error.clock",
  address_not_allowed: "computer.error.address",
  node_unreachable: "computer.error.unreachable",
  node_mismatch: "computer.error.mismatch",
  node_refused: "computer.error.refused",
  node_check_failed: "computer.error.check",
  node_conflict: "computer.error.conflict",
  nodes_closed: "computer.error.closed",
  hosted_storage_off: "computer.error.off",
  unavailable: "computer.error.later",
  // Of an organisation's computer; the identity module's, which this one passes on.
  device_too_new: "computer.error.deviceTooNew",
} as const satisfies Partial<Record<MediaProblemCode | "device_too_new", MessageId>>;

/** What other modules refuse to who asks for money. */
type AskedForMoney = "device_too_new" | "organisation_not_found";
type OwnRefusal =
  | "page_not_public"
  | "receive_first"
  | "no_goal"
  | "no_page"
  | "not_kept"
  | "goal_changed"
  | "part_closed";

/** The refusals of a request about money that a person can meet. */
const PAYMENT_MESSAGES = {
  payments_off: "money.receive.closed",
  words_outdated: "money.error.words",
  terms_not_current: "money.error.terms",
  country_not_supported: "money.error.country",
  country_fixed: "money.error.countryFixed",
  provider_unavailable: "money.error.provider",
  cannot_receive: "money.error.cannotReceive",
  device_too_new: "money.error.deviceTooNew",
  organisation_not_found: "money.error.notAnOwner",
  project_not_found: "money.error.notInProject",
  not_the_owner: "money.error.notTheOwner",
  not_a_member: "money.error.memberLeft",
  split_changed: "money.error.splitChanged",
  support_limit_reached: "money.error.limit",
  support_closed: "money.payment.over",
  goal_open: "money.error.goalOpen",
  goal_ended: "money.error.goalEnded",
  goal_words_invalid: "money.error.goalWords",
  goal_words_removed: "money.error.goalWordsRemoved",
  paid_work_closed: "collaborations.error.paidWorkClosed",
  part_not_found: "money.error.partGone",
  part_paid: "money.error.partPaid",
  parts_limit_reached: "money.error.partsLimit",
  payer_not_set_up: "money.error.payerNotSetUp",
  // The app's own: see `startReceiving`, `acceptShare`, `raise`, `pay` and `payPart` in money/api.ts and the form.
  page_not_public: "money.error.pageNotPublic",
  receive_first: "money.error.receiveFirst",
  no_goal: "money.error.noGoal",
  no_page: "money.give.noPage",
  not_kept: "money.give.notKept",
  goal_changed: "money.error.goalChanged",
  part_closed: "money.error.partClosed",
} as const satisfies Partial<Record<PaymentProblemCode | AskedForMoney | OwnRefusal, MessageId>>;

/** The refusals of the collaborations module that a person can meet. */
const COLLABORATION_MESSAGES = {
  request_not_found: "collaborations.error.gone",
  request_answered: "collaborations.error.answered",
  request_removed: "collaborations.error.removed",
  terms_changed: "collaborations.error.termsChanged",
  last_day_passed: "collaborations.error.lastDay",
  version_limit_reached: "collaborations.error.versionLimit",
  price_fixed: "collaborations.error.priceFixed",
  paid_work_closed: "collaborations.error.paidWorkClosed",
  invalid_title: "collaborations.error.text",
  invalid_terms: "collaborations.error.text",
  invalid_note: "collaborations.error.text",
  not_reachable: "collaborations.error.notReachable",
  invalid_brief: "collaborations.error.text",
  post_not_found: "collaborations.error.postGone",
  request_open: "collaborations.error.requestOpen",
  asked_recently: "collaborations.error.askedRecently",
  open_request_limit_reached: "collaborations.error.openLimit",
  daily_request_limit_reached: "collaborations.error.dailyLimit",
  page_not_public: "collaborations.error.pageNotPublic",
  not_a_member: "collaborations.error.notAMember",
  thread_people_limit_reached: "collaborations.error.threadLimit",
  // Of every route on which an account acts for an organisation.
  organisation_not_found: "collaborations.error.organisationGone",
  part_not_found: "collaborations.error.partGone",
  draft_waits: "collaborations.error.draftWaits",
  part_live: "collaborations.error.partLive",
  missing_partnership_label: "collaborations.error.missingLabel",
  draft_not_found: "collaborations.error.draftGone",
  // The app's own: see `problemOfApproved`.
  draft_files_gone: "collaborations.error.draftFilesGone",
  // The app's own: `not_reachable` of a draft, see `collaborationRefusal`, and see collaborations/api.ts.
  draft_not_reachable: "collaborations.error.draftNotReachable",
  figures_agreed: "collaborations.error.figuresAgreed",
  // The app's own: see `shareFigures` in collaborations/api.ts.
  figures_not_reachable: "collaborations.error.figuresNotReachable",
  part_post_gone: "collaborations.error.partPostGone",
  // The app's own: see `readParts` in collaborations/parts.ts.
  signers_gone: "collaborations.error.signersGone",
  terms_unproven: "collaborations.error.termsUnproven",
  story_mention_refused: "collaborations.error.mentionRefused",
  draft_changed: "collaborations.error.draftChanged",
  draft_used: "collaborations.error.draftUsed",
  no_rounds_left: "collaborations.error.noRounds",
  // The posts module's, for a draft that its author publishes.
  draft_not_approved: "collaborations.error.notApproved",
  part_not_paid: "collaborations.error.partNotPaid",
  part_disputed: "collaborations.error.partDisputed",
  part_open: "collaborations.error.partOpen",
  part_objected: "collaborations.error.partObjected",
  cannot_object: "collaborations.error.cannotObject",
  objection_not_found: "collaborations.error.objectionGone",
  objection_closed: "collaborations.error.objectionClosed",
  partnership_not_found: "collaborations.error.partnershipGone",
  // The posts and the stories modules', for one that counts for a partnership.
  partnership_not_running: "collaborations.error.partnershipNotRunning",
  month_not_found: "collaborations.error.monthGone",
  month_open: "collaborations.error.monthOpen",
  // The app's own: see `confirmMonth` in collaborations/api.ts.
  month_money_away: "collaborations.error.monthMoneyAway",
  // The app's own, both: see `refusalOf` in collaborations/PartDraftScreen.tsx.
  part_over: "collaborations.error.partOver",
  part_done: "collaborations.error.partDone",
  // The app's own: `draft_not_approved` of a part with a price, see collaborations/DraftScreen.tsx.
  part_money_away: "collaborations.error.partMoneyAway",
  // The app's own: see `sendRequest` in collaborations/api.ts.
  cannot_ask: "collaborations.error.cannotAsk",
  // The app's own: see `readThread` there.
  not_in_thread: "collaborations.error.notInThread",
} as const satisfies Partial<
  Record<
    | CollaborationProblemCode
    | "organisation_not_found"
    | "draft_files_gone"
    | "draft_not_reachable"
    | "figures_not_reachable"
    | "part_post_gone"
    | "signers_gone"
    | "terms_unproven"
    | "part_over"
    | "part_done"
    | "part_money_away"
    | "month_money_away"
    | "partnership_not_running"
    | "story_mention_refused"
    | "draft_not_approved"
    | "cannot_ask"
    | "not_in_thread",
    MessageId
  >
>;

export type PaymentRefusal = keyof typeof PAYMENT_MESSAGES;

/** What a page with members is. */
export type PageKind = keyof typeof PAGE_MESSAGES;
export type OrganisationRefusal = keyof typeof PAGE_MESSAGES.organisation;
export type ProjectRefusal = keyof typeof PAGE_MESSAGES.project;

const has = <M extends object>(messages: M, code: PropertyKey): code is keyof M =>
  Object.hasOwn(messages, code);

/** What a refusal of a draft for a part of a collaboration says, or null if `code` is none. */
export function collaborationRefusal(code: string): Problem | null {
  // The sentence of the terms speaks of signing.
  if (code === "not_reachable") return { kind: "collaboration", code: "draft_not_reachable" };
  return has(COLLABORATION_MESSAGES, code) ? { kind: "collaboration", code } : null;
}

/**
 * What a refusal says that only a draft shared in an organisation gets, or null if `code` is none.
 * One that `saves` it is a request about the organisation, and a post made of it is not.
 */
export function sharedDraftRefusal(code: string, saves: boolean): Problem | null {
  if (code === "shared_draft_changed") return { kind: "organisation", code: "draft_changed" };
  if (code === "shared_draft_gone") return { kind: "organisation", code: "draft_not_found" };
  if (saves && code === "voice_key_ended") return { kind: "voice", why: "draft_photos" };
  return saves && has(PAGE_MESSAGES.organisation, code) ? { kind: "organisation", code } : null;
}

/** The hub's code of a refusal about an organisation or a project, otherwise null. */
export function pageRefusal(problem: Problem): OrganisationRefusal | ProjectRefusal | null {
  return problem.kind === "organisation" || problem.kind === "project" ? problem.code : null;
}

export type SignInFault = "no_account" | "other_root_key" | "unverified" | "deleted" | "refused";

/**
 * Why a passkey does not do what the person wanted: what `Passkeys` answers, or
 *
 * - `no_account`, `closed`, `unverified`: at a sign-in, as `signInWithPasskey`
 *   names them.
 * - `not_opening`, `not_fitting`, `other_account`: on a device that holds the
 *   account, where the same means something else.
 * - `not_done`: the same at an act that needs the key to the account.
 * - `opener_ends`: it is the one that the act removes.
 * - `not_ticked`: a new key without words, and it is not one of those that stay.
 * - `not_chosen`: the same key once more, and it was not one of those that
 *   stayed at the first try.
 * - `other_tab`: another tab of this browser is at the passkey right now, or
 *   changed the account record while the passkey was checked.
 * - `list_changed`, `in_use`, `too_new`, `full`: the hub took no list with it,
 *   see `problemOfOpeners`.
 */
export type PasskeyFault =
  | PasskeyFailure["reason"]
  /** The act takes the key on this phone, and nobody confirmed by its lock. */
  | "not_confirmed"
  /** The act was to take the key that this device holds, and it has none any more. */
  | "key_gone"
  | "no_account"
  | "closed"
  | "unverified"
  | "not_opening"
  | "not_fitting"
  | "not_done"
  | "other_account"
  | "not_chosen"
  | "not_ticked"
  | "opener_ends"
  | "other_tab"
  | "list_changed"
  | "in_use"
  | "too_new"
  | "full";

/** Why the hub took no address. `changed`: another device or tab changed it since it was read. */
export type EmailFault =
  | "invalid"
  | "code_wrong"
  | "code_over"
  | "changed"
  | "too_new"
  | "unavailable";

/**
 * Why a key file does not do what the person wanted. `no_account` to
 * `not_ticked` are what `PasskeyFault` says of a passkey, or
 *
 * - `dismissed`: no file was chosen.
 * - `no_key`: the file holds no key that this version reads, or a damaged one.
 * - `another`: it is not the file that the app just made.
 */
const KEY_FILE_FAULTS = [
  "no_account",
  "closed",
  "unverified",
  "other_account",
  "opener_ends",
  "not_chosen",
  "not_ticked",
  "dismissed",
  "no_key",
  "another",
] as const;

export type KeyFileFault = (typeof KEY_FILE_FAULTS)[number];

/**
 * Why nobody was signed in with the help of another device: the results of
 * `signInByApproval` and `approveDevice` by their names, and for a code of the
 * same side, whether both devices are new or both are signed in.
 */
export type ApprovalFault =
  | Exclude<NotApproved["step"], "stopped" | "code" | "read">
  | "not_a_code"
  | "newer"
  | "both_new"
  | "both_signed_in";

export type Problem =
  /** No answer: offline, a dropped connection or a timeout. */
  | { readonly kind: "unreachable" }
  /** The hub failed or answered something the app cannot read. */
  | { readonly kind: "server" }
  /** The device clock is too far from the hub's. */
  | { readonly kind: "clock" }
  /** The hub refused this device's request. */
  | { readonly kind: "refused" }
  /**
   * The account shows this only to people who are signed in (401
   * `sign_in_required`), and the read went without a reading pass.
   */
  | { readonly kind: "sign_in_required" }
  /** The same refusal to a person without an account, whom only an account helps. */
  | { readonly kind: "signed_in_only" }
  /**
   * The hub answered 429 `rate_limited`: too many requests from this
   * address or this account. `retryAt` is when a new request can pass, in
   * seconds since the Unix epoch, if the hub said.
   */
  | { readonly kind: "rate_limited"; readonly retryAt?: number }
  /**
   * A signed request of a signed-in device got 401 `wrong_signer`: the hub
   * no longer knows this device's key, because the account was deleted or
   * the key was revoked. Only signing out helps.
   */
  | { readonly kind: "device_not_accepted" }
  /**
   * Another device of the account blocked this one (403 `device_paused`),
   * until that signs it out or this one replaces the recovery words.
   */
  | { readonly kind: "device_paused" }
  /**
   * The hub refused the creation of this account for good: 409 `revoked`,
   * `key_in_use` or `account_exists`, or 404 `unknown_account`. Sending it
   * again cannot help; only starting over can.
   */
  | { readonly kind: "creation_refused" }
  /** 409 `terms_not_current`: no account, because the terms the person accepted changed. */
  | { readonly kind: "terms_changed" }
  /**
   * 403 `invitation_unknown` or `invitation_over`: no account, because the
   * hub does not know the code, or because it is used up or has ended.
   */
  | { readonly kind: "invitation"; readonly why: "unknown" | "over" }
  /** 403 `sign_up_closed`: the hub creates no accounts now. */
  | { readonly kind: "sign_up_closed" }
  /** The text is no recovery phrase (identity protocol section 6.1). */
  | { readonly kind: "phrase"; readonly fault: PhraseFault }
  /**
   * Why a recovery phrase signs nobody in, or does not open this account's
   * root key: the results of `signInWithPhrase` and `openRootKey` by their
   * names, or `refused`, when the hub refused this device's key for good
   * (the codes of `creation_refused`).
   */
  | { readonly kind: "sign_in"; readonly why: SignInFault }
  /** Newer words replaced these ones, at `at` in seconds since the Unix epoch. */
  | { readonly kind: "phrase_replaced" | "phrase_recovered"; readonly at: number }
  | { readonly kind: "passkey"; readonly why: PasskeyFault }
  | { readonly kind: "key_file"; readonly why: KeyFileFault }
  | { readonly kind: "email"; readonly why: EmailFault }
  /** Why a device let no other one in, or was not let in itself. */
  | { readonly kind: "approval"; readonly why: ApprovalFault }
  /** The hub deleted the account. */
  | { readonly kind: "account_deleted" }
  /**
   * A moderator suspended the account (403 `account_suspended`), so the hub
   * takes nothing it would publish. `until` is the end, in seconds since
   * the Unix epoch, where the answer reached the screen whole.
   */
  | { readonly kind: "account_suspended"; readonly until?: number }
  /** The hub takes no report from the account for a time but of a danger (403 `reports_set_aside`). */
  | { readonly kind: "reports_set_aside" }
  /** A moderator closed the account (403 `account_closed`). */
  | { readonly kind: "account_closed" }
  /**
   * The hub answered 404 `unknown_account` to a request about an account:
   * it says it has none with this id. The answer is unsigned.
   */
  | { readonly kind: "unknown_account" }
  /** The account already follows as many accounts as the hub allows (409 `following_limit_reached`). */
  | { readonly kind: "following_limit" }
  /** The account already blocks as many accounts as the hub allows (409 `block_limit_reached`). */
  | { readonly kind: "block_limit" }
  /**
   * The hub deleted a post with this id (409 `post_deleted`): it was
   * published once and never is again.
   */
  | { readonly kind: "post_deleted" }
  /**
   * The hub no longer publishes the post a request named (404
   * `post_not_found`): its author deleted it, or the author's account.
   */
  | { readonly kind: "post_gone" }
  /** The collection in Explore ended, or too few of its posts are left (404 `collection_not_found`). */
  | { readonly kind: "collection_gone" }
  /** A moderator took this topic off the post, and the decision stands (409 `topic_removed`). */
  | { readonly kind: "topic_removed" }
  /** The same of the place the post is about (409 `area_removed`). */
  | { readonly kind: "area_removed" }
  /**
   * The hub takes no report of the comment a report named (404
   * `comment_not_found`): it was deleted or hidden, or its post or an
   * account is gone, and the answer does not say which.
   */
  | { readonly kind: "comment_gone" }
  /**
   * The hub takes no report of the story a report named (404
   * `story_not_found`): it ended, or it was deleted or removed, and the
   * answer does not say which.
   */
  | { readonly kind: "story_gone" }
  /** The hub shows no profile of the account a report named (404 `profile_not_found`). */
  | { readonly kind: "profile_gone" }
  /** What the request named to follow is no person and no public page (404 `page_not_found`). */
  | { readonly kind: "page_gone" }
  /**
   * The hub puts no post of this account on the page: the account is no
   * member there or the project is archived (404 `page_not_found`), or the
   * page of the organisation, or of the project for a paid part, is not public
   * (409 `page_not_public`), or the project is, and the person read that only its
   * members see the post (409 `project_public`).
   */
  | { readonly kind: "not_placed"; readonly why: "no_member" | "not_public" | "now_public" }
  /** The post is a paid part, and its project is public only from `until` on (409 `project_opens_later`). */
  | { readonly kind: "not_placed"; readonly why: "opens_later"; readonly until: number }
  /**
   * The hub publishes no new post for a page, for the reasons of `not_placed`.
   */
  | { readonly kind: "not_published"; readonly why: "no_member" | "not_public" | "now_public" }
  /**
   * The account may not post as the organisation, this device holds no key
   * for it that works, or its page is not public. Or the project chosen for its
   * post went public, which then stands on its page too (`now_public`).
   */
  | {
      readonly kind: "voice";
      readonly why:
        | "role"
        | "key"
        | "draft_photos"
        | "not_public"
        | "now_public"
        | "delete"
        | "comments"
        | "topic"
        | "area"
        | "place"
        | "collections"
        | "blocks"
        | "decisions"
        | "reports"
        | "reports_set_aside"
        | "notifications"
        | "usage"
        | "posts"
        | "node"
        | "export";
    }
  /** The account neither owns nor administers the page it takes a post off (404 `page_not_found`). */
  | { readonly kind: "not_taken_off" }
  /** The same for a story in a project (404 `page_not_found`). */
  | { readonly kind: "story_not_taken_off" }
  /** The organisation a report named has no public page (404 `organisation_not_found`). */
  | { readonly kind: "organisation_gone" }
  /** The project a report named has no public page (404 `project_not_found`). */
  | { readonly kind: "project_gone" }
  /**
   * The request to work together that a report named is no more, or the
   * other side wrote nothing in it (404 `request_not_found`).
   */
  | { readonly kind: "request_gone" }
  /** Another device already started a conversation in the place of this one. */
  | { readonly kind: "goes_on" }
  /** The conversation takes no message before the person says if they go on in it. */
  | { readonly kind: "asks" }
  /** The person has to say first if somebody who came back by mail is still the same person. */
  | { readonly kind: "came_back" }
  /** The hub has no conversation of this account by the id a report named (404 `conversation_not_found`). */
  | { readonly kind: "conversation_gone" }
  /**
   * The comment can no longer be appealed (404 `comment_not_found`): it
   * was published, deleted or replaced. A repeat of an open or rejected
   * appeal answers 200 on the hub; only a published comment answers 404.
   */
  | { readonly kind: "appeal_gone" }
  /**
   * The hub runs another export of this account (409 `export_in_progress`)
   * or as many exports as it allows at once (429 `export_busy`).
   */
  | { readonly kind: "export_busy" }
  /**
   * The export ended before its last chunk, or did not pass the checks of
   * the client core or of the bundle's frame. Nothing was kept.
   */
  | { readonly kind: "export_failed" }
  /**
   * The hub could not lock the account for its deletion within its time
   * limit, as while an export of it runs (409 `account_busy`). It recorded
   * no deletion.
   */
  | { readonly kind: "account_busy" }
  /** This device signed in too recently to delete the account (403 `device_too_new`). */
  | { readonly kind: "device_too_new" }
  /** The account's storage at the hub is full (409 `storage_full`): a photo would pass its byte limit. */
  | { readonly kind: "storage_full" }
  /**
   * The storage did not give the hub the photos as the app sent them, also
   * after a second upload (`objects_missing`, `size_mismatch`, `hash_mismatch`).
   */
  | { readonly kind: "photos_not_kept" }
  /** The hub got no usable answer from the account's own storage (422 `node_unreachable`). */
  | { readonly kind: "node_unreachable" }
  /** The account's own storage does not take the files of this account (422 `node_refused`). */
  | { readonly kind: "node_refused" }
  /** The account's own storage takes no more now: it may be full (422 `node_full`). */
  | { readonly kind: "node_full" }
  /** The account keeps its uploads on its own storage, and the hub makes no smaller versions of videos, which it wants for one there (422 `node_photos_only`). */
  | { readonly kind: "node_photos_only" }
  /** A photo reached the storage changed at every try, so something on the way changes it. */
  | { readonly kind: "bytes_altered" }
  /**
   * A copy of a post this device sent may still reach the hub, so it cannot
   * be given up yet. `retryAt` is when no copy can arrive any more, in
   * seconds since the Unix epoch, by the device clock.
   */
  | { readonly kind: "post_settling"; readonly retryAt: number }
  /** The messages that came last are in no backup. `last`: when the hub got the last one, if there is one. */
  | { readonly kind: "backup"; readonly last: number | null }
  /** The text of a post breaks a rule of the posts protocol. */
  | { readonly kind: "post_text"; readonly code: PostTextCode }
  /** The text of a comment breaks a rule of the comments protocol. */
  | { readonly kind: "comment_text"; readonly code: CommentTextCode }
  /** The client core refused the text of a message. */
  | { readonly kind: "message_text" }
  /**
   * The hub refused a complaint's explanation (422 `invalid_complaint`,
   * pointer `/explanation`, moderation protocol section 8.1).
   */
  | { readonly kind: "complaint_text" }
  /**
   * The hub takes no complaint from this account about the decision the
   * complaint named (404 `decision_not_found`, or 409 `decision_taken_back`):
   * it is gone for this account, never was its to contest, or staff took it back.
   */
  | { readonly kind: "decision_gone" }
  /**
   * The hub refused a member of a report (422 `invalid_report`, moderation
   * protocol section 1), which its pointer names.
   */
  | { readonly kind: "report_field"; readonly field: ReportField }
  /** The text of a story breaks a rule of the posts protocol, which stories take on. */
  | { readonly kind: "story_text"; readonly code: PostTextCode }
  /** The words over the picture of a story break one of the same rules. */
  | { readonly kind: "story_words"; readonly code: PostTextCode }
  /** The hub does not let the story mention the account it names (409 `mention_refused`), and says no more. */
  | { readonly kind: "mention_refused" }
  /**
   * The hub takes no story of this author in the project (404 `page_not_found`),
   * or the project went public after the person read that only its members
   * would see it (409 `project_public`).
   */
  | { readonly kind: "story_not_placed"; readonly why: "no_member" | "now_public" }
  /**
   * The hub refused a story as signed too long ago or ahead of its clock
   * (422 `expired` or `not_yet_valid`, stories protocol section 10). It
   * never publishes those bytes, so the app signs anew.
   */
  | { readonly kind: "story_stale" }
  /**
   * The hub takes the signed photo story no more: it was signed about a day
   * ago, so it has ended if it was published, or the person deleted it.
   */
  | { readonly kind: "story_over" }
  /** The hub or the provider did not take a story's photo, or has no room for it. */
  | { readonly kind: "story_photo"; readonly fault: PhotoFault | "no_room" }
  /** The same for a story's video. `too_slow`: the time of its upload passed before it was there. */
  | {
      readonly kind: "story_video";
      readonly fault: "refused" | "too_slow" | "no_parts" | "no_room" | "not_yet" | "gone";
    }
  /**
   * A story did not become a highlight. `full`: the profile holds as many as
   * there can be (409 `too_many_highlights`). `no_photo`, `no_video`: neither the hub nor
   * this device has the photo or the video of the story. `over`: the story ended meanwhile.
   */
  | { readonly kind: "highlight"; readonly why: "full" | "no_photo" | "no_video" | "over" }
  /** The post's author turned comments off (409 `comments_closed`). Nothing was stored. */
  | { readonly kind: "comments_closed" }
  /** The post takes comments of followers only (409 `followers_only`), and the account is none. */
  | { readonly kind: "followers_only" }
  /**
   * The hub takes no comment or no like of this account under the post (409
   * `comment_not_allowed`, `like_not_allowed`, `follow_not_allowed`), and says no more.
   */
  | { readonly kind: "comment_not_allowed" | "like_not_allowed" | "follow_not_allowed" }
  /**
   * The account has as many comments waiting for review as the hub allows
   * (409 `too_many_waiting`). Nothing was stored.
   */
  | { readonly kind: "too_many_waiting" }
  /**
   * The hub held this very comment and does not any more (409
   * `comment_deleted`): it was deleted, replaced or removed. The hub never
   * accepts it again.
   */
  | { readonly kind: "comment_deleted" }
  /**
   * The comment named in `replaces` can no longer be replaced: it was
   * deleted, is no longer sent back, or the hub has no such comment of
   * this account (409 `not_replaceable` or 404 `comment_not_found` for
   * the replaced comment).
   */
  | { readonly kind: "not_replaceable" }
  /**
   * The hub answered the platform's costs with JSON this version of the
   * app cannot read, such as a category a newer hub knows. The same
   * request gets the same answer, so only an update of the app helps.
   */
  | { readonly kind: "costs_unreadable" }
  /** The search query has fewer than 2 characters (400 `query_too_short`). */
  | { readonly kind: "query_too_short" }
  /** The search query is too long, has too many words, or is otherwise malformed (400 `malformed`). */
  | { readonly kind: "search_malformed" }
  /** The usage answer holds a value this version cannot read. */
  | { readonly kind: "footprint_unreadable" }
  /** The hub refused a request about an organisation, its members or its invitations. */
  | { readonly kind: "organisation"; readonly code: OrganisationRefusal }
  /** The same about a project. */
  | { readonly kind: "project"; readonly code: ProjectRefusal }
  /** The hub refused a connect code, or could not check the computer it names. */
  | { readonly kind: "node"; readonly code: keyof typeof NODE_MESSAGES }
  /** The hub refused the picture of a page. */
  | { readonly kind: "picture"; readonly code: keyof typeof PICTURE_MESSAGES }
  /** The hub checks no code of this account before `retryAt`, in seconds since the Unix epoch (429). */
  | { readonly kind: "node_wait"; readonly retryAt: number }
  /** The hub refused a request about money. */
  | { readonly kind: "payment"; readonly code: PaymentRefusal }
  /** The hub refused a request about working together. */
  | { readonly kind: "collaboration"; readonly code: keyof typeof COLLABORATION_MESSAGES }
  /** Storage on this device failed. */
  | { readonly kind: "storage" }
  /** Anything else. The app has no better words for it. */
  | { readonly kind: "unexpected" }
  /**
   * A field of the profile breaks a rule. `retryAt` is when the handle can
   * change again, in seconds since the Unix epoch, if the hub said.
   */
  | {
      readonly kind: "field";
      readonly field: ProfileField;
      readonly code: FieldCode;
      readonly retryAt?: number;
    };

const FIELDS: Record<string, ProfileField> = {
  "/handle": "handle",
  "/display_name": "display_name",
  "/bio": "bio",
  "/links": "links",
  "/title": "title",
  "/legal_notice": "legal_notice",
};

const CLOCK_CODES = new Set(["expired", "not_yet_valid"]);

/** The refusals of an enrolment, a creation or a sign-in, that a retry of the same request gets again. */
const FINAL_CREATION_REFUSALS: readonly { status: number; code: string }[] = [
  { status: 409, code: "revoked" },
  { status: 409, code: "key_in_use" },
  { status: 409, code: "account_exists" },
  { status: 404, code: "unknown_account" },
];

/**
 * Which request failed, where that changes what the answer means.
 *
 * - `signed`: a signed request of a signed-in device.
 * - `creation`: the account creation, `POST /identity/accounts`.
 * - `sign_in`: the enrolment of this device with the recovery phrase,
 *   `POST /identity/accounts/{account}/certificates`.
 * - `post`: the publication of a post, `PUT /posts/{post_id}`, signed.
 * - `place`: where an own post shows, `PUT /posts/{post_id}/pages`, signed.
 * - `take_off`: taking a post off a page, `DELETE /posts/{post_id}/pages/{page}`, signed.
 * - `take_story_off`: taking a story off a project, `DELETE /stories/{story_id}/pages/{project}`, signed.
 * - `comment`: the sending of a comment, `PUT /comments/{comment_id}`, signed.
 * - `story`: the publication of a story, `PUT /stories/{story_id}`, signed.
 * - `complaint`: a complaint, `POST /moderation/complaints`, signed.
 * - `report`: a report, `POST /moderation/reports`, signed.
 * - `organisation`, `project`, `payment`, `collaboration`: any request of that module, signed.
 * - `node`: any request about the account's own computer, signed.
 * - `picture`: setting or removing the picture of a page, signed.
 */
export type ProblemContext =
  | "signed"
  | "creation"
  | "sign_in"
  | "post"
  | "place"
  | "take_off"
  | "take_story_off"
  | "comment"
  | "story"
  | "complaint"
  | "report"
  | "organisation"
  | "project"
  | "payment"
  | "collaboration"
  | "node"
  | "picture";

function isFieldCode(code: string): code is FieldCode {
  return FIELD_CODES.some((known) => known === code);
}

export function isPostTextCode(code: string): code is PostTextCode {
  return POST_TEXT_CODES.some((known) => known === code);
}

/** What an error from the API client means for the person. */
export function problemOf(error: ApiError, context?: ProblemContext): Problem {
  switch (error.kind) {
    case "network":
      return { kind: "unreachable" };
    case "response":
    case "redirect":
      return { kind: "server" };
    case "signature":
    case "request":
      return { kind: "unexpected" };
    case "problem": {
      const data = error.read();
      const code = data.code ?? "";
      // A 422 is about the story; the same codes in a 401 are about the request.
      if (context === "story" && error.status === 422 && CLOCK_CODES.has(code)) {
        return { kind: "story_stale" };
      }
      // A 401 is about the request, any other status about the connect code.
      if (context === "node" && error.status !== 401) {
        if (has(NODE_MESSAGES, code)) return { kind: "node", code };
        const retryAt = retryAtOf(data.headers.get("Retry-After"));
        if (error.status === 429 && retryAt !== undefined) return { kind: "node_wait", retryAt };
      }
      if (CLOCK_CODES.has(code)) return { kind: "clock" };
      if (error.status === 410 && code === "account_deleted") return { kind: "account_deleted" };
      if (code === DEVICE_PAUSED) return { kind: "device_paused" };
      if (code === ACCOUNT_CLOSED) return { kind: "account_closed" };
      if (code === ACCOUNT_SUSPENDED) {
        return { kind: "account_suspended", ...(data.until !== null && { until: data.until }) };
      }
      // Before the statuses: `website_check_busy` is a 503 that says what to do.
      if (context === "organisation" && has(PAGE_MESSAGES.organisation, code)) {
        return { kind: "organisation", code };
      }
      if (context === "payment" && has(PAYMENT_MESSAGES, code)) return { kind: "payment", code };
      if (context === "collaboration" && has(COLLABORATION_MESSAGES, code)) {
        return { kind: "collaboration", code };
      }
      if (context === "picture") {
        if (has(PICTURE_MESSAGES, code)) return { kind: "picture", code };
        // Every other fault of the file, whatever the hub calls it.
        if (error.status === 422) return { kind: "picture", code: "picture_dimensions" };
      }
      if (error.status >= 500) return { kind: "server" };
      if (error.status === 429 && code === "rate_limited") {
        // The hub's limits refill within minutes. A wait of more than a
        // day, or one too large to be a number, is not the hub's: the
        // sentence without a time shows then.
        const retryAt = retryAtOf(data.headers.get("Retry-After"));
        const soon = retryAt !== undefined && retryAt - Date.now() / 1000 <= 86_400;
        return { kind: "rate_limited", ...(soon && { retryAt }) };
      }
      if (context === "complaint") {
        if (error.status === 422 && code === "invalid_complaint" && data.pointer === "/explanation")
          return { kind: "complaint_text" };
        if (error.status === 404 && code === "decision_not_found") return { kind: "decision_gone" };
        if (error.status === 409 && code === "decision_taken_back")
          return { kind: "decision_gone" };
      }
      if (context === "report" && error.status === 403 && code === "reports_set_aside") {
        return { kind: "reports_set_aside" };
      }
      // Only messages can make a report too large: every other member has a limit of its own.
      if (context === "report" && error.status === 413) {
        return { kind: "report_field", field: "messages" };
      }
      if (context === "report" && error.status === 422 && code === "invalid_report") {
        const pointer = data.pointer ?? "";
        // `/messages/3` names one of them.
        const field = pointer.startsWith("/messages") ? "messages" : REPORT_FIELDS[pointer];
        if (field !== undefined) return { kind: "report_field", field };
      }
      if (context === "project" && has(PAGE_MESSAGES.project, code)) {
        return { kind: "project", code };
      }
      if (
        (context === "signed" ||
          context === "place" ||
          context === "take_off" ||
          context === "take_story_off" ||
          context === "complaint" ||
          context === "report" ||
          context === "organisation" ||
          context === "project" ||
          context === "node" ||
          context === "picture" ||
          context === "payment" ||
          context === "collaboration") &&
        error.status === 401 &&
        code === "wrong_signer"
      ) {
        return { kind: "device_not_accepted" };
      }
      if (context === "post") {
        // A post is signed twice: the request, and the post by the same
        // device key. Either refusal of the key means the hub no longer
        // accepts this device.
        if ((error.status === 401 || error.status === 403) && code === "wrong_signer") {
          return { kind: "device_not_accepted" };
        }
        if (error.status === 422 && isPostTextCode(code)) return { kind: "post_text", code };
        if (error.status === 409 && code === "post_deleted") return { kind: "post_deleted" };
      }
      if (context === "story") {
        if (error.status === 422 && isPostTextCode(code)) return { kind: "story_text", code };
        // The person may not publish for the organisation any more.
        if (code === "wrong_account" || code === "organisation_not_found") {
          return { kind: "voice", why: "role" };
        }
        if (code === "page_not_public") return { kind: "voice", why: "not_public" };
        if (code === "mention_refused") return { kind: "mention_refused" };
        if (code === "page_not_found") return { kind: "story_not_placed", why: "no_member" };
        if (code === "project_public") return { kind: "story_not_placed", why: "now_public" };
      }
      if (context === "comment" || context === "story") {
        // A comment and a story are signed twice, as a post is.
        if ((error.status === 401 || error.status === 403) && code === "wrong_signer") {
          return { kind: "device_not_accepted" };
        }
        if (error.status === 422 && isCommentTextCode(code)) return { kind: "comment_text", code };
        if (error.status === 409 && code === "too_many_waiting")
          return { kind: "too_many_waiting" };
      }
      if (context === "comment") {
        if (error.status === 409 && code === "comments_closed") return { kind: "comments_closed" };
        if (error.status === 409 && code === "followers_only") return { kind: code };
        if (error.status === 409 && code === "comment_not_allowed") return { kind: code };
        if (error.status === 409 && code === "comment_deleted") return { kind: "comment_deleted" };
        if (error.status === 409 && code === "not_replaceable") return { kind: "not_replaceable" };
        if (error.status === 404 && code === "comment_not_found")
          return { kind: "not_replaceable" };
      }
      if (error.status === 409 && (code === "like_not_allowed" || code === "follow_not_allowed")) {
        return { kind: code };
      }
      if (error.status === 409 && code === "following_limit_reached") {
        return { kind: "following_limit" };
      }
      if (error.status === 409 && code === "block_limit_reached") {
        return { kind: "block_limit" };
      }
      if (context === "creation" && error.status === 409 && code === "terms_not_current") {
        return { kind: "terms_changed" };
      }
      if (error.status === 403) {
        if (code === "sign_up_closed") return { kind: "sign_up_closed" };
        if (code === "invitation_unknown") return { kind: "invitation", why: "unknown" };
        if (code === "invitation_over") return { kind: "invitation", why: "over" };
      }
      if (
        (context === "creation" || context === "sign_in") &&
        FINAL_CREATION_REFUSALS.some((r) => r.status === error.status && r.code === code)
      ) {
        return context === "creation"
          ? { kind: "creation_refused" }
          : { kind: "sign_in", why: "refused" };
      }
      if (code === "sign_in_required") return { kind: "sign_in_required" };
      if (error.status === 404 && code === "unknown_account") return { kind: "unknown_account" };
      if (context === "place" && code === "page_not_found") {
        return { kind: "not_placed", why: "no_member" };
      }
      if (context === "place" && code === "page_not_public") {
        return { kind: "not_placed", why: "not_public" };
      }
      if (context === "place" && code === "project_public") {
        return { kind: "not_placed", why: "now_public" };
      }
      if (context === "place" && code === "project_opens_later" && data.until !== null) {
        return { kind: "not_placed", why: "opens_later", until: data.until };
      }
      if (context === "take_off" && code === "page_not_found") return { kind: "not_taken_off" };
      if (context === "take_story_off" && code === "page_not_found") {
        return { kind: "story_not_taken_off" };
      }
      if (error.status === 404 && code === "page_not_found") return { kind: "page_gone" };
      if (error.status === 404 && code === "post_not_found") return { kind: "post_gone" };
      if (error.status === 409 && (code === "topic_removed" || code === "area_removed")) {
        return { kind: code };
      }
      if (context === "report" && error.status === 404 && code === "comment_not_found") {
        return { kind: "comment_gone" };
      }
      if (error.status === 404 && code === "story_not_found") return { kind: "story_gone" };
      if (context === "report" && error.status === 404 && code === "profile_not_found") {
        return { kind: "profile_gone" };
      }
      if (context === "report" && error.status === 404 && code === "organisation_not_found") {
        return { kind: "organisation_gone" };
      }
      if (context === "report" && error.status === 404 && code === "project_not_found") {
        return { kind: "project_gone" };
      }
      if (context === "report" && error.status === 404 && code === "request_not_found") {
        return { kind: "request_gone" };
      }
      if (context === "report" && error.status === 404 && code === "conversation_not_found") {
        return { kind: "conversation_gone" };
      }
      const field = data.pointer === null ? undefined : FIELDS[data.pointer];
      if (field !== undefined && isFieldCode(code)) {
        const retryAt = retryAtOf(data.headers.get("Retry-After"));
        return { kind: "field", field, code, ...(retryAt !== undefined && { retryAt }) };
      }
      return { kind: "refused" };
    }
  }
}

/** What a refusal of the account export, `POST /identity/accounts/{account}/export`, means. */
export function problemOfExport(error: ApiError): Problem {
  if (
    error.kind === "problem" &&
    ((error.status === 409 && error.is("export_in_progress")) ||
      (error.status === 429 && error.is("export_busy")))
  ) {
    return { kind: "export_busy" };
  }
  if (
    error.kind === "response" &&
    (error.reason === "incomplete_export" || error.reason === "malformed_export")
  ) {
    return { kind: "export_failed" };
  }
  return problemOf(error, "signed");
}

/**
 * What a refusal of the account deletion, `POST
 * /identity/accounts/{account}/deletion`, means.
 */
export function problemOfDeletion(error: ApiError): Problem {
  if (error.kind === "problem" && error.status === 409 && error.is("account_busy")) {
    return { kind: "account_busy" };
  }
  if (error.kind === "problem" && error.is("device_too_new")) return { kind: "device_too_new" };
  return problemOf(error, "signed");
}

/**
 * Whether the hub can have deleted the account although a deletion ended in
 * `error`: there was no answer of its own, or it knows this device's key no
 * more. The deletion status tells.
 */
export function mayBeDeleted(error: ApiError): boolean {
  if (error.kind !== "problem") return true;
  return error.status >= 500 || error.is("wrong_signer") || error.is("account_deleted");
}

/**
 * Why `signInWithPhrase`, or the later try of the same sign-in, enrolled
 * nothing, or why the typed phrase opens no root key.
 */
export function problemOfSignIn(
  result:
    | Exclude<SignInResult, { readonly ok: true } | { readonly step: "account" }>
    | { readonly step: "other_root_key" },
): Problem {
  switch (result.step) {
    case "phrase":
      return { kind: "phrase", fault: result.fault };
    case "lookup":
      return problemOf(result.error);
    case "replaced":
      return { kind: "phrase_replaced", at: result.at };
    case "recovered":
      return { kind: "phrase_recovered", at: result.at };
    case "no_account":
    case "other_root_key":
    case "unverified":
    case "deleted":
      return { kind: "sign_in", why: result.step };
  }
}

/** Why the system's sheet gave nothing. */
export const problemOfPasskey = ({ reason }: PasskeyFailure): Problem => ({
  kind: "passkey",
  why: reason,
});

/** Why a passkey signed nobody in. */
export function problemOfOpening(result: NotOpened): Problem {
  return result.step === "read" ? problemOf(result.error) : { kind: "passkey", why: result.step };
}

export const isOtherTab = (problem: Problem): boolean =>
  problem.kind === "passkey" && problem.why === "other_tab";

/** Whether `error` is the one of the crypto package with this name. */
export function isNamed(error: unknown, name: string): boolean {
  return error instanceof Error && error.name === name;
}

/** `problem` of what `from` was to open, which speaks of a key file if it was one. */
export function problemWith(from: KeyFrom | null, problem: Problem): Problem {
  if (from === null || typeof from === "string" || !("name" in from)) return problem;
  const why = KEY_FILE_FAULTS.find((fault) => problem.kind === "passkey" && problem.why === fault);
  return why === undefined ? problem : { kind: "key_file", why };
}

/** What the hub says of a list of passkeys, and what else can go wrong with a signed request. */
export function problemOfOpeners(error: ApiError): Problem {
  if (error.kind === "problem") {
    // Another device or tab changed the list since it was read.
    if (error.is("broken_chain") || error.is("opener_not_found")) {
      return { kind: "passkey", why: "list_changed" };
    }
    if (error.is("opener_in_use")) return { kind: "passkey", why: "in_use" };
    if (error.is("device_too_new")) return { kind: "passkey", why: "too_new" };
    if (error.is("over_limit")) return { kind: "passkey", why: "full" };
  }
  return problemOf(error, "signed");
}

/** What the hub says of the address of the account, and what else can go wrong with a signed request. */
export function problemOfEmail(error: ApiError): Problem {
  if (error.kind === "problem") {
    if (error.is("email_unavailable")) return { kind: "email", why: "unavailable" };
    if (error.is("email_invalid")) return { kind: "email", why: "invalid" };
    if (error.is("email_code_wrong")) return { kind: "email", why: "code_wrong" };
    if (error.is("email_code_over")) return { kind: "email", why: "code_over" };
    if (error.is("device_too_new")) return { kind: "email", why: "too_new" };
    // Status 403: the key that signed is no longer the account's. With 401 it is the device's.
    const isOldKey = error.status === 403 && error.is("wrong_signer");
    if (isOldKey || error.is("broken_chain") || error.is("email_consent_wrong")) {
      return { kind: "email", why: "changed" };
    }
  }
  return problemOf(error, "signed");
}

/** Why the address was not read or sent. */
export function problemOfAddress(
  result: Extract<NotOwn, { readonly step: "read" | "unverified" | "not_signed_in" }>,
): Problem {
  switch (result.step) {
    case "read":
      return problemOfEmail(result.error);
    case "unverified":
      return { kind: "sign_in", why: "unverified" };
    case "not_signed_in":
      return { kind: "unexpected" };
  }
}

/** Why nobody was signed in from `side`, or `null` if the person left. */
export function problemOfApproval(result: NotApproved, side: "new" | "signed_in"): Problem | null {
  switch (result.step) {
    case "stopped":
      return null;
    case "read":
      return problemOf(result.error);
    case "code":
      return {
        kind: "approval",
        why: result.fault === "same_side" ? `both_${side}` : result.fault,
      };
    default:
      return { kind: "approval", why: result.step };
  }
}

/** Why the words or a passkey do not open the account of this device for an act. Nothing was done. */
export function problemOfOwnKey(
  result: NotOwn | OpenerEnds | Exclude<OpenRootKeyResult, { readonly ok: true }>,
): Problem {
  switch (result.step) {
    case "phrase":
    case "other_root_key":
      return problemOfSignIn(result);
    case "read":
      return problemOfOpeners(result.error);
    case "unverified":
      return { kind: "passkey", why: "not_done" };
    case "closed":
    case "other_account":
    case "opener_ends":
      return { kind: "passkey", why: result.step };
    case "not_signed_in":
      return { kind: "unexpected" };
  }
}

/** What an error from a search means. */
export function searchProblemOf(error: ApiError): Problem {
  if (error.kind === "problem" && error.status === 400) {
    if (error.is("query_too_short")) return { kind: "query_too_short" };
    if (error.is("malformed")) return { kind: "search_malformed" };
  }
  return problemOf(error);
}

/** Whether the hub refused the text of a search: the same text again gets the same answer. */
export const refusesText = ({ kind }: Problem) =>
  kind === "query_too_short" || kind === "search_malformed";

/** A `Retry-After` HTTP-date or delay in seconds, as seconds since the Unix epoch. */
function retryAtOf(header: string | null, now: number = Date.now()): number | undefined {
  if (header === null) return undefined;
  const trimmed = header.trim();
  if (/^\d+$/.test(trimmed)) return Math.floor(now / 1000) + Number(trimmed);
  const date = Date.parse(trimmed);
  return Number.isNaN(date) ? undefined : Math.floor(date / 1000);
}

/** What a thrown error means. Errors from storage come out as `storage`. */
export function problemOfThrown(error: unknown): Problem {
  if (error instanceof Error && error.name === "AcknowledgementError") return { kind: "server" };
  if (error instanceof Error && error.name === "StorageError") return { kind: "storage" };
  if (error instanceof Error && error.name === "NotConfirmedError") {
    return { kind: "passkey", why: "not_confirmed" };
  }
  return { kind: "unexpected" };
}

const HIGHLIGHT_MESSAGES = {
  full: "highlights.full",
  no_photo: "highlights.noPhoto",
  no_video: "highlights.noVideo",
  over: "highlights.over",
} as const;

const NOT_PLACED = {
  no_member: "places.error.member",
  not_public: "places.error.public",
  now_public: "places.error.nowPublic",
} as const satisfies Record<string, MessageId>;

const NOT_PUBLISHED = {
  no_member: "compose.error.noMember",
  not_public: "compose.error.notPublic",
  now_public: "compose.error.nowPublic",
} as const satisfies Record<string, MessageId>;

/** The message a screen shows for a problem, with its values. */
export function messageOf(problem: Problem): {
  id: MessageId;
  values?: Record<string, string | number | Date>;
} {
  switch (problem.kind) {
    case "unreachable":
      return { id: "problem.unreachable" };
    case "server":
      return { id: "problem.server" };
    case "clock":
      return { id: "problem.clock" };
    case "refused":
      return { id: "problem.refused" };
    case "sign_in_required":
      return { id: "problem.signInRequired" };
    case "signed_in_only":
      return { id: "visitor.signedInOnly" };
    case "rate_limited":
      return problem.retryAt === undefined
        ? { id: "problem.rateLimited" }
        : {
            id: "problem.rateLimitedIn",
            // Whole minutes from now, rounded up, and never less than one.
            values: {
              minutes: Math.max(1, Math.ceil((problem.retryAt * 1000 - Date.now()) / 60_000)),
            },
          };
    case "device_not_accepted":
      return { id: "problem.deviceNotAccepted" };
    case "device_paused":
      return { id: "problem.devicePaused" };
    case "creation_refused":
      return { id: "problem.creationRefused" };
    case "terms_changed":
      return { id: "problem.termsChanged" };
    case "invitation":
      return { id: `problem.invitation.${problem.why}` };
    case "sign_up_closed":
      return { id: "welcome.closed" };
    case "phrase":
      return problem.fault.kind === "wrong_word"
        ? { id: "signIn.error.wrong_word", values: { number: problem.fault.position } }
        : { id: `signIn.error.${problem.fault.kind}` };
    case "phrase_replaced":
      return { id: "signIn.error.replaced", values: { date: new Date(problem.at * 1000) } };
    case "phrase_recovered":
      return { id: "signIn.error.recovered", values: { date: new Date(problem.at * 1000) } };
    case "sign_in":
      return { id: `signIn.error.${problem.why}` };
    case "passkey":
      return { id: `passkey.error.${problem.why}` };
    case "key_file":
      return { id: `keyFile.error.${problem.why}` };
    case "email":
      return { id: `email.error.${problem.why}` };
    case "approval":
      return { id: `approval.error.${problem.why}` };
    case "account_deleted":
      return { id: "problem.accountDeleted" };
    case "account_closed":
      return { id: "problem.accountClosed" };
    case "reports_set_aside":
      return { id: "problem.reportsSetAside" };
    case "account_suspended":
      return problem.until === undefined
        ? { id: "problem.accountSuspended" }
        : {
            id: "problem.accountSuspendedUntil",
            values: { date: new Date(problem.until * 1000) },
          };
    case "unknown_account":
      return { id: "problem.unknownAccount" };
    case "following_limit":
      return { id: "problem.followingLimit" };
    case "block_limit":
      return { id: "problem.blockLimit" };
    case "post_deleted":
      return { id: "problem.postDeleted" };
    case "post_gone":
      return { id: "problem.postGone" };
    case "collection_gone":
      return { id: "problem.collectionGone" };
    case "topic_removed":
      return { id: "problem.topicRemoved" };
    case "area_removed":
      return { id: "problem.areaRemoved" };
    case "comment_gone":
      return { id: "report.commentGone" };
    case "story_gone":
      return { id: "report.storyGone" };
    case "profile_gone":
      return { id: "report.profileGone" };
    case "page_gone":
      return { id: "follow.pageGone" };
    case "not_placed":
      if (problem.why === "opens_later") {
        return {
          id: "places.error.opensLater",
          values: { date: new Date(problem.until * 1000) },
        };
      }
      return { id: NOT_PLACED[problem.why] };
    case "not_published":
      return { id: NOT_PUBLISHED[problem.why] };
    case "voice":
      return { id: `compose.error.voice.${problem.why}` };
    case "not_taken_off":
      return { id: "pagePost.notAllowed" };
    case "story_not_taken_off":
      return { id: "stories.project.notAllowed" };
    case "organisation_gone":
    case "project_gone":
      return { id: "report.organisationGone" };
    case "request_gone":
      return { id: "report.requestGone" };
    case "goes_on":
      return { id: "messages.goesOnElsewhere" };
    case "asks":
      return { id: "messages.asking.first" };
    case "came_back":
      return { id: "messages.cameBack.first" };
    case "conversation_gone":
      return { id: "report.messagesGone" };
    case "appeal_gone":
      return { id: "comments.appealGone" };
    case "export_busy":
      return { id: "problem.exportBusy" };
    case "export_failed":
      return { id: "problem.exportFailed" };
    case "account_busy":
      return { id: "problem.accountBusy" };
    case "device_too_new":
      return { id: "problem.deviceTooNew" };
    case "storage_full":
      return { id: "problem.storageFull" };
    case "highlight":
      return { id: HIGHLIGHT_MESSAGES[problem.why] };
    case "photos_not_kept":
      return { id: "problem.photosNotKept" };
    case "node_unreachable":
      return { id: "problem.nodeUnreachable" };
    case "node_refused":
      return { id: "problem.nodeRefused" };
    case "node_full":
      return { id: "problem.nodeFull" };
    case "node_photos_only":
      return { id: "problem.nodePhotosOnly" };
    case "bytes_altered":
      return { id: "problem.bytesAltered" };
    case "post_settling":
      return {
        id: "problem.postSettling",
        values: { minutes: Math.max(1, Math.ceil((problem.retryAt * 1000 - Date.now()) / 60_000)) },
      };
    case "backup":
      return problem.last === null
        ? { id: "problem.backup" }
        : { id: "problem.backupSince", values: { date: new Date(problem.last * 1000) } };
    case "post_text":
      return postTextMessage(problem.code);
    case "comment_text":
      return commentTextMessage(problem.code);
    case "message_text":
      return { id: "messages.error.text" };
    case "story_text":
    case "story_words":
      return storyTextMessage(problem.code);
    case "mention_refused":
      return { id: "storyWriter.mention.refused" };
    case "story_not_placed":
      return {
        id:
          problem.why === "no_member"
            ? "storyWriter.error.noMember"
            : "storyWriter.error.nowPublic",
      };
    case "story_stale":
      return { id: "storyWriter.error.stale" };
    case "story_over":
      return { id: "storyWriter.error.over" };
    case "story_photo":
      return { id: `storyWriter.photo.${problem.fault}` };
    case "story_video":
      return {
        id:
          problem.fault === "gone"
            ? "compose.recording.notHere"
            : `storyWriter.video.${problem.fault}`,
      };
    case "complaint_text":
      return { id: "complaint.error.text" };
    case "decision_gone":
      return { id: "complaint.error.gone" };
    case "report_field":
      return { id: REPORT_FIELD_MESSAGES[problem.field] };
    case "comments_closed":
      return { id: "comments.closed" };
    case "followers_only":
      return { id: "comments.followersOnly" };
    case "comment_not_allowed":
      return { id: "comments.error.notAllowed" };
    case "like_not_allowed":
      return { id: "like.notAllowed" };
    case "follow_not_allowed":
      return { id: "follow.notAllowed" };
    case "too_many_waiting":
      return { id: "comments.error.tooManyWaiting" };
    case "comment_deleted":
      return { id: "comments.error.deleted" };
    case "not_replaceable":
      return { id: "comments.error.notReplaceable" };
    case "costs_unreadable":
      // The web app gets the newest version when it loads again; a native
      // app only by an update.
      return { id: Platform.OS === "web" ? "costs.unreadableWeb" : "costs.unreadableApp" };
    case "query_too_short":
      return { id: "search.error.tooShort" };
    case "search_malformed":
      return { id: "search.error.malformed" };
    case "footprint_unreadable":
      return { id: Platform.OS === "web" ? "footprint.unreadableWeb" : "footprint.unreadableApp" };
    case "organisation":
      return { id: PAGE_MESSAGES.organisation[problem.code] };
    case "project":
      return { id: PAGE_MESSAGES.project[problem.code] };
    case "node":
      return { id: NODE_MESSAGES[problem.code] };
    case "picture":
      return { id: PICTURE_MESSAGES[problem.code] };
    case "node_wait":
      return { id: "computer.error.wait", values: { date: new Date(problem.retryAt * 1000) } };
    case "payment":
      return { id: PAYMENT_MESSAGES[problem.code] };
    case "collaboration":
      return { id: COLLABORATION_MESSAGES[problem.code] };
    case "storage":
      return { id: "problem.storage" };
    case "unexpected":
      return { id: "problem.unexpected" };
    case "field":
      return fieldMessage(problem.field, problem.code, problem.retryAt);
  }
}

const REPORT_FIELD_MESSAGES: Readonly<Record<ReportField, MessageId>> = {
  messages: "report.error.messages",
  explanation: "report.error.explanation",
  good_faith: "report.error.goodFaith",
  name: "report.error.name",
  email: "report.error.email",
};

/**
 * Whether the hub may hold what a request sent although no answer came: it
 * may have arrived before the connection or the hub failed. For a request
 * the hub answers again with its first result, sending again is safe.
 */
export function mayHaveArrived(problem: Problem): boolean {
  return problem.kind === "unreachable" || problem.kind === "server";
}

function fieldMessage(
  field: ProfileField,
  code: FieldCode,
  retryAt: number | undefined,
): { id: MessageId; values?: Record<string, string | number | Date> } {
  // These two have words of their own for every other refusal.
  if (field === "title" && code !== "check_mark") {
    return { id: code === "value_removed" ? "title.removed" : "title.error" };
  }
  if (field === "legal_notice" && code !== "check_mark") {
    return { id: code === "value_removed" ? "money.notice.removed" : "money.notice.error" };
  }
  switch (code) {
    case "check_mark":
      return { id: "profileForm.error.checkMark" };
    case "handle_taken":
      return { id: "profileForm.error.handleTaken" };
    case "handle_held":
      return { id: "profileForm.error.handleHeld" };
    case "handle_reserved":
      return { id: "profileForm.error.handleReserved" };
    case "handle_removed":
      return { id: "profileForm.error.handleRemoved" };
    case "value_removed":
      return {
        id:
          field === "links"
            ? "links.removed"
            : field === "bio"
              ? "profileForm.error.bioRemoved"
              : "profileForm.error.nameRemoved",
      };
    case "handle_change_too_soon":
      return retryAt === undefined
        ? { id: "profileForm.error.handleTooSoon" }
        : {
            id: "profileForm.error.handleTooSoonUntil",
            values: { date: new Date(retryAt * 1000) },
          };
    case "invalid_format":
      return { id: field === "links" ? "links.error" : "profileForm.error.handleFormat" };
    case "too_short":
      return {
        id:
          field === "handle"
            ? "profileForm.error.handleTooShort"
            : field === "display_name"
              ? "profileForm.error.nameEmpty"
              : "profileForm.error.bioInvalid",
      };
    case "too_long":
    case "cluster_too_long":
      return {
        id:
          field === "handle"
            ? "profileForm.error.handleTooLong"
            : field === "display_name"
              ? "profileForm.error.nameTooLong"
              : "profileForm.error.bioTooLong",
      };
    case "too_many_line_breaks":
      return { id: "profileForm.error.bioLineBreaks" };
    case "invalid_characters":
      return {
        id:
          field === "handle"
            ? "profileForm.error.handleFormat"
            : field === "display_name"
              ? "profileForm.error.nameCharacters"
              : "profileForm.error.bioCharacters",
      };
  }
}

export function postTextMessage(code: PostTextCode): { id: MessageId } {
  switch (code) {
    case "too_long":
      return { id: "compose.error.tooLong" };
    case "invalid_characters":
      return { id: "compose.error.characters" };
    case "not_normalized":
    case "invalid_format":
    case "unsupported_block":
      return { id: "compose.error.format" };
    case "cluster_too_long":
      return { id: "compose.error.cluster" };
  }
}

function commentTextMessage(code: CommentTextCode): { id: MessageId } {
  switch (code) {
    case "too_long":
      return { id: "comments.error.tooLong" };
    case "invalid_characters":
      return { id: "comments.error.characters" };
    case "not_normalized":
    case "invalid_format":
      return { id: "comments.error.format" };
    case "cluster_too_long":
      return { id: "comments.error.cluster" };
  }
}

function storyTextMessage(code: PostTextCode): { id: MessageId } {
  switch (code) {
    case "too_long":
      return { id: "storyWriter.error.tooLong" };
    case "invalid_characters":
      return { id: "storyWriter.error.characters" };
    case "not_normalized":
    case "invalid_format":
    case "unsupported_block":
      return { id: "storyWriter.error.format" };
    case "cluster_too_long":
      return { id: "storyWriter.error.cluster" };
  }
}
