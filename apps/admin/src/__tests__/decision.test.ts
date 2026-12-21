import {
  type ApiError,
  ApiNetworkError,
  ApiProblem,
  ApiResponseError,
} from "@whitespace/api-client";
import type { PostBlock, PostRead, VerifiedPost } from "@whitespace/crypto";
import { ADMIN_MESSAGES } from "@whitespace/i18n/admin";
import { createIntl } from "react-intl";
import {
  type ComplaintField,
  complaintBodyOf,
  complaintQuestionOf,
  complaintSentOf,
  type NewComplaintDecision,
  outcomesFor,
  type Party,
} from "../moderation/complaint";
import {
  bodyOf,
  type Draft,
  EMPTY_DRAFT,
  type Field,
  type Format,
  type NewDecision,
  questionOf,
  type Sent,
  sentOf,
  unseenOf,
} from "../moderation/decision";
import { type Decision, decisionNotes } from "../moderation/words";

const intl = createIntl({ locale: "en", messages: ADMIN_MESSAGES.en });
const t: Format = (id, values) => intl.formatMessage({ id }, values);

const why = "The post calls for violence.";
const draft = (fields: Partial<Draft>): Draft => ({ ...EMPTY_DRAFT, explanation: why, ...fields });
const illegal = { outcome: "removed", ground: "illegal", law: "Section 130" } as const;

test.each<[string, Draft, ReturnType<typeof bodyOf>]>([
  [
    "no action, with whatever a removal would take left over",
    draft({ outcome: "no_action", ground: "illegal", law: "x", rule: "hate", delist: true }),
    { ok: true, body: { outcome: "no_action", explanation: why } },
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
    "a removal against the guideline",
    draft({ outcome: "removed", ground: "guideline", law: "x", rule: "spam", delist: true }),
    {
      ok: true,
      body: { outcome: "removed", ground: "guideline", rule: "spam", explanation: why },
    },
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
    draft({ outcome: "no_action", explanation: "x".repeat(2001) }),
    { ok: false, fields: ["explanation"] },
  ],
  [
    "an explanation with a control character",
    draft({ outcome: "no_action", explanation: "a\u0000b" }),
    { ok: false, fields: ["explanation"] },
  ],
  [
    "an explanation over lines and tabs, which it may hold",
    draft({ outcome: "no_action", explanation: "a\n\tb" }),
    { ok: true, body: { outcome: "no_action", explanation: "a\n\tb" } },
  ],
])("the form's body for %s", (_, given, expected) => {
  expect(bodyOf(given)).toEqual(expected);
});

test.each<[string, NewDecision, string]>([
  ["no action", { outcome: "no_action", explanation: why }, "Decide: no action. The post stays."],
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
])("the question before %s repeats it and says it is final", (_, body, decision) => {
  expect(questionOf(t, body)).toBe(
    `${decision} A case is decided once: this version of the admin app cannot change or lift a decision.`,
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
  ...(["explanation", "ground", "law", "rule", "delist_media"] as const).map(
    (field): [string, ApiError, Sent<Field>] => [
      `invalid_decision at /${field}`,
      problem(422, "invalid_decision", `/${field}`),
      { kind: "field", field },
    ],
  ),
  [
    "invalid_decision at a pointer the form has no field for",
    problem(422, "invalid_decision", "/outcome"),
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
  "You decide without having seen the post here: it did not verify, could not be read, or the hub no longer serves it.";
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
  ["a post that does not verify", { kind: "unverified" }, 0, unread],
  ["a post the hub no longer serves", { kind: "not_found" }, 0, unread],
  [
    "a post read without an answer",
    { kind: "failed", error: new ApiNetworkError(false) },
    0,
    unread,
  ],
])("what the moderator has not seen of %s", (_, post, seen, expected) => {
  expect(unseenOf(t, post, seen)).toBe(expected);
});

const decision = (fields: Partial<Decision>) => ({ ...fields }) as Decision;

test.each<[string, Decision, boolean, string[]]>([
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
      "A complaint reversed this decision: it no longer applies, and the hub serves the post again if it still exists.",
      "The decision orders the post's media taken off the platform (delisted). This cannot be undone.",
    ],
  ],
])("a decision of %s says what it did", (_, given, reversed, expected) => {
  expect(decisionNotes(given, reversed).map(([id, values]) => t(id, values))).toEqual(expected);
});

test.each<[Party, string[]]>([
  ["author", ["upheld", "reversed"]],
  ["reporter", ["upheld"]],
])("the complaint of the %s can be decided as %j, which the hub takes", (party, expected) => {
  expect(outcomesFor(party)).toEqual(expected);
});

test.each<[string, Parameters<typeof complaintBodyOf>, ReturnType<typeof complaintBodyOf>]>([
  ["nothing chosen and nothing written", [null, ""], { ok: false, fields: ["outcome", "reasons"] }],
  ["reasons of 2001 characters", ["upheld", "x".repeat(2001)], { ok: false, fields: ["reasons"] }],
  [
    "a reversal with reasons",
    ["reversed", why],
    { ok: true, body: { outcome: "reversed", reasons: why } },
  ],
])("the complaint's body for %s", (_, [outcome, reasons], expected) => {
  expect(complaintBodyOf(outcome, reasons)).toEqual(expected);
});

const reversal =
  "The case's decision no longer applies: the hub serves the post to everyone again at once, with its likes and comments, if it still exists. Images the removal took off the platform stay off. The author reads your reasons.";
const yours =
  "You made the case's decision yourself. The hub records that you decide this complaint about it too.";
const once = "A complaint is decided once: this page cannot change the decision afterwards.";

test.each<[string, NewComplaintDecision["outcome"], Party, boolean, string]>([
  ["a reversal of the author's complaint", "reversed", "author", false, `${reversal} ${once}`],
  [
    "the author's complaint upheld",
    "upheld",
    "author",
    false,
    `The case's decision stands, and the post's author reads your reasons. ${once}`,
  ],
  [
    "a reporter's complaint upheld",
    "upheld",
    "reporter",
    false,
    `The case's decision stands, and the person who reported the post reads your reasons. ${once}`,
  ],
  [
    "a reversal by the moderator of the case's decision",
    "reversed",
    "author",
    true,
    `${reversal} ${yours} ${once}`,
  ],
])("the question before %s says what happens", (_, outcome, party, first, expected) => {
  expect(complaintQuestionOf(t, { outcome, reasons: why }, party, first)).toBe(expected);
});

test.each<[string, ApiError, Sent<ComplaintField>]>([
  ["no answer", new ApiNetworkError(false), { kind: "lost" }],
  ["own timeout, a 503 problem without a code", problem(503, null), { kind: "lost" }],
  ["complaint_decided", problem(409, "complaint_decided"), { kind: "first" }],
  [
    "invalid_decision at /reasons",
    problem(422, "invalid_decision", "/reasons"),
    { kind: "field", field: "reasons" },
  ],
  [
    "complaint_not_found",
    problem(404, "complaint_not_found"),
    { kind: "refused", refusal: "refusal.other" },
  ],
  [
    "reversal_not_built",
    problem(422, "reversal_not_built"),
    { kind: "refused", refusal: "refusal.other" },
  ],
  ["not_staff", problem(401, "not_staff"), { kind: "refused", refusal: "refusal.not_staff" }],
])("the hub's %s means this for the complaint's form", (_, error, expected) => {
  expect(complaintSentOf(error)).toEqual(expected);
});
