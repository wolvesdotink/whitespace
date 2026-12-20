// The statements of reasons about the own posts: the sentences of each
// member, a value this version has no words for, and the page with the
// removed post in each of its states.

import { MESSAGES, type MessageId } from "@whitespace/i18n";
import { fireEvent, screen, within } from "expo-router/testing-library";
import { createIntl } from "react-intl";
import type { Post, Statement } from "../session/controller";
import { StatementsScreen } from "../statements/StatementsScreen";
import { RULES, statementText } from "../statements/sentences";
import { memoryApi, OWN, photo, refused, textPost } from "../testing/memoryApi";
import { renderScreens } from "../testing/screens";

const en = MESSAGES.en;
const POST = `01${"1".repeat(64)}`;
const DECIDED = 1_800_000_000;

function statement(change: Partial<Record<keyof Statement, unknown>> = {}): Statement {
  const base: Statement = {
    case_id: "9".repeat(32),
    content: { kind: "post", author: OWN, post_id: POST },
    outcome: "removed",
    reach: "platform",
    ends_at: null,
    decided_at: DECIDED,
    started_by: "report",
    automated: false,
    ground: "illegal",
    law: "Section 130 of the Criminal Code",
    rule: null,
    explanation: "The post calls for violence against a group.",
    media_delisted: true,
    complaint: { state: "possible" },
  };
  // A newer hub's values, which the generated types do not name.
  return Object.assign(base, change);
}

/** A verified post of the own account, written in German. */
function german(publishedAt: number): Post {
  const parts = [{ kind: "text", text: "Ein Beitrag." }] as const;
  return { id: POST, kind: "text", author: OWN, parts, language: "de", publishedAt };
}

function ids(lines: readonly { id: MessageId }[]): MessageId[] {
  return lines.map((line) => line.id);
}

describe("the sentences of a statement", () => {
  it("say every member of an illegal removal in order, with the redress", () => {
    const intl = createIntl({ locale: "en", messages: en, timeZone: "UTC" });
    const text = statementText(statement());
    const say = (lines: typeof text.decision) =>
      lines.map((line) => intl.formatMessage({ id: line.id }, line.values));
    expect(say(text.decision)).toEqual([
      "Whitespace removed your post on January 15, 2027.",
      en["statements.reachPlatform"],
      en["statements.noEnd"],
      "The decision says the post breaks the law: \u2068Section 130 of the Criminal Code\u2069.",
    ]);
    expect(text.explanation).toBe("The post calls for violence against a group.");
    expect(say(text.facts)).toEqual([
      en["statements.startedByReport"],
      en["statements.byPerson"],
      en["statements.mediaDelisted"],
    ]);
    expect(say(text.redress)).toEqual([
      en["statements.complaintPossible"],
      en["statements.disputeBody"],
      en["statements.courts"],
    ]);
    expect(text.complete).toBe(true);
  });

  it.each(Object.entries(RULES))("names the guideline rule %s in words", (rule, id) => {
    const text = statementText(statement({ ground: "guideline", law: null, rule }));
    expect(ids(text.decision).at(-1)).toBe(id);
    expect(text.complete).toBe(true);
  });

  it.each<[string, Partial<Record<keyof Statement, unknown>>, MessageId[], MessageId[]]>([
    ["an end date", { ends_at: DECIDED + 86_400 }, ["statements.endsAt"], ["statements.noEnd"]],
    ["automated means", { automated: true }, ["statements.automated"], ["statements.byPerson"]],
    [
      "media kept",
      { media_delisted: false },
      ["statements.mediaKept"],
      ["statements.mediaDelisted"],
    ],
    [
      "a lodged complaint",
      { complaint: { state: "lodged", complaint_id: "c".repeat(32), lodged_at: DECIDED } },
      ["statements.complaintLodged"],
      ["statements.complaintPossible"],
    ],
  ])("say %s", (_, change, present, absent) => {
    const text = statementText(statement(change));
    const all = ids([...text.decision, ...text.facts, ...text.redress]);
    expect(all).toEqual(expect.arrayContaining(present));
    for (const id of absent) expect(all).not.toContain(id);
  });

  // The sentences that speak of a removed post.
  const REMOVAL: MessageId[] = [
    "statements.removed",
    "statements.reachPlatform",
    "statements.noEnd",
    "statements.illegal",
    "statements.byPerson",
    "statements.mediaDelisted",
  ];
  it.each<[string, Partial<Record<keyof Statement, unknown>>, MessageId[]]>([
    ["outcome", { outcome: "suspended" }, REMOVAL],
    ["reach", { reach: "germany" }, ["statements.reachPlatform"]],
    ["ground", { ground: "contract" }, ["statements.illegal"]],
    ["rule", { ground: "guideline", law: null, rule: "misinformation" }, ["statements.illegal"]],
    ["start", { started_by: "own_check" }, ["statements.startedByReport"]],
    ["complaint", { complaint: { state: "decided" } }, ["statements.complaintPossible"]],
    ["content", { content: { kind: "comment", author: OWN, post_id: POST } }, REMOVAL],
  ])("show an unknown %s as nothing else, and say the decision is not whole", (_, change, gone) => {
    const text = statementText(statement(change));
    const all = ids([...text.decision, ...text.facts, ...text.redress]);
    for (const id of gone) expect(all).not.toContain(id);
    expect(all.some((id) => id.startsWith("statements.rule."))).toBe(false);
    expect(all).toEqual(expect.arrayContaining(["statements.disputeBody", "statements.courts"]));
    expect(text.complete).toBe(false);
  });
});

describe("the page", () => {
  const other = (id: string) =>
    statement({ case_id: id, content: { kind: "post", author: OWN, post_id: id } });
  const withPhoto: Post = {
    id: `01${"3".repeat(64)}`,
    kind: "text",
    author: OWN,
    parts: [
      { kind: "text", text: "Look at this." },
      { kind: "image", image: photo("c1", 1, "A red door.") },
    ],
    language: "en",
    publishedAt: DECIDED - 60,
  };

  it.each<[string, Post | null, readonly string[], readonly string[]]>([
    [
      "verified, with its language and time",
      german(DECIDED - 60),
      ["Ein Beitrag.", "Published on January 15, 2027, in German."],
      [],
    ],
    ["not verified", { id: POST, kind: "unverified" }, [en["timeline.unverified"]], []],
    ["gone", null, [en["statements.postGone"]], []],
    [
      "with a photo taken off the platform",
      withPhoto,
      [
        "Look at this.",
        "A photo, described as: \u2068A red door.\u2069",
        en["statements.imagesNotShown"],
        en["statements.delisted"],
      ],
      ["c1"],
    ],
  ])("shows a statement whose post is %s, with the redress", async (_, post, shown, delisted) => {
    const postId = post?.id ?? POST;
    const memory = memoryApi({
      statements: [other(postId), statement({ case_id: "8".repeat(32) })],
      withheld: new Map(post === null ? [] : [[postId, { post, delisted }]]),
    });
    await renderScreens(memory.api, { index: () => <StatementsScreen api={memory.api} /> });
    const panels = await screen.findAllByTestId("statement");
    expect(panels).toHaveLength(2);
    const [first] = panels;
    if (first === undefined) throw new Error("no statement");
    for (const sentence of shown) expect(within(first).getByText(sentence)).toBeOnTheScreen();
    for (const panel of panels) {
      expect(within(panel).getByRole("heading", { name: /^Decision of / })).toBeOnTheScreen();
      expect(within(panel).getByText(en["statements.disputeBody"])).toBeOnTheScreen();
      expect(within(panel).getByText(en["statements.courts"])).toBeOnTheScreen();
    }
    expect(screen.getByRole("heading", { name: en["statements.title"] })).toBeOnTheScreen();
  });

  it.each<[string, Partial<Record<keyof Statement, unknown>>]>([
    ["another outcome", { outcome: "suspended" }],
    ["another content", { content: { kind: "comment", author: OWN, post_id: POST } }],
  ])("reads no post and shows no removed post for a decision of %s", async (_, change) => {
    const memory = memoryApi({ statements: [statement(change)] });
    await renderScreens(memory.api, { index: () => <StatementsScreen api={memory.api} /> });
    const panel = await screen.findByTestId("statement");
    expect(within(panel).getByText(en["statements.incomplete"])).toBeOnTheScreen();
    expect(within(panel).queryByText(en["statements.postTitle"])).toBeNull();
    expect(within(panel).getByText(en["statements.courts"])).toBeOnTheScreen();
    expect(memory.count("GET /posts/withheld/")).toBe(0);
  });

  it("marks the explanation and the post's text with their languages", async () => {
    const memory = memoryApi({
      statements: [statement()],
      withheld: new Map([
        [
          POST,
          {
            post: german(DECIDED),
            delisted: [],
          },
        ],
      ]),
    });
    await renderScreens(memory.api, { index: () => <StatementsScreen api={memory.api} /> });
    expect(await screen.findByTestId("statement-explanation")).toHaveProp("lang", "");
    expect(screen.getByTestId("statement-post-text")).toHaveProp("lang", "de");
  });

  it("says a post that could not be read, and reads it again on Try again", async () => {
    const memory = memoryApi({
      statements: [statement()],
      withheld: new Map([
        [POST, { post: textPost(POST, OWN, "Back again.", DECIDED), delisted: [] }],
      ]),
    });
    memory.queue("readWithheldPost", refused({ kind: "unreachable" }));
    await renderScreens(memory.api, { index: () => <StatementsScreen api={memory.api} /> });
    await fireEvent.press(await screen.findByRole("button", { name: en["common.tryAgain"] }));
    expect(await screen.findByText("Back again.")).toBeOnTheScreen();
    expect(memory.count("GET /posts/withheld/")).toBe(2);
  });

  it("shows another account on the device none of the first's, and says so in one sentence", async () => {
    const first = memoryApi({ statements: [statement()] });
    const view = await renderScreens(first.api, {
      index: () => <StatementsScreen api={first.api} />,
    });
    expect(await screen.findByTestId("statement")).toBeOnTheScreen();
    await view.unmount();
    const empty = memoryApi();
    await renderScreens(empty.api, { index: () => <StatementsScreen api={empty.api} /> });
    expect(await screen.findByText(en["statements.empty"])).toBeOnTheScreen();
    expect(screen.queryByTestId("statement")).toBeNull();
  });

  it("reads the next page with Show older decisions", async () => {
    const memory = memoryApi(
      { statements: [statement(), other(`01${"2".repeat(64)}`)] },
      { pageSize: 1 },
    );
    await renderScreens(memory.api, { index: () => <StatementsScreen api={memory.api} /> });
    await fireEvent.press(await screen.findByRole("button", { name: en["statements.more"] }));
    expect(await screen.findByText(`Reference: 01${"2".repeat(64)}`)).toBeOnTheScreen();
    expect(screen.getAllByTestId("statement")).toHaveLength(2);
    expect(screen.queryByText(en["statements.empty"])).toBeNull();
  });
});
