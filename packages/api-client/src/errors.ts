// The failures a call can end in. Each has a `kind`, so callers branch on it
// and, for a problem, on its code through `is`, never on a message.
//
// An error may be logged, shown in a crash report or sent to an error
// tracker. Such a tool may read own properties, walk the prototype chain and
// call every getter it finds, or call `toJSON`. So no error has a property,
// own or inherited, data or accessor, that holds text or headers from the hub
// or from a transport. Its properties hold only what the client sets from
// fixed words and numbers: the class name, `kind`, a fixed message, `status`
// as a number, `reason` from the client's own list, and booleans. Everything
// the hub sent, the problem code included, sits in a WeakMap and comes out
// only through a method, `read` or `is`, which no logger calls. The WeakMap
// works on every target platform, unlike private fields in some of them.
//
// An error keeps no underlying error (`cause`), because a platform error can
// quote a request body, a header or a response body.

import type { components } from "./generated/openapi.ts";

type ProblemSchema = components["schemas"]["Problem"];

/** Every member name the spec's `Problem` schema declares. */
const problemMembers = [
  "type",
  "title",
  "status",
  "detail",
  "instance",
  "code",
  "pointer",
  "block",
  "objects",
  "accounts",
  "until",
] as const;

// If the spec adds a member to `Problem`, this fails to compile until the list
// above and `parseProblem` know it.
type Missing = Exclude<keyof ProblemSchema, (typeof problemMembers)[number]>;
const allMembersListed: [Missing] extends [never] ? true : Missing = true;
void allMembersListed;

// Node calls a method under this key to inspect an object. Symbol.for needs no
// Node import, and other platforms ignore the method.
const inspectKey: unique symbol = Symbol.for("nodejs.util.inspect.custom");

/** The own fields an error may show when it is logged or serialised. */
const safeFields = ["kind", "status", "reason", "aborted", "followed"] as const;

/**
 * A status as a property may hold it: an integer from 0 to 999. Anything else,
 * which only a broken or hostile transport gives, becomes 0, so no text from
 * outside reaches a property or the message.
 */
function safeStatus(status: unknown): number {
  return typeof status === "number" && Number.isInteger(status) && status >= 0 && status <= 999
    ? status
    : 0;
}

function shown(error: Error): Record<string, unknown> {
  const fields: Record<string, unknown> = { name: error.name, message: error.message };
  for (const field of safeFields) {
    if (Object.hasOwn(error, field))
      fields[field] = (error as unknown as Record<string, unknown>)[field];
  }
  return fields;
}

/** The common base of the client's errors. It controls how an error shows itself. */
abstract class ApiErrorBase extends Error {
  /** What `JSON.stringify` writes: the safe fields only. */
  toJSON(): Record<string, unknown> {
    return shown(this);
  }

  /** What Node's `util.inspect` and `console.error` write: the stack and the safe fields. */
  [inspectKey](): string {
    const { name, message, ...fields } = shown(this);
    const head =
      typeof this.stack === "string" ? this.stack : `${String(name)}: ${String(message)}`;
    const lines = Object.entries(fields).map(
      ([key, value]) => `  ${key}: ${JSON.stringify(value)}`,
    );
    return lines.length === 0 ? head : `${head} {\n${lines.join(",\n")}\n}`;
  }
}

/** Sets the class name on the prototype, so instances carry no own `name`. */
function named(errorClass: { prototype: Error }, name: string): void {
  Object.defineProperty(errorClass.prototype, "name", {
    value: name,
    writable: true,
    configurable: true,
  });
}

/** What the hub sent with a problem, as `ApiProblem.read` returns it. */
export interface ProblemData {
  /** The stable error code, such as `expired`, or null if the hub sent none. */
  readonly code: string | null;
  /** The problem type URI, `about:blank` if the hub sent none. */
  readonly type: string;
  /** The short summary of the problem type, or null. */
  readonly title: string | null;
  /** The explanation of this occurrence, meant for a human, or null. */
  readonly detail: string | null;
  /** The URI of this occurrence, or null. */
  readonly instance: string | null;
  /**
   * The JSON Pointer to the member of the request body the problem is about,
   * such as `/handle`, or null if the problem is about no single member.
   */
  readonly pointer: string | null;
  /**
   * The index of the block of a post the problem is about, counted from 0, or
   * null if the problem is about no single block.
   */
  readonly block: number | null;
  /**
   * The content ids of the objects the problem is about, such as the objects
   * a provider reported absent, or null if the problem names none.
   */
  readonly objects: readonly string[] | null;
  /** The accounts the problem is about, 32 hex digits each, or null if the problem names none. */
  readonly accounts: readonly string[] | null;
  /** When a suspension ends, in seconds since the Unix epoch, or null if the problem names none. */
  readonly until: number | null;
  /** The members of the problem object that the spec does not declare. */
  readonly extensions: Record<string, unknown>;
  /** The response headers, for example `Date` to compare clocks. */
  readonly headers: Headers;
}

/** What the hub sent with an unusable response, as `ApiResponseError.read` returns it. */
export interface ResponseErrorData {
  /** The response headers. */
  readonly headers: Headers;
}

/** The members of a problem as `parseProblem` read them. */
export interface ProblemMembers {
  readonly type: string;
  readonly title: string | null;
  readonly detail: string | null;
  readonly instance: string | null;
  readonly pointer: string | null;
  readonly block: number | null;
  readonly objects: readonly string[] | null;
  readonly code: string | null;
  readonly accounts?: readonly string[] | null;
  readonly until?: number | null;
}

interface StoredProblem extends ProblemMembers {
  /** The extension members as JSON, so each read gets its own copy. */
  readonly extensions: string;
  readonly headers: Headers;
}

const storedProblems = new WeakMap<object, StoredProblem>();
const storedHeaders = new WeakMap<object, Headers>();

function storedProblem(problem: object): StoredProblem {
  const stored = storedProblems.get(problem);
  if (stored === undefined) throw new TypeError("Not an ApiProblem made by the client.");
  return stored;
}

/**
 * The hub answered with `application/problem+json` (RFC 9457).
 *
 * `status` is the HTTP status of the response, which RFC 9457 makes the
 * authoritative one. Everything else the hub sent, the code included, comes
 * out through methods: `is(code)` compares the code, and `read()` returns a
 * fresh object with every member and the headers. A logger reads properties
 * and calls getters and `toJSON`, never these methods, so it sees none of it.
 */
export class ApiProblem extends ApiErrorBase {
  readonly kind = "problem";
  readonly status: number;

  constructor(
    status: number,
    members: ProblemMembers,
    extensions: Record<string, unknown>,
    headers: Headers,
  ) {
    const safe = safeStatus(status);
    super(`The hub answered ${safe} with a problem.`);
    this.status = safe;
    storedProblems.set(this, {
      code: members.code,
      type: members.type,
      title: members.title,
      detail: members.detail,
      instance: members.instance,
      pointer: members.pointer,
      block: members.block,
      objects: members.objects === null ? null : Object.freeze([...members.objects]),
      accounts: members.accounts == null ? null : Object.freeze([...members.accounts]),
      until: members.until ?? null,
      extensions: JSON.stringify(extensions),
      headers,
    });
  }

  /** Whether the hub sent this code, such as `expired`. */
  is(code: string): boolean {
    const stored = storedProblem(this).code;
    return stored !== null && stored === code;
  }

  /**
   * What the hub sent: the members of the problem and the response headers.
   * Each call returns new objects, so changing them changes nothing here.
   */
  read(): ProblemData {
    const stored = storedProblem(this);
    return {
      code: stored.code,
      type: stored.type,
      title: stored.title,
      detail: stored.detail,
      instance: stored.instance,
      pointer: stored.pointer,
      block: stored.block,
      objects: stored.objects === null ? null : [...stored.objects],
      accounts: stored.accounts == null ? null : [...stored.accounts],
      until: stored.until ?? null,
      extensions: JSON.parse(stored.extensions) as Record<string, unknown>,
      headers: new Headers(stored.headers),
    };
  }
}
named(ApiProblem, "ApiProblem");

/** Why a response could not be used. */
export type ResponseErrorReason =
  /** An error status without an `application/problem+json` body. */
  | "not_a_problem"
  /** A problem body that is not a JSON object. */
  | "invalid_problem"
  /** A body that should be JSON but does not parse. */
  | "invalid_json"
  /** A success status that the spec does not list for this operation. */
  | "unexpected_status"
  /** A success body that the spec types as JSON but that is not. */
  | "unexpected_content_type"
  /**
   * A sealed export whose framing is wrong: not a sealed export, or bytes
   * after the chunk marked last. Discard what arrived.
   */
  | "malformed_export"
  /**
   * A sealed export that ended before the chunk marked last: the export
   * failed, ran past its deadline, or the connection broke. Discard what
   * arrived and ask for a new export.
   */
  | "incomplete_export"
  /** The caller's `onSealedBytes` threw. The rest of the body was not read. */
  | "export_callback_failed";

/**
 * The hub answered, but not with anything the spec allows. `read()` returns
 * the response headers. They come out only through that method, so a logger
 * does not see them.
 */
export class ApiResponseError extends ApiErrorBase {
  readonly kind = "response";
  readonly status: number;
  readonly reason: ResponseErrorReason;

  constructor(status: number, reason: ResponseErrorReason, headers: Headers) {
    const safe = safeStatus(status);
    super(`The hub answered ${safe} with an unusable response: ${reason}.`);
    this.status = safe;
    this.reason = reason;
    storedHeaders.set(this, headers);
  }

  /** What the hub sent: the response headers, as a new copy on each call. */
  read(): ResponseErrorData {
    const headers = storedHeaders.get(this);
    if (headers === undefined) throw new TypeError("Not an ApiResponseError made by the client.");
    return { headers: new Headers(headers) };
  }
}
named(ApiResponseError, "ApiResponseError");

/**
 * `fetch` rejected: no connection, a TLS failure, or the call was aborted.
 * The platform's error is not kept, as it can quote the request.
 */
export class ApiNetworkError extends ApiErrorBase {
  readonly kind = "network";
  /** True if the caller's `AbortSignal` ended the call. */
  readonly aborted: boolean;

  constructor(aborted: boolean) {
    super(aborted ? "The request was aborted." : "The request did not reach the hub.");
    this.aborted = aborted;
  }
}
named(ApiNetworkError, "ApiNetworkError");

/**
 * A signed request was answered with a redirect. The client asks `fetch` not
 * to follow redirects of signed requests, so the signature never travels to
 * another place than the one it was made for.
 *
 * `followed` is false when the redirect came back unfollowed: `status` is
 * then the 3xx status, or 0 where the platform hides the redirect (a
 * browser's opaque redirect). `followed` is true when the transport followed
 * the redirect although the client asked it not to: the signed request has
 * then already reached the other place, and `status` is the status of the
 * last response, which may itself be a 3xx.
 */
export class ApiRedirectError extends ApiErrorBase {
  readonly kind = "redirect";
  readonly status: number;
  readonly followed: boolean;

  constructor(status: number, followed: boolean) {
    super(
      followed
        ? "The transport followed a redirect of a signed request, which the client asked it not to do."
        : "The hub answered a signed request with a redirect, which the client does not follow.",
    );
    this.status = safeStatus(status);
    this.followed = followed;
  }
}
named(ApiRedirectError, "ApiRedirectError");

/** Why a signed request was not sent. */
export type SignatureErrorReason =
  /** The operation needs a signature and the client has no signer. */
  | "missing_signer"
  /** The signer threw or rejected. Its error is not kept. */
  | "signer_failed"
  /** The signer returned something that is not a base64url header value. */
  | "invalid_signature_value"
  /** The base URL is `http:` and the configuration does not allow signing over it. */
  | "cleartext_refused";

/** A signed request could not be signed. Nothing was sent. */
export class ApiSignatureError extends ApiErrorBase {
  readonly kind = "signature";
  readonly reason: SignatureErrorReason;

  constructor(reason: SignatureErrorReason) {
    super(`The request was not signed, so it was not sent: ${reason}.`);
    this.reason = reason;
  }
}
named(ApiSignatureError, "ApiSignatureError");

/** Why a request could not be built. */
export type RequestErrorReason =
  /** The path and method are not an operation of the spec. */
  | "unknown_operation"
  /** Reading the options threw, for example a getter or a `toString`. */
  | "invalid_options"
  /** The body cannot be serialised as JSON. */
  | "invalid_body"
  /** A path parameter is missing, empty, `.`, `..`, or has no UTF-8 form. */
  | "invalid_path_parameter"
  /** A query name or value has no UTF-8 form, such as a lone surrogate. */
  | "invalid_query_parameter"
  /** The path of the spec has characters outside the wire-safe form. */
  | "path_not_wire_safe"
  /**
   * The URL parser changed the path or the query, or left them outside the
   * wire-safe form, so what is sent would not be what was built.
   */
  | "path_changed";

/** The client could not build the request. Nothing was signed or sent. */
export class ApiRequestError extends ApiErrorBase {
  readonly kind = "request";
  readonly reason: RequestErrorReason;

  constructor(reason: RequestErrorReason) {
    super(`The request could not be built, so it was not sent: ${reason}.`);
    this.reason = reason;
  }
}
named(ApiRequestError, "ApiRequestError");

/**
 * The `code` of a signed request that the hub refuses, with 403, because a
 * moderator suspended the account until the problem's `until`. Every route
 * that publishes, follows or uploads answers it.
 */
export const ACCOUNT_SUSPENDED = "account_suspended";

/**
 * The `code` of a signed request that the hub refuses, with 403, because a
 * moderator closed the account. It has no end. The account still reads its
 * statements and notifications, contests decisions, exports and deletes.
 */
export const ACCOUNT_CLOSED = "account_closed";

/**
 * The `code` of a signed request that the hub refuses, with 403, because
 * another device of the account blocked the one that signed it. It ends when
 * the block signs that device out, or when the device replaces the recovery
 * words. Reading the account's keys and replacing the words stay open to it.
 */
export const DEVICE_PAUSED = "device_paused";

/**
 * Every `code` the hub's media module sends, in the order of
 * `crates/modules/media/src/error.rs`. A test checks the list against that
 * file, so a code that changes there changes here in the same commit.
 */
export const mediaProblemCodes = [
  "malformed",
  "over_limit",
  "unknown_version",
  "unknown_critical_extension",
  "unsupported_algorithm",
  "wrong_structure_type",
  "unknown_media_type",
  "wrong_signer",
  "bad_signature",
  "wrong_audience",
  "wrong_account",
  "not_yet_valid",
  "expired",
  "size_mismatch",
  "hash_mismatch",
  "rate_limited",
  "manifest_id_mismatch",
  "unsupported_location",
  "objects_missing",
  "storage_full",
  "manifest_deleted",
  "manifest_not_found",
  "not_found",
  "manifest_in_use",
  "hosted_storage_off",
  "unavailable",
  "relay_off",
  "account_deleted",
  "delisted",
  "media_type_not_supported",
  "image_type_mismatch",
  "image_over_limit",
  "image_truncated",
  "image_trailing_data",
  "image_malformed",
  "image_unsupported_orientation",
  "image_location_metadata",
  "image_personal_metadata",
  "address_not_allowed",
  "node_unreachable",
  "node_mismatch",
  "node_refused",
  "node_full",
  "node_check_failed",
  "node_conflict",
  "nodes_closed",
  "node_photos_only",
  "scan_not_found",
  "scan_pending",
  "scan_failed",
  "video_too_long",
  "video_too_large",
  "video_quality_too_high",
  "video_unsupported_format",
  "video_type_mismatch",
  "video_malformed",
  "video_not_clean_copy",
  "picture_dimensions",
  "picture_removed",
  "not_a_member",
  "attachment_not_found",
  "backup_not_found",
] as const;

/** A `code` of the media module, for `POST /media/grants`, `/media/manifests/...`, `/media/scans/...`, `/media/nodes`, `/media/attachments`, `/media/backups` and the relay. */
export type MediaProblemCode = (typeof mediaProblemCodes)[number];

/**
 * Every `code` the hub's posts module sends, in the order of
 * `crates/modules/posts/src/error.rs`, checked against it by a test.
 */
export const postProblemCodes = [
  "malformed",
  "over_limit",
  "unknown_version",
  "unknown_critical_extension",
  "unsupported_algorithm",
  "wrong_structure_type",
  "wrong_signer",
  "bad_signature",
  "not_yet_valid",
  "wrong_account",
  "manifest_mismatch",
  "expired",
  "expiring_manifest",
  "unknown_source",
  "media_mismatch",
  "unsupported_block",
  "invalid_characters",
  "not_normalized",
  "invalid_format",
  "cluster_too_long",
  "too_long",
  "unused_media",
  "aspect_mismatch",
  "media_not_scanned",
  "media_refused",
  "duration_mismatch",
  "unsupported_ratio",
  "poster_missing",
  "post_id_mismatch",
  "post_deleted",
  "page_not_public",
  "project_public",
  "draft_not_approved",
  "project_opens_later",
  "partnership_not_running",
  "shared_draft_changed",
  "shared_draft_gone",
  "missing_partnership_label",
  "too_many_highlights",
  "page_not_found",
  "post_not_found",
  "topic_removed",
  "area_removed",
  "collection_not_found",
  "collection_changed",
  "collection_ended",
  "too_many_collections",
  "post_unfit",
  "same_account",
  "invalid_end",
  "invalid_words",
  "invalid_cursor",
  "invalid_limit",
  "account_deleted",
] as const;

/** A `code` of the posts module, for `/posts/...`. */
export type PostProblemCode = (typeof postProblemCodes)[number];

/**
 * Every `code` the hub's comments module sends, in the order of
 * `crates/modules/comments/src/error.rs`, checked against it by a test.
 */
export const commentProblemCodes = [
  "malformed",
  "over_limit",
  "unknown_version",
  "unknown_critical_extension",
  "unsupported_algorithm",
  "wrong_structure_type",
  "wrong_signer",
  "bad_signature",
  "not_yet_valid",
  "wrong_account",
  "invalid_characters",
  "not_normalized",
  "invalid_format",
  "cluster_too_long",
  "too_long",
  "unreviewed_extension",
  "comment_id_mismatch",
  "comment_deleted",
  "not_replaceable",
  "too_many_waiting",
  "comments_closed",
  "followers_only",
  "comment_not_allowed",
  "comment_not_found",
  "post_not_found",
  "invalid_cursor",
  "invalid_limit",
  "account_deleted",
] as const;

/** A `code` of the comments module, for `/comments/...`. */
export type CommentProblemCode = (typeof commentProblemCodes)[number];

/**
 * Every `code` the hub's staff module sends, in the order of
 * `crates/modules/staff/src/error.rs`, checked against it by a test.
 */
export const staffProblemCodes = [
  "not_staff",
  "not_yet_valid",
  "expired",
  "replayed",
  "missing_permission",
  "malformed",
  "not_found",
  "key_unavailable",
  "member_revoked",
  "last_owner",
] as const;

/**
 * A `code` of a staff request, for `/staff/...` and every route that takes one.
 * The first five can answer any staff request; the rest only the staff routes.
 */
export type StaffProblemCode = (typeof staffProblemCodes)[number];

/**
 * Every `code` of the operations service's own, in the order of `Code` in
 * `bins/ws-ops/src/problems.rs`, checked against it by a test. Its routes also
 * answer the first five of `staffProblemCodes`.
 */
export const opsProblemCodes = [
  "token_refused",
  "provider_rate_limited",
  "provider_unavailable",
  "provider_answer_unusable",
  "servers_changed",
] as const;

/** A `code` of the operations service, for `/ops/...`. */
export type OpsProblemCode = (typeof opsProblemCodes)[number];

/**
 * Every `code` an action of the operations service answers beyond
 * `opsProblemCodes`, in the order of `ActionCode` in `bins/ws-ops/src/problems.rs`,
 * checked against it by a test. A read of the load answers `server_not_found` too.
 */
export const opsActionProblemCodes = [
  "actions_off",
  "server_not_found",
  "server_not_declared",
  "server_busy",
  "token_read_only",
] as const;

/** A `code` of an action of the operations service, such as a reboot. */
export type OpsActionProblemCode = (typeof opsActionProblemCodes)[number];

/**
 * Every `code` a read of a reboot of the operations service answers beyond
 * `opsProblemCodes`, in the order of `ReadCode` in `bins/ws-ops/src/problems.rs`,
 * checked against it by a test.
 */
export const opsReadProblemCodes = ["action_not_found", "read_too_soon"] as const;

/** A `code` of a read of a reboot of the operations service. */
export type OpsReadProblemCode = (typeof opsReadProblemCodes)[number];

/**
 * Every `code` the hub's stories module sends, in the order of
 * `crates/modules/stories/src/error.rs`, checked against it by a test.
 */
export const storyProblemCodes = [
  "malformed",
  "over_limit",
  "unknown_version",
  "unknown_critical_extension",
  "unsupported_algorithm",
  "wrong_structure_type",
  "unsupported_block",
  "wrong_signer",
  "bad_signature",
  "wrong_account",
  "not_yet_valid",
  "expired",
  "manifest_mismatch",
  "unknown_source",
  "media_mismatch",
  "lasting_manifest",
  "expiring_manifest",
  "invalid_characters",
  "not_normalized",
  "invalid_format",
  "cluster_too_long",
  "too_long",
  "aspect_mismatch",
  "unused_media",
  "media_not_scanned",
  "media_refused",
  "poster_missing",
  "duration_mismatch",
  "video_too_long",
  "story_id_mismatch",
  "story_deleted",
  "page_not_public",
  "project_public",
  "mention_refused",
  "draft_not_approved",
  "project_opens_later",
  "partnership_not_running",
  "missing_partnership_label",
  "story_not_found",
  "page_not_found",
  "account_deleted",
] as const;

/** A `code` of the stories module, for `/stories/...`. */
export type StoryProblemCode = (typeof storyProblemCodes)[number];

/**
 * Every `code` the hub's costs module sends, in the order of
 * `crates/modules/costs/src/error.rs`, checked against it by a test.
 */
export const costProblemCodes = [
  "malformed",
  "invalid_day",
  "invalid_limit",
  "invalid_month",
  "account_deleted",
  "invalid_entry",
  "entry_conflict",
] as const;

/**
 * A `code` of the costs module, for `/costs/...`. The staff routes
 * `POST /costs/entries` and `GET /costs/entries` also answer the first five of
 * `staffProblemCodes`.
 */
export type CostProblemCode = (typeof costProblemCodes)[number];

/**
 * Every `code` the hub's moderation module sends, in the order of
 * `crates/modules/moderation/src/error.rs`, checked against it by a test.
 */
export const moderationProblemCodes = [
  "malformed",
  "invalid_report",
  "invalid_cursor",
  "post_not_found",
  "case_not_found",
  "account_deleted",
  "invalid_decision",
  "case_closed",
  "invalid_complaint",
  "decision_not_found",
  "complaint_not_found",
  "complaint_decided",
  "own_decision",
  "reversal_not_built",
  "comment_not_found",
  "cannot_publish",
  "no_prior_warning",
  "no_repeated_breaches",
  "no_prior_suspension",
  "suspension_not_running",
  "story_not_found",
  "image_not_found",
  "profile_not_found",
  "organisation_not_found",
  "project_not_found",
  "request_not_found",
  "report_not_found",
  "year_not_counted",
  "year_not_over",
  "reports_set_aside",
  "invalid_order",
  "order_entered",
  "order_not_found",
  "order_undecided",
  "order_silent",
  "nobody_to_tell",
  "case_changed",
  "known_image",
  "conversation_not_found",
  "messages_not_found",
  "nothing_to_take_back",
  "complaint_open",
  "order_holds",
  "owner_only",
  "decision_taken_back",
] as const;

/**
 * A `code` of the moderation module, for `/moderation/...`. The staff routes
 * also answer the first five of `staffProblemCodes`.
 */
export type ModerationProblemCode = (typeof moderationProblemCodes)[number];

/**
 * Every `code` the hub's notifications module sends, in the order of
 * `crates/modules/notifications/src/error.rs`, checked against it by a test.
 */
export const notificationProblemCodes = [
  "malformed",
  "invalid_cursor",
  "push_kind_unavailable",
  "push_address_refused",
  "revoked",
] as const;

/** A `code` of the notifications module, for `/notifications/...`. */
export type NotificationProblemCode = (typeof notificationProblemCodes)[number];

/**
 * Every `code` the hub's projects module sends, in the order of
 * `crates/modules/projects/src/error.rs`, checked against it by a test.
 */
export const projectProblemCodes = [
  "malformed",
  "invalid_cursor",
  "invalid_limit",
  "name_too_short",
  "name_too_long",
  "name_bad_characters",
  "name_check_mark",
  "description_too_long",
  "description_bad_characters",
  "too_many_line_breaks",
  "invalid_links",
  "project_limit_reached",
  "not_found",
  "account_deleted",
  "forbidden",
  "cannot_invite_account",
  "already_a_member",
  "invitation_limit_reached",
  "invitation_not_found",
  "invalid_role",
  "last_owner",
  "project_archived",
  "part_open",
  "words_changed",
  "project_public",
  "page_not_public",
  "not_a_member",
  "named_limit_reached",
  "entry_limit_reached",
  "projects_closed",
] as const;

/** A `code` of the projects module, for `/projects/...`. */
export type ProjectProblemCode = (typeof projectProblemCodes)[number];

/**
 * Every `code` the hub's collaborations module sends: its own, in the order of
 * `crates/modules/collaborations/src/error.rs`, then those of a signature under
 * the terms, in the order of `crates/ws-protocol/src/error.rs`. A test checks both.
 */
export const collaborationProblemCodes = [
  "malformed",
  "invalid_cursor",
  "invalid_limit",
  "invalid_title",
  "invalid_brief",
  "account_deleted",
  "post_not_found",
  "not_reachable",
  "asked_recently",
  "request_open",
  "open_request_limit_reached",
  "daily_request_limit_reached",
  "request_not_found",
  "request_answered",
  "request_removed",
  "invalid_terms",
  "invalid_note",
  "terms_changed",
  "version_limit_reached",
  "last_day_passed",
  "part_not_found",
  "draft_not_found",
  "draft_waits",
  "draft_changed",
  "no_rounds_left",
  "part_live",
  "missing_partnership_label",
  "draft_used",
  "figures_agreed",
  "page_not_public",
  "not_a_member",
  "thread_people_limit_reached",
  "paid_work_closed",
  "price_fixed",
  "part_not_paid",
  "part_disputed",
  "part_open",
  "part_objected",
  "cannot_object",
  "objection_not_found",
  "objection_closed",
  "objection_waits",
  "partnership_not_found",
  "month_not_found",
  "month_open",
  "over_limit",
  "unknown_version",
  "unknown_critical_extension",
  "unsupported_algorithm",
  "wrong_structure_type",
  "wrong_signer",
  "bad_signature",
  "not_yet_valid",
  "terms_mismatch",
  "wrong_account",
] as const;

/** A `code` of the collaborations module, for `/collaborations/...`. */
export type CollaborationProblemCode = (typeof collaborationProblemCodes)[number];

/**
 * Every `code` the hub's organisations module sends, in the order of
 * `crates/modules/organisations/src/error.rs`, checked against it by a test.
 */
export const organisationProblemCodes = [
  "malformed",
  "invalid_cursor",
  "invalid_limit",
  "query_too_short",
  "name_too_short",
  "name_too_long",
  "name_bad_characters",
  "name_check_mark",
  "description_too_long",
  "description_bad_characters",
  "too_many_line_breaks",
  "invalid_links",
  "organisation_limit_reached",
  "not_found",
  "account_deleted",
  "forbidden",
  "cannot_invite_account",
  "already_a_member",
  "invitation_limit_reached",
  "invitation_not_found",
  "invalid_role",
  "last_owner",
  "invalid_legal_entity",
  "invalid_legal_address",
  "invalid_legal_contact",
  "invalid_website",
  "legal_notice_missing",
  "words_changed",
  "website_missing",
  "website_changed",
  "website_held",
  "website_unproven",
  "website_too_new",
  "website_unreachable",
  "website_redirects",
  "website_file_missing",
  "website_file_too_large",
  "website_file_wrong",
  "website_check_busy",
  "invalid_draft",
  "draft_not_found",
  "draft_changed",
  "draft_limit_reached",
  "draft_photos_missing",
  "voices_closed",
] as const;

/** A `code` of the organisations module, for `/organisations/...`. */
export type OrganisationProblemCode = (typeof organisationProblemCodes)[number];

/**
 * Every `code` of the hub's payments module for an account, in the order of
 * `crates/modules/payments/src/error.rs`, checked against it by a test.
 */
export const paymentProblemCodes = [
  "malformed",
  "account_deleted",
  "payments_off",
  "words_outdated",
  "terms_not_current",
  "country_not_supported",
  "country_fixed",
  "not_started",
  "provider_unavailable",
  "amount_too_small",
  "cannot_receive",
  "support_limit_reached",
  "payment_id_taken",
  "support_closed",
  "payment_not_found",
  "action_id_taken",
  "action_not_possible",
  "project_not_found",
  "not_the_owner",
  "not_a_member",
  "split_changed",
  "goal_open",
  "goal_ended",
  "goal_words_invalid",
  "goal_words_removed",
  "nothing_shown",
  "paid_work_closed",
  "part_not_found",
  "part_paid",
  "parts_limit_reached",
  "month_not_over",
  "payer_not_set_up",
] as const;

/** A `code` of the payments module, for every route under `/payments` but the webhook. */
export type PaymentProblemCode = (typeof paymentProblemCodes)[number];

/** Codes the messaging module returns: its own, those of `ws-mls`, those of a certificate. */
export const messagingProblemCodes = [
  "malformed",
  "account_deleted",
  "invalid_key_package",
  "batch_too_large",
  "device_package_limit_reached",
  "too_many_devices",
  "direct_chat_full",
  "not_reachable",
  "fell_behind",
  "welcome_not_found",
  "not_founder",
  "account_left",
  "thread_exists",
  "already_replaced",
  "thread_closed",
  "over_limit",
  "epoch_conflict",
  "forbidden_proposal",
  "stale_epoch",
  "future_epoch",
  "group_full",
  "not_a_member",
  "post_quantum_guard",
  "unknown_version",
  "unknown_critical_extension",
  "unsupported_algorithm",
  "wrong_structure_type",
  "wrong_signer",
  "bad_signature",
  "not_yet_valid",
  "wrong_account",
] as const;

/** A `code` of the messaging module, for `/messaging/...`. */
export type MessagingProblemCode = (typeof messagingProblemCodes)[number];

/**
 * The code of `problem` if it is one of `codes`, otherwise null: a code
 * this client does not know, such as one a newer hub sends, or none.
 */
export function knownCode<C extends string>(problem: ApiProblem, codes: readonly C[]): C | null {
  return codes.find((code) => problem.is(code)) ?? null;
}

/** Every way a call can fail. Switch on `kind`. */
export type ApiError =
  | ApiProblem
  | ApiResponseError
  | ApiNetworkError
  | ApiRedirectError
  | ApiSignatureError
  | ApiRequestError;

export function isApiError(error: unknown): error is ApiError {
  return error instanceof ApiErrorBase;
}

function stringOrNull(value: unknown): string | null {
  return typeof value === "string" ? value : null;
}

/** A block index, or the end of a suspension, as the spec has them: an integer from 0 to 2^32 - 1. */
function indexOrNull(value: unknown): number | null {
  return typeof value === "number" && Number.isInteger(value) && value >= 0 && value <= 0xffffffff
    ? value
    : null;
}

/** A list of strings, or null for anything else or a list with a non-string. */
function stringsOrNull(value: unknown): readonly string[] | null {
  return Array.isArray(value) && value.every((item) => typeof item === "string")
    ? [...(value as string[])]
    : null;
}

/**
 * Reads a problem object. Returns undefined if `body` is not a JSON object.
 *
 * Each member is read on its own. A member of the wrong type is ignored, as
 * RFC 9457 section 3.1 says: a `type` that is not a string becomes
 * `about:blank`, `title`, `detail`, `instance`, `pointer` and `code`
 * become null, and so does a `block` or `until` that is not a whole number
 * from 0 and an `objects` or `accounts` that is not a list of strings.
 * The `status` member is not read at all: the HTTP status is the status.
 */
export function parseProblem(
  status: number,
  body: unknown,
  headers: Headers,
): ApiProblem | undefined {
  if (typeof body !== "object" || body === null || Array.isArray(body)) return undefined;
  const record = body as { readonly [K in (typeof problemMembers)[number]]?: unknown };
  const type = typeof record.type === "string" ? record.type : "about:blank";
  const members: ProblemMembers = {
    type,
    title: stringOrNull(record.title),
    detail: stringOrNull(record.detail),
    instance: stringOrNull(record.instance),
    pointer: stringOrNull(record.pointer),
    block: indexOrNull(record.block),
    objects: stringsOrNull(record.objects),
    accounts: stringsOrNull(record.accounts),
    until: indexOrNull(record.until),
    code: stringOrNull(record.code),
  };
  // Object.fromEntries defines own properties, so a member named __proto__
  // stays a plain member and does not change the object's prototype.
  const extensions = Object.fromEntries(
    Object.entries(body).filter(([key]) => !problemMembers.some((member) => member === key)),
  );
  return new ApiProblem(status, members, extensions, headers);
}
