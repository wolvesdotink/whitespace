import {
  type ApiError,
  ApiNetworkError,
  ApiProblem,
  ApiResponseError,
  type components,
} from "@whitespace/api-client";
import type {
  CaseCommentRead,
  CaseStoryRead,
  PostBlock,
  PostRead,
  PublishedComment,
  VerifiedPost,
  VerifiedStory,
} from "@whitespace/crypto";
import { ADMIN_MESSAGES } from "@whitespace/i18n/admin";
import { createIntl } from "react-intl";
import {
  type Asked,
  askedBefore,
  type ComplaintField,
  type ComplaintOutcome,
  complaintBodyOf,
  complaintQuestionOf,
  complaintSentOf,
  complaintUnseenOf,
  liftsUnfounded,
  type NewComplaintDecision,
  outcomesFor,
  type Party,
  type Reversal,
  reversalOf,
  sanctionOf,
} from "../moderation/complaint";
import {
  type AuthorRecord,
  bodyOf,
  type Closing,
  caseOutcomesFor,
  type Draft,
  draftFor,
  EMPTY_DRAFT,
  endSentOf,
  FIELD_ERRORS,
  type Field,
  type Format,
  type Ground,
  lacksLabel,
  lesserOutcomesOf,
  matchedDraft,
  type NewDecision,
  notFollowedFor,
  offeredFields,
  offeredSanctions,
  offersDelisting,
  outcomeHintOf,
  questionOf,
  type Sent,
  sentOf,
  staysInternal,
  suspensionBasisOf,
  suspensionEnd,
  unseenOf,
} from "../moderation/decision";
import type { Stage } from "../moderation/form";
import { takeBackQuestionOf, takeBackSentOf, takesBack } from "../moderation/takeBack";
import {
  answersOf,
  type CaseView,
  type ContentRef,
  changedOf,
  commentSentence,
  commentShown,
  type Decision,
  decisionNotes,
  type Kind,
  type MessagesShown,
  messagesShown,
  type OrderView,
  type PageWords,
  type ProfileField,
  type ProfileWords,
  pageRows,
  pageShown,
  profileSentence,
  profileShown,
  type RequestShown,
  reasonsHintOf,
  requestRows,
  requestShown,
  type Shown,
  storySentence,
  storyShown,
  suspensionRuns,
} from "../moderation/words";

const intl = createIntl({ locale: "en", timeZone: "UTC", messages: ADMIN_MESSAGES.en });
const t: Format = (id, values) => intl.formatMessage({ id }, values);

type RequestRead = components["schemas"]["CaseRequest"];

const why = "The post calls for violence.";
/** One report called manifestly unfounded, with a warning. */
const unfounded = { ["3f".repeat(16)]: "warned" } as const;
const draft = (fields: Partial<Draft>): Draft => ({ ...EMPTY_DRAFT, explanation: why, ...fields });
const illegal = { outcome: "removed", ground: "illegal", law: "Section 130" } as const;
const guideline = { outcome: "removed", ground: "guideline", rule: "spam" } as const;
const suspends = { sanction: "suspend", days: "9" } as const;
const closes = { sanction: "close", closing: "grave" } as const;

/** 1 January 2026, 00:00 UTC, when the forms of these tests are decided. */
const NOW = 1767225600;
const DAY = 86_400;

const readStory = (state: string, kind: "text" | "image" | "video" | null) =>
  ({
    ok: true,
    state,
    story: kind === null ? null : ({ content: { kind } } as VerifiedStory),
    markedAsAd: false,
    delisted: [],
    recordings: new Map(),
  }) as CaseStoryRead;
const aPost: Shown = { kind: "post", read: null, seen: 0, played: 0 };
const aProfile: Shown = { kind: "profile", shown: null };
const anOrganisation: Shown = { kind: "organisation", shown: null };
const aComment: Shown = { kind: "comment", shown: null };
const gonePost: Shown = { kind: "post", read: { kind: "not_found" }, seen: 0, played: 0 };
const closedOrganisation: Shown = {
  kind: "organisation",
  shown: {
    kind: "page",
    reported: {} as PageWords,
    changed: null,
    pictures: { removed: false },
    state: "gone",
  },
};
const aStory = (state: string, kind: "text" | "image" | null): Shown => ({
  kind: "story",
  shown: storyShown(readStory(state, kind)),
  seen: 0,
  played: 0,
});

const oneSide = { title: "A walk", brief: "Come alone.", terms: null };
const requestRead = (state: string, reported: RequestRead["reported"] = oneSide) =>
  requestShown({
    ok: true,
    data: {
      collaboration_request_id: "06",
      state,
      reported,
      has_newer_terms: false,
    } as RequestRead,
  } as Parameters<typeof requestShown>[0]);
const aRequest = (state: string): Shown => ({ kind: "request", shown: requestRead(state) });

// A row's last column is what the case names, a post when left out.
test.each<[string, Draft, ReturnType<typeof bodyOf>, Shown?]>([
  [
    "no action, with whatever a removal would take left over",
    draft({
      ...{ outcome: "no_action", ground: "illegal", law: "x", rule: "hate", delist: true },
      reason: "Satire.",
    }),
    { ok: true, body: { outcome: "no_action", explanation: "Satire." } },
  ],
  [
    "a removal against the law, without delisting",
    draft({ ...illegal, rule: "hate" }),
    { ok: true, body: { ...illegal, delist_media: false, explanation: why } },
  ],
  [
    "a removal against the law, with delisting",
    draft({ ...illegal, delist: true }),
    { ok: true, body: { ...illegal, delist_media: true, explanation: why } },
  ],
  [
    "a removal of terrorist content",
    draft({ ...illegal, terrorist: true }),
    { ok: true, body: { ...illegal, delist_media: false, terrorist: true, explanation: why } },
  ],
  [
    "a comment's removal against the law that suspends its writer",
    draft({ ...illegal, ...suspends }),
    { ok: true, body: { ...illegal, suspend_until: NOW + 9 * DAY, explanation: why } },
    aComment,
  ],
  [
    "a story's removal against the law that closes the author's account",
    draft({ ...illegal, ...closes, days: "9" }),
    { ok: true, body: { ...illegal, close_account: "grave", explanation: why } },
    aStory("ended", "text"),
  ],
  [
    "a closing chosen without what it rests on",
    draft({ ...illegal, sanction: "close", days: "9" }),
    { ok: false, fields: ["close_account"] },
  ],
  [
    "a suspension chosen without its days",
    draft({ ...illegal, sanction: "suspend" }),
    { ok: false, fields: ["suspend_until"] },
  ],
  [
    "a comment's removal against the law, which holds no delisting",
    draft({ ...illegal, delist: true }),
    { ok: true, body: { ...illegal, explanation: why } },
    aComment,
  ],
  [
    "a profile's removal against the law, which names its parts in order and holds no delisting",
    draft({ ...illegal, delist: true, fields: ["bio", "handle"] }),
    { ok: true, body: { ...illegal, fields: ["handle", "bio"], explanation: why } },
    aProfile,
  ],
  [
    "an organisation's removal against the law, which holds no delisting and no suspension",
    draft({ ...illegal, ...suspends, delist: true }),
    { ok: true, body: { ...illegal, explanation: why } },
    anOrganisation,
  ],
  [
    "a profile's removal without a part chosen",
    draft(illegal),
    { ok: false, fields: ["fields"] },
    aProfile,
  ],
  [
    "a story's removal against the law, with delisting",
    draft({ ...illegal, delist: true }),
    { ok: true, body: { ...illegal, delist_media: true, explanation: why } },
    aStory("live", "image"),
  ],
  [
    "a text story's removal, with the box ticked before the page could read it",
    draft({ ...illegal, delist: true }),
    { ok: true, body: { ...illegal, explanation: why } },
    aStory("live", "text"),
  ],
  [
    "a removal against the guideline, with whatever one against the law takes left over",
    draft({ ...illegal, ground: "guideline", rule: "spam", delist: true }),
    { ok: true, body: { ...guideline, explanation: why } },
  ],
  [
    "a removal against the guideline that suspends the author",
    draft({ ...guideline, ...suspends }),
    { ok: true, body: { ...guideline, suspend_until: NOW + 9 * DAY, explanation: why } },
  ],
  [
    "a removal against the guideline that closes the author's account",
    draft({ ...guideline, sanction: "close", closing: "after_suspension" }),
    { ok: true, body: { ...guideline, close_account: "after_suspension", explanation: why } },
  ],
  [
    "appeal upheld, with whatever a removal would take left over",
    draft({ outcome: "appeal_upheld", ground: "illegal", law: "x", rule: "hate", delist: true }),
    { ok: true, body: { outcome: "appeal_upheld", explanation: why } },
    aComment,
  ],
  [
    "appeal rejected",
    draft({ outcome: "appeal_rejected" }),
    { ok: true, body: { outcome: "appeal_rejected", explanation: why } },
    aComment,
  ],
  [
    "nothing chosen and nothing typed",
    EMPTY_DRAFT,
    { ok: false, fields: ["outcome", "explanation"] },
  ],
  ["a removal without a ground", draft({ outcome: "removed" }), { ok: false, fields: ["ground"] }],
  [
    "a guideline removal without a rule",
    draft({ outcome: "removed", ground: "guideline" }),
    { ok: false, fields: ["rule"] },
  ],
  ["a law of white space only", draft({ ...illegal, law: " \t" }), { ok: false, fields: ["law"] }],
  [
    "a law over two lines",
    draft({ ...illegal, law: "Section\n130" }),
    { ok: false, fields: ["law"] },
  ],
  [
    "a law with a line separator",
    draft({ ...illegal, law: "Section\u2028130" }),
    { ok: false, fields: ["law"] },
  ],
  [
    "a law of 201 characters",
    draft({ ...illegal, law: "x".repeat(201) }),
    { ok: false, fields: ["law"] },
  ],
  [
    "a law and an explanation at their limits, counted in code points",
    draft({ ...illegal, law: "\u{1F600}".repeat(200), explanation: "\u{1F600}".repeat(2000) }),
    {
      ok: true,
      body: {
        ...illegal,
        law: "\u{1F600}".repeat(200),
        delist_media: false,
        explanation: "\u{1F600}".repeat(2000),
      },
    },
  ],
  [
    "an explanation of 2001 characters",
    draft({ outcome: "no_action", reason: "x".repeat(2001) }),
    { ok: false, fields: ["explanation"] },
  ],
  [
    "an explanation with a control character",
    draft({ outcome: "no_action", reason: "a\u0000b" }),
    { ok: false, fields: ["explanation"] },
  ],
  [
    "an explanation over lines and tabs, which it may hold",
    draft({ outcome: "no_action", reason: "a\n\tb" }),
    { ok: true, body: { outcome: "no_action", explanation: "a\n\tb" } },
  ],
  [
    "no action that calls a report unfounded",
    draft({ outcome: "no_action", reason: why, unfounded }),
    { ok: true, body: { outcome: "no_action", explanation: why, unfounded } },
  ],
  [
    "a removal, with a report called unfounded before",
    draft({ ...guideline, unfounded }),
    { ok: true, body: { ...guideline, explanation: why } },
  ],
])("the form's body for %s", (_, given, expected, content = aPost) => {
  expect(bodyOf(given, content, NOW)).toEqual(expected);
});

type MessagesRead = Parameters<typeof messagesShown>[0];
const said = (id: string, replies_to: string | null = null, replies_to_other = false) => ({
  ...{ message_id: id, received_at: NOW, text: id, replies_to, replies_to_other },
  replies_to_story: false,
  photo: id.startsWith("photo") ? "image/jpeg" : null,
});
const readMessages = (...messages: ReturnType<typeof said>[]) =>
  messagesShown({ ok: true, data: { account: null, messages } } as MessagesRead);
const messagesOf = (shown: ReturnType<typeof messagesShown> | null, seen = 0): Shown => ({
  ...{ kind: "messages", shown, seen },
});
const someMessages = messagesOf(readMessages(said("a"), said("b")));
const aPhoto = messagesOf(readMessages(said("photo"), said("b")));
const warning = { ...guideline, outcome: "warned" } as const;

test("reported messages say what each answers", () => {
  const shown = readMessages(said("a", "c"), said("b", "a"), said("c", null, true), said("d", "e"));
  const messages = shown.kind === "messages" ? shown.messages : [];
  const answers = messages.map((_, place) => answersOf(messages, place));
  expect(answers.map((answer) => answer && t(...answer))).toEqual([
    "It answers message 3.",
    "It answers message 1.",
    "It answers a message of somebody else. That one is not here, and the hub cannot know what it said.",
    "It answers another message of the same person, which nobody reported in this case.",
  ]);
  expect(answersOf([said("a")], 0)).toBeNull();
  expect(answersOf([{ ...said("a"), replies_to_story: true }], 0)).toEqual([
    "case.message_answers_story",
    {},
  ]);
  expect(unseenOf(t, messagesOf(shown))).toBeNull();
  expect(unseenOf(t, messagesOf(readMessages()))).toMatch(/without having seen/);
  expect(unseenOf(t, aPhoto)).toBe(
    "You have not seen 1 photo of these messages here. You decide on less than the reporter sent.",
  );
  expect(unseenOf(t, messagesOf(readMessages(said("photo")), 1))).toBeNull();
});

test.each<[string, Partial<Draft>, ReturnType<typeof bodyOf>, Shown?]>([
  [
    "a warning that takes the photo of a message off the platform",
    { ...illegal, outcome: "warned", messages: [1, 0], delist: true, explanation: why },
    {
      ok: true,
      body: {
        ...{ ...illegal, outcome: "warned", messages: [0, 1], delist_media: true },
        explanation: why,
      },
    },
    aPhoto,
  ],
  [
    "a warning that takes photos off the platform and is about none",
    { ...illegal, outcome: "warned", messages: [1], delist: true, explanation: why },
    { ok: false, fields: ["delist_media"] },
    aPhoto,
  ],
  [
    "a warning that suspends, with the places in order and nothing delisted",
    { ...illegal, ...suspends, outcome: "warned", messages: [1, 0], delist: true },
    {
      ok: true,
      body: {
        ...{ ...illegal, outcome: "warned", messages: [0, 1], explanation: why },
        suspend_until: NOW + 9 * DAY,
      },
    },
  ],
  ["a warning about no message", warning, { ok: false, fields: ["messages"] }],
  [
    "a warning with nothing else",
    { outcome: "warned", messages: [0], explanation: "" },
    { ok: false, fields: ["ground", "explanation"] },
  ],
])("the form's body for messages: %s", (_, given, expected, content = someMessages) => {
  expect(bodyOf(draft(given), content, NOW)).toEqual(expected);
});

const goneProfile: Shown = { kind: "profile", shown: { kind: "gone" } };
const goneComment: Shown = { kind: "comment", shown: { kind: "gone" } };

test.each<[string, Partial<Draft>, Shown, boolean]>([
  ["no action", { outcome: "no_action" }, aPost, true],
  ["the removal of a post that shows", guideline, aPost, false],
  ["the removal of a post that is gone", guideline, gonePost, true],
  ["the same with a suspension", { ...guideline, ...suspends }, gonePost, false],
  ["the removal of a comment that is gone", guideline, goneComment, true],
  ["the removal of a story that ended", guideline, aStory("ended", "text"), true],
  [
    "the same as terrorist content",
    { outcome: "removed", ground: "illegal", terrorist: true },
    aStory("ended", "text"),
    false,
  ],
  ["the removal from a deleted account's profile", guideline, goneProfile, true],
  ["the removal of a closed organisation", guideline, closedOrganisation, true],
  ["the removal of a request the hub no longer has", guideline, aRequest("gone"), true],
  ["the removal of a request that stands", guideline, aRequest("shown"), false],
  ["a warning", warning, someMessages, false],
  ["an appeal rejected", { outcome: "appeal_rejected" }, goneComment, false],
])("the form says whether the author reads the words of %s", (_, given, content, internal) => {
  expect(staysInternal(draft(given), content)).toBe(internal);
});

/** The author sent the content, of a profile `fields`, after each measure in `after`. */
const record = (
  after: readonly ("illegal" | "suspension" | "removals")[],
  fields: ProfileField[] = [],
): AuthorRecord => ({
  removals: [],
  after_illegal: after.includes("illegal") ? fields : null,
  after_suspension: after.includes("suspension") ? fields : null,
  after_removals: after.includes("removals") ? fields : null,
});
const all = ["illegal", "suspension", "removals"] as const;
test.each<[string, AuthorRecord, Ground, boolean, readonly Closing[], string]>([
  ["illegal, no warning", record([]), "illegal", false, ["grave"], "no_suspension_illegal"],
  [
    "illegal, all of it",
    record(all),
    "illegal",
    true,
    ["after_suspension", "grave"],
    "suspends_after_illegal",
  ],
  [
    "illegal after two breaches",
    record(["removals"]),
    "illegal",
    true,
    ["grave"],
    "suspends_after_repeated",
  ],
  [
    "guideline, too few warnings",
    record(["illegal"]),
    "guideline",
    false,
    [],
    "no_suspension_guideline",
  ],
  [
    "guideline, all of it",
    record(all),
    "guideline",
    true,
    ["after_suspension"],
    "suspends_after_repeated",
  ],
])("the form offers what the hub would take: %s", (_, given, ground, suspend, closings, basis) => {
  expect(offeredSanctions(ground, given)).toEqual({ suspend, closings });
  expect(suspensionBasisOf(ground, given)).toBe(`decide.${basis}`);
});

test.each<[ProfileField[], Ground, boolean, string]>([
  [["handle"], "guideline", false, "no_suspension_guideline"],
  [["handle", "bio"], "guideline", true, "suspends_after_repeated"],
])("a removal of %j on %s offers a suspension: %s", (fields, ground, suspend, basis) => {
  const given = record(all, ["bio"]);
  const closings = suspend ? ["after_suspension"] : [];
  expect(offeredSanctions(ground, given, fields)).toEqual({ suspend, closings });
  expect(suspensionBasisOf(ground, given, fields)).toBe(`decide.${basis}`);
});

test.each<[string, number | null]>([
  [" 9 ", 9 * DAY],
  // The hub measures the shortest and the longest when the decision arrives.
  ["1", DAY + 900],
  ["184", 184 * DAY - 900],
  ["185", null],
  ["0", null],
  ["9.0", null],
])("%j days, decided now, end this many seconds later: %s", (days, seconds) => {
  expect(suspensionEnd(days, NOW)).toBe(seconds === null ? null : NOW + seconds);
});

test.each<[string, NewDecision, string, Kind?]>([
  [
    "appeal upheld",
    { outcome: "appeal_upheld", explanation: why },
    "Decide: the comment is published for everyone now. The writer reads the decision and your explanation among their decisions.",
    "comment",
  ],
  [
    "appeal rejected",
    { outcome: "appeal_rejected", explanation: why },
    "Decide: the comment stays unpublished. The writer reads the decision and your explanation among their decisions.",
    "comment",
  ],
  // The content may be gone already, so it never says that it stays.
  [
    "no action",
    { outcome: "no_action", explanation: why },
    "Decide: no action. This removes nothing.",
  ],
  [
    "a comment's removal against the guideline",
    { outcome: "removed", ground: "guideline", rule: "harassment", explanation: why },
    "Decide: remove the comment as against the guideline, rule: harassment.",
    "comment",
  ],
  [
    "a comment's removal against the law",
    { ...illegal, explanation: why },
    "Decide: remove the comment as against the law.",
    "comment",
  ],
  [
    "a removal against the guideline",
    { outcome: "removed", ground: "guideline", rule: "spam", explanation: why },
    "Decide: remove the post as against the guideline, rule: spam.",
  ],
  [
    "a removal against the law",
    { ...illegal, delist_media: false, explanation: why },
    "Decide: remove the post as against the law. Its media stays at the provider.",
  ],
  [
    "a removal against the law that delists the media",
    { ...illegal, delist_media: true, explanation: why },
    "Decide: remove the post as against the law, and take its media off the platform for good.",
  ],
  [
    "a removal of a comment that is terrorist content",
    { ...illegal, terrorist: true, explanation: why },
    "Decide: remove the comment as against the law. It counts as terrorist content, and the hub keeps a copy for six months.",
    "comment",
  ],
  [
    "a comment's removal against the law that suspends its writer",
    { ...illegal, suspend_until: NOW + 9 * DAY, explanation: why },
    "Decide: remove the comment as against the law. Also suspend the account of the comment's writer for 9 days, until Saturday, January 10, 2026, 12:00 AM.",
    "comment",
  ],
  [
    "a removal from a profile that closes its owner's account, of which nothing stays public",
    { ...illegal, fields: ["bio"], close_account: "after_suspension", explanation: why },
    "Decide: remove the chosen parts of the profile as against the law. To remove: Bio. Also close the account of the profile's owner for good, after an earlier suspension. This does not end by itself. Nobody sees the person's profile, posts, comments and stories any more. They can still sign in, read the decision, complain, export their data and delete the account, and nothing else.",
    "profile",
  ],
  [
    "a profile's removal against the guideline",
    {
      outcome: "removed",
      fields: ["display_name", "bio"],
      ground: "guideline",
      rule: "spam",
      explanation: why,
    },
    "Decide: remove the chosen parts of the profile as against the guideline, rule: spam. To remove: Name on the profile, Bio. The rest of the profile stays public. This removes neither the account nor its posts.",
    "profile",
  ],
  [
    "a removal of a handle against the law",
    { ...illegal, fields: ["handle"], explanation: why },
    "Decide: remove the chosen parts of the profile as against the law. To remove: Handle. Without its handle the whole profile is hidden, until the owner takes another one. This removes neither the account nor its posts.",
    "profile",
  ],
  [
    "a warning that closes the account",
    { ...warning, messages: [0, 2], close_account: "after_suspension", explanation: why },
    "Decide: a warning as against the guideline, rule: spam. The person who wrote the messages reads the decision, your explanation and messages 1, 3 among their decisions. The messages stay where they are. Also close the account of the person who wrote the messages for good, after an earlier suspension. This does not end by itself. Nobody sees the person's profile, posts, comments and stories any more. They can still sign in, read the decision, complain, export their data and delete the account, and nothing else.",
    "messages",
  ],
  [
    "a warning that takes photos off the platform",
    { ...illegal, outcome: "warned", messages: [1], delist_media: true, explanation: why },
    "Decide: a warning as against the law. The person who wrote the messages reads the decision, your explanation and message 2 among their decisions. The messages stay where they are. The photos in them are taken off the platform for good.",
    "messages",
  ],
  [
    "a story's removal against the law that delists its picture",
    { ...illegal, delist_media: true, explanation: why },
    "Decide: remove the story as against the law, and take its picture off the platform for good.",
    "story",
  ],
  [
    "the removal against the law of a post without media",
    { ...illegal, explanation: why },
    "Decide: remove the post as against the law.",
  ],
  [
    "no action that calls reports unfounded",
    {
      outcome: "no_action",
      explanation: why,
      unfounded: { a: "counted", b: "warned", c: "set_aside" },
    },
    `${t("decide.question_no_action")} You call 3 reports manifestly unfounded. One person is warned. For 30 days the hub takes no report from one person, except of violence or a threat, of self-harm and of child sexual abuse.`,
  ],
])("the question before %s repeats it and says it is final", (_, body, decision, kind = "post") => {
  expect(questionOf(t, body, kind, "9")).toBe(
    `${decision} A case is decided once: nobody can change the decision afterwards. What it does to somebody can only be taken back.`,
  );
});

function problem(status: number, code: string | null, pointer: string | null = null): ApiProblem {
  const members = { type: "about:blank", title: null, detail: null, instance: null, block: null };
  return new ApiProblem(status, { ...members, objects: null, code, pointer }, {}, new Headers());
}

test.each<[string, ApiError, Sent<Field>]>([
  ["no answer", new ApiNetworkError(false), { kind: "lost" }],
  [
    "answer that is not the hub's, as a gateway's timeout page",
    new ApiResponseError(504, "unexpected_content_type", new Headers()),
    { kind: "lost" },
  ],
  ["own timeout, a 503 problem without a code", problem(503, null), { kind: "lost" }],
  ["case_closed", problem(409, "case_closed"), { kind: "first" }],
  [
    "cannot_publish, which proves the case is still open",
    problem(409, "cannot_publish"),
    { kind: "refused", refusal: "decide.cannot_publish", certain: true },
  ],
  [
    "no_prior_warning, which proves the case is still open",
    problem(409, "no_prior_warning"),
    { kind: "refused", refusal: "decide.no_prior_warning", certain: true },
  ],
  [
    "no_repeated_breaches, which proves the case is still open",
    problem(409, "no_repeated_breaches"),
    { kind: "refused", refusal: "decide.no_repeated_breaches", certain: true },
  ],
  [
    "no_prior_suspension, which proves the case is still open",
    problem(409, "no_prior_suspension"),
    { kind: "refused", refusal: "decide.no_prior_suspension", certain: true },
  ],
  ...(["explanation", "fields", "law", "rule", "suspend_until", "close_account"] as const).map(
    (field): [string, ApiError, Sent<Field>] => [
      `invalid_decision at /${field}`,
      problem(422, "invalid_decision", `/${field}`),
      { kind: "field", field },
    ],
  ),
  ...["outcome", "not_followed", "ground", "terrorist", "delist_media"].map(
    (member): [string, ApiError, Sent<Field>] => [
      `invalid_decision at /${member}, for an order that joined the case`,
      problem(422, "invalid_decision", `/${member}`),
      { kind: "refused", refusal: "decide.ordered_meanwhile", certain: true },
    ],
  ),
  [
    "case_changed, for a known picture that joined the case",
    problem(409, "case_changed"),
    { kind: "refused", refusal: "decide.known_meanwhile", certain: true },
  ],
  [
    "busy, for another case that opened or ended",
    problem(503, "busy"),
    { kind: "refused", refusal: "decide.busy", certain: true },
  ],
  [
    "invalid_decision at /topic, for a post whose topic changed",
    problem(422, "invalid_decision", "/topic"),
    { kind: "refused", refusal: "decide.topic_changed", certain: true },
  ],
  [
    "invalid_decision at /area, for a post about another place by now",
    problem(422, "invalid_decision", "/area"),
    { kind: "refused", refusal: "decide.area_changed", certain: true },
  ],
  [
    "invalid_decision at a pointer the form has no field for",
    problem(422, "invalid_decision", "/other"),
    { kind: "refused", refusal: "refusal.other" },
  ],
  ["case_not_found", problem(404, "case_not_found"), { kind: "refused", refusal: "refusal.other" }],
  [
    "missing_permission",
    problem(403, "missing_permission"),
    { kind: "refused", refusal: "refusal.missing_permission" },
  ],
])("the hub's %s means this for the form", (_, error, expected) => {
  expect(sentOf(error)).toEqual(expected);
});

const posted = (...kinds: PostBlock["kind"][]): PostRead => ({
  kind: "verified",
  post: { blocks: kinds.map((kind) => ({ kind, text: "One." })) } as unknown as VerifiedPost,
  delisted: [],
});
const unread =
  "You decide without having seen the post here: it did not verify, could not be read, or the hub no longer holds it.";
const less = "You decide on less than the whole post.";

test.each<[string, PostRead, number, string | null]>([
  ["a post of text alone", posted("text"), 0, null],
  [
    "a post with an image not opened",
    posted("text", "image"),
    0,
    `You have not seen 1 image of this post here. ${less}`,
  ],
  ["a post with an image opened", posted("text", "image"), 1, null],
  [
    "a post with two images, one opened",
    posted("image", "image"),
    1,
    `You have not seen 1 image of this post here. ${less}`,
  ],
  [
    "a post with two images and a part it cannot show, none opened",
    posted("image", "image", "unsupported"),
    0,
    `You have not seen 2 images and one part of this post here. ${less}`,
  ],
  [
    "a post with two images opened and two parts it cannot show",
    posted("text", "image", "image", "unsupported", "unsupported"),
    2,
    `You have not seen 2 parts of this post here. ${less}`,
  ],
  [
    "a post with a video and a recording, one played",
    posted("video", "audio"),
    0,
    `You have not seen one part of this post here. ${less}`,
  ],
  ["a post that does not verify", { kind: "unverified" }, 0, unread],
  [
    "a post read without an answer",
    { kind: "failed", error: new ApiNetworkError(false) },
    0,
    unread,
  ],
])(
  "what the moderator has not seen of %s, on the case's form and on a reversal that delists",
  (_, post, seen, expected) => {
    const content = { kind: "post", read: post, seen, played: 1 } as const;
    const delisting = draft({ ground: "illegal", law: "Section 130", delist: true });
    expect([
      unseenOf(t, content),
      complaintUnseenOf(t, "reversed", "remove", delisting, content),
    ]).toEqual([expected, expected]);
  },
);

test.each<[string, PostRead, boolean]>([
  ["a post of text alone", posted("text"), false],
  ["a post with an image", posted("text", "image"), true],
  ["a post with a part this version cannot show", posted("text", "unsupported"), true],
  ["a post that does not verify", { kind: "unverified" }, true],
])("the form offers to delist media where there may be some: %s", (_, read, offered) => {
  expect(offersDelisting({ kind: "post", read, seen: 0, played: 0 })).toBe(offered);
});

test("a post that is gone can be decided, unseen, and has no media to delist", () => {
  expect(unseenOf(t, gonePost)).toBe(unread);
  expect(offersDelisting(gonePost)).toBe(false);
  expect(outcomeHintOf(t, "removed", gonePost, true)).toMatch(
    /^The post is gone, so removing takes nothing down .+ no statement, unless it is terrorist content or you also suspend/,
  );
});

// What the case page says of the reported comment for each answer of the
// hub's staff read, beside its text or in its place, and what the form says
// the moderator decides without having read.
const verified = { comment: { text: "A reply." }, publishedAt: 1767225600 } as PublishedComment;
const unreadComment = "You decide without having read the comment";
test.each<[string, CaseCommentRead, string, string | null]>([
  [
    "published",
    { ok: true, state: "published", comment: verified, reason: null },
    "When this page read it, the comment was published: everyone sees it under the post.",
    null,
  ],
  [
    "hidden by the post's author",
    { ok: true, state: "hidden", comment: verified, reason: null },
    "When this page read it, the post's author had hidden the comment: the post's list does not show it.",
    null,
  ],
  [
    "withheld by a removal",
    { ok: true, state: "withheld", comment: verified, reason: null },
    "When this page read it, a removal withheld the comment: the hub serves it to its writer alone, and to staff through its case.",
    null,
  ],
  [
    "held by the reviewer",
    { ok: true, state: "held", comment: verified, reason: "personal_attack" },
    "When this page read it, the reviewer held this comment: it was not published.",
    null,
  ],
  [
    "sent back by the reviewer",
    { ok: true, state: "rephrase", comment: verified, reason: "mockery" },
    "When this page read it, the reviewer sent this comment back: the writer may send a rephrasing in its place.",
    null,
  ],
  [
    "gone",
    { ok: true, state: "gone", comment: null, reason: null },
    "The hub holds no text of this comment any more: it went with an account, or it was deleted, replaced or gone with its post, and no case needed it.",
    `${unreadComment}: the hub holds no text of it any more.`,
  ],
  [
    "withheld, in an answer that does not verify",
    { ok: true, state: "withheld", comment: null, reason: null },
    "The comment the hub sent does not verify as this writer's comment, so it is not shown.",
    `${unreadComment}: what the hub sent did not verify.`,
  ],
  [
    "not read",
    { ok: false, error: new ApiNetworkError(false) },
    ADMIN_MESSAGES.en["refusal.unreachable"],
    `${unreadComment}: the page could not read it.`,
  ],
])("a comment %s shows as such", (_, read, page, form) => {
  const shown = commentShown(read);
  expect([t(...commentSentence(shown)), unseenOf(t, { kind: "comment", shown })]).toEqual([
    page,
    form,
  ]);
});

// What the case page says of the reported story for each answer of the
// hub's staff read, what the form says a removal does and was not seen,
// and whether it offers to delist the picture.
const unseenPicture =
  "You have not seen the picture of this story here. You decide on less than the whole story.";
const unseenStory =
  "You decide without having seen the story here: it did not verify, could not be read, or the hub no longer holds it.";
test.each<[string, CaseStoryRead, number, RegExp, RegExp, string | null, boolean]>([
  [
    "live, with a picture not opened",
    readStory("live", "image"),
    0,
    /the story was live/,
    /^Removing takes the story down for everyone at once/,
    unseenPicture,
    true,
  ],
  [
    "withheld, with a picture opened",
    readStory("withheld", "image"),
    1,
    /a removal withheld the story/,
    /^Another removal withholds this story already/,
    null,
    true,
  ],
  [
    "live, a text card",
    readStory("live", "text"),
    0,
    /the story was live/,
    /^Removing takes the story down for everyone at once/,
    null,
    false,
  ],
  [
    "ended, with a picture not opened",
    readStory("ended", "image"),
    0,
    /the story had ended/,
    /^The story has ended .+ Its author gets no statement, unless it is terrorist content\./,
    unseenPicture,
    false,
  ],
  [
    "live, with a video that did not play",
    readStory("live", "video"),
    0,
    /the story was live/,
    /^Removing takes the story down for everyone at once/,
    unseenPicture.replace("picture", "video"),
    true,
  ],
  [
    "gone",
    readStory("gone", null),
    0,
    /^The hub holds nothing of this story any more/,
    /^The story is gone/,
    unseenStory,
    false,
  ],
  [
    "in an answer that does not verify",
    readStory("live", null),
    0,
    /does not verify as this author's story/,
    /^Removing takes a live story down/,
    unseenStory,
    true,
  ],
  [
    "its author deleted, with a picture not opened",
    readStory("deleted", "image"),
    0,
    /its author had deleted the story\. The hub keeps it for this case alone/,
    /^The author has deleted the story, .+ they get the statement/,
    unseenPicture,
    true,
  ],
  [
    "not read",
    { ok: false, error: new ApiNetworkError(false) },
    0,
    new RegExp(ADMIN_MESSAGES.en["refusal.unreachable"]),
    /^Removing takes a live story down/,
    unseenStory,
    true,
  ],
])("a story %s shows as such", (_, read, seen, page, removing, unseen, delisting) => {
  const shown = storyShown(read);
  const content = { kind: "story", shown, seen, played: 0 } as const;
  expect(t(...storySentence(shown))).toMatch(page);
  expect(outcomeHintOf(t, "removed", content, false)).toMatch(removing);
  expect([unseenOf(t, content), offersDelisting(content)]).toEqual([unseen, delisting]);
});

// What the page says of the reported profile for each answer of the hub's
// staff read, which words it shows as the new ones, what the form says a
// removal does, and whether it says that the words were not seen.
type ProfileRead = Parameters<typeof profileShown>[0];
const old: ProfileWords = { handle: "quill.fern", display_name: "Quill", bio: "Mocks." };
const profile = (
  state: string,
  now: ProfileWords | null,
  reported: ProfileWords | null = old,
  withheld_fields: ProfileField[] = [],
) => {
  const pictures = { removed: false };
  return { ok: true, data: { state, reported, now, withheld_fields, pictures } } as ProfileRead;
};
const shows = /everyone could see the profile/;
const hides =
  /^Removing hides what you choose at once .+ The account, its posts and its comments stay\./;
const goneHint = /^The profile is gone, so removing hides nothing/;
const [handle, name, bio, goal, links, title, noticed] = [
  { ...old, handle: "fern" },
  { ...old, display_name: "Fern" },
  { ...old, bio: null },
  { ...old, goal: "A saddle." },
  { ...old, links: "https://example.org/" },
  { ...old, title: "Saddler" },
  { ...old, legal_notice: "Quill, 1 Moss Lane" },
];
const failed: ProfileRead = { ok: false, error: new ApiNetworkError(false) };
test.each<[string, ProfileRead, RegExp, ProfileWords | null, RegExp, boolean]>([
  ["with the reported words", profile("shown", { ...old }), shows, null, hides, false],
  ["with another handle", profile("shown", handle), shows, handle, hides, false],
  ["without its bio", profile("shown", bio), shows, bio, hides, false],
  ["with a goal", profile("shown", goal), shows, goal, hides, false],
  ["with links", profile("shown", links), shows, links, hides, false],
  ["with a title", profile("shown", title), shows, title, hides, false],
  ["with a legal notice", profile("shown", noticed), shows, noticed, hides, false],
  [
    "reported by its handle alone",
    profile("shown", old, name, ["display_name"]),
    shows,
    null,
    hides,
    false,
  ],
  ["a removal hid", profile("withheld", { ...old }), /a removal hid/, null, hides, false],
  ["its owner deleted", profile("gone", null), /its owner deleted it/, null, goneHint, false],
  ["of no account", profile("gone", null, null), /account was deleted/, null, goneHint, true],
  ["not read", failed, /^The hub did not answer/, null, hides, true],
])("a profile %s shows as such", (_, read, page, changed, removing, unseen) => {
  const shown = profileShown(read);
  const content = { kind: "profile", shown } as const;
  expect(t(...profileSentence(shown))).toMatch(page);
  expect(shown.kind === "profile" ? changedOf(shown) : null).toEqual(changed);
  expect(outcomeHintOf(t, "removed", content, false)).toMatch(removing);
  expect(unseenOf(t, content)?.includes("without having seen the reported words") ?? false).toBe(
    unseen,
  );
});

test("the words on what a removal does go once no action is chosen", () => {
  const content = { kind: "profile", shown: profileShown(profile("shown", old)) } as const;
  const hint = (chosen: "removed" | "no_action" | null) =>
    outcomeHintOf(t, "removed", content, false, chosen);
  expect([hint("removed"), hint("no_action")]).toEqual([hint(null), null]);
});

// The same for the reported organisation, whose removal holds whatever its page says by then.
type OrganisationRead = Parameters<typeof pageShown>[0];
const notice = { entity: "Fern Ltd", address: "1 Example Street", contact: "office@example.org" };
const words = {
  name: "Fern",
  description: "",
  website: "https://example.org",
  legal_notice: notice,
};
const organisation = (state: string, now: PageWords | null, reported?: string) => {
  const pictures = { reported, removed: false };
  const data = { organisation_id: "0f", state, reported: words, now, pictures };
  return { ok: true, data } as OrganisationRead;
};
const moved = { ...words, legal_notice: { ...notice, address: "2 Example Street" } };
const row = { spent_on: "2026-05-31", amount: 4200 };
const entries = [
  { ...row, id: "01", words: "Two brushes" },
  { ...row, id: "02", words: null },
];
const funded = { ...words, goal: "A press.", fund: { purpose: "Paint", entries } };
const withholds = /^Removing hides the page at once .+ It suspends nobody and closes no account/;
test.each<[string, OrganisationRead, PageWords | null, RegExp, boolean]>([
  ["with the reported words", organisation("shown", { ...words }), null, withholds, false],
  ["with another legal notice", organisation("shown", moved), moved, withholds, false],
  [
    "without its website",
    organisation("unverified", { ...words, website: null }),
    { ...words, website: null },
    withholds,
    false,
  ],
  ["with other words on a fund", organisation("shown", funded), funded, withholds, false],
  ["that closed", organisation("gone", null), null, /^The organisation has closed/, false],
  ["not read", { ok: false, error: new ApiNetworkError(false) }, null, withholds, true],
  ["without its words", { ok: true, data: {} } as OrganisationRead, null, withholds, true],
])("an organisation %s shows as such", (_, read, changed, removing, unseen) => {
  const shown = pageShown(read);
  const content = { kind: "organisation", shown } as const;
  expect(shown.kind === "page" ? shown.changed : null).toEqual(changed);
  expect(outcomeHintOf(t, "removed", content, false)).toMatch(removing);
  expect(unseenOf(t, content) !== null).toBe(unseen);
});

test("a moderator reads what a project says of its goal and its fund, without what was taken back", () => {
  expect(pageRows("project", funded).slice(2)).toEqual([
    ["case.profile_goal", "A press."],
    ["case.project_fund", "Paint"],
    ["case.project_spent", "2026-05-31: Two brushes"],
  ]);
});

test("of a page with a picture the picture can go alone, and the question says so", () => {
  const read = organisation("shown", words, "f1".repeat(33));
  const content = { kind: "organisation", shown: pageShown(read) } as const;
  expect(offeredFields(content)).toEqual(["picture"]);
  expect(offeredFields({ ...content, shown: pageShown(organisation("shown", words)) })).toEqual([]);
  const asked = (fields: ProfileField[]) => {
    const made = bodyOf(draft({ ...guideline, fields }), content, NOW);
    if (!made.ok) throw new Error(made.fields.join());
    return [made.body.fields, questionOf(t, made.body, "organisation", "")];
  };
  expect(asked([])).toEqual([undefined, expect.stringContaining("remove the organisation's page")]);
  expect(asked(["picture"])).toEqual([
    ["picture"],
    expect.stringMatching(
      /^Decide: remove the picture of the page as against [^.]+\. A case is decided once/,
    ),
  ]);
});

// A removal of a request ends all of it, also newer terms than the reported ones.
const ends = /^Removing ends the whole request at once: .+ they can tell who reported them/;
const notRead = requestShown({ ok: false, error: new ApiNetworkError(false) });
test.each<[string, RequestShown, RegExp, boolean]>([
  ["that stands", requestRead("shown"), ends, false],
  ["the hub no longer has", requestRead("gone"), /^The hub no longer has the request/, false],
  ["of a deleted account", requestRead("gone", null), /^The hub no longer has/, true],
  ["not read", notRead, ends, true],
])("a request %s shows as such", (_, shown, removing, unseen) => {
  const content = { kind: "request", shown } as const;
  expect(outcomeHintOf(t, "removed", content, false)).toMatch(removing);
  expect(offersDelisting(content)).toBe(false);
  expect(unseenOf(t, content)?.includes("without having seen the reported words") ?? false).toBe(
    unseen,
  );
});

test("a moderator reads every text one side wrote, and none it left empty", () => {
  const terms = {
    number: 3,
    title: "Harbour",
    agreed: "",
    parts: ["Door.", "Boat."],
    note: "Now.",
  };
  const read = requestRows({ title: "", brief: "", terms, drafts: ["A yard."], answers: ["No."] });
  expect(read.map(([label, values, text]) => `${t(label, values)}: ${text}`)).toEqual([
    "Title of the terms, version 3: Harbour",
    "What part 1 shows: Door.",
    "What part 2 shows: Boat.",
    "Note beside the terms: Now.",
    "Text of draft 1, which nobody published: A yard.",
    "Changes asked for to a draft of the other side, 1: No.",
  ]);
});

test("a profile reported without a bio offers no bio to remove", () => {
  const content = { kind: "profile", shown: profileShown(profile("shown", bio, bio)) } as const;
  expect(offeredFields(content)).toEqual(["handle", "display_name"]);
});

test.each([[true], [false]])(
  "a hint names a suspension only while one is on offer: %s",
  (offered) => {
    const hint = outcomeHintOf(
      t,
      "removed",
      { kind: "story", shown: { kind: "gone" }, seen: 0, played: 0 },
      offered,
    );
    expect(hint?.includes("or you also suspend them or close their account.")).toBe(offered);
  },
);

const REPORTED = ["no_action", "removed"];
test.each<[string, string, string | null, readonly string[]]>([
  ["a report case", "report", "post", ["no_action", "removed"]],
  ["a case of an order", "order", "post", ["no_action", "removed"]],
  ["a case of a known picture", "scan", "story", ["no_action", "removed"]],
  ["an appeal case of a comment", "appeal", "comment", ["appeal_upheld", "appeal_rejected"]],
  ["an appeal case of a non-comment kind", "appeal", "post", []],
  ["an unknown started_by", "future", "post", []],
])("the outcomes offered for %s", (_, startedBy, kind, expected) => {
  expect(caseOutcomesFor(startedBy, kind)).toEqual(expected);
});

const LEIPZIG = { id: "q2079", within: "de-sn", name: { en: "Leipzig", de: "Leipzig" } };
test("a post offers to take its topic and its place off, and nobody else's content does", () => {
  const post = { kind: "post", read: null, seen: 0, played: 0 } as const;
  const offered = (content: Shown) =>
    caseOutcomesFor("report", content.kind, lesserOutcomesOf(content));
  expect(offered(post)).toEqual(REPORTED);
  expect(offered({ ...post, topic: "music", area: LEIPZIG })).toEqual([
    ...REPORTED,
    "topic_removed",
    "area_removed",
  ]);
  expect(offered({ kind: "comment", shown: null })).toEqual(REPORTED);
});

test.each<[string, Partial<{ state: string; paid: boolean; markedAsAd: true }>, boolean]>([
  ["without the label", {}, true],
  ["with its author's label", { paid: true }, false],
  ["with the mark", { markedAsAd: true }, false],
  ["that ended", { state: "ended" }, false],
])(
  "a story %s can get the mark: %s, a post too",
  (_, { state = "live", paid = false, ...mark }, can) => {
    const paidPartnership = paid;
    const story = { content: { kind: "text" }, paidPartnership } as unknown as VerifiedStory;
    const marked = { markedAsAd: false, delisted: [], recordings: new Map(), ...mark };
    const shown = { kind: "story", state, story, ...marked } as const;
    expect(lacksLabel({ kind: "story", shown, seen: 0, played: 0 })).toBe(can);
    if (state !== "live") return;
    const post = { blocks: [], paidPartnership } as unknown as VerifiedPost;
    const read = { kind: "verified", post, delisted: [] } as const;
    expect(lacksLabel({ kind: "post", read, ...mark, seen: 0, played: 0 })).toBe(can);
  },
);

test("the mark of an advertisement is a decision by its own rule, and says that the post stays", () => {
  expect(caseOutcomesFor("report", "post", ["marked_as_ad"])).toEqual([
    ...REPORTED,
    "marked_as_ad",
  ]);
  const chosen = draft({ ...illegal, ...suspends, outcome: "marked_as_ad", rule: "hate" });
  const body = {
    outcome: "marked_as_ad",
    ground: "guideline",
    rule: "unlabelled_ad",
    explanation: why,
  } as const;
  expect(bodyOf(chosen, aPost, NOW)).toEqual({ ok: true, body });
  expect(outcomeHintOf(t, "marked_as_ad", aPost, false)).toMatch(
    /^For advertising .+ The post stays/,
  );
  const notes = (reversed: boolean) =>
    decisionNotes(t, decision(body), reversed, "post", "en").map(([id]) => id);
  expect([notes(false), notes(true)]).toEqual([["case.marked_as_ad"], ["case.mark_reversed"]]);
  const refused = problem(422, "invalid_decision", "/outcome");
  expect(sentOf(refused, body)).toMatchObject({ refusal: "decide.not_marked", certain: true });
});

test("a topic taken off names what the moderator saw, and says that the post stays", () => {
  const content: Shown = { kind: "post", read: null, topic: "music", seen: 0, played: 0 };
  // Whatever a removal would take is left over from before.
  const chosen = draft({ ...illegal, ...suspends, outcome: "topic_removed", rule: "hate" });
  const body = {
    outcome: "topic_removed",
    topic: "music",
    ground: "guideline",
    rule: "other",
    explanation: why,
  } as const;
  expect(bodyOf(chosen, content, NOW)).toEqual({ ok: true, body });
  expect(questionOf(t, body, "post", "")).toMatch(
    /take the topic off .+: Music\. The post stays\./,
  );
  const notes = (reversed: boolean) =>
    decisionNotes(t, decision(body), reversed, "post", "en").map(([id, values]) => t(id, values));
  expect(notes(false)).toEqual([
    "The post stays without this topic: Music. Its author cannot give it this one again.",
  ]);
  expect(notes(true)).toEqual([expect.stringMatching(/^A complaint reversed this .+: Music\.$/)]);
});

test("a place taken off is named in the page's language, by one of two rules, and the post stays", () => {
  const munich = { id: "q1726", within: "de-by", name: { en: "Munich", de: "München" } };
  const content: Shown = { kind: "post", read: null, area: munich, seen: 0, played: 0 };
  // A rule of a removal is left over from before, and no rule for a place.
  const left = draft({ ...illegal, ...suspends, outcome: "area_removed", rule: "hate" });
  expect(bodyOf(left, content, NOW)).toEqual({ ok: false, fields: ["rule"] });
  const body = {
    outcome: "area_removed",
    area: "q1726",
    ground: "guideline",
    rule: "privacy",
    explanation: why,
  } as const;
  expect(bodyOf({ ...left, rule: "privacy" }, content, NOW)).toEqual({ ok: true, body });
  expect(questionOf(t, body, "post", "", "Munich")).toMatch(
    /place off .+: Munich\. The post stays\./,
  );
  const notes = (reversed: boolean, locale = "en") =>
    decisionNotes(t, decision({ ...body, area: munich }), reversed, "post", locale).map(
      ([id, values]) => t(id, values),
    );
  expect(notes(false)).toEqual([
    "The post stays without this place: Munich. Its author cannot give it this one again.",
  ]);
  expect(notes(true, "de")).toEqual([
    expect.stringMatching(/^A complaint reversed .+: München\.$/),
  ]);
});

test("only who entered none of a case's orders can say that no authority ordered it", () => {
  const by = (staff: string) => ({ staff }) as unknown as OrderView;
  const five = ["gone", "errors", "unclear", "impossible", "owner"];
  expect(notFollowedFor([by("a"), by("b")], "b")).toEqual(five);
  expect(notFollowedFor([by("a"), by("b")], "c")).toEqual([...five, "not_an_order"]);
});

test("no action on an ordered case asks why, and the question and the case say it", () => {
  const chosen = draft({ outcome: "no_action", ordered: "content", reason: "A forged mail." });
  const content: Shown = { kind: "post", read: null, seen: 0, played: 0 };
  expect(bodyOf(chosen, content, NOW)).toEqual({ ok: false, fields: ["not_followed"] });
  const checked = bodyOf({ ...chosen, notFollowed: "not_an_order" }, content, NOW);
  const body = {
    outcome: "no_action",
    not_followed: "not_an_order",
    explanation: "A forged mail.",
  } as const;
  expect(checked).toEqual({ ok: true, body });
  expect(questionOf(t, body, "post", "")).toContain(
    "The order is not followed: no authority ordered this.",
  );
  expect(
    decisionNotes(t, decision(body), false, "post", "en").map(([id, values]) => t(id, values)),
  ).toEqual(["The order was not followed: no authority ordered this."]);
});

test("a removal that orders ask for is by the last one's law, keeps terrorist content and delists none", () => {
  const order = (kind: string, legal_basis: string) =>
    ({ order: { kind, legal_basis } }) as unknown as OrderView;
  const orders = [order("content", "Section 130"), order("terrorist", "Article 3")];
  const content: Shown = { kind: "post", read: null, seen: 0, played: 0 };
  const removed = { outcome: "removed", explanation: "Ordered.", delist: true } as const;
  const body = { outcome: "removed", ground: "illegal", explanation: "Ordered." };
  expect(bodyOf({ ...draftFor(orders), ...removed }, content, NOW)).toEqual({
    ok: true,
    body: { ...body, law: "Section 130", terrorist: true },
  });
  expect(bodyOf({ ...draftFor(orders.slice(0, 1)), ...removed }, content, NOW)).toEqual({
    ok: true,
    body: { ...body, law: "Section 130", delist_media: true },
  });
  const silent = orders.slice(0, 1).map((view) => ({ ...view, silent_until: NOW + 1 }));
  const suspended = { ...removed, sanction: "suspend", days: "7" } as const;
  expect(bodyOf({ ...draftFor(silent, [], NOW), ...suspended }, content, NOW)).toEqual({
    ok: true,
    body: { ...body, law: "Section 130" },
  });
  expect(draftFor(silent, [], NOW + 1).silent).toBe(false);
  expect(draftFor([])).toEqual(EMPTY_DRAFT);
});

test("every decision on a known picture names it, and a right match closes the account", () => {
  const content: Shown = { kind: "post", read: null, seen: 0, played: 0 };
  const known = { ...draftFor([], ["a1"]), reason: "A lake.", explanation: "Abuse.", law: "184b" };
  const said = (body: NewDecision) => questionOf(t, body, "post", "");
  const removed: Draft = { ...known, outcome: "removed" };
  expect(bodyOf({ ...removed, ground: "illegal" }, content, NOW)).toEqual({
    ok: false,
    fields: ["matched"],
  });

  const right = bodyOf({ ...removed, ...matchedDraft(true, record([])) }, content, NOW);
  const body: NewDecision = {
    outcome: "removed",
    known_images: ["a1"],
    matched: true,
    ground: "illegal",
    law: "184b",
    delist_media: true,
    close_account: "grave",
    explanation: "Abuse.",
  };
  expect(right).toEqual({ ok: true, body });
  expect(said(body)).toContain("You say that the match with the list is right.");
  // They read nothing of it for up to 28 days, so the question does not say that they can.
  expect(said(body)).not.toContain("They can still sign in");
  expect(said({ ...body, matched: false })).toContain("They can still sign in");
  const gone = bodyOf({ ...removed, ...matchedDraft(true, null) }, content, NOW);
  expect(gone.ok && gone.body.close_account).toBeUndefined();

  expect(matchedDraft(false, record([]))).toMatchObject({ ground: null, delist: false });
  // Of a page the list knows the picture, so a right match removes at least that.
  const page = { ...aProfile, shown: null };
  const ofPage = { ...removed, ...matchedDraft(true, null, ["bio", "picture"]) };
  const picture = bodyOf(ofPage, page, NOW);
  expect(picture.ok && picture.body.fields).toEqual(["picture"]);
  const spared = bodyOf({ ...ofPage, fields: ["bio"] }, page, NOW);
  expect(spared).toEqual({ ok: false, fields: ["fields"] });
  const none = bodyOf({ ...known, outcome: "no_action" }, content, NOW);
  const wrong: NewDecision = { outcome: "no_action", known_images: ["a1"], explanation: "A lake." };
  expect(none).toEqual({ ok: true, body: wrong });
  expect(said(wrong)).toContain("You say that the match with the list is wrong.");

  const until = Date.UTC(2027, 0, 20) / 1000;
  const waits = { ...decision({ ...body, area: null }), untold_until: until };
  const notes = decisionNotes(t, waits, false, "post", "en").map(([id, values]) => t(id, values));
  expect(notes[0]).toContain("The match with the list was right.");
  expect(notes[1]).toContain("until Wednesday, January 20, 2027");
  const silent = decisionNotes(t, { ...waits, silent: true }, false, "post", "en");
  expect(silent[1]?.[0]).toBe("case.silent");
});

const delists = draft({ ...illegal, delist: true });

const unopened: Shown = { kind: "post", read: posted("image"), seen: 0, played: 0 };

test.each<[string, ComplaintOutcome, Reversal, Draft, Shown]>([
  ["a removal that keeps the media", "reversed", "remove", draft(illegal), unopened],
  [
    "a guideline removal with the box ticked before",
    "reversed",
    "remove",
    draft({ ground: "guideline", delist: true }),
    unopened,
  ],
  ["an upheld complaint", "upheld", "remove", delists, unopened],
  ["a later reversal, which takes no removal", "reversed", "repeat", delists, unopened],
  ["a post whose read runs", "reversed", "remove", delists, aPost],
  ["a story that is gone", "reversed", "remove", delists, aStory("gone", null)],
])("the complaint's form says nothing unseen for %s", (_, outcome, reversal, removal, content) => {
  expect(complaintUnseenOf(t, outcome, reversal, removal, content)).toBeNull();
});

const decision = (fields: Partial<Decision>) => ({ ...fields }) as Decision;

test.each<[string, Decision, boolean, string[], Kind?]>([
  [
    "no action",
    decision({ outcome: "no_action", withheld: false, delist_media: false }),
    false,
    [],
  ],
  [
    "a removal that withheld the post",
    decision({ outcome: "removed", withheld: true, delist_media: false }),
    false,
    ["The decision withholds the post: the hub no longer serves it."],
  ],
  [
    "a removal that withheld the post and delists its media",
    decision({ outcome: "removed", withheld: true, delist_media: true }),
    false,
    [
      "The decision withholds the post: the hub no longer serves it.",
      "The decision orders the post's media taken off the platform (delisted). This cannot be undone.",
    ],
  ],
  [
    "a removal that withheld a comment",
    decision({ outcome: "removed", withheld: true, delist_media: false }),
    false,
    ["The decision withholds the comment: the hub no longer serves it."],
    "comment",
  ],
  [
    "a removal of a comment already gone",
    decision({ outcome: "removed", withheld: false, delist_media: false }),
    false,
    ["Nothing was withheld: the comment was already gone when the case was decided."],
    "comment",
  ],
  [
    "a removal of a comment, reversed by a complaint",
    decision({ outcome: "removed", withheld: true, delist_media: false }),
    true,
    [
      "A complaint reversed this decision: it no longer applies, and the comment is back as it stood before the removal, if it still exists.",
    ],
    "comment",
  ],
  [
    "a removal of a story that had ended",
    decision({ outcome: "removed", withheld: false, delist_media: false }),
    false,
    ["Nothing was withheld: the story had already ended or was gone when the case was decided."],
    "story",
  ],
  [
    "a removal of a story that suspended its author, reversed by a complaint",
    decision({ outcome: "removed", withheld: true, suspended_until: NOW }),
    true,
    [
      "A complaint reversed this decision: it no longer applies, and the hub serves the story again until its end, if it still exists and no other case withholds it.",
      "With this decision the hub had suspended the account of the story's author until Thursday, January 1, 2026, 12:00 AM. The reversal ended that suspension.",
    ],
    "story",
  ],
  [
    "a removal of a story whose suspension a moderator ended before the reversal",
    decision({
      outcome: "removed",
      withheld: true,
      suspended_until: NOW + 86_400,
      suspension_end: { ended_at: NOW, reasons: "The warning was wrong." },
    }),
    true,
    [
      "A complaint reversed this decision: it no longer applies, and the hub serves the story again until its end, if it still exists and no other case withholds it.",
      "With this decision the hub had suspended the account of the story's author until Friday, January 2, 2026, 12:00 AM. A moderator ended that suspension early, on Thursday, January 1, 2026, 12:00 AM.",
    ],
    "story",
  ],
  [
    "a removal from a profile that closed its owner's account",
    decision({
      outcome: "removed",
      withheld: true,
      fields: ["bio"],
      withheld_fields: ["bio"],
      account_closed: "grave",
    }),
    false,
    [
      "The decision hides from everyone but the profile's owner: Bio.",
      "With this decision the hub closed the account of the profile's owner, because the moderator held the content to be so grave that no warning was due. It stays closed unless a complaint reverses this decision or staff take it back.",
    ],
    "profile",
  ],
  [
    "a removal of a post that closed its author's account after a suspension",
    decision({ outcome: "removed", withheld: true, account_closed: "after_suspension" }),
    false,
    [
      "The decision withholds the post: the hub no longer serves it.",
      "With this decision the hub closed the account of the post's author, after an earlier suspension. It stays closed unless a complaint reverses this decision or staff take it back.",
    ],
    "post",
  ],
  [
    "a removal of a comment that closed its writer's account, reversed by a complaint",
    decision({ outcome: "removed", withheld: true, account_closed: "after_suspension" }),
    true,
    [
      "A complaint reversed this decision: it no longer applies, and the comment is back as it stood before the removal, if it still exists.",
      "With this decision the hub had closed the account of the comment's writer. The reversal opened it again, unless another decision closed or suspended it too.",
    ],
    "comment",
  ],
  [
    "a removal of a profile that says other words, which suspended its owner for repeated breaches",
    decision({
      outcome: "removed",
      withheld: false,
      fields: ["bio"],
      suspended_until: NOW,
      counted_removals: 2,
    }),
    false,
    [
      "Nothing was withheld: the profile no longer had the reported words, or was gone, when the case was decided.",
      "Not hidden, because the profile no longer had the reported words there: Bio.",
      "With this decision the hub suspended the account of the profile's owner until Thursday, January 1, 2026, 12:00 AM.",
      "The suspension rests on repeated breaches: 2 earlier removals or warnings of this person counted.",
    ],
    "profile",
  ],
  [
    "a removal of two parts of a profile that still said one",
    decision({
      outcome: "removed",
      withheld: true,
      fields: ["display_name", "bio"],
      withheld_fields: ["display_name"],
    }),
    false,
    [
      "The decision hides from everyone but the profile's owner: Name on the profile. The rest of the profile stays public. It does not touch the account or its posts.",
      "Not hidden, because the profile no longer had the reported words there: Bio.",
    ],
    "profile",
  ],
  [
    "a removal of a post already gone",
    decision({ outcome: "removed", withheld: false, delist_media: false }),
    false,
    ["Nothing was withheld: the post was already gone when the case was decided."],
  ],
  [
    "a removal of a post already gone that chose delisting",
    decision({ outcome: "removed", withheld: false, delist_media: true }),
    false,
    [
      "Nothing was withheld: the post was already gone when the case was decided. No media was delisted, although the decision chose it.",
    ],
  ],
  [
    "a removal that delists the media, reversed by a complaint",
    decision({ outcome: "removed", withheld: true, delist_media: true }),
    true,
    [
      "A complaint reversed this decision: it no longer applies, and the hub serves the post again if it still exists and no other case withholds it.",
      "The decision orders the post's media taken off the platform (delisted). This cannot be undone.",
    ],
  ],
  [
    "no action, reversed by a complaint",
    decision({ outcome: "no_action", withheld: false, delist_media: false }),
    true,
    [
      "A complaint reversed this decision: it no longer applies, and a removal on a case of its own took its place.",
    ],
  ],
  [
    "a warning that suspends",
    decision({ outcome: "warned", withheld: false, messages: [2], suspended_until: NOW }),
    false,
    [
      "The decision warns the person who wrote the messages. At fault: message 3. The messages stay with everyone who has them.",
      "With this decision the hub suspended the account of the person who wrote the messages until Thursday, January 1, 2026, 12:00 AM.",
      "The suspension rests on an earlier removal or warning of this person as against the law.",
    ],
    "messages",
  ],
  [
    "a warning, reversed by a complaint",
    decision({ outcome: "warned", withheld: false, messages: [2], delist_media: true }),
    true,
    [
      "A complaint reversed this decision: the warning no longer applies and counts for nothing.",
      "The decision orders the photos of the messages at fault taken off the platform (delisted). This cannot be undone.",
    ],
    "messages",
  ],
  [
    "a removal with a suspension whose order ended",
    decision({ outcome: "removed", withheld: true, suspended_until: NOW, fell_at: NOW }),
    true,
    [
      "The order that this decision rested on no longer holds, so the hub reversed the decision: what it removed is shown again, as far as it still exists and no other case withholds it.",
      expect.stringMatching(
        /^With this decision the hub had suspended .* The reversal ended that suspension\.$/,
      ),
    ],
    "post",
  ],
  [
    "a topic taken off, which staff took back",
    decision({
      ...{ outcome: "topic_removed", topic: "music" },
      taken_back: { taken_back_at: NOW, reasons: why },
    }),
    true,
    [
      "Staff took this decision back: the post has this topic again, unless its author chose another or deleted the post: Music.",
    ],
  ],
])("a decision of %s says what it did", (_, given, reversed, expected, kind = "post") => {
  expect(
    decisionNotes(t, given, reversed, kind, "en").map(([id, values]) => t(id, values)),
  ).toEqual(expected);
});

// The hub sends the closed sets in lowercase, whatever api/openapi.json says.
const content = (kind: string, comment_id: string | null = null) =>
  ({ kind, author: "5f".repeat(16), post_id: "01".repeat(33), comment_id }) as ContentRef;
const story = { kind: "story", story_id: "03".repeat(33) } as ContentRef;
const caseOf = (outcome: string, complaintOutcomes: (string | null)[], of = content("post")) =>
  ({
    content: of,
    started_by: "report",
    decision: { outcome },
    complaints: complaintOutcomes.map((o) => ({ decision: o === null ? null : { outcome: o } })),
  }) as unknown as CaseView;

test.each<[string, CaseView, Party, Reversal, string[]]>([
  ["the author's complaint", caseOf("removed", [null]), "author", "lift", ["upheld", "reversed"]],
  [
    "a reporter's complaint against a removal",
    caseOf("removed", [null]),
    "reporter",
    "not_built",
    ["upheld"],
  ],
  [
    "a reporter's complaint against a removal another complaint reversed",
    caseOf("removed", ["reversed", null]),
    "reporter",
    "not_built",
    ["upheld"],
  ],
  [
    "a reporter's complaint against no action",
    caseOf("no_action", ["upheld", null]),
    "reporter",
    "remove",
    ["upheld", "reversed"],
  ],
  [
    "a reporter's complaint against no action another complaint reversed",
    caseOf("no_action", ["reversed", null]),
    "reporter",
    "repeat",
    ["upheld", "reversed"],
  ],
  [
    "a reporter's complaint against a decision this version has no word for",
    caseOf("restricted", [null]),
    "reporter",
    "not_built",
    ["upheld"],
  ],
  [
    "the author's complaint against a topic taken off",
    caseOf("topic_removed", [null]),
    "author",
    "give_topic",
    ["upheld", "reversed"],
  ],
  [
    "the author's complaint against a place taken off",
    caseOf("area_removed", [null]),
    "author",
    "give_area",
    ["upheld", "reversed"],
  ],
  [
    "the author's complaint against the mark on a story",
    caseOf("marked_as_ad", [null], story),
    "author",
    "take_mark",
    ["upheld", "reversed"],
  ],
  [
    "a complaint on a case of a story without its id",
    caseOf("removed", [null], content("story")),
    "author",
    "unknown",
    [],
  ],
  [
    "a complaint on a case of a comment without its id",
    caseOf("removed", [null], content("comment")),
    "author",
    "unknown",
    [],
  ],
  [
    "a complaint on a case of a kind this version does not know",
    caseOf("no_action", [null], content("later")),
    "reporter",
    "unknown",
    [],
  ],
])("%s reverses as %s and offers what the hub takes", (_, view, party, reversal, outcomes) => {
  expect([reversalOf(view, party), outcomesFor(reversalOf(view, party), aPost)]).toEqual([
    reversal,
    outcomes,
  ]);
});

test("a complaint reverses no action with a warning only for messages the page has", () => {
  const offered = (shown: MessagesShown | null) =>
    outcomesFor("remove", messagesOf(shown)).includes("reversed");
  const failed = { kind: "failed", refusal: "refusal.unreachable" } as const;
  expect([offered({ kind: "gone" }), offered(failed), offered(null)]).toEqual([false, false, true]);
});

test("whoever was warned for messages reads no hint at who reported in any reasons", () => {
  const hint = (...[kind, reader]: Parameters<typeof reasonsHintOf>) =>
    /^Name neither the person who reported/.test(t(reasonsHintOf(kind, reader)));
  expect(hint("messages", "author")).toBe(true);
  expect(hint("messages", "reporter")).toBe(false);
  expect(hint("post", "author")).toBe(false);
});

const spam = draft({ ground: "guideline", rule: "spam" });

test("a decided complaint reads the case again when it lifts what was said of its reports", () => {
  const said = (...lifted: (number | null)[]): CaseView =>
    Object.assign(caseOf("no_action", [null]), {
      reports: lifted.map((lifted_at) => ({ unfounded: { measure: "counted", lifted_at } })),
    });
  expect([
    liftsUnfounded(said(null), "reporter", "unfounded_lifted"),
    liftsUnfounded(said(null), "reporter", "reversed"),
    liftsUnfounded(said(null), "reporter", "upheld"),
    liftsUnfounded(said(1), "reporter", "reversed"),
    liftsUnfounded(said(), "reporter", "reversed"),
    liftsUnfounded(said(null), "author", "reversed"),
  ]).toEqual([true, true, false, false, false, false]);
});

test("a complaint offers to lift that a report was unfounded only where the decision says so", () => {
  expect(outcomesFor("remove", aPost, true)).toEqual(["upheld", "unfounded_lifted", "reversed"]);
  const body = { outcome: "unfounded_lifted", reasons: why } as const;
  expect(complaintBodyOf(body.outcome, why, "remove", spam, aPost, true)).toEqual({
    ok: true,
    body,
  });
  expect(complaintBodyOf(body.outcome, why, "remove", spam, aPost)).toEqual({
    ok: false,
    fields: ["outcome"],
  });
});

test.each<[string, Parameters<typeof complaintBodyOf>, ReturnType<typeof complaintBodyOf>]>([
  [
    "nothing chosen and nothing written",
    [null, "", "lift", EMPTY_DRAFT, aPost],
    { ok: false, fields: ["outcome", "reasons"] },
  ],
  [
    "reasons of 2001 characters",
    ["upheld", "x".repeat(2001), "lift", EMPTY_DRAFT, aPost],
    { ok: false, fields: ["reasons"] },
  ],
  [
    "the author's reversal with reasons",
    ["reversed", why, "lift", spam, aPost],
    { ok: true, body: { outcome: "reversed", reasons: why } },
  ],
  [
    "a reporter's reversal of no action, with a removal against the guideline",
    ["reversed", "The post is spam.", "remove", spam, aPost],
    {
      ok: true,
      body: {
        outcome: "reversed",
        reasons: "The post is spam.",
        removal: { ground: "guideline", rule: "spam", explanation: why },
      },
    },
  ],
  [
    "a reporter's reversal of no action, with a removal against the law",
    ["reversed", why, "remove", draft({ ...illegal, delist: true }), aPost],
    {
      ok: true,
      body: {
        outcome: "reversed",
        reasons: why,
        removal: { ground: "illegal", law: "Section 130", delist_media: true, explanation: why },
      },
    },
  ],
  [
    "a reporter's reversal of no action, with nothing of the removal",
    ["reversed", why, "remove", EMPTY_DRAFT, aPost],
    { ok: false, fields: ["ground", "explanation"] },
  ],
  [
    "a reporter's complaint against no action upheld, with a removal left over",
    ["upheld", why, "remove", spam, aPost],
    { ok: true, body: { outcome: "upheld", reasons: why } },
  ],
  [
    "a reversal of no action another complaint reversed, which takes no removal",
    ["reversed", why, "repeat", spam, aPost],
    { ok: true, body: { outcome: "reversed", reasons: why } },
  ],
  [
    "a reversal this version cannot send",
    ["reversed", why, "not_built", EMPTY_DRAFT, aPost],
    { ok: false, fields: ["outcome"] },
  ],
  [
    "a reporter's reversal of no action on a comment, with a removal against the law",
    ["reversed", why, "remove", draft({ ...illegal, delist: true }), aComment],
    {
      ok: true,
      body: {
        outcome: "reversed",
        reasons: why,
        removal: { ground: "illegal", law: "Section 130", explanation: why },
      },
    },
  ],
  [
    "a reporter's reversal of no action on messages, with a warning",
    ["reversed", why, "remove", { ...spam, messages: [1] }, someMessages],
    {
      ok: true,
      body: {
        outcome: "reversed",
        reasons: why,
        removal: { ground: "guideline", rule: "spam", messages: [1], explanation: why },
      },
    },
  ],
  [
    "a reporter's reversal on a text story, with the box ticked before the page could read it",
    ["reversed", why, "remove", draft({ ...illegal, delist: true }), aStory("live", "text")],
    {
      ok: true,
      body: {
        outcome: "reversed",
        reasons: why,
        removal: { ground: "illegal", law: "Section 130", explanation: why },
      },
    },
  ],
])("the complaint's body for %s", (_, given, expected) => {
  expect(complaintBodyOf(...given)).toEqual(expected);
});

const reversal =
  "The case's decision no longer applies: the hub serves the post to everyone again at once, with its likes and comments, if it still exists and no other case withholds it. Images the removal took off the platform stay off. The author reads your reasons.";
const yours =
  "You made the case's decision yourself. The hub records that you decide this complaint about it too.";
const once = "A complaint is decided once: this page cannot change the decision afterwards.";

const removal = { ground: "illegal", law: "Section 130", explanation: why } as const;

test.each<[string, NewComplaintDecision, Party, Reversal, boolean, string, Kind?]>([
  [
    "a reversal of the author's complaint",
    { outcome: "reversed", reasons: why },
    "author",
    "lift",
    false,
    `${reversal} ${once}`,
  ],
  [
    "the author's complaint upheld",
    { outcome: "upheld", reasons: why },
    "author",
    "lift",
    false,
    `The case's decision stands, and the post's author reads your reasons. ${once}`,
  ],
  [
    "a reporter's complaint upheld",
    { outcome: "upheld", reasons: why },
    "reporter",
    "remove",
    false,
    `The case's decision stands, and the person who reported the post reads your reasons. ${once}`,
  ],
  [
    "a reversal by the moderator of the case's decision",
    { outcome: "reversed", reasons: why },
    "author",
    "lift",
    true,
    `${reversal} ${yours} ${once}`,
  ],
  [
    "a reporter's reversal of no action with a removal that delists the media",
    { outcome: "reversed", reasons: why, removal: { ...removal, delist_media: true } },
    "reporter",
    "remove",
    false,
    `The case's decision no longer applies, and the post is removed for everyone at once, with its media taken off the platform for good. The post's author reads your explanation and can complain about the removal. The person who complained reads your reasons. Every person who reported the post in this case reads that the decision was reversed and the post removed. If the post has an open case, the removal decides it too, and its reporters read the removal with the ground you chose, though you may not have read their reports. ${once}`,
  ],
  [
    "a reversal of no action another complaint reversed",
    { outcome: "reversed", reasons: why },
    "reporter",
    "repeat",
    false,
    `The case's decision no longer applies, as an earlier complaint decided. The post stays removed by that complaint's removal, nothing else changes, and the person who reported the post reads your reasons. ${once}`,
  ],
  [
    "an upholding of a decision of no action another complaint reversed",
    { outcome: "upheld", reasons: why },
    "reporter",
    "repeat",
    false,
    `The person who reported the post reads that the decision stands, with your reasons, although an earlier complaint reversed it, which they read as well. ${once}`,
  ],
  [
    "a reversal of the writer's complaint",
    { outcome: "reversed", reasons: why },
    "author",
    "lift",
    false,
    `The case's decision no longer applies: the comment is back under its post at once, as it stood before the removal, if it still exists. The comment's writer reads your reasons. ${once}`,
    "comment",
  ],
  [
    "a reversal of a story's removal",
    { outcome: "reversed", reasons: why },
    "author",
    "lift",
    false,
    `The case's decision no longer applies: the hub serves the story to everyone again at once, until its end, if it still exists and no other case withholds it. If the story has ended, this corrects the record and serves nothing again. A picture the removal took off the platform stays off. The author reads your reasons. ${once}`,
    "story",
  ],
  [
    "a reversal of a profile's removal",
    { outcome: "reversed", reasons: why },
    "author",
    "lift",
    false,
    `The case's decision no longer applies: what it removed shows to everyone again at once where the profile still has it. What the owner has replaced meanwhile stays replaced, and a removed handle the profile no longer has is kept for the owner alone for 30 days. The owner reads your reasons. ${once}`,
    "profile",
  ],
  [
    "the writer's complaint upheld",
    { outcome: "upheld", reasons: why },
    "author",
    "lift",
    false,
    `The case's decision stands, and the comment's writer reads your reasons. ${once}`,
    "comment",
  ],
  [
    "a reporter's reversal of no action on a comment, with a removal",
    { outcome: "reversed", reasons: why, removal },
    "reporter",
    "remove",
    false,
    `The case's decision no longer applies, and the comment is removed for everyone at once. The comment's writer reads your explanation and can complain about the removal. The person who complained reads your reasons. Every person who reported the comment in this case reads that the decision was reversed and the comment removed. If the comment has an open case, the removal decides it too, and its reporters read the removal with the ground you chose, though you may not have read their reports. ${once}`,
    "comment",
  ],
  [
    "a reversal of no action on a comment another complaint reversed",
    { outcome: "reversed", reasons: why },
    "reporter",
    "repeat",
    false,
    `The case's decision no longer applies, as an earlier complaint decided. The comment stays removed by that complaint's removal, nothing else changes, and the person who reported the comment reads your reasons. ${once}`,
    "comment",
  ],
  [
    "a reporter's reversal of no action on messages, with a warning",
    { outcome: "reversed", reasons: why, removal: { ...removal, messages: [0, 2] } },
    "reporter",
    "remove",
    false,
    `The case's decision no longer applies, and the person who wrote the messages is warned. They read messages 1, 3 and your explanation, and can complain about the warning. The person who complained reads your reasons. Every person who reported the messages in this case reads that the decision was reversed and a warning given. If the same messages have an open case, the warning decides it too, and its reporters read the warning with the ground you chose, though you may not have read their reports. ${once}`,
    "messages",
  ],
])(
  "the question before %s says what happens",
  (_, body, party, reversal, first, expected, kind = "post") => {
    expect(complaintQuestionOf(t, body, party, reversal, first, kind, null)).toBe(expected);
  },
);

test.each<[ComplaintOutcome, Partial<Decision>, boolean, string]>([
  ["reversed", { suspended_until: NOW }, true, "ends the suspension of the comment's writer"],
  ["upheld", { suspended_until: NOW }, false, "the suspension"],
  [
    "reversed",
    { suspended_until: NOW, suspension_end: { ended_at: NOW, reasons: why } },
    false,
    "the suspension",
  ],
  ["reversed", { account_closed: "grave" }, true, "opens the account of the comment's writer"],
  ["upheld", { account_closed: "grave" }, false, "the account"],
])(
  "the question before %s of a decision with %j says what a reversal ends: %s",
  (outcome, did, says, words) => {
    const body = { outcome, reasons: why };
    const sanction = sanctionOf(decision({ outcome: "removed", withheld: true, ...did }));
    const question = complaintQuestionOf(t, body, "author", "lift", false, "comment", sanction);
    expect(question.includes(words)).toBe(says);
  },
);

const asked = (reversal: Reversal): Asked => ({
  body: { outcome: "reversed", reasons: why },
  reversal,
});

test.each<[string, Stage<Asked>, Reversal, boolean]>([
  [
    "a question asked for the case as it is",
    { kind: "asking", body: asked("remove") },
    "remove",
    false,
  ],
  [
    "a question asked before another complaint reversed the decision",
    { kind: "asking", body: asked("remove") },
    "repeat",
    true,
  ],
  [
    "a body out, which the hub may hold",
    { kind: "sending", body: asked("remove"), asked: true },
    "repeat",
    false,
  ],
  [
    "a body kept after a lost answer",
    { kind: "lost", body: asked("remove"), refusal: null },
    "repeat",
    false,
  ],
])("whether %s goes back to the fields", (_, stage, reversal, expected) => {
  expect(askedBefore(stage, reversal)).toBe(expected);
});

test("the page offers to end a suspension only while it runs", () => {
  const runs = (fields: Partial<Decision>, complaint: string | null = null) =>
    suspensionRuns({ ...caseOf("removed", [complaint]), decision: decision(fields) }, NOW);
  const suspended_until = NOW + DAY;
  expect(runs({ suspended_until }, "upheld")).toBe(true);
  expect(runs({})).toBe(false);
  expect(runs({ suspended_until: NOW })).toBe(false);
  expect(runs({ suspended_until }, "reversed")).toBe(false);
  expect(runs({ suspended_until, taken_back: { taken_back_at: NOW, reasons: why } })).toBe(false);
  expect(runs({ suspended_until, suspension_end: { ended_at: NOW, reasons: why } })).toBe(false);
});

const me = "7d".repeat(16);
const author = (outcome: string | null) => ({ party: "author", decision: outcome && { outcome } });
const standing = (fields: object, complaints: object[] = [], more: object = {}) =>
  ({
    ...{ content: content("post"), complaints, orders: [], reports: [{}], ...more },
    decision: decision({ outcome: "removed", withheld: true, staff: me, ...fields }),
  }) as unknown as CaseView;

test.each<[string, CaseView, boolean, boolean]>([
  ["a removal", standing({}), true, true],
  ["the warning of another", standing({ outcome: "warned", staff: "x" }), false, true],
  ["terrorist content", standing({ terrorist: true }), false, true],
  ["a known picture", standing({ matched: true }), false, true],
  ["a removal that a complaint left standing", standing({}, [author("upheld")]), false, true],
  ["a removal under an open complaint", standing({}, [author(null)]), false, false],
  ["one that a complaint reversed", standing({}, [author("reversed")]), false, false],
  ["one that an order names", standing({}, [], { orders: [{}] }), false, false],
  ["one that an order named", standing({}, [], { orders: [{ ended: "withdrawn" }] }), true, true],
  ["no action", standing({ outcome: "no_action", withheld: false }), false, false],
  ["a removal of what was gone", standing({ withheld: false }), false, false],
])("whether who decided %s, and an owner, can take it back", (_, view, decider, owner) => {
  expect(takesBack(view, { staff: me, owner: false })).toBe(decider);
  expect(takesBack(view, { staff: "other", owner: true })).toBe(owner);
  expect(takesBack(view, { staff: "other", owner: false })).toBe(false);
});

test("the question before a decision is taken back names what ends and who has to hear of it", () => {
  const ask = (view: CaseView) => takeBackQuestionOf(t, view, "post", (at) => `<${at}>`);
  expect(ask(standing({ outcome: "marked_as_ad" }))).toBe(
    "The case's decision no longer applies: the mark goes off the post at once. The author reads your reasons. Whoever reported this reads that the decision was reversed, without your reasons. This page cannot bring the decision back.",
  );
  const crime_reports = [1, 3, 2].map((reported_at) => ({ report: { reported_at } }));
  const grave = { matched: true, account_closed: "grave", untold_until: 9, silent: true };
  const question = ask(standing(grave, [], { crime_reports }));
  expect(question).toContain("Images the removal took off the platform stay off.");
  expect(question).toContain("This also opens the account of the post's author");
  expect(question).toContain("at the latest on <9>. The copy that the hub keeps");
  expect(question).toContain("The police were told of this case, last on <3>");
  expect(question).not.toContain("Whoever reported this");
});

test.each([
  ["nothing_to_take_back", 409],
  ["complaint_open", 409],
  ["order_holds", 409],
  ["owner_only", 403],
  ["busy", 503],
] as const)(
  "%s says that nothing was taken back, also on a retry after a lost answer",
  (code, status) => {
    const refused = { kind: "refused", refusal: `take_back.${code}`, certain: true };
    expect(takeBackSentOf(problem(status, code))).toEqual(refused);
  },
);

test("a suspension that no longer runs says so, also on a retry after a lost answer", () => {
  expect(endSentOf(problem(409, "suspension_not_running"))).toEqual({
    kind: "refused",
    refusal: "suspension.not_running",
    certain: true,
  });
});

// The last column, where the page reads the case again, is what `reversed`
// does by that read, or `null` for a read that failed. The test takes its
// row as rest parameters, which jest does not count as a `done` callback.
type Answer = [string, ApiError, Reversal, Sent<ComplaintField>, (Reversal | null)?];
test.each<Answer>([
  ["complaint_decided", problem(409, "complaint_decided"), "lift", { kind: "first" }],
  [
    "own_decision, read again for who can decide",
    problem(409, "own_decision"),
    "lift",
    { kind: "refused", refusal: "complaint.own_decision" },
    "lift",
  ],
  [
    "invalid_decision at /reasons",
    problem(422, "invalid_decision", "/reasons"),
    "lift",
    { kind: "field", field: "reasons" },
  ],
  [
    "invalid_decision at /removal/law",
    problem(422, "invalid_decision", "/removal/law"),
    "remove",
    { kind: "field", field: "law" },
  ],
  [
    "invalid_decision at /removal, a removal missing or not taken",
    problem(422, "invalid_decision", "/removal"),
    "repeat",
    { kind: "refused", refusal: "refusal.other" },
  ],
  [
    "invalid_decision at /removal on a removal, read again after another complaint reversed",
    problem(422, "invalid_decision", "/removal"),
    "remove",
    { kind: "refused", refusal: "complaint.changed" },
    "repeat",
  ],
  [
    "invalid_decision at /removal on a removal, read again with nothing decided: an order joined",
    problem(422, "invalid_decision", "/removal"),
    "remove",
    { kind: "refused", refusal: "complaint.ordered" },
    "remove",
  ],
  [
    "complaint_not_found",
    problem(404, "complaint_not_found"),
    "lift",
    { kind: "refused", refusal: "refusal.other" },
  ],
  [
    "reversal_not_built on a removal, read again while another case's removal stands",
    problem(422, "reversal_not_built"),
    "remove",
    { kind: "refused", refusal: "complaint.not_built_standing" },
    "remove",
  ],
  [
    "reversal_not_built on a removal, read again after a later removal was reversed",
    problem(422, "reversal_not_built"),
    "remove",
    { kind: "refused", refusal: "complaint.not_built_reversed" },
    "repeat",
  ],
  [
    "reversal_not_built on a removal, read again without an answer",
    problem(422, "reversal_not_built"),
    "remove",
    { kind: "refused", refusal: "complaint.unread" },
    null,
  ],
  [
    "reversal_not_built on a repeat, once the earlier removal was reversed",
    problem(422, "reversal_not_built"),
    "repeat",
    { kind: "refused", refusal: "complaint.not_built_reversed" },
  ],
  [
    "busy",
    problem(503, "busy"),
    "remove",
    { kind: "refused", refusal: "complaint.busy", certain: true },
  ],
])(
  "the hub's %s means this for the complaint's form",
  async (...[, error, kind, expected, now]: Answer) => {
    let reads = 0;
    const sent = await complaintSentOf(error, kind, async () => {
      reads += 1;
      return now ?? null;
    });
    expect([sent, reads]).toEqual([expected, now === undefined ? 0 : 1]);
  },
);

// The sentence a refusal on a comment's case shows, at its field or above
// the button, for the reversal the body was sent with and, where the page
// reads the case again, what `reversed` does by that read.
test.each<[string, ApiError, Reversal, string, Reversal?]>([
  [
    "reversal_not_built on a removal, while another case's removal stands",
    problem(422, "reversal_not_built"),
    "remove",
    "The hub did not reverse the decision: another case's removal already withholds the comment, so the reporter loses nothing by waiting. Once that removal is reversed, you can reverse this complaint with a removal. The complaint stays open.",
    "remove",
  ],
  [
    "reversal_not_built on a repeat",
    problem(422, "reversal_not_built"),
    "repeat",
    "The hub did not reverse the decision: the writer's complaint reversed the removal an earlier complaint made on this decision, and a second removal is not built. The complaint stays open, and you can uphold it.",
  ],
  [
    "invalid_decision at /removal/delist_media",
    problem(422, "invalid_decision", "/removal/delist_media"),
    "remove",
    "A comment has no media to take off the platform.",
  ],
  [
    "invalid_decision at /removal/rule",
    problem(422, "invalid_decision", "/removal/rule"),
    "remove",
    "Choose the rule the comment breaks.",
  ],
  [
    "busy",
    problem(503, "busy"),
    "remove",
    "Another case about the comment opened, changed or ended while the hub decided, so nothing changed. Try again.",
  ],
])(
  "on a comment's case, the hub's %s says so of the comment",
  async (...[, error, reversal, expected, now]) => {
    const sent = await complaintSentOf(error, reversal, async () => now ?? null);
    const field =
      sent.kind === "field" && sent.field !== "reasons" ? FIELD_ERRORS[sent.field] : null;
    const id = sent.kind === "refused" ? sent.refusal : field;
    expect(id === null ? sent : t(id, { kind: "comment" })).toBe(expected);
  },
);
