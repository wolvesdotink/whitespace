import { ApiNetworkError } from "@whitespace/api-client";
import type { PostBlock, PostRead, VerifiedPost } from "@whitespace/crypto";
import { ADMIN_MESSAGES, type AdminMessageId } from "@whitespace/i18n/admin";
import { createIntl } from "react-intl";
import {
  accountOf,
  appealCommentNotice,
  type CaseSummary,
  type CaseView,
  type CommentShown,
  type ContentRef,
  caseIdIn,
  caseRow,
  commentShown,
  heldOr,
  otherReader,
  plain,
  postNotice,
  postParts,
  timeLeft,
} from "../moderation/words";

const intl = createIntl({ locale: "en", timeZone: "UTC", messages: ADMIN_MESSAGES.en });

function summary(
  report_count: number,
  illegal: boolean,
  kind = "post",
  started_by = "report",
): CaseSummary {
  const comment_id = kind === "comment" ? "02".repeat(33) : null;
  const story_id = kind === "story" ? "03".repeat(33) : null;
  const organisation_id = kind === "organisation" ? "04".repeat(16) : null;
  const collaboration_request_id = kind === "request" ? "06".repeat(16) : null;
  const ids = {
    ...{ post_id: "01".repeat(33), comment_id, story_id, organisation_id },
    collaboration_request_id,
  };
  return {
    case_id: "9a3e8d7b41c2a6e0f1d2c3b4a5965f0c",
    content: { author: "5f".repeat(16), ...ids, kind } as ContentRef,
    started_by: started_by as CaseSummary["started_by"],
    opened_at: 1767225600,
    report_count,
    categories: report_count === 3 ? ["child_sexual_abuse", "spam", "other"] : ["spam"],
    illegal,
    ordered: false,
    deadline_at: null,
  };
}

test.each([
  [
    "one report on the guideline",
    summary(1, false),
    "Post. Opened Jan 1, 2026, 12:00 AM. 1 report. Reported as: spam.",
  ],
  [
    "two reports on the guideline",
    summary(2, false),
    "Post. Opened Jan 1, 2026, 12:00 AM. 2 reports. Reported as: spam.",
  ],
  [
    "one illegal report",
    summary(1, true),
    "Post. Opened Jan 1, 2026, 12:00 AM. 1 report, which says illegal. Reported as: spam.",
  ],
  [
    "three reports, one illegal",
    summary(3, true),
    "Post. Opened Jan 1, 2026, 12:00 AM. 3 reports, at least one says illegal. Reported as: child sexual abuse, spam, and other.",
  ],
  [
    "a report of a comment",
    summary(1, false, "comment"),
    "Comment. Opened Jan 1, 2026, 12:00 AM. 1 report. Reported as: spam.",
  ],
  [
    "a report of a story",
    summary(1, false, "story"),
    "Story. Opened Jan 1, 2026, 12:00 AM. 1 report. Reported as: spam.",
  ],
  [
    "a report of a profile",
    summary(1, false, "profile"),
    "Profile. Opened Jan 1, 2026, 12:00 AM. 1 report. Reported as: spam.",
  ],
  [
    "a report of an organisation",
    summary(1, false, "organisation"),
    "Organisation. Opened Jan 1, 2026, 12:00 AM. 1 report. Reported as: spam.",
  ],
  [
    "a report of a request to work together",
    summary(1, false, "request"),
    "Request to work together. Opened Jan 1, 2026, 12:00 AM. 1 report. Reported as: spam.",
  ],
  [
    "a report of messages",
    summary(1, false, "messages"),
    "Messages. Opened Jan 1, 2026, 12:00 AM. 1 report. Reported as: spam.",
  ],
  [
    "a report of a kind this version does not know",
    summary(1, false, "later"),
    "Of a kind this version cannot show. Opened Jan 1, 2026, 12:00 AM. 1 report. Reported as: spam.",
  ],
  [
    "an order alone",
    {
      ...summary(0, false, "post", "order"),
      categories: [],
      ordered: true,
      deadline_at: 1767229200,
    },
    "Order of an authority, to be met by Jan 1, 2026, 1:00 AM. Post. Opened Jan 1, 2026, 12:00 AM. 0 reports.",
  ],
  [
    "a report and an order without a deadline",
    { ...summary(1, false), ordered: true },
    "Order of an authority, without a deadline. Post. Opened Jan 1, 2026, 12:00 AM. 1 report. Reported as: spam.",
  ],
  [
    "a match with a list of known pictures",
    { ...summary(0, true, "story", "scan"), categories: [] },
    "Story with a picture from a list of known pictures of child abuse. Opened Jan 1, 2026, 12:00 AM. 0 reports.",
  ],
  [
    "a match in the picture of an organisation",
    { ...summary(0, true, "organisation", "scan"), categories: [] },
    "Organisation with a picture from a list of known pictures of child abuse. Opened Jan 1, 2026, 12:00 AM. 0 reports.",
  ],
  [
    "an appeal of a comment",
    summary(0, false, "comment", "appeal"),
    "Appeal: the comment's writer asks for a second look. Opened Jan 1, 2026, 12:00 AM.",
  ],
  [
    "an appeal of something that is not a comment",
    summary(0, false, "post", "appeal"),
    "Of a kind this version does not know. Opened Jan 1, 2026, 12:00 AM.",
  ],
  [
    "a start this version does not know",
    summary(1, false, "comment", "later"),
    "Of a kind this version does not know. Opened Jan 1, 2026, 12:00 AM.",
  ],
])("the queue's row of a case with %s says what the queue knows", (_, row, expected) => {
  expect(caseRow(intl, row)).toBe(expected);
});

test.each([
  [3600, "Time left: 1 hour 0 minutes."],
  [119, "Time left: 1 minute."],
  [2 * 86_400 + 60, "Time left: 2 days 1 minute."],
  [0, "The time ran out 0 minutes ago. Decide now all the same."],
  [-3660, "The time ran out 1 hour 1 minute ago. Decide now all the same."],
])("%d seconds before its deadline an order says how much time is left", (seconds, expected) => {
  expect(timeLeft(intl, 1767229200, 1767229200 - seconds)).toBe(expected);
});

const id = "9a3e8d7b41c2a6e0f1d2c3b4a5965f0c";
test.each<[string, string, string | null]>([
  ["as the hub writes it", id, id],
  ["in capitals and groups of four", ` ${id.toUpperCase().replace(/.{4}/g, "$& ")}\n`, id],
  ["with the label it stands after", `Aktenzeichen: ${id}`, id],
  ["with a character missing", id.slice(1), null],
  ["of a post, which is longer", `${id}${id}0a`, null],
])("the case is found by a reference %s", (_, quoted, expected) => {
  expect(caseIdIn(quoted)).toBe(expected);
});

test("a case with something left to decide says who else opened it lately", () => {
  const read_by_other = { staff: "5f0c", read_at: 1767225600 };
  const view = (state: string, decision: object | null, other: object | null = read_by_other) =>
    ({ state, complaints: [{ decision }], read_by_other: other }) as unknown as CaseView;
  const other = otherReader(view("open", {}));
  expect(other).toEqual(read_by_other);
  expect(otherReader(view("closed", null))).toEqual(other);
  expect(otherReader(view("closed", {}))).toBeNull();
  expect(otherReader(view("open", null, null))).toBeNull();
});

test("a match holds a post back until somebody decides, and a removal withholds it", () => {
  const view = (decision: object | null, known_images?: object[]) =>
    ({ decision, known_images }) as unknown as CaseView;
  expect(heldOr(view(null, [{}]), "withheld")).toBe("held");
  expect(heldOr(view(null, [{}]), "deleted")).toBe("deleted");
  expect(heldOr(view({}, [{}]), "withheld")).toBe("withheld");
  expect(heldOr(view(null), "withheld")).toBe("withheld");
});

test("a case names its author by id and handle, and says so when the account was deleted", () => {
  const { content } = summary(1, false, "comment");
  const says = (id: AdminMessageId, author: string | null, author_handle: string | null = null) => {
    const view = { content: { ...content, author }, author_handle } as unknown as CaseView;
    return intl.formatMessage({ id }, { author: accountOf(view) });
  };
  expect(says("case.author", "5f0c")).toBe("Author's account: 5f0c");
  expect(says("case.author", "5f0c", "moss.eater")).toBe("Author's account: 5f0c (@moss.eater)");
  expect(says("case.author", null)).toBe("The author's account was deleted.");
  expect(says("case.writer", null)).toBe("The writer's account was deleted.");
  expect(says("case.about_comment", null)).toMatch(/^This case is about a comment whose writer's /);
  expect(says("case.about_appeal", null)).toMatch(/Their account was deleted since\. The post /);
});

const verified: PostRead = { kind: "verified", post: {} as VerifiedPost, delisted: [] };
const unanswered: PostRead = { kind: "failed", error: new ApiNetworkError(false) };
test.each<[string, PostRead, string | null, string | null]>([
  ["a verified post", verified, "withheld", null],
  ["the post of a case, which is gone", { kind: "not_found" }, "gone", "case.post_absent"],
  ["the post above a comment, not served", { kind: "not_found" }, null, "case.post_not_found"],
  ["a post that does not verify", { kind: "unverified" }, "published", "case.post_unverified"],
  ["a read with no answer", unanswered, null, "refusal.unreachable"],
])("%s gets its sentence", (_, read, state, expected) => {
  expect(postNotice(read, state)).toBe(expected);
});

test.each([
  ["published", /no removal withheld the post/],
  ["withheld", /a removal withheld the post: the hub serves it to its author alone/],
  ["held", /the match with the list held the post back/],
  ["withheld_deleted", /its author had deleted it\. .+ reversing the removal deletes it/],
  ["deleted", /its author had deleted the post\. The hub keeps it for this case alone/],
  ["later", /a state of the post this version does not know/],
])("a post the hub names %s says who it is served to", (state, expected) => {
  expect(intl.formatMessage({ id: "case.post_state" }, { state })).toMatch(expected);
});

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

const textShown = (state: string, reason: string | null = null) =>
  ({
    kind: "text",
    comment: { comment: { text: "A reply." }, publishedAt: 1767225600 },
    state,
    reason,
  }) as CommentShown;

test.each<[string, CommentShown | null, string | null]>([
  ["held, the state the writer appeals", textShown("held", "mockery"), null],
  ["rephrase, the state the writer appeals", textShown("rephrase", "personal_attack"), null],
  ["unreviewable, the state the writer appeals", textShown("unreviewable"), null],
  [
    "published, already published",
    textShown("published"),
    "The comment is already published. Reject the appeal to close the case.",
  ],
  [
    "hidden by the post's author",
    textShown("hidden"),
    "The post's author hid the comment after it was published: the appeal can no longer publish it. Reject the appeal to close the case.",
  ],
  [
    "withheld by a removal",
    textShown("withheld"),
    "A removal withheld the comment: the appeal can no longer publish it. Reject the appeal to close the case.",
  ],
  [
    "gone, as commentShown returns it",
    commentShown({ ok: true, state: "gone", comment: null, reason: null }),
    "The comment was deleted, replaced, or its post or account went: the appeal can no longer publish it. Reject the appeal to close the case.",
  ],
  ["the read still running", null, null],
])("the appeal comment notice for %s", (_, shown, expected) => {
  const [id, values] = appealCommentNotice(shown) ?? [];
  expect(id === undefined ? null : intl.formatMessage({ id }, values)).toBe(expected);
});

test("every block of a post is a text shown, an image counted, a recording in its place or a part named as not shown", () => {
  const block = (kind: PostBlock["kind"], text: string | null) => ({ kind, text }) as PostBlock;
  const video = block("video", null);
  const blocks = [block("text", "One."), block("unsupported", null), video, block("image", null)];
  expect(postParts(blocks)).toEqual({
    texts: ["One."],
    images: 1,
    recordings: [{ block: video, place: 2 }],
    unsupported: 1,
  });
});
