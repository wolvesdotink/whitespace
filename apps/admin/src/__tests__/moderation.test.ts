import { ApiNetworkError } from "@whitespace/api-client";
import type { PostBlock, PostRead, VerifiedPost } from "@whitespace/crypto";
import { ADMIN_MESSAGES } from "@whitespace/i18n/admin";
import { createIntl } from "react-intl";
import {
  type CaseSummary,
  type ContentRef,
  caseRow,
  commentAbsent,
  type Decision,
  plain,
  postNotice,
  postParts,
} from "../moderation/words";

const intl = createIntl({ locale: "en", timeZone: "UTC", messages: ADMIN_MESSAGES.en });

function summary(report_count: number, illegal: boolean, kind = "post"): CaseSummary {
  const comment_id = kind === "comment" ? "02".repeat(33) : null;
  return {
    case_id: "9a3e8d7b41c2a6e0f1d2c3b4a5965f0c",
    content: { author: "5f".repeat(16), post_id: "01".repeat(33), comment_id, kind } as ContentRef,
    opened_at: 1767225600,
    report_count,
    illegal,
  };
}

test.each([
  [
    "one report on the guideline",
    summary(1, false),
    "Post. Opened Jan 1, 2026, 12:00 AM. 1 report.",
  ],
  [
    "two reports on the guideline",
    summary(2, false),
    "Post. Opened Jan 1, 2026, 12:00 AM. 2 reports.",
  ],
  [
    "one illegal report",
    summary(1, true),
    "Post. Opened Jan 1, 2026, 12:00 AM. 1 report, which says illegal.",
  ],
  [
    "three reports, one illegal",
    summary(3, true),
    "Post. Opened Jan 1, 2026, 12:00 AM. 3 reports, at least one says illegal.",
  ],
  [
    "a report of a comment",
    summary(1, false, "comment"),
    "Comment. Opened Jan 1, 2026, 12:00 AM. 1 report.",
  ],
  [
    "a report of a kind this version does not know",
    summary(1, false, "profile"),
    "Of a kind this version cannot show. Opened Jan 1, 2026, 12:00 AM. 1 report.",
  ],
])("the queue's row of a case with %s says what the queue knows", (_, row, expected) => {
  expect(caseRow(intl, row)).toBe(expected);
});

// The hub sends the closed sets in lowercase, whatever api/openapi.json says.
const removed = { outcome: "removed", withheld: true } as unknown as Decision;
const noAction = { outcome: "no_action" } as unknown as Decision;
const verified: PostRead = { kind: "verified", post: {} as VerifiedPost, delisted: [] };

test.each<[string, PostRead, Decision | null, boolean, string | null]>([
  ["a verified post", verified, null, false, null],
  [
    "a post the hub no longer serves, in an open case",
    { kind: "not_found" },
    null,
    false,
    "case.post_not_found",
  ],
  [
    "a post the hub no longer serves, after no action",
    { kind: "not_found" },
    noAction,
    false,
    "case.post_not_found",
  ],
  ["a post this case removed", { kind: "not_found" }, removed, false, "case.post_withheld"],
  [
    "a post this case removed after it was gone",
    { kind: "not_found" },
    { ...removed, withheld: false },
    false,
    "case.post_not_found",
  ],
  [
    "a post whose removal a complaint reversed",
    { kind: "not_found" },
    removed,
    true,
    "case.post_not_found",
  ],
  [
    "a post a complaint's reversal of no action removed",
    { kind: "not_found" },
    noAction,
    true,
    "case.post_removed",
  ],
  ["a post that does not verify", { kind: "unverified" }, null, false, "case.post_unverified"],
  [
    "a read with no answer",
    { kind: "failed", error: new ApiNetworkError(false) },
    null,
    false,
    "refusal.unreachable",
  ],
])("%s gets its sentence", (_, read, decision, reversed, expected) => {
  expect(postNotice(read, decision, reversed)).toBe(expected);
});

test.each<[string, Decision | null, boolean, string]>([
  ["in an open case", null, false, "case.comment_absent"],
  ["that this case removed", removed, false, "case.comment_withheld"],
  [
    "that this case removed after it was gone",
    { ...removed, withheld: false },
    false,
    "case.comment_absent",
  ],
  ["whose removal a complaint reversed", removed, true, "case.comment_absent"],
  ["that a complaint's reversal of no action removed", noAction, true, "case.comment_removed"],
])(
  "a comment the post's list does not hold, %s, gets its sentence",
  (_, decision, reversed, expected) => {
    expect(commentAbsent(decision, reversed)).toBe(expected);
  },
);

test.each([
  ["plain words", "Calls for violence.", "Calls for violence."],
  ["lines and tabs, which stay", "one\n\ttwo", "one\n\ttwo"],
  ["a right-to-left override", "abc\u202Edcb", "abc[U+202E]dcb"],
  ["an isolate and a mark", "\u2066x\u2069\u200F", "[U+2066]x[U+2069][U+200F]"],
  ["a control character", "a\u0000b\u001bc\u0085", "a[U+0000]b[U+001B]c[U+0085]"],
  ["a zero-width space and a tag character", "a\u200Bb\u{E0041}", "a[U+200B]b[U+E0041]"],
  ["a line separator", "one\u2028two", "one[U+2028]two"],
  ["a joiner inside an emoji, which stays", "\u{1F469}\u200D\u{1F4BB}", "\u{1F469}\u200D\u{1F4BB}"],
])("text with %s shows as %j", (_, text, expected) => {
  expect(plain(text)).toBe(expected);
});

test("every block of a post is a text shown, an image counted or a part named as not shown", () => {
  const block = (kind: PostBlock["kind"], text: string | null) => ({ kind, text }) as PostBlock;
  const blocks = [block("text", "One."), block("unsupported", null), block("image", null)];
  expect(postParts(blocks)).toEqual({ texts: ["One."], images: 1, unsupported: 1 });
});
