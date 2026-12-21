// The body a report sends for each ground and category, and what the hub's
// answer makes of the form.

import { MESSAGES } from "@whitespace/i18n";
import {
  CATEGORIES,
  CATEGORY_ORDER,
  EMPTY_DRAFT,
  formAfter,
  type ReportDraft,
  reportBody,
} from "../report/report";
import type { Problem } from "../session/problems";

const POST = `01${"ab".repeat(32)}`;
const FILLED: ReportDraft = {
  category: "harassment",
  ground: "illegal",
  explanation: " Threatens a person by name. ",
  goodFaith: true,
  name: " A. Reporter ",
  email: " reporter@example.org ",
};
const SENT = { post_id: POST, explanation: " Threatens a person by name. " };

describe("the body of a report", () => {
  it.each<[string, Partial<ReportDraft>, object | null]>([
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
    ["illegal without the person's tick: nothing", { goodFaith: false }, null],
    [
      "illegal child sexual abuse without the tick: nothing",
      { category: "child_sexual_abuse", goodFaith: false },
      null,
    ],
    ["illegal without a name: nothing", { name: "  " }, null],
    ["illegal without an address: nothing", { email: "" }, null],
    ["no category: nothing", { category: null }, null],
    ["no ground: nothing", { ground: null }, null],
    ["reasons of white space only: nothing", { explanation: " \n " }, null],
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
    ["reasons of 2001 characters: nothing", { explanation: "😀".repeat(2001) }, null],
    ["the empty form: nothing", EMPTY_DRAFT, null],
  ])("%s", (_, change, expected) => {
    expect(reportBody(POST, { ...FILLED, ...change })).toEqual(expected);
  });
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
    ...(
      [
        { kind: "unreachable" },
        { kind: "server" },
        { kind: "report_field", field: "email" },
        { kind: "account_deleted" },
        { kind: "rate_limited", retryAt: 1767225960 },
        { kind: "refused" },
      ] satisfies Problem[]
    ).map((problem): [string, Parameters<typeof formAfter>[0], ReturnType<typeof formAfter>] => [
      `${problem.kind}: open with what was typed, and the problem`,
      { ok: false, problem },
      { kind: "open", problem },
    ]),
  ])("%s", (_, answer, expected) => {
    expect(formAfter(answer)).toEqual(expected);
  });
});

it("names each category in English and German, in the protocol's order", () => {
  const words = CATEGORY_ORDER.map((category) => [
    category,
    MESSAGES.en[CATEGORIES[category]],
    MESSAGES.de[CATEGORIES[category]],
  ]);
  expect(words).toEqual([
    ["violence_or_threat", "Violence or a threat", "Gewalt oder Drohung"],
    ["harassment", "Harassment", "Belästigung"],
    ["hate", "Hate", "Hass"],
    ["sexual_content", "Sexual content", "Sexuelle Inhalte"],
    ["child_sexual_abuse", "Child sexual abuse", "Sexueller Missbrauch von Kindern"],
    ["self_harm", "Self-harm", "Selbstverletzung"],
    ["fraud", "Fraud", "Betrug"],
    ["intellectual_property", "Intellectual property", "Geistiges Eigentum"],
    ["privacy", "Privacy", "Privatsphäre"],
    ["spam", "Spam", "Spam"],
    ["other", "Something else", "Etwas anderes"],
  ]);
});
