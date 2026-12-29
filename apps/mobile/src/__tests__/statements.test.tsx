// The statements of reasons about the own posts and comments: the
// sentences of each member, a value this version has no words for, the
// page with the removed post or comment in each of its states, and the
// complaint beside each.

import { loadCrypto } from "@whitespace/crypto";
import { MESSAGES, type MessageId } from "@whitespace/i18n";
import { fireEvent, screen, waitFor, within } from "expo-router/testing-library";
import { createIntl } from "react-intl";
import type {
  Outcome,
  OwnComments,
  Post,
  ReviewStatement,
  Statement,
  WithheldComment,
} from "../session/controller";
import type { Problem } from "../session/problems";
import { StatementsScreen } from "../statements/StatementsScreen";
import { inVoice, reviewText, statementText } from "../statements/sentences";
import { confirm, own } from "../testing/comments";
import { fakeHub } from "../testing/fakeHub";
import { imagePost, memoryApi, OWN, photo, refused, textPost } from "../testing/memoryApi";
import { renderScreens } from "../testing/screens";
import { environmentFor, newDevice, startedController } from "../testing/session";
import { HUB_ROOT_KEY } from "../testing/signedPosts";

const en = MESSAGES.en;
/** What the page asks beside its list: what waits, and what authorities got. */
const HELD = "GET /moderation/held";
const GIVEN = "GET /moderation/disclosures";
const POST = `01${"1".repeat(64)}`;
const DECIDED = 1_800_000_000;

/** Members to change or add, also ones a newer hub sends that the generated types do not name. */
type Change = Readonly<Record<string, unknown>>;

function statement(change: Change = {}): Statement {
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

/** A verified post, of the own account unless `author` says otherwise, written in German, that is advertising. */
function german(publishedAt: number, author = OWN): Post {
  const parts = [{ kind: "text", text: "Ein Beitrag." }] as const;
  return {
    id: POST,
    kind: "text",
    author,
    parts,
    language: "de",
    cameBackAt: null,
    paidPartnership: true,
    publishedAt,
  };
}

function ids(lines: readonly { id: MessageId }[]): MessageId[] {
  return lines.map((line) => line.id);
}

/** The ids of every sentence of `text`, in order. */
function allIds(text: ReturnType<typeof statementText>): MessageId[] {
  const { complaint } = text;
  return ids([
    ...text.decision,
    ...text.facts,
    ...(complaint === null ? [] : [...complaint.lines, ...complaint.after]),
    ...text.redress,
  ]);
}

const REASONS = "The post quotes the call in order to criticise it.";
function decided(outcome: string) {
  const at = { lodged_at: DECIDED + 86_400, decided_at: DECIDED + 2 * 86_400 };
  return { state: "decided", complaint_id: "c".repeat(32), ...at, outcome, reasons: REASONS };
}
const REVERSED = { reversed_at: DECIDED + 2 * 86_400, complaint: decided("reversed") };
const TAKEN_BACK = {
  reversed_at: DECIDED,
  taken_back: { taken_back_at: DECIDED, reasons: "It was a mistake." },
  complaint: { state: "not_available" },
};
/** The order of an authority of another country, as a statement names it. */
const ORDERED = {
  order: {
    ...{ kind: "terrorist", authority: "Example Office", country: "AT", cross_border: true },
    ...{ reference: "AO-17/2027", legal_basis: "Article 3 of the regulation" },
    ...{ received_at: DECIDED - 60, territory: "The whole Union", redress: "A court in Vienna" },
  },
};
const TOPIC = { outcome: "topic_removed", topic: "music", media_delisted: false };
const AREA = {
  outcome: "area_removed",
  area: { id: "q2079", within: "de-sn", name: { en: "Leipzig", de: "Leipzig" } },
  media_delisted: false,
};
const MARK = { outcome: "marked_as_ad", media_delisted: false };
const GUIDELINE = { ground: "guideline", law: null, rule: "hate" };
const COMMENT = `01${"4".repeat(64)}`;
const COMMENT_REF = { kind: "comment", author: OWN, post_id: POST, comment_id: COMMENT };
const STORY_REF = { kind: "story", author: OWN, story_id: POST };
const ABOUT_PROFILE = {
  content: { kind: "profile", author: OWN },
  profile: {
    ...{ handle: "moss.eater", display_name: "Moss Eater", bio: "Eats moss." },
    goal: "A moss bed.",
    links: "https://moss.example/",
    title: "Moss taster",
    legal_notice: "Moss Eater, 1 Fern Lane",
  },
  withheld_fields: ["display_name", "bio", "goal", "links", "title", "legal_notice"],
  media_delisted: false,
};
const ABOUT_PAGE = {
  content: { kind: "organisation", author: null, organisation_id: "0f".repeat(16) },
  organisation: {
    name: "Fern Works",
    description: "Sells ferns.",
    links: ["https://fern.example/shop"],
    website: "https://fern.example",
  },
  media_delisted: false,
};
const TEXTS = [
  { received_at: DECIDED - 60, text: "I know where you live.", photo: false },
  { received_at: DECIDED - 30, text: "Look outside.", photo: true },
];
const WARNED = {
  ...{ outcome: "warned", content: { kind: "messages", author: OWN }, media_delisted: false },
  messages: TEXTS,
};
/** A statement about a removed comment. */
const aboutComment = (change: Change = {}) =>
  statement({ case_id: "7".repeat(32), content: COMMENT_REF, media_delisted: false, ...change });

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
      "A person decided. No automated means were used, neither to find the post nor to decide.",
      en["statements.mediaDelisted"],
    ]);
    expect(text.complaint?.lines.map((line) => line.id)).toEqual(["statements.complaintPossible"]);
    expect(say(text.redress)).toEqual([en["statements.disputeBody"], en["statements.courts"]]);
    expect(text.complete).toBe(true);
  });

  it("say a removed comment in the words of a removed post, and nothing of photos", () => {
    const intl = createIntl({ locale: "en", messages: en, timeZone: "UTC" });
    const text = statementText(aboutComment({ ground: "guideline", law: null, rule: "hate" }));
    const say = (lines: typeof text.decision) =>
      lines.map((line) => intl.formatMessage({ id: line.id }, line.values));
    expect(say(text.decision)).toEqual([
      "Whitespace removed your comment on January 15, 2027.",
      en["statements.reachPlatform"],
      en["statements.noEnd"],
      "The decision says the comment breaks Whitespace's guidelines on hate.",
    ]);
    expect(say(text.facts)).toEqual([
      en["statements.startedByReport"],
      "A person decided. No automated means were used, neither to find the comment nor to decide.",
    ]);
    expect(text.complete).toBe(true);
  });

  it("say of a topic taken off that the post stays and may show less often, until it was reversed", () => {
    const taken = statement({ ...TOPIC, ...GUIDELINE, rule: "other" });
    const text = statementText(taken);
    expect(allIds(text)).toEqual([
      "statements.topicRemoved",
      "statements.topicStays",
      "statements.topicReach",
      "statements.rule.other",
      "statements.startedByReport",
      "statements.byPerson",
      "statements.complaintPossible",
      "statements.disputeBody",
      "statements.courts",
    ]);
    expect(text.complete).toBe(true);
    expect(ids(inVoice(text).decision)[0]).toBe("statements.voice.topicRemoved");
    expect(ids(statementText({ ...taken, reversed_at: DECIDED }).decision)).toEqual([
      "statements.topicReversed",
      "statements.topicRemoved",
      "statements.rule.other",
    ]);
  });

  it("say of a place taken off that the post stays, until it was reversed, also once the place left the list", () => {
    const taken = statement({ ...AREA, ...GUIDELINE, rule: "privacy" });
    const text = statementText(taken);
    expect(ids(text.decision)).toEqual([
      "statements.areaRemoved",
      "statements.areaStays",
      "statements.topicReach",
      "statements.rule.privacy",
    ]);
    expect(text.complete).toBe(true);
    expect(statementText({ ...taken, area: null }).complete).toBe(true);
    expect(ids(inVoice(text).decision)[0]).toBe("statements.voice.areaRemoved");
    expect(ids(statementText({ ...taken, reversed_at: DECIDED }).decision)).toEqual([
      "statements.areaReversed",
      "statements.areaRemoved",
      "statements.rule.privacy",
    ]);
  });

  it("say of a marked story that it stays with the mark and can come again with the label, until it was reversed", () => {
    const intl = createIntl({ locale: "en", messages: en, timeZone: "UTC" });
    const marked = statement({ ...MARK, ...GUIDELINE, rule: "unlabelled_ad", content: STORY_REF });
    const text = statementText(marked);
    expect(text.decision.map((line) => intl.formatMessage({ id: line.id }, line.values))).toEqual([
      "Whitespace marked your story as advertising on January 15, 2027, because the label was missing.",
      expect.stringMatching(/^The story itself stays visible, .+ Published again with the label, /),
      en["statements.topicReach"],
      "The decision says the story breaks Whitespace's guidelines on labelling advertising.",
    ]);
    expect(text.complete).toBe(true);
    expect(ids(inVoice(text).decision)[0]).toBe("statements.voice.markedAsAd");
    expect(ids(statementText({ ...marked, reversed_at: DECIDED }).decision)).toEqual([
      "statements.markReversed",
      "statements.markedAsAd",
      "statements.rule.unlabelled_ad",
    ]);
  });

  it("say a removed story as removed until its end, and that it is not shown", () => {
    const intl = createIntl({ locale: "en", messages: en, timeZone: "UTC" });
    const say = (lines: ReturnType<typeof statementText>["decision"]) =>
      lines.map((line) => intl.formatMessage({ id: line.id }, line.values));
    const story = { content: STORY_REF, published_at: DECIDED - 3600 };
    const text = statementText(statement({ ...story, media_delisted: false }));
    expect(say(text.decision)).toEqual([
      "Whitespace removed your story on January 15, 2027.",
      expect.stringMatching(/^This story was published on January 15, 2027, 7:00/),
      en["statements.reachPlatform"],
      en["statements.storyEnd"],
      "The decision says the story breaks the law: \u2068Section 130 of the Criminal Code\u2069.",
    ]);
    expect(say(text.facts)).toEqual([
      en["statements.startedByReport"],
      "A person decided. No automated means were used, neither to find the story nor to decide.",
      "If it had a photo or a video, only moderators can see it while the story is removed, unless another post or story still shows the same one.",
      en["statements.storyNotShown"],
    ]);
    expect(text.complete).toBe(true);
    const reversed = statementText(statement({ content: STORY_REF, ...REVERSED }));
    expect(say(reversed.decision)[1]).toMatch(
      /^This removal no longer keeps your story off Whitespace\./,
    );
    expect(allIds(reversed)).not.toContain("statements.storyEnd");
    expect(allIds(reversed)).not.toContain("statements.storyNotShown");
    expect(reversed.complete).toBe(true);
  });

  it("say a reversed removal first as reversed, then what it was, with its photos still off", () => {
    const text = statementText(statement({ ...REVERSED, ends_at: DECIDED + 86_400 }));
    expect(ids(text.decision)).toEqual([
      "statements.reversed",
      "statements.reversedPost",
      "statements.removed",
      "statements.reachPlatformWas",
      "statements.illegal",
    ]);
    expect(ids(text.facts)).toEqual([
      "statements.startedByReport",
      "statements.byPerson",
      "statements.mediaDelisted",
      "statements.reversedMediaStaysOff",
    ]);
    const date = new Date((DECIDED + 2 * 86_400) * 1000);
    expect(text.decision[0]?.values).toEqual({ date, content: "post" });
    expect(text.complete).toBe(true);
  });

  it.each<[string, Change, MessageId[], MessageId[]]>([
    ["an end date", { ends_at: DECIDED + 86_400 }, ["statements.endsAt"], ["statements.noEnd"]],
    [
      "a suspension",
      { suspended_until: DECIDED },
      ["statements.suspendedUntil", "statements.priorWarning"],
      ["statements.repeatedBreaches"],
    ],
    [
      "a suspension for repeated breaches, which names no law",
      { ...GUIDELINE, suspended_until: DECIDED, counted_removals: 2 },
      ["statements.suspendedUntil", "statements.repeatedBreaches", "statements.rule.hate"],
      ["statements.illegal"],
    ],
    [
      "a suspension that a reversal ended",
      { ...REVERSED, ...GUIDELINE, suspended_until: DECIDED, counted_removals: 2 },
      ["statements.suspendedWas"],
      ["statements.suspendedUntil", "statements.repeatedBreaches", "statements.priorWarning"],
    ],
    [
      "a suspension that a moderator ended before the reversal",
      {
        ...REVERSED,
        suspended_until: DECIDED,
        suspension_end: { ended_at: DECIDED, reasons: "x" },
      },
      ["statements.suspensionEnded"],
      ["statements.suspendedUntil", "statements.suspendedWas"],
    ],
    [
      "a removal that staff took back",
      TAKEN_BACK,
      ["statements.reversed", "statements.takenBack", "statements.complaintTakenBack"],
      ["statements.noEnd", "statements.complaintNotAvailable"],
    ],
    [
      "a removal that stands, to somebody who cannot contest it for the organisation",
      { complaint: { state: "not_available" } },
      ["statements.complaintNotAvailable"],
      ["statements.complaintTakenBack"],
    ],
    [
      "a topic taken off that staff gave back after a complaint",
      { ...TOPIC, ...GUIDELINE, ...TAKEN_BACK, complaint: decided("upheld") },
      ["statements.topicReversed", "statements.takenBack", "statements.complaintUpheld"],
      ["statements.topicStays", "statements.complaintTakenBack"],
    ],
    ["a closed account", { account_closed: "grave" }, ["statements.accountClosed"], []],
    [
      "a closed account that a reversal opened",
      { ...REVERSED, account_closed: "after_suspension" },
      ["statements.accountClosedWas"],
      ["statements.accountClosed"],
    ],
    ["automated means", { automated: true }, ["statements.automated"], ["statements.byPerson"]],
    [
      "media kept",
      { media_delisted: false },
      ["statements.mediaKept"],
      ["statements.mediaDelisted"],
    ],
    [
      "terrorist content of which a copy stays",
      { terrorist: true, kept_until: DECIDED },
      ["statements.illegal", "statements.terrorist", "statements.kept"],
      [],
    ],
    [
      "a removal that an authority ordered as terrorist content, of which a copy stays",
      { orders: [ORDERED], kept_until: DECIDED },
      ["statements.kept"],
      ["statements.keptMatch"],
    ],
    [
      "a known picture of which a copy stays",
      { started_by: "scan", kept_until: DECIDED },
      ["statements.startedByScan", "statements.keptMatch"],
      ["statements.kept"],
    ],
    [
      "terrorist content that had ended before the decision",
      { content: STORY_REF, terrorist: true, withheld_nothing: true, media_delisted: false },
      ["statements.removedGone", "statements.terrorist", "statements.storyNotShown"],
      [
        "statements.removed",
        "statements.reachPlatform",
        "statements.storyEnd",
        "statements.mediaKept",
      ],
    ],
    [
      "a lodged complaint",
      { complaint: { state: "lodged", complaint_id: "c".repeat(32), lodged_at: DECIDED } },
      ["statements.complaintLodged"],
      ["statements.complaintPossible"],
    ],
    [
      "a complaint upheld",
      { complaint: decided("upheld") },
      ["statements.complaintUpheld", "statements.complaintFinal"],
      ["statements.complaintPossible", "statements.complaintReversed"],
    ],
    [
      "a complaint reversed",
      { complaint: decided("reversed") },
      ["statements.complaintReversed", "statements.complaintFinal"],
      ["statements.complaintPossible", "statements.complaintUpheld"],
    ],
    [
      "a complaint upheld before another owner's reversed the removal",
      { ...REVERSED, ...ABOUT_PAGE, complaint: decided("upheld") },
      ["statements.complaintUpheld", "reports.reversedBesideAnswer"],
      ["statements.organisationWayBack"],
    ],
    [
      "a reversed removal that kept the photos",
      { ...REVERSED, media_delisted: false },
      ["statements.reversed"],
      ["statements.mediaKept", "statements.reversedMediaStaysOff"],
    ],
  ])("say %s", (_, change, present, absent) => {
    const text = statementText(statement(change));
    const all = allIds(text);
    expect(text.complete).toBe(true);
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
  it.each<[string, Change, MessageId[]]>([
    ["outcome", { outcome: "suspended" }, REMOVAL],
    ["reach", { reach: "germany" }, ["statements.reachPlatform"]],
    ["ground", { ground: "contract" }, ["statements.illegal"]],
    ["rule", { ground: "guideline", law: null, rule: "misinformation" }, ["statements.illegal"]],
    ["start", { started_by: "own_check" }, ["statements.startedByReport"]],
    ["complaint", { complaint: { state: "withdrawn" } }, ["statements.complaintPossible"]],
    [
      "complaint outcome",
      { complaint: decided("partly") },
      ["statements.complaintUpheld", "statements.complaintReversed", "statements.complaintFinal"],
    ],
    ["member", { closed_at: DECIDED }, []],
    ["content", { content: { kind: "message", author: OWN, post_id: POST } }, REMOVAL],
    [
      "media of a comment",
      { content: COMMENT_REF, media_delisted: true },
      ["statements.mediaDelisted", "statements.mediaKept"],
    ],
    [
      "part of a profile",
      { ...ABOUT_PROFILE, withheld_fields: ["pronouns"] },
      ["statements.removedField", "statements.removedNothing"],
    ],
  ])("show an unknown %s as nothing else, and say the decision is not whole", (_, change, gone) => {
    const text = statementText(statement(change));
    const all = allIds(text);
    for (const id of gone) expect(all).not.toContain(id);
    expect(all.some((id) => id.startsWith("statements.rule."))).toBe(false);
    expect(all).toEqual(expect.arrayContaining(["statements.disputeBody", "statements.courts"]));
    expect(text.complete).toBe(false);
  });

  it("name the order of an authority as what started the case, and say that it is not whole for one without words", () => {
    const said = (change: Change) =>
      statementText(statement({ started_by: "order", orders: [{ ...ORDERED, ...change }] }));
    expect(allIds(said({}))).toContain("statements.startedByOrder");
    const forged = allIds(statementText(statement({ started_by: "order" })));
    expect(forged).toContain("statements.startedByLetter");
    expect(forged).not.toContain("statements.startedByOrder");
    const staying = { ...TOPIC, ...GUIDELINE, started_by: "order" } as const;
    const letter = statementText(statement(staying));
    expect(allIds(letter)).toContain("statements.startedByLetter");
    expect(allIds(letter)).not.toContain("statements.startedByReport");
    expect(letter.complete).toBe(true);
    expect(said({ ended: "withdrawn", ended_at: DECIDED }).complete).toBe(true);
    expect(said({ order: { ...ORDERED.order, kind: "information" } }).complete).toBe(false);
    expect(said({ ended: "lapsed", ended_at: DECIDED }).complete).toBe(false);
  });

  it("name a list of known pictures as what started the case", () => {
    const text = statementText(statement({ started_by: "scan" }));
    expect(allIds(text)).toContain("statements.startedByScan");
    expect(text.complete).toBe(true);
  });

  it.each([
    ["appeal_upheld", "statements.appealUpheld"],
    ["appeal_rejected", "statements.appealRejected"],
  ] as const)(
    "say the sentence of %s, with no ground, no removal and no complaint form",
    (outcome, id) => {
      const text = statementText(
        statement({
          outcome,
          started_by: "appeal",
          ground: null,
          law: null,
          rule: null,
          media_delisted: false,
          complaint: { state: "not_available" },
          content: COMMENT_REF,
        }),
      );
      expect(ids(text.decision)).toEqual([id]);
      expect(text.decision[0]?.values).toEqual({ date: new Date(DECIDED * 1000) });
      expect(ids(text.facts)).toEqual(["statements.startedByAppeal"]);
      expect(text.complaint?.lines.map((l) => l.id)).toEqual(["statements.complaintNotAvailable"]);
      expect(text.complete).toBe(true);
    },
  );
});

describe("the page", () => {
  const other = (id: string) =>
    statement({ case_id: id, content: { kind: "post", author: OWN, post_id: id } });

  it("says which authority ordered a removal, where that holds and how to contest it there, also once it fell", async () => {
    const memory = memoryApi({
      statements: [
        statement({ orders: [ORDERED] }),
        statement({
          case_id: "8".repeat(32),
          orders: [{ ...ORDERED, ended: "withdrawn", ended_at: DECIDED + 60 }],
          reversed_at: DECIDED + 60,
        }),
      ],
    });
    await renderScreens(memory.api, { index: () => <StatementsScreen api={memory.api} /> });
    const panels = await screen.findAllByTestId("statement");
    const says = (words: string | RegExp) =>
      panels.map((panel) => within(panel).queryAllByText(words).length);
    expect(says(/as terrorist content.*Example Office.*AO-17\/2027.*Article 3 of the/)).toEqual([
      1, 1,
    ]);
    expect(says("The whole Union")).toEqual([1, 1]);
    expect(says("A court in Vienna")).toEqual([1, 1]);
    expect(says(en["statements.orderExamination"])).toEqual([1, 0]);
    expect(says(/^The order was withdrawn\..*It no longer holds\.$/)).toEqual([0, 1]);
  });
  const withPhoto: Post = {
    id: `01${"3".repeat(64)}`,
    kind: "text",
    author: OWN,
    parts: [
      { kind: "text", text: "Look at this." },
      { kind: "image", image: photo("c1", 1, "A red door.") },
    ],
    language: "en",
    cameBackAt: null,
    paidPartnership: false,
    publishedAt: DECIDED - 60,
  };

  it.each<[string, Post | null, readonly string[], readonly string[]]>([
    [
      "verified, with its label, language and time",
      german(DECIDED - 60),
      [en["advertising.label"], "Ein Beitrag.", "Published on January 15, 2027, in German."],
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
    [
      "with a part this version cannot show",
      imagePost(POST, OWN, ["Look at this.", { kind: "unsupported" }], DECIDED - 60),
      ["Look at this.", en["timeline.unsupported"]],
      [],
    ],
  ])("shows a statement whose post is %s, with the redress", async (_, post, shown, delisted) => {
    const postId = post?.id ?? POST;
    const memory = memoryApi({
      statements: [other(postId), statement({ case_id: "8".repeat(32), decided_at: DECIDED - 1 })],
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

  it.each([
    ["topic", TOPIC, "Topic: Music"],
    ["place", AREA, "Place: Leipzig"],
  ])("names the %s that was taken off and leads to the post", async (_, taken, words) => {
    const memory = memoryApi({ statements: [statement({ ...taken, ...GUIDELINE })] });
    await renderScreens(memory.api, { index: () => <StatementsScreen api={memory.api} /> });
    expect(await screen.findByText(words)).toBeOnTheScreen();
    expect(screen.getByRole("link", { name: en["reports.openPost"] })).toBeOnTheScreen();
  });

  it("leads to a marked post, which stays, and does not show it as removed", async () => {
    const marked = statement({ ...MARK, ...GUIDELINE, rule: "unlabelled_ad" });
    const memory = memoryApi({ statements: [marked] });
    await renderScreens(memory.api, { index: () => <StatementsScreen api={memory.api} /> });
    expect(await screen.findByRole("link", { name: en["reports.openPost"] })).toBeOnTheScreen();
    expect(screen.queryByText(en["statements.postTitle"])).toBeNull();
  });

  it.each<[string, Change, boolean]>([
    ["another outcome", { outcome: "suspended" }, false],
    ["a removed profile", ABOUT_PROFILE, true],
    ["a removed story", { content: STORY_REF }, true],
    ["a removal that was reversed", REVERSED, true],
  ])("reads no post and shows no removed post for %s", async (_, change, complete) => {
    const memory = memoryApi({ statements: [statement(change)] });
    await renderScreens(memory.api, { index: () => <StatementsScreen api={memory.api} /> });
    const panel = await screen.findByTestId("statement");
    expect(within(panel).queryAllByText(en["statements.incomplete"])).toHaveLength(
      complete ? 0 : 1,
    );
    expect(within(panel).queryByText(en["statements.postTitle"])).toBeNull();
    expect(within(panel).getByText(en["statements.courts"])).toBeOnTheScreen();
    expect(memory.count("GET /posts/withheld/")).toBe(0);
  });

  it("shows the removed words of a profile, and the way back unless it was reversed", async () => {
    const memory = memoryApi({
      statements: [
        statement(ABOUT_PROFILE),
        statement({ ...ABOUT_PROFILE, withheld_fields: [], case_id: "6".repeat(32) }),
        statement({ ...ABOUT_PROFILE, ...REVERSED, case_id: "8".repeat(32), decided_at: 1 }),
      ],
    });
    await renderScreens(memory.api, { index: () => <StatementsScreen api={memory.api} /> });
    const panels = await screen.findAllByTestId("statement");
    const says = (words: string | RegExp) =>
      panels.map((panel) => within(panel).queryAllByText(words).length);
    expect(says("Moss Eater")).toEqual([1, 1, 1]);
    expect(says("Eats moss.")).toEqual([1, 1, 1]);
    expect(says("A moss bed.")).toEqual([1, 1, 1]);
    expect(says("https://moss.example/")).toEqual([1, 1, 1]);
    expect(says("Moss taster")).toEqual([1, 1, 1]);
    expect(says("Moss Eater, 1 Fern Lane")).toEqual([1, 1, 1]);
    // A decision that removed nothing shows all the words it was about.
    expect(says("@moss.eater")).toEqual([0, 1, 0]);
    expect(says(/^Whitespace removed the (name|bio|title) in your profile on/)).toEqual([3, 0, 3]);
    expect(says(/^Whitespace removed the (description of your goal|links|legal notice)/)).toEqual([
      3, 0, 3,
    ]);
    expect(says(/so nothing was removed\.$/)).toEqual([0, 1, 0]);
    expect(says(/^The removal (holds everywhere|has no end)/)).toEqual([2, 0, 0]);
    expect(says(/The rest of your profile still shows/)).toEqual([1, 0, 0]);
  });

  it("shows the messages a warning is about with their times, whether they had a photo, what it means while it stands, and never that they are gone", async () => {
    const { messages: _, ...dropped } = WARNED;
    const memory = memoryApi({
      statements: [
        statement({ ...WARNED, ...GUIDELINE }),
        statement({
          ...{ ...WARNED, media_delisted: true, suspended_until: DECIDED + 60 },
          case_id: "6".repeat(32),
        }),
        statement({
          ...{ ...dropped, ...REVERSED, media_delisted: true, decided_at: 1 },
          case_id: "8".repeat(32),
        }),
      ],
    });
    await renderScreens(memory.api, { index: () => <StatementsScreen api={memory.api} /> });
    const panels = await screen.findAllByTestId("statement");
    const says = (words: string | RegExp) =>
      panels.map((panel) => within(panel).queryAllByText(words).length);
    expect(says(/, Whitespace warned you for messages you sent\.$/)).toEqual([1, 1, 1]);
    for (const { text } of TEXTS) expect(says(text)).toEqual([1, 1, 0]);
    expect(says(/^Sent Jan 1[45], 2027, /)).toEqual([2, 2, 0]);
    expect(says(en["statements.messagesGone"])).toEqual([0, 0, 1]);
    expect(says(en["statements.warningCounts"])).toEqual([1, 0, 0]);
    expect(says(/^The decision also suspends your account/)).toEqual([0, 1, 0]);
    expect(says(/content of the messages breaks .+ on hate\.$/)).toEqual([1, 0, 0]);
    expect(says(/^On .+ reversed this warning\. It no longer applies\.$/)).toEqual([0, 0, 1]);
    expect(says(en["statements.startedByReport"])).toEqual([1, 1, 1]);
    expect(says(en["statements.messagePhoto"])).toEqual([1, 1, 0]);
    expect(says(en["statements.messagePhotosDelisted"])).toEqual([0, 1, 1]);
    expect(says(en["statements.messagePhotosStayOff"])).toEqual([0, 0, 1]);
    expect(says(/removal|removed|media/i)).toEqual([0, 0, 0]);
    expect(says(en["statements.incomplete"])).toEqual([0, 0, 0]);
    expect(memory.requests).toEqual(["GET /moderation/statements", HELD, GIVEN]);
  });

  it("shows the reported words of an organisation's page, and what brings it back until it was reversed", async () => {
    const reversed = { ...REVERSED, case_id: "8".repeat(32), decided_at: 1 };
    const memory = memoryApi({
      statements: [statement(ABOUT_PAGE), statement({ ...ABOUT_PAGE, ...reversed })],
    });
    await renderScreens(memory.api, { index: () => <StatementsScreen api={memory.api} /> });
    const panels = await screen.findAllByTestId("statement");
    const says = (words: string | RegExp) =>
      panels.map((panel) => within(panel).queryAllByText(words).length);
    for (const words of Object.values(ABOUT_PAGE.organisation).flat())
      expect(says(words)).toEqual([1, 1]);
    expect(says(en["statements.organisationNotice"])).toEqual([1, 1]);
    expect(says(/^Whitespace removed your organisation's public page on/)).toEqual([1, 1]);
    expect(says(en["statements.organisationWayBack"])).toEqual([1, 0]);
    expect(says(/^The reversal showed the page again/)).toEqual([0, 1]);
    expect(says(en["statements.incomplete"])).toEqual([0, 0]);
    expect(memory.requests).toEqual(["GET /moderation/statements", HELD, GIVEN]);
  });

  it("says that the picture alone went from a page it names, and what the page can do", async () => {
    const alone = { ...ABOUT_PAGE, withheld_fields: ["picture"] };
    const memory = memoryApi({
      statements: [
        statement(alone),
        statement({ ...alone, case_id: "8".repeat(32), withheld_nothing: true }),
        statement({ ...alone, ...REVERSED, case_id: "7".repeat(32) }),
      ],
    });
    await renderScreens(memory.api, { index: () => <StatementsScreen api={memory.api} /> });
    const panels = await screen.findAllByTestId("statement");
    const says = (words: string | RegExp) =>
      panels.map((panel) => within(panel).queryAllByText(words).length);
    expect(says(/^Whitespace removed your page's picture on/)).toEqual([1, 0, 1]);
    expect(says(/decided to remove your page's picture\. It was already gone/)).toEqual([0, 1, 0]);
    expect(says(/^The page, as it was reported: \W*Fern Works/)).toEqual([1, 1, 1]);
    expect(says(en["statements.pictureWayBack"])).toEqual([1, 0, 0]);
    expect(says(/^This removal no longer hides the picture\./)).toEqual([0, 0, 1]);
    expect(says(en["statements.organisationWayBack"])).toEqual([0, 0, 0]);
    expect(says(ABOUT_PAGE.organisation.description)).toEqual([0, 0, 0]);
    expect(says(en["statements.incomplete"])).toEqual([0, 0, 0]);
  });

  it("shows the words of a removed page of a project, and no word of a legal notice", async () => {
    const memory = memoryApi({
      statements: [
        statement({
          content: { kind: "project", author: null, project_id: "0f".repeat(16) },
          project: { name: "Night Shift", description: "A film." },
          media_delisted: false,
        }),
      ],
    });
    await renderScreens(memory.api, { index: () => <StatementsScreen api={memory.api} /> });
    const panel = within(await screen.findByTestId("statement"));
    for (const words of [
      "Night Shift",
      "A film.",
      /^Whitespace removed your project's public page on/,
      en["statements.projectWayBack"],
    ])
      expect(panel.getByText(words)).toBeOnTheScreen();
    expect(panel.queryByText(en["statements.organisationNotice"])).toBeNull();
    expect(panel.queryByText(en["statements.incomplete"])).toBeNull();
  });

  it("shows what the account wrote in a request, and what the removal ends until it was reversed", async () => {
    const terms = { number: 3, title: "Day Shift", agreed: "Mira pays.", parts: ["The loft."] };
    const about = {
      content: { kind: "request", author: null, collaboration_request_id: "0f".repeat(16) },
      request: { title: "Night Shift", brief: "Two photos.", terms: { ...terms, note: "Now." } },
      media_delisted: false,
    };
    const reversed = { ...REVERSED, case_id: "8".repeat(32), decided_at: 1 };
    const memory = memoryApi({
      statements: [statement(about), statement({ ...about, ...reversed })],
    });
    await renderScreens(memory.api, { index: () => <StatementsScreen api={memory.api} /> });
    const panels = await screen.findAllByTestId("statement");
    const says = (words: string | RegExp) =>
      panels.map((panel) => within(panel).queryAllByText(words).length);
    expect(says("Night Shift\nTwo photos.")).toEqual([1, 1]);
    expect(says("In version 3 of the terms")).toEqual([1, 1]);
    expect(says("Day Shift\nMira pays.\nThe loft.\nNow.")).toEqual([1, 1]);
    expect(says(/^Whitespace removed your words in a request to work together on/)).toEqual([1, 1]);
    expect(says(en["statements.requestWayBack"])).toEqual([1, 0]);
    expect(says(/^The reversal brought back what was removed of the request/)).toEqual([0, 1]);
    expect(says(en["statements.incomplete"])).toEqual([0, 0]);
    expect(memory.requests).toEqual(["GET /moderation/statements", HELD, GIVEN]);
  });

  it("says since when a post, a story or a picture waits for a person's check, also with no decision", async () => {
    const memory = memoryApi();
    memory.queue("readHeld", {
      ok: true,
      value: [
        { story_id: POST, since: DECIDED },
        { post_id: POST, since: DECIDED - 172_800 },
        { picture: POST, since: DECIDED - 172_800 },
      ],
    });
    await renderScreens(memory.api, { index: () => <StatementsScreen api={memory.api} /> });
    const held = within(await screen.findByTestId("held"));
    expect(
      held.getByText(/^One of your stories has waited since January 15, 2027/),
    ).toBeOnTheScreen();
    expect(
      held.getByText(/^One of your posts has waited since January 13, 2027/),
    ).toBeOnTheScreen();
    expect(
      held.getByText(/^Your profile picture has waited since January 13, 2027/),
    ).toBeOnTheScreen();
    expect(screen.getByText(en["statements.empty"])).toBeOnTheScreen();
  });

  it("says what an authority got about the person, by whose order, and how to contest it", async () => {
    const memory = memoryApi();
    memory.queue("readDisclosures", {
      ok: true,
      value: [
        {
          order_id: "8".repeat(32),
          order: {
            authority: "Public prosecutor of Example",
            country: "DE",
            reference: "StA-1",
            legal_basis: "Section 22 of the TDDDG",
            received_at: DECIDED - 172_800,
            deadline_at: null,
            redress: "A complaint to the court of Example.",
          },
          sections: ["profiles", "a part of a newer hub"],
          given_at: DECIDED,
          told_at: DECIDED + 86_400,
        },
      ],
    });
    await renderScreens(memory.api, { index: () => <StatementsScreen api={memory.api} /> });
    const given = within(await screen.findByTestId("disclosure"));
    const says = (text: string | RegExp) => expect(given.getByText(text)).toBeOnTheScreen();
    says("An authority got data about you");
    says(
      /^Its order reached Whitespace on January 13, 2027\. .*Public prosecutor of Example.*\(DE\)/,
    );
    says(/^On January 15, 2027, Whitespace took this from .* at most this:$/);
    says(
      "The profile with all its words and links, what Whitespace removed from it, and the handles, also earlier ones.",
    );
    says(/a part of a newer hub/);
    says("A complaint to the court of Example.");
  });

  it("offers one way to try again when the hub is away, and says when only this read failed", async () => {
    const memory = memoryApi();
    memory.queue("readStatements", refused({ kind: "unreachable" }));
    memory.queue("readDisclosures", refused({ kind: "unreachable" }));
    memory.queue("readDisclosures", refused({ kind: "unreachable" }));
    await renderScreens(memory.api, { index: () => <StatementsScreen api={memory.api} /> });
    await waitFor(() => expect(memory.requests).toContain(GIVEN));
    expect(screen.getAllByText(en["problem.unreachable"])).toHaveLength(1);
    await fireEvent.press(screen.getByText(en["common.tryAgain"]));
    expect(await screen.findByText(en["statements.empty"])).toBeOnTheScreen();
    expect(await screen.findAllByText(en["problem.unreachable"])).toHaveLength(1);
    await fireEvent.press(screen.getByText(en["common.tryAgain"]));
    await waitFor(() => expect(screen.queryByText(en["problem.unreachable"])).toBeNull());
    expect(memory.requests.filter((request) => request === GIVEN)).toHaveLength(3);
  });

  it.each<[string, WithheldComment | null, Problem | null, string]>([
    ["read", { kind: "text", text: "A sharp reply.", language: "en" }, null, "A sharp reply."],
    ["gone", null, null, en["statements.commentGone"]],
    ["not verified", { kind: "unverified" }, null, en["statements.commentUnverified"]],
    ["not read", null, { kind: "unreachable" }, en["problem.unreachable"]],
  ])(
    "shows a statement whose comment is %s, after one read of it",
    async (_, comment, problem, shown) => {
      const memory = memoryApi({
        statements: [aboutComment()],
        withheldComments: new Map(comment === null ? [] : [[COMMENT, comment]]),
      });
      if (problem !== null) memory.queue("readWithheldComment", refused(problem));
      await renderScreens(memory.api, { index: () => <StatementsScreen api={memory.api} /> });
      const panel = await screen.findByTestId("statement");
      expect(within(panel).getByText(en["statements.commentTitle"])).toBeOnTheScreen();
      expect(within(panel).getByText(shown)).toBeOnTheScreen();
      expect(memory.requests).toEqual([
        "GET /moderation/statements",
        HELD,
        `GET /comments/withheld/${COMMENT}`,
        GIVEN,
      ]);
    },
  );

  it("shows the decision and its complaint form when the hub's answer about the comment is malformed", async () => {
    const hub = fakeHub(await loadCrypto(), DECIDED);
    const controller = await startedController(
      environmentFor(
        newDevice(),
        { fetch: hub.fetch, hubRootKey: HUB_ROOT_KEY },
        { now: () => DECIDED * 1000 },
      ),
    );
    await controller.create();
    const state = controller.getState();
    if (state.status !== "signed_in") throw new Error(`expected signed_in, got ${state.status}`);
    const { api } = state;
    hub.queue("GET /moderation/statements", {
      status: 200,
      body: { statements: [], comment_statements: [aboutComment()], next_cursor: null },
    });
    hub.queue("GET /comments/withheld/{post_id}", { status: 200, body: { comment: "AA" } });
    await renderScreens(api, { index: () => <StatementsScreen api={api} /> });
    const panel = within(await screen.findByTestId("statement"));
    expect(panel.getByText(en["statements.commentUnverified"])).toBeOnTheScreen();
    await fireEvent.press(panel.getByRole("button", { name: /^Complain about this decision of / }));
    expect(panel.getByRole("button", { name: en["complaint.send"] })).toBeOnTheScreen();
  });

  it("lists the statements about posts and about comments as one list, newest first, across pages", async () => {
    const ids = ["a", "c", "b", "d"].map((digit) => digit.repeat(32));
    const [a = "", c = "", b = "", d = ""] = ids;
    // The hub's order: newest first, by case id within a second.
    const memory = memoryApi(
      {
        statements: [
          statement({ case_id: a }),
          aboutComment({ case_id: c, decided_at: DECIDED - 10 }),
          statement({ case_id: b, decided_at: DECIDED - 10 }),
          aboutComment({ case_id: d, decided_at: DECIDED - 20 }),
        ],
      },
      { pageSize: 3 },
    );
    await renderScreens(memory.api, { index: () => <StatementsScreen api={memory.api} /> });
    await fireEvent.press(await screen.findByRole("button", { name: en["statements.more"] }));
    expect(await screen.findByText(`Reference: ${d}`)).toBeOnTheScreen();
    expect(screen.getAllByText(/^Reference: /)).toEqual(
      ids.map((id) => screen.getByText(`Reference: ${id}`)),
    );
    expect(screen.queryByText(en["statements.empty"])).toBeNull();
  });

  it("marks the explanation, the reasons and the post's text with their languages", async () => {
    const memory = memoryApi({
      statements: [statement({ complaint: decided("upheld") })],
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
    expect(screen.getByTestId("complaint-reasons")).toHaveProp("lang", "");
    expect(screen.getByTestId("complaint-reasons")).toHaveTextContent(REASONS);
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
});

describe("a comment the review did not publish", () => {
  /** What the review decided of the comment, `change` over a held one that its writer can ask a person about. */
  function review(change: Partial<ReviewStatement["review"]> = {}, id = COMMENT): ReviewStatement {
    return {
      comment_id: id,
      post_id: POST,
      review: { outcome: "held", reason: "threat", decided_at: DECIDED, ...change },
      complaint: { state: "possible" },
    };
  }
  const UNREVIEWABLE = { outcome: "unreviewable", reason: null } as const;
  const GONE = { ...review(), complaint: { state: "not_available" } } as const;

  function said(statement: ReviewStatement, locale: "en" | "de" = "en"): string[] {
    const intl = createIntl({ locale, messages: MESSAGES[locale], timeZone: "UTC" });
    const text = reviewText(statement);
    expect(text.complete).toBe(true);
    const complaint = text.complaint === null ? [] : [text.complaint];
    return [...text.decision, ...text.facts, ...complaint].map((line) =>
      intl.formatMessage({ id: line.id }, line.values),
    );
  }

  it("is said with its rule, that a program decided and that a person can look", () => {
    expect(said(review())).toEqual([
      "On January 15, 2027, Whitespace decided not to publish your comment.",
      "Only you see it. That holds everywhere on Whitespace, in every country, and has no end date.",
      "The decision says the comment breaks the comment guideline, rule “threat”.",
      "This comment reads as a threat.",
      "A program decided this by automated means. It reads the text of every new comment. No person took part, and no report started it. The program does not get your name, the post or your earlier comments.",
      "You can ask a person to look at this comment, once and free of charge. That is your complaint to Whitespace.",
    ]);
  });

  it("is said without a finding when the program could not judge it, in both languages", () => {
    const [ended, , nothing, program] = said(review(UNREVIEWABLE));
    expect(ended).toBe(
      "On January 15, 2027, the review of your comment ended without a result, so Whitespace did not publish it.",
    );
    expect(nothing).toBe(en["statements.review.notJudged"]);
    expect(program).toMatch(
      /^A program reviews every new comment. No person has judged this one, /,
    );
    for (const locale of ["en", "de"] as const) {
      expect(said(review(UNREVIEWABLE), locale).join(" ")).not.toMatch(
        /decided|decision|guideline|entschieden|Entscheidung|Richtlinie/,
      );
    }
  });

  it("is said to be out of sight no longer once it is gone, and offers nobody to look", () => {
    const sentences = said(GONE);
    expect(sentences.at(-1)).toBe(en["statements.review.gone"]);
    expect(sentences.join(" ")).not.toMatch(/Only you see it|You can ask/);
  });

  it("says that it is not whole for an outcome or a reason without words", () => {
    for (const change of [{ reason: "spam" }, { outcome: "shadowed" }]) {
      const later: ReviewStatement = Object.assign(review(), {
        review: { ...review().review, ...change },
      });
      expect(reviewText(later).complete).toBe(false);
    }
  });

  it("stands among the other decisions in the hub's order, with its text from one read of all", async () => {
    const at = (digit: string) => `01${digit.repeat(64)}`;
    const memory = memoryApi({
      statements: [statement({ case_id: "5".repeat(32), decided_at: DECIDED })],
      reviewStatements: [review({}, at("6")), review(UNREVIEWABLE, at("4"))],
      ownComments: new Map([
        [POST, [own(at("6"), "held", "threat"), own(at("4"), "unreviewable")]],
      ]),
    });
    await renderScreens(memory.api, { index: () => <StatementsScreen api={memory.api} /> });
    expect(await screen.findByText(`Words of ${at("6")}.`)).toBeOnTheScreen();
    expect(screen.getByText(`Words of ${at("4")}.`)).toBeOnTheScreen();
    expect(screen.getAllByText(/^Reference: /)).toEqual(
      [at("6"), "5".repeat(32), at("4")].map((id) => screen.getByText(`Reference: ${id}`)),
    );
    expect(memory.count("GET /comments/mine")).toBe(1);
  });

  it.each<[string, Outcome<OwnComments>, string]>([
    ["could not be read", refused({ kind: "unreachable" }), en["problem.unreachable"]],
    [
      "does not verify",
      { ok: true, value: { comments: [], failed: true } },
      en["statements.commentUnverified"],
    ],
  ])("keeps its reasons when its text %s", async (_, answer, sentence) => {
    const memory = memoryApi({ reviewStatements: [review()] });
    memory.queue("readOwnComments", answer);
    await renderScreens(memory.api, { index: () => <StatementsScreen api={memory.api} /> });
    const panel = within(await screen.findByTestId("review-statement"));
    expect(panel.getByText(sentence)).toBeOnTheScreen();
    expect(panel.getByText(en["comments.reason.threat"])).toBeOnTheScreen();
  });

  it("asks a person to look after a question, and says since when it waits", async () => {
    const memory = memoryApi({ reviewStatements: [review(), { ...GONE, comment_id: POST }] });
    await renderScreens(memory.api, { index: () => <StatementsScreen api={memory.api} /> });
    // The one that is gone offers no such button.
    await fireEvent.press(await screen.findByTestId("ask-person"));
    expect(memory.count("POST /moderation/appeals")).toBe(0);
    await confirm(en["comments.appeal"]);
    expect(
      await screen.findByText(
        "On January 16, 2027, you asked a person to look at this comment. No moderator has decided yet.",
      ),
    ).toBeOnTheScreen();
    expect(screen.queryByTestId("ask-person")).toBeNull();
    expect(memory.count("POST /moderation/appeals")).toBe(1);
  });

  it("is named with its rule in the decision of the person who looked", () => {
    const intl = createIntl({ locale: "en", messages: en, timeZone: "UTC" });
    const appeal = (change: Partial<ReviewStatement["review"]>) => {
      const { decision, complete } = statementText(
        aboutComment({
          outcome: "appeal_rejected",
          started_by: "appeal",
          complaint: { state: "not_available" },
          decided_at: DECIDED + 86_400,
          ...{ ground: null, law: null, review: review(change).review },
        }),
      );
      expect(complete).toBe(true);
      return decision.map((line) => intl.formatMessage({ id: line.id }, line.values));
    };
    const stays = "A moderator read your comment again on January 16, 2027. It stays unpublished.";
    expect(appeal({})).toEqual([
      stays,
      "Before that, on January 15, 2027, a program had decided not to publish it, by the rule “threat” of the comment guideline.",
    ]);
    expect(appeal(UNREVIEWABLE)).toEqual([
      stays,
      "Before that, on January 15, 2027, a program had not published it because it could not judge it.",
    ]);
  });
});

describe("a complaint", () => {
  const LODGED = { state: "lodged", complaint_id: "c".repeat(32), lodged_at: DECIDED + 86_400 };
  const lodgedSentence =
    "Whitespace received your complaint about this decision on January 16, 2027. It is not decided yet.";
  const local = createIntl({ locale: "en", messages: en });
  const complain = {
    name: local.formatMessage({ id: "complaint.openName" }, { date: new Date(DECIDED * 1000) }),
  };
  const upheldSentences = [
    "On January 17, 2027, Whitespace looked at your complaint and decided that the decision stands.",
    en["statements.complaintReasonsLabel"],
    REASONS,
    en["statements.complaintFinal"],
  ].join("");

  async function open(memory: ReturnType<typeof memoryApi>) {
    await renderScreens(memory.api, { index: () => <StatementsScreen api={memory.api} /> });
    await fireEvent.press(await screen.findByRole("button", complain));
    return screen.getByLabelText(en["complaint.label"]);
  }

  it.each<[string, Change, string, boolean]>([
    ["possible", {}, en["statements.complaintPossible"], true],
    ["lodged", { complaint: LODGED }, lodgedSentence, false],
    ["decided", { complaint: decided("upheld") }, upheldSentences, false],
  ])(
    "offers the form beside a statement whose complaint is %s",
    async (_, change, said, offered) => {
      const memory = memoryApi({ statements: [statement(change)] });
      await renderScreens(memory.api, { index: () => <StatementsScreen api={memory.api} /> });
      expect(await screen.findByTestId("statement-complaint")).toHaveTextContent(said);
      expect(screen.queryAllByRole("button", complain)).toHaveLength(offered ? 1 : 0);
    },
  );

  it("counts the limit as the hub does and keeps the text when the form closes", async () => {
    const memory = memoryApi({ statements: [statement()] });
    const field = await open(memory);
    expect(screen.getByText(en["complaint.waits"])).toBeOnTheScreen();
    expect(screen.getByText("In your own words, up to 2000 characters.")).toBeOnTheScreen();
    const send = () => screen.getByRole("button", { name: en["complaint.send"] });
    expect(send()).toBeDisabled();
    // A thumb with a skin tone is one grapheme cluster and two code points.
    await fireEvent.changeText(field, "\u{1F44D}\u{1F3FD}".repeat(1000));
    expect(send()).toBeEnabled();
    await fireEvent.changeText(field, `${"\u{1F44D}\u{1F3FD}".repeat(1000)}.`);
    expect(screen.getByText(/^1 character too many\./)).toBeOnTheScreen();
    expect(send()).toBeDisabled();
    await fireEvent.changeText(field, REASONS);
    await fireEvent.press(screen.getByRole("button", { name: en["common.cancel"] }));
    expect(screen.queryByTestId("complaint-form")).toBeNull();
    await fireEvent.press(screen.getByRole("button", complain));
    expect(screen.getByLabelText(en["complaint.label"])).toHaveProp("value", REASONS);
    expect(memory.complaints).toEqual([]);
  });

  it.each<[string, Problem | null, readonly string[], boolean]>([
    ["received", null, [lodgedSentence], false],
    ["lost", { kind: "unreachable" }, [en["problem.unreachable"], en["complaint.lost"]], true],
    ["refused for its text", { kind: "complaint_text" }, [en["complaint.error.text"]], true],
    ["refused as gone", { kind: "decision_gone" }, [en["complaint.error.gone"]], false],
  ])(
    "sends the case id and the text once, and says what the answer %s means",
    async (_, problem, said, kept) => {
      const memory = memoryApi({ statements: [statement()], time: DECIDED + 86_400 });
      if (problem !== null) memory.queue("lodgeComplaint", refused(problem));
      await fireEvent.changeText(await open(memory), REASONS);
      await fireEvent.press(screen.getByRole("button", { name: en["complaint.send"] }));
      const panel = screen.getByTestId("statement");
      for (const sentence of said)
        expect(await within(panel).findByText(sentence)).toBeOnTheScreen();
      expect(memory.complaints).toEqual([{ case_id: "9".repeat(32), explanation: REASONS }]);
      const fields = screen.queryAllByLabelText(en["complaint.label"]);
      expect(fields).toHaveLength(kept ? 1 : 0);
      for (const field of fields) expect(field).toHaveProp("value", REASONS);
      expect(screen.queryAllByRole("button", complain)).toHaveLength(0);
    },
  );

  it("sends the same body again after a lost answer and shows the complaint the hub holds", async () => {
    const memory = memoryApi({ statements: [statement()], time: DECIDED + 86_400 });
    memory.queue("lodgeComplaint", refused({ kind: "server" }));
    await fireEvent.changeText(await open(memory), REASONS);
    await fireEvent.press(screen.getByRole("button", { name: en["complaint.send"] }));
    await fireEvent.press(await screen.findByRole("button", { name: en["common.tryAgain"] }));
    expect(await screen.findByTestId("statement-complaint")).toHaveTextContent(lodgedSentence);
    const [first, second] = memory.complaints;
    expect(second).toEqual(first);
    expect(memory.complaints).toHaveLength(2);
    expect(screen.getByTestId("announcements")).toHaveTextContent(en["complaint.received"]);
  });
});

describe("the decisions about an organisation", () => {
  const NORTH = "b".repeat(32);
  const ref = (kind: "post" | "story" | "organisation" | "project" | "request" | "picture") => ({
    ...(kind === "picture" && { withheld_fields: ["picture"] }),
    content: {
      kind: kind === "picture" ? "project" : kind,
      ...(kind === "organisation" && { organisation_id: NORTH }),
      ...((kind === "project" || kind === "picture") && { project_id: NORTH }),
      ...((kind === "post" || kind === "story" || kind === "request") && { author: NORTH }),
      ...(kind === "request" && { collaboration_request_id: NORTH }),
      ...(kind === "post" && { post_id: POST }),
      ...(kind === "story" && { story_id: POST }),
    },
  });

  it.each(["post", "story", "organisation", "project", "request", "picture"] as const)(
    "speak of a %s as such, and as nothing of the reader's own",
    (kind) => {
      const intl = createIntl({ locale: "en", messages: en });
      const states: Change[] = [
        { kept_until: DECIDED + 86_400, terrorist: true, published_at: DECIDED - 60 },
        { withheld_nothing: true, complaint: { state: "not_available" } },
        { complaint: { state: "lodged", complaint_id: "c".repeat(32), lodged_at: DECIDED } },
        { complaint: decided("upheld") },
        REVERSED,
      ];
      for (const change of states) {
        const { decision, facts, complaint } = inVoice(
          statementText(statement({ ...ref(kind), media_delisted: false, ...change })),
        );
        const lines = [
          ...decision,
          ...facts,
          ...(complaint?.lines ?? []),
          ...(complaint?.after ?? []),
        ];
        const said = decision.map(({ id, values }) => intl.formatMessage({ id }, values)).join(" ");
        expect(said).toContain(kind);
        expect(/\bpost\b/.test(said)).toBe(kind === "post");
        for (const { id, values } of lines) {
          expect(intl.formatMessage({ id }, values)).not.toMatch(/\byou\b|\byour\b|each person/i);
        }
      }
    },
  );

  it("show the words removed from a request as the organisation's", async () => {
    const request = { title: "A walk", brief: "Come alone." };
    const memory = memoryApi({ statements: [statement({ ...ref("request"), request })] });
    await renderScreens(memory.api, {
      index: () => <StatementsScreen api={memory.api} organisation={NORTH} />,
    });
    expect(await screen.findByText(/Come alone\./)).toBeOnTheScreen();
    expect(screen.getByText(en["statements.voice.requestTitle"])).toBeOnTheScreen();
  });

  it("show an admin what was removed and take the organisation's complaint", async () => {
    const north = german(DECIDED - 60, NORTH);
    const memory = memoryApi({
      statements: [statement(ref("post"))],
      withheld: new Map([[POST, { post: north, delisted: [] }]]),
      time: DECIDED + 86_400,
    });
    await renderScreens(memory.api, {
      index: () => <StatementsScreen api={memory.api} organisation={NORTH} />,
    });
    expect(await screen.findByText("Ein Beitrag.")).toBeOnTheScreen();
    expect(screen.getByText(en["statements.voice.intro"])).toBeOnTheScreen();
    await fireEvent.press(screen.getByRole("button", { name: /^Complain about this decision/ }));
    await fireEvent.changeText(screen.getByLabelText(en["complaint.label"]), REASONS);
    await fireEvent.press(screen.getByRole("button", { name: en["complaint.send"] }));
    expect(await screen.findByText(/received the organisation's complaint/)).toBeOnTheScreen();
    expect(memory.requests).toEqual([
      `GET /moderation/statements?organisation=${NORTH}`,
      `${HELD}?organisation=${NORTH}`,
      `GET /posts/withheld/${POST}?organisation=${NORTH}`,
      `${GIVEN}?organisation=${NORTH}`,
      `POST /moderation/complaints?organisation=${NORTH}`,
    ]);
  });
});
