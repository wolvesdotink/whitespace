// The reporter's own reports: the sentences of an open and of a decided
// report, a value this version has no words for, the page with the
// redress beside each decided report, and a complaint that names the report.

import { MESSAGES } from "@whitespace/i18n";
import { Link } from "expo-router";
import { fireEvent, screen, within } from "expo-router/testing-library";
import { createIntl } from "react-intl";
import { isolate } from "../i18n/isolate";
import { ReportsScreen } from "../reports/ReportsScreen";
import { linkOf, reportText } from "../reports/reports";
import type { OwnReport } from "../session/controller";
import { memoryApi, profileOf } from "../testing/memoryApi";
import { renderScreens } from "../testing/screens";

const en = MESSAGES.en;
const DECIDED = 1_800_000_000;
const REPORT = "3".repeat(32);
const POST = `01${"1".repeat(64)}`;
const COMMENT = `01${"2".repeat(64)}`;
const STORY = `01${"6".repeat(64)}`;
const ORGANISATION = "0f".repeat(16);
type Named =
  | { post_id: string; comment_id?: string }
  | { story_id: string }
  | { account: string }
  | { organisation_id: string }
  | { project_id: string }
  | { collaboration_request_id: string }
  | { account: string; about: "messages" };
const OF_COMMENT: Named = { post_id: POST, comment_id: COMMENT };
const OF_STORY: Named = { story_id: STORY };
const ADA = "a".repeat(32);
const OF_PROFILE: Named = { account: ADA };
const OF_MESSAGES: Named = { account: ADA, about: "messages" };
const OF_ORGANISATION: Named = { organisation_id: ORGANISATION };
const OF_REQUEST: Named = { collaboration_request_id: ORGANISATION };
const intl = createIntl({ locale: "en", messages: en });

function report(
  decision: Record<string, unknown> | null,
  id = REPORT,
  named: Named = { post_id: POST },
): OwnReport {
  const base: OwnReport = {
    report_id: id,
    received_at: DECIDED - 3600,
    category: "hate",
    ...named,
  };
  // A newer hub's values, which the generated types do not name.
  return Object.assign(base, { decision });
}

function decided(change: Record<string, unknown> = {}): Record<string, unknown> {
  return {
    decided_at: DECIDED,
    outcome: "no_action",
    ground: null,
    automated: false,
    complaint: { state: "possible" },
    ...change,
  };
}

function said(text: ReturnType<typeof reportText>): string[] {
  const say = (lines: typeof text.status) =>
    lines.map((line) => intl.formatMessage({ id: line.id }, line.values));
  const { complaint } = text;
  return [
    ...say(text.status),
    ...(complaint === null
      ? []
      : [
          ...say(complaint.lines),
          ...(complaint.reasons === null ? [] : [complaint.reasons]),
          ...say(complaint.after),
        ]),
    ...say(text.redress),
  ];
}

const REDRESS = [en["statements.disputeBody"], en["statements.courts"]];
const ILLEGAL = "The decision says the post breaks the law.";
const LODGED = { state: "lodged", complaint_id: "c".repeat(32), lodged_at: DECIDED + 86_400 };
const LODGED_SENTENCE = intl.formatMessage(
  { id: "statements.complaintLodged" },
  { date: new Date(LODGED.lodged_at * 1000) },
);
const REASONS = "The post does not break the law.";
const UPHELD = { ...LODGED, state: "decided", outcome: "upheld", decided_at: DECIDED + 2 * 86_400 };
const REVERSED_AT = DECIDED + 3 * 86_400;
/** When the reader looks at the sentences, before `REVERSED_AT`. */
const NOW = DECIDED + 2 * 86_400;
/** A decision of no action that a complaint reversed, with a removal in its place. */
const replaced = (replacing: object = {}, complaint: object = { state: "possible" }) =>
  decided({
    reversed_at: REVERSED_AT,
    replaced_by: { outcome: "removed", ground: "illegal", decided_at: REVERSED_AT, ...replacing },
    complaint,
  });
const REVERSED = "On January 18, 2027, Whitespace reversed this decision. It no longer applies.";
const REPLACED = [REVERSED, "In its place, Whitespace removed the post on January 18, 2027."];
const REPLACED_ILLEGAL = "The removal says the post breaks the law.";
const UNFOUNDED = { measure: "counted", until: null, lifted_at: null };
const NO_GROUND = "The moderator also found that your report had no ground at all";
const CONTEST = "If that is wrong, complain about this decision.";
const NO_ACTION = [
  "On January 15, 2027, Whitespace decided to take no action on the post.",
  en["reports.byPerson"],
];

describe("the sentences of a report", () => {
  it.each<[string, Record<string, unknown> | null, string[], Named?]>([
    ["open", null, [en["reports.open"]]],
    [
      "of messages, with a warning",
      decided({ outcome: "warned", ground: "guideline" }),
      [
        "On January 15, 2027, Whitespace warned the person who sent the messages, for at least one of them. The messages stay where they are.",
        "The decision says the content of the messages breaks the platform's guidelines.",
        en["reports.byPerson"],
        en["statements.complaintPossible"],
        ...REDRESS,
      ],
      OF_MESSAGES,
    ],
    [
      "of messages, of no action, replaced by a warning that was reversed too",
      replaced({ outcome: "warned", reversed_at: REVERSED_AT }),
      [
        REVERSED,
        "In its place, Whitespace warned the person who sent the messages on January 18, 2027, for at least one of them. The messages stay where they are.",
        "The warning says the content of the messages breaks the law.",
        "On January 18, 2027, Whitespace reversed this warning too. It no longer applies.",
        "On January 15, 2027, Whitespace decided to take no action on the messages.",
        en["reports.byPerson"],
        en["statements.complaintPossible"],
        ...REDRESS,
      ],
      OF_MESSAGES,
    ],
    [
      "of a comment, decided with no action",
      decided(),
      [
        "On January 15, 2027, Whitespace decided to take no action on the comment.",
        en["reports.byPerson"],
        en["statements.complaintPossible"],
        ...REDRESS,
      ],
      OF_COMMENT,
    ],
    [
      "of a post that stays without its topic",
      decided({ outcome: "topic_removed", ground: "guideline" }),
      [
        "Whitespace took the topic off the post on January 15, 2027. The post itself stays.",
        "The decision says the topic of the post breaks the platform's guidelines.",
        en["reports.byPerson"],
        en["statements.complaintPossible"],
        ...REDRESS,
      ],
    ],
    [
      "of a post that stays without its place",
      decided({ outcome: "area_removed", ground: "guideline" }),
      [
        "Whitespace took the place off the post on January 15, 2027. The post itself stays.",
        "The decision says the place of the post breaks the platform's guidelines.",
        en["reports.byPerson"],
        en["statements.complaintPossible"],
        ...REDRESS,
      ],
    ],
    [
      "of a post that stays with the mark",
      decided({ outcome: "marked_as_ad", ground: "guideline" }),
      [
        "Whitespace marked the post as advertising on January 15, 2027. The post itself stays.",
        "The decision says the post breaks the platform's guidelines.",
        en["reports.byPerson"],
        en["statements.complaintPossible"],
        ...REDRESS,
      ],
    ],
    [
      "of a comment, removed as illegal",
      decided({ outcome: "removed", ground: "illegal" }),
      [
        "Whitespace removed the comment on January 15, 2027.",
        "The decision says the comment breaks the law.",
        en["reports.byPerson"],
        en["statements.complaintPossible"],
        ...REDRESS,
      ],
      OF_COMMENT,
    ],
    [
      "of a story, of no action, replaced by a removal",
      replaced(),
      [
        REVERSED,
        "In its place, Whitespace decided on January 18, 2027 to remove the story. If it had ended or been deleted by then, it was already gone.",
        "The removal says the story breaks the law.",
        "On January 15, 2027, Whitespace decided to take no action on the story.",
        en["reports.byPerson"],
        en["statements.complaintPossible"],
        ...REDRESS,
      ],
      OF_STORY,
    ],
    [
      "of an organisation, of no action, replaced by a removal",
      replaced(),
      [
        REVERSED,
        "In its place, Whitespace decided on January 18, 2027 to remove the organisation's page. If the organisation had closed by then, the page was already gone.",
        "The removal says the organisation's page breaks the law.",
        "On January 15, 2027, Whitespace decided to take no action on the organisation's page.",
        en["reports.byPerson"],
        en["statements.complaintPossible"],
        ...REDRESS,
      ],
      OF_ORGANISATION,
    ],
    [
      "decided with no action",
      decided(),
      [
        "On January 15, 2027, Whitespace decided to take no action on the post.",
        en["reports.byPerson"],
        en["statements.complaintPossible"],
        ...REDRESS,
      ],
    ],
    [
      "removed as illegal",
      decided({ outcome: "removed", ground: "illegal" }),
      [
        "Whitespace removed the post on January 15, 2027.",
        ILLEGAL,
        en["reports.byPerson"],
        en["statements.complaintPossible"],
        ...REDRESS,
      ],
    ],
    [
      "removed against the guidelines by automated means, with a complaint lodged",
      decided({ outcome: "removed", ground: "guideline", automated: true, complaint: LODGED }),
      [
        "Whitespace removed the post on January 15, 2027.",
        "The decision says the post breaks the platform's guidelines.",
        en["reports.automated"],
        LODGED_SENTENCE,
        ...REDRESS,
      ],
    ],
    [
      "removed, then reversed",
      decided({ outcome: "removed", ground: "illegal", reversed_at: DECIDED + 86_400 }),
      [
        "On January 16, 2027, Whitespace reversed this decision. It no longer applies.",
        "Whitespace removed the post on January 15, 2027.",
        ILLEGAL,
        en["reports.byPerson"],
        en["statements.complaintPossible"],
        ...REDRESS,
      ],
    ],
    [
      "decided, with a complaint upheld",
      decided({ complaint: { ...UPHELD, reasons: REASONS } }),
      [
        "On January 15, 2027, Whitespace decided to take no action on the post.",
        en["reports.byPerson"],
        "On January 17, 2027, Whitespace looked at your complaint and decided that the decision stands.",
        REASONS,
        en["statements.complaintFinal"],
        ...REDRESS,
      ],
    ],
    [
      "of no action, replaced by a removal",
      replaced(),
      [...REPLACED, REPLACED_ILLEGAL, ...NO_ACTION, en["statements.complaintPossible"], ...REDRESS],
    ],
    [
      "of no action, replaced by a removal that was reversed too",
      replaced({ ground: "guideline", reversed_at: REVERSED_AT + 86_400 }),
      [
        ...REPLACED,
        "The removal says the post breaks the platform's guidelines.",
        "On January 19, 2027, Whitespace reversed this removal too. It no longer applies.",
        ...NO_ACTION,
        en["statements.complaintPossible"],
        ...REDRESS,
      ],
    ],
    [
      "of no action, replaced on the reader's own complaint",
      replaced({}, { ...UPHELD, outcome: "reversed", decided_at: REVERSED_AT, reasons: REASONS }),
      [
        ...REPLACED,
        REPLACED_ILLEGAL,
        ...NO_ACTION,
        "On January 18, 2027, Whitespace looked at your complaint and decided that the decision no longer applies.",
        REASONS,
        en["statements.complaintFinal"],
        ...REDRESS,
      ],
    ],
    [
      "of no action, replaced although the reader's own complaint was upheld",
      replaced({}, { ...UPHELD, reasons: REASONS }),
      [
        ...REPLACED,
        REPLACED_ILLEGAL,
        ...NO_ACTION,
        "On January 17, 2027, Whitespace looked at your complaint and decided that the decision stands.",
        REASONS,
        en["statements.complaintFinal"],
        "Whitespace reversed the decision on January 18, 2027. It no longer applies.",
        ...REDRESS,
      ],
    ],
    ...(
      [
        [
          {},
          `${NO_GROUND}. If it happens again within 184 days of this decision, Whitespace can warn you.`,
        ],
        [
          { measure: "warned" },
          `${NO_GROUND}. This is a warning: if you send another one like it within 184 days of this decision, Whitespace can stop taking your reports for a time.`,
        ],
        [
          { measure: "set_aside", until: NOW },
          expect.stringMatching(
            /Until January 17, 2027, .+, Whitespace took no report from you, .+ That is over\. If you send another report like it within 184 days/,
          ),
        ],
        [
          { measure: "set_aside", until: REVERSED_AT },
          expect.stringMatching(
            /after an earlier warning. Until January 18, 2027, .+, Whitespace takes no report from you, except of violence or a threat, of self-harm and of child sexual abuse/,
          ),
        ],
        [
          { lifted_at: REVERSED_AT },
          "The moderator had also found that your report had no ground at all. Whitespace took that back on January 18, 2027, and it counts no more.",
        ],
      ] as const
    ).map(([change, sentence]): [string, Record<string, unknown>, string[]] => [
      `without ground (${JSON.stringify(change)})`,
      decided({ unfounded: { ...UNFOUNDED, ...change } }),
      [
        ...NO_ACTION,
        sentence,
        ...("lifted_at" in change ? [] : [CONTEST]),
        en["statements.complaintPossible"],
        ...REDRESS,
      ],
    ]),
    [
      "without ground, whose complaint was upheld",
      decided({ unfounded: UNFOUNDED, complaint: { ...UPHELD, reasons: REASONS } }),
      [
        ...NO_ACTION,
        `${NO_GROUND}. If it happens again within 184 days of this decision, Whitespace can warn you.`,
        "On January 17, 2027, Whitespace looked at your complaint and decided that the decision stands.",
        REASONS,
        en["statements.complaintFinal"],
        ...REDRESS,
      ],
    ],
    [
      "of no action that stands, although it was not without ground",
      decided({ complaint: { ...UPHELD, outcome: "unfounded_lifted", reasons: REASONS } }),
      [
        ...NO_ACTION,
        "On January 17, 2027, Whitespace looked at your complaint and decided that the decision stands, but that your report was not without ground.",
        REASONS,
        en["statements.complaintFinal"],
        ...REDRESS,
      ],
    ],
    [
      "decided, with a newer member that says nothing",
      decided({ withdrawn_at: null }),
      [
        "On January 15, 2027, Whitespace decided to take no action on the post.",
        en["reports.byPerson"],
        en["statements.complaintPossible"],
        ...REDRESS,
      ],
    ],
    // The default keeps the function at three parameters, so jest passes no `done` for a row of three.
  ])("say a report %s in order, and no more", (_, decision, sentences, named = undefined) => {
    const text = reportText(report(decision, REPORT, named), NOW);
    expect(said(text)).toEqual(sentences);
    expect(text.complete).toBe(true);
  });

  it.each<[string, Record<string, unknown>, string[]]>([
    [
      "outcome",
      { outcome: "suspended" },
      [en["reports.byPerson"], en["statements.complaintPossible"]],
    ],
    [
      "ground",
      { outcome: "removed", ground: "contract" },
      [
        "Whitespace removed the post on January 15, 2027.",
        en["reports.byPerson"],
        en["statements.complaintPossible"],
      ],
    ],
    [
      "complaint state",
      { complaint: { state: "withdrawn" } },
      [
        "On January 15, 2027, Whitespace decided to take no action on the post.",
        en["reports.byPerson"],
      ],
    ],
    [
      "outcome of the removal in place",
      replaced({ outcome: "no_action" }),
      [REVERSED, ...NO_ACTION, en["statements.complaintPossible"]],
    ],
    [
      "member of the removal in place",
      replaced({ law: "Section 130" }),
      [...REPLACED, REPLACED_ILLEGAL, ...NO_ACTION, en["statements.complaintPossible"]],
    ],
    [
      "member",
      { suspended_until: DECIDED + 86_400 },
      [
        "On January 15, 2027, Whitespace decided to take no action on the post.",
        en["reports.byPerson"],
        en["statements.complaintPossible"],
      ],
    ],
  ])(
    "show an unknown %s as nothing else, and say the decision is not whole",
    (_, change, sentences) => {
      const text = reportText(report(decided(change)), NOW);
      expect(said(text)).toEqual([...sentences, ...REDRESS]);
      expect(text.complete).toBe(false);
    },
  );
});

it("leads to what still stands and has an address, and to nothing that a decision keeps removed", () => {
  const removed = decided({ outcome: "removed", ground: "illegal" });
  const links = [
    report(null),
    report(decided(), REPORT, OF_COMMENT),
    report(null, REPORT, OF_ORGANISATION),
    report(null, REPORT, { project_id: ORGANISATION }),
    report(null, REPORT, OF_REQUEST),
    report(null, REPORT, OF_PROFILE),
    report(null, REPORT, OF_STORY),
    report(removed),
    report({ ...removed, reversed_at: DECIDED }),
    report(replaced()),
    report(replaced({ reversed_at: REVERSED_AT })),
  ].map((one) => {
    const link = linkOf(one);
    return link && [link.label, Link.resolveHref(link.href)];
  });
  const post = ["reports.openPost", `/post-comments/${POST}`];
  expect(links).toEqual([
    post,
    ["comments.open", `/post-comments/${POST}`],
    ["reports.openOrganisation", `/organisation-page/${ORGANISATION}`],
    ["reports.openProject", `/project-page/${ORGANISATION}`],
    null,
    null,
    null,
    null,
    post,
    null,
    post,
  ]);
});

it("names the request in what was decided about a report of one", () => {
  const removed = decided({ outcome: "removed", ground: "illegal" });
  const text = reportText(report(removed, REPORT, OF_REQUEST), NOW);
  expect(said(text).slice(0, 2)).toEqual([
    "On January 15, 2027, Whitespace decided to remove the request. If it was gone by then, there was nothing left to remove.",
    "The decision says the request to work together breaks the law.",
  ]);
  expect(text.complete).toBe(true);
});

describe("the page", () => {
  const heading = (seconds: number) =>
    intl.formatMessage({ id: "reports.heading" }, { date: new Date(seconds * 1000) });

  it("shows each report under its own heading, of a comment, a story, a profile and an organisation among those of posts by time, with the redress beside a decided one only", async () => {
    const older = { ...report(null, "4".repeat(32)), received_at: DECIDED - 7200 };
    const ofComment = { ...report(null, "5".repeat(32), OF_COMMENT), received_at: DECIDED - 5400 };
    const ofStory = { ...report(null, "6".repeat(32), OF_STORY), received_at: DECIDED - 9000 };
    const ofProfile = { ...report(null, "7".repeat(32), OF_PROFILE), received_at: DECIDED - 9900 };
    const ofPage = {
      ...report(null, "8".repeat(32), OF_ORGANISATION),
      received_at: DECIDED - 9950,
    };
    const decision = report(decided({ outcome: "suspended" }));
    const memory = memoryApi({
      reports: [decision, ofComment, older, ofStory, ofProfile, ofPage],
      profiles: new Map([[ADA, profileOf(ADA, "ada", "Ada")]]),
    });
    await renderScreens(memory.api, { index: () => <ReportsScreen api={memory.api} /> });
    const [first, middle, second, fourth, last, sixth] = await screen.findAllByTestId("report");
    if (!first || !middle || !second || !fourth || !last || !sixth)
      throw new Error("no six reports");
    expect(
      within(sixth).getByRole("heading", { name: /^Your report of an organisation's page, / }),
    ).toBeVisible();
    expect(
      within(last).getByRole("heading", { name: /^Your report of a profile, / }),
    ).toBeVisible();
    expect(
      within(fourth).getByRole("heading", { name: /^Your report of a story, / }),
    ).toBeVisible();
    expect(
      within(middle).getByRole("heading", {
        name: intl.formatMessage(
          { id: "reports.commentHeading" },
          { date: new Date((DECIDED - 5400) * 1000) },
        ),
      }),
    ).toBeOnTheScreen();
    expect(screen.getByRole("heading", { name: en["reports.title"] })).toBeOnTheScreen();
    expect(within(first).getByRole("heading", { name: heading(DECIDED - 3600) })).toBeOnTheScreen();
    expect(
      within(second).getByRole("heading", { name: heading(DECIDED - 7200) }),
    ).toBeOnTheScreen();
    expect(within(first).getByText(en["statements.incomplete"])).toBeOnTheScreen();
    expect(within(first).getByText(en["statements.courts"])).toBeOnTheScreen();
    expect(within(second).getByText(en["reports.open"])).toBeOnTheScreen();
    expect(within(second).queryByText(en["statements.courts"])).toBeNull();
    expect(within(second).getByText(`Reference: ${"4".repeat(32)}`)).toBeOnTheScreen();
    expect(screen.getAllByText("What you said is wrong: Hate")).toHaveLength(6);
    expect(within(second).getByRole("link", { name: en["reports.openPost"] })).toBeOnTheScreen();
    const named = `${isolate("Ada")}, @${isolate("ada")}, open their page`;
    expect(within(last).getByRole("link", { name: named })).toBeOnTheScreen();
    expect(memory.requests).toEqual(["GET /moderation/reports", `GET /profiles/by-account/${ADA}`]);
  });

  it("says that a report was of messages, and names who sent them", async () => {
    const memory = memoryApi({
      reports: [report(null, REPORT, OF_MESSAGES)],
      profiles: new Map([[ADA, profileOf(ADA, "ada", "Ada")]]),
    });
    await renderScreens(memory.api, { index: () => <ReportsScreen api={memory.api} /> });
    expect(
      await screen.findByRole("heading", { name: /^Your report of messages, / }),
    ).toBeVisible();
    expect(screen.getByRole("link", { name: /Ada.+open their page$/ })).toBeOnTheScreen();
  });

  it("reads the next page with Show older reports", async () => {
    const memory = memoryApi(
      { reports: [report(null), report(null, "4".repeat(32))] },
      { pageSize: 1 },
    );
    await renderScreens(memory.api, { index: () => <ReportsScreen api={memory.api} /> });
    await fireEvent.press(await screen.findByRole("button", { name: en["reports.more"] }));
    expect(await screen.findByText(`Reference: ${"4".repeat(32)}`)).toBeOnTheScreen();
    expect(screen.getAllByTestId("report")).toHaveLength(2);
  });

  it("sends a complaint that names the report its button names, and then says it was received", async () => {
    // Two reports of one day, decided at the same time: their buttons differ by the report's time.
    const older = { ...report(decided(), "4".repeat(32)), received_at: DECIDED - 7200 };
    const memory = memoryApi({ reports: [report(decided()), older], time: DECIDED + 86_400 });
    await renderScreens(memory.api, { index: () => <ReportsScreen api={memory.api} /> });
    const name = (seconds: number) =>
      intl.formatMessage({ id: "complaint.openNameReport" }, { date: new Date(seconds * 1000) });
    expect(await screen.findByRole("button", { name: name(DECIDED - 7200) })).toBeOnTheScreen();
    await fireEvent.press(screen.getByRole("button", { name: name(DECIDED - 3600) }));
    await fireEvent.changeText(
      screen.getByLabelText(en["complaint.label"]),
      "The post still threatens.",
    );
    await fireEvent.press(screen.getByRole("button", { name: en["complaint.send"] }));
    const [first] = screen.getAllByTestId("report");
    if (first === undefined) throw new Error("no report");
    expect(await within(first).findByTestId("statement-complaint")).toHaveTextContent(
      LODGED_SENTENCE,
    );
    expect(memory.complaints).toEqual([
      { report_id: REPORT, explanation: "The post still threatens." },
    ]);
  });
});
