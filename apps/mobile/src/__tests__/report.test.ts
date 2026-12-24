// The body a report sends for each ground and category, and what the hub's
// answer makes of the form.

import {
  changed,
  EMPTY_DRAFT,
  formAfter,
  missingIn,
  type ReportDraft,
  reportBody,
  type Subject,
} from "../report/report";

const POST = `01${"ab".repeat(32)}`;
const COMMENT = `01${"cd".repeat(32)}`;
const FILLED: ReportDraft = {
  category: "harassment",
  ground: "illegal",
  explanation: " Threatens a person by name. ",
  goodFaith: true,
  name: " A. Reporter ",
  email: " reporter@example.org ",
};
const ADA = "a1".repeat(16);
const SENT = { post_id: POST, explanation: " Threatens a person by name. " };

describe("the body of a report", () => {
  it.each<[string, Partial<ReportDraft>, object, Subject?]>([
    [
      "illegal: every member, the name and address without white space around them",
      {},
      {
        ...SENT,
        category: "harassment",
        ground: "illegal",
        good_faith: true,
        name: "A. Reporter",
        email: "reporter@example.org",
      },
    ],
    [
      "illegal child sexual abuse: no name and no address, also when typed",
      { category: "child_sexual_abuse" },
      { ...SENT, category: "child_sexual_abuse", ground: "illegal", good_faith: true },
    ],
    [
      "guideline: no good faith, name or address, also when typed and ticked",
      { ground: "guideline" },
      { ...SENT, category: "harassment", ground: "guideline" },
    ],
    [
      "guideline without a tick",
      { ground: "guideline", goodFaith: false },
      { ...SENT, category: "harassment", ground: "guideline" },
    ],
    [
      "reasons of 2000 characters, counted as code points",
      { explanation: "😀".repeat(2000), ground: "guideline" },
      {
        post_id: POST,
        category: "harassment",
        ground: "guideline",
        explanation: "😀".repeat(2000),
      },
    ],
    [
      "a comment: its id beside its post's",
      { ground: "guideline" },
      { ...SENT, comment_id: COMMENT, category: "harassment", ground: "guideline" },
      { kind: "comment", post: POST, comment: COMMENT },
    ],
    [
      "a story: its id alone",
      { ground: "guideline" },
      {
        story_id: POST,
        category: "harassment",
        ground: "guideline",
        explanation: SENT.explanation,
      },
      { kind: "story", story: POST },
    ],
    [
      "a profile: its account alone",
      { ground: "guideline" },
      {
        account: "a1".repeat(16),
        category: "harassment",
        ground: "guideline",
        explanation: SENT.explanation,
      },
      { kind: "profile", account: "a1".repeat(16) },
    ],
    [
      "an organisation: its id alone",
      { ground: "guideline" },
      {
        organisation_id: "0f".repeat(16),
        category: "harassment",
        ground: "guideline",
        explanation: SENT.explanation,
      },
      { kind: "organisation", organisation: "0f".repeat(16) },
    ],
    [
      "a project: its id alone",
      { ground: "guideline" },
      {
        project_id: "0f".repeat(16),
        category: "harassment",
        ground: "guideline",
        explanation: SENT.explanation,
      },
      { kind: "project", project: "0f".repeat(16) },
    ],
    [
      "a request to work together: its id alone",
      { ground: "guideline" },
      {
        collaboration_request_id: "0f".repeat(16),
        category: "harassment",
        ground: "guideline",
        explanation: SENT.explanation,
      },
      { kind: "request", request: "0f".repeat(16) },
    ],
    [
      "messages: who sent them and the conversation",
      { ground: "guideline" },
      {
        ...{ account: ADA, group_id: "e1".repeat(32) },
        ...{ category: "harassment", ground: "guideline", explanation: SENT.explanation },
      },
      { kind: "messages", account: ADA, conversation: "e1".repeat(32) },
    ],
  ])("%s", (_, change, expected, subject = { kind: "post", post: POST }) => {
    expect(reportBody(subject, { ...FILLED, ...change })).toEqual(expected);
    expect(missingIn(subject, { ...FILLED, ...change })).toBeNull();
  });

  it.each<[string, Partial<ReportDraft>, ReturnType<typeof missingIn>, Subject?]>([
    [
      "messages of which none is chosen",
      { category: null },
      "messages",
      { kind: "messages", account: ADA, conversation: null },
    ],
    ["the empty form", EMPTY_DRAFT, "category"],
    ["no ground", { ground: null, explanation: "" }, "ground"],
    ["reasons of white space only", { explanation: " \n ", goodFaith: false }, "explanation"],
    ["reasons of 2001 characters", { explanation: "😀".repeat(2001) }, "explanation"],
    ["illegal without the person's tick", { goodFaith: false, name: "" }, "good_faith"],
    [
      "illegal child sexual abuse without the tick",
      { category: "child_sexual_abuse", goodFaith: false },
      "good_faith",
    ],
    ["illegal without a name", { name: "  ", email: "" }, "name"],
    ["illegal without an address", { email: "" }, "email"],
  ])(
    "is none, and names the first thing missing, for %s",
    (_, change, missing, subject = { kind: "post", post: POST }) => {
      const draft = { ...FILLED, ...change };
      expect(reportBody(subject, draft)).toBeNull();
      expect(missingIn(subject, draft)).toBe(missing);
    },
  );
});

describe("the form after the hub's answer", () => {
  const receipt = { report_id: "3f".repeat(16), received_at: 1767225600, repeat: true };
  it.each<[string, Parameters<typeof formAfter>[0], ReturnType<typeof formAfter>]>([
    ["201 or 200: the confirmation", { ok: true, value: receipt }, { kind: "received", receipt }],
    [
      "post_not_found: closed, nothing left to report",
      { ok: false, problem: { kind: "post_gone" } },
      { kind: "gone" },
    ],
    [
      "comment_not_found: closed, nothing left to report",
      { ok: false, problem: { kind: "comment_gone" } },
      { kind: "gone" },
    ],
    [
      "organisation_not_found: closed, nothing left to report",
      { ok: false, problem: { kind: "organisation_gone" } },
      { kind: "gone" },
    ],
    [
      "conversation_not_found: closed, nothing left to report",
      { ok: false, problem: { kind: "conversation_gone" } },
      { kind: "gone" },
    ],
    [
      "a refusal: open with what was typed, and the problem",
      { ok: false, problem: { kind: "report_field", field: "email" } },
      { kind: "open", problem: { kind: "report_field", field: "email" } },
    ],
  ])("%s", (_, answer, expected) => {
    expect(formAfter(answer)).toEqual(expected);
  });
});

it("takes the tick of good faith away when the category or the ground changes", () => {
  expect(changed(FILLED, { name: "B. Reporter" }).goodFaith).toBe(true);
  expect(changed(FILLED, { category: "hate" }).goodFaith).toBe(false);
  expect(changed(FILLED, { ground: "guideline" }).goodFaith).toBe(false);
});
