// Finding the reported comment of a comment case in the post's public list
// of comments, page by page. The hub has a staff read of a case's comment
// (`GET /moderation/cases/{case_id}/comment`), which this version does
// not use yet. Each page arrives verified (`readPostComments` of
// `@whitespace/crypto`); this decides what the page says of the comment.

import type { CommentPage, PublishedComment } from "@whitespace/crypto";
import { type Refusal, refusalOf } from "../staff/refusal";

/**
 * How many pages one search reads before it asks the moderator to look
 * further, and how many comments a page holds: 4 pages of the hub's most,
 * 50, find a comment among the first 200, and cost 4 requests of the
 * public read class, whose budget is 6000 a minute (root README, "Rate
 * limits").
 */
export const PAGES = 4;
export const PAGE_SIZE = 50;

/** What a search found. */
export type Found =
  | { readonly kind: "found"; readonly comment: PublishedComment }
  /** The hub listed the comment, and it does not verify as the writer's. */
  | { readonly kind: "unverified" }
  /** The list ended without it. */
  | { readonly kind: "absent" }
  /** The hub serves no post with this id, and so none of its comments. */
  | { readonly kind: "gone" }
  /** `PAGES` pages did not hold it, and the list goes on from `cursor`. */
  | { readonly kind: "further"; readonly cursor: string }
  /** A page could not be read; a retry starts again at `cursor`. */
  | { readonly kind: "failed"; readonly refusal: Refusal; readonly cursor: string | null };

/**
 * Reads up to `PAGES` pages from `cursor` with `read`, until one holds the
 * comment `commentId` of the account `writer` (hex), the list ends or
 * the hub answers that it serves no such post.
 */
export async function findComment(
  read: (cursor: string | null) => Promise<CommentPage<PublishedComment>>,
  commentId: string,
  writer: string,
  cursor: string | null,
): Promise<Found> {
  let at = cursor;
  for (let page = 0; page < PAGES; page += 1) {
    const answer = await read(at);
    if (!answer.ok) {
      // No retry changes this answer, so it is not a failure to read.
      if (answer.error.kind === "problem" && answer.error.is("post_not_found")) {
        return { kind: "gone" };
      }
      return { kind: "failed", refusal: refusalOf(answer.error), cursor: at };
    }
    const found = answer.comments.find(({ comment }) => comment.commentIdText === commentId);
    if (found !== undefined) {
      return found.comment.accountText === writer
        ? { kind: "found", comment: found }
        : { kind: "unverified" };
    }
    if (answer.failedIds.includes(commentId)) return { kind: "unverified" };
    if (answer.nextCursor === null) return { kind: "absent" };
    at = answer.nextCursor;
  }
  return at === null ? { kind: "absent" } : { kind: "further", cursor: at };
}
