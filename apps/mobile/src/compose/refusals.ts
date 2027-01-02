// Where a refusal of a post belongs on the composer, and in which words: at
// the text, at a photo or its alt text, or on the screen. The client core
// and the hub name the block at fault, counted from 0, or the originals by
// content id; the composer's blocks are its recording, its photos in order, then the text.

import type { MediaStoryRefusalCode, RetryReason } from "@whitespace/crypto";
import type { RecordingRefusal } from "../recordings/prepare";
import { collaborationRefusal, type PostTextCode, type Problem } from "../session/problems";

/** Why the hub did not take a photo of the post, in words a person can act on. */
export type PhotoFault =
  /** The copy carries location or personal metadata, or an orientation the hub refuses. */
  | "metadata"
  /** The hub could not read the copy as the type it states. */
  | "unreadable"
  /** Larger than the hub or the provider accepts. */
  | "too_large"
  /** The copy's pixels do not match the frame its block states. */
  | "shape";

export type ComposeProblem =
  | { readonly at: "text"; readonly problem: Problem }
  | { readonly at: "alt"; readonly photo: string; readonly code: PostTextCode }
  | { readonly at: "photo"; readonly photo: string; readonly fault: PhotoFault }
  | { readonly at: "recording"; readonly refusal: RecordingRefusal }
  | { readonly at: "screen"; readonly problem: Problem };

/** A photo or the recording of the post as a refusal can name it: its key in the draft and its content id. */
export type NamedPhoto = { readonly key: string; readonly contentId: string };

const TEXT_CODES: readonly PostTextCode[] = [
  "too_long",
  "invalid_characters",
  "not_normalized",
  "invalid_format",
  "cluster_too_long",
  "unsupported_block",
];

const PHOTO_FAULTS: Readonly<Record<string, PhotoFault>> = {
  image_location_metadata: "metadata",
  image_personal_metadata: "metadata",
  image_unsupported_orientation: "metadata",
  image_type_mismatch: "unreadable",
  image_truncated: "unreadable",
  image_trailing_data: "unreadable",
  image_malformed: "unreadable",
  scan_failed: "unreadable",
  media_type_not_supported: "unreadable",
  unknown_media_type: "unreadable",
  image_over_limit: "too_large",
  too_large: "too_large",
  over_limit: "too_large",
  aspect_mismatch: "shape",
};

/** Codes that only the video or the sound of a post gets. */
const RECORDING_REFUSALS: Readonly<Record<string, RecordingRefusal>> = {
  video_too_long: "too_long",
  video_too_large: "too_large",
  video_quality_too_high: "quality",
  video_unsupported_format: "codec",
  video_type_mismatch: "damaged",
  video_malformed: "damaged",
  video_not_clean_copy: "damaged",
  duration_mismatch: "damaged",
  unsupported_ratio: "shape",
  poster_missing: "no_picture",
  upload_too_slow: "too_slow",
  file_unreadable: "damaged",
  upload_without_parts: "no_parts",
};

/** Codes that are about the account or this device, whatever block they name. */
const SCREEN_PROBLEMS: Readonly<Record<string, Problem>> = {
  storage_full: { kind: "storage_full" },
  objects_missing: { kind: "photos_not_kept" },
  size_mismatch: { kind: "photos_not_kept" },
  hash_mismatch: { kind: "photos_not_kept" },
  node_unreachable: { kind: "node_unreachable" },
  node_refused: { kind: "node_refused" },
  node_full: { kind: "node_full" },
  node_photos_only: { kind: "node_photos_only" },
  device_not_accepted: { kind: "device_not_accepted" },
  device_paused: { kind: "device_paused" },
  device_clock: { kind: "clock" },
  post_deleted: { kind: "post_deleted" },
  too_many_highlights: { kind: "highlight", why: "full" },
  account_deleted: { kind: "account_deleted" },
  account_suspended: { kind: "account_suspended" },
  account_closed: { kind: "account_closed" },
  account_not_served: { kind: "refused" },
  bytes_altered: { kind: "bytes_altered" },
  delisted: { kind: "refused" },
  media_refused: { kind: "refused" },
  page_not_found: { kind: "not_published", why: "no_member" },
  page_not_public: { kind: "not_published", why: "not_public" },
  project_public: { kind: "not_published", why: "now_public" },
  wrong_account: { kind: "voice", why: "role" },
  voice_key_ended: { kind: "voice", why: "key" },
};

function isTextCode(code: string): code is PostTextCode {
  return TEXT_CODES.some((known) => known === code);
}

/**
 * Where a refusal with `code` belongs: the code of the client core's check,
 * the hub's problem code, or a code of `publishPost`. `block` and
 * `objects` name what is at fault, as the refusal gives them; `photos` are
 * the post's recording and photos in its order, so block `photos.length` is the text.
 */
export function placeOf(
  code: string,
  block: number | null,
  objects: readonly string[],
  photos: readonly NamedPhoto[],
): ComposeProblem {
  const screen = SCREEN_PROBLEMS[code];
  if (screen !== undefined) return { at: "screen", problem: screen };
  const refusal = RECORDING_REFUSALS[code];
  if (refusal !== undefined) return { at: "recording", refusal };
  const byBlock = block === null ? undefined : photos[block];
  const byObject = photos.find((photo) => objects.includes(photo.contentId));
  const photo = byBlock ?? byObject;
  if (isTextCode(code)) {
    if (photo !== undefined) return { at: "alt", photo: photo.key, code };
    return { at: "text", problem: { kind: "post_text", code } };
  }
  // The core refuses a text over its byte limit as malformed.
  if (code === "malformed" && photo === undefined && block === photos.length) {
    return { at: "text", problem: { kind: "post_text", code: "too_long" } };
  }
  const fault = PHOTO_FAULTS[code];
  if (fault !== undefined && photo !== undefined) return { at: "photo", photo: photo.key, fault };
  return { at: "screen", problem: collaborationRefusal(code) ?? { kind: "unexpected" } };
}

/**
 * What a refusal of a story with media means: `placeOf` for the one photo or
 * video it is, in the words of a story. `held` says that the core still
 * holds the signed story, which `expired` then ends for good.
 */
export function problemOfMediaStory(
  code: MediaStoryRefusalCode,
  held: boolean,
  medium: "photo" | "video",
): Problem {
  if (code === "expired") return { kind: held ? "story_over" : "story_stale" };
  if (code === "story_deleted") return { kind: "story_over" };
  if (code === "page_not_public") return { kind: "voice", why: "not_public" };
  if (code === "mention_refused") return { kind: "mention_refused" };
  if (code === "page_not_found") return { kind: "story_not_placed", why: "no_member" };
  if (code === "project_public") return { kind: "story_not_placed", why: "now_public" };
  const video = medium === "video";
  if (code === "storage_full") {
    return { kind: video ? "story_video" : "story_photo", fault: "no_room" };
  }
  // The hub's own switch for video stories is off.
  if (video && code === "unsupported_block") return { kind: "story_video", fault: "not_yet" };
  const placed = placeOf(code, 0, [], [{ key: "", contentId: "" }]);
  if (placed.at === "alt") return { kind: "story_text", code: placed.code };
  if (placed.at === "text" || placed.at === "screen") return placed.problem;
  if (video) {
    const why = placed.at === "recording" ? placed.refusal : null;
    return {
      kind: "story_video",
      fault: why === "too_slow" || why === "no_parts" ? why : "refused",
    };
  }
  return placed.at === "photo"
    ? { kind: "story_photo", fault: placed.fault }
    : { kind: "unexpected" };
}

/** The provider lost a file, or the account uploads to another provider now. */
const FILES_GONE = ["objects_missing", "size_mismatch", "hash_mismatch", "unsupported_location"];

/**
 * What a refusal of a story means that the other side of a collaboration
 * approved as a draft. Its files went up with the draft and never do again.
 */
export function problemOfApproved(code: MediaStoryRefusalCode, medium: "photo" | "video"): Problem {
  return FILES_GONE.includes(code)
    ? { kind: "collaboration", code: "draft_files_gone" }
    : problemOfMediaStory(code, false, medium);
}

/** Why something is not published yet, where nothing tries again by itself. */
export function problemOfRetry(reason: RetryReason): Problem {
  switch (reason) {
    case "network":
      return { kind: "unreachable" };
    case "rate_limited":
      return { kind: "rate_limited" };
    case "node_full":
      return { kind: "node_full" };
    case "node_off":
    case "node_slow":
      return { kind: "node_unreachable" };
    case "unavailable":
    case "upload_running":
    case "scan_pending":
    case "unexpected":
    case "in_flight":
      return { kind: "server" };
  }
}
