// What the case page says of a reported comment, for each page the post's
// list answers: found and verified, not verified, not in the list, past
// the pages one search reads, under a post that is gone, and a page that
// could not be read.

import { ApiNetworkError, ApiProblem } from "@whitespace/api-client";
import type { CommentPage, PublishedComment, VerifiedComment } from "@whitespace/crypto";
import { type Found, findComment, PAGES } from "../moderation/comment";

const ID = "02".repeat(33);
const WRITER = "5f".repeat(16);
const published = (commentIdText: string, accountText = WRITER): PublishedComment => ({
  comment: { commentIdText, accountText, text: "A reply." } as VerifiedComment,
  publishedAt: 1767225600,
});
const page = (
  comments: PublishedComment[],
  nextCursor: string | null,
  failedIds: string[] = [],
): CommentPage<PublishedComment> => ({
  ok: true,
  comments,
  failed: failedIds.length,
  failedIds,
  nextCursor,
});
const other = published("03".repeat(33));
const postGone = new ApiProblem(
  404,
  {
    type: "about:blank",
    title: null,
    detail: null,
    instance: null,
    pointer: null,
    block: null,
    objects: null,
    code: "post_not_found",
  },
  {},
  new Headers(),
);

test.each<[string, CommentPage<PublishedComment>[], Found, (string | null)[]]>([
  [
    "on the second page, verified as the writer's",
    [page([other], "c1"), page([published(ID)], null)],
    { kind: "found", comment: published(ID) },
    [null, "c1"],
  ],
  ["listed, but failing its checks", [page([other], null, [ID])], { kind: "unverified" }, [null]],
  [
    "verified as another account's",
    [page([published(ID, "6a".repeat(16))], null)],
    { kind: "unverified" },
    [null],
  ],
  [
    "not in a list that ends",
    [page([other], "c1"), page([], null)],
    { kind: "absent" },
    [null, "c1"],
  ],
  [
    "not in the pages one search reads",
    Array.from({ length: PAGES }, (_, n) => page([other], `c${n + 1}`)),
    { kind: "further", cursor: `c${PAGES}` },
    Array.from({ length: PAGES }, (_, n) => (n === 0 ? null : `c${n}`)),
  ],
  [
    "under a post the hub no longer serves",
    [{ ok: false, error: postGone }],
    { kind: "gone" },
    [null],
  ],
  [
    "behind a page that could not be read",
    [page([other], "c1"), { ok: false, error: new ApiNetworkError(false) }],
    { kind: "failed", refusal: "refusal.unreachable", cursor: "c1" },
    [null, "c1"],
  ],
])("a comment %s shows as such", async (_, pages, expected, cursors) => {
  const asked: (string | null)[] = [];
  const found = await findComment(
    async (cursor) => {
      asked.push(cursor);
      return pages[asked.length - 1] ?? page([], null);
    },
    ID,
    WRITER,
    null,
  );
  expect([found, asked]).toEqual([expected, cursors]);
});
