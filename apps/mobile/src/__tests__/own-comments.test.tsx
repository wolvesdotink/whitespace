// The account's own comments on the comments screen: writing one and what
// the hub's refusals leave, the own comments others do not see with their
// states, deleting one, replacing one, and the appeal.

import { MESSAGES } from "@whitespace/i18n";
import { fireEvent, screen, waitFor, within } from "expo-router/testing-library";
import type { Outcome, OwnComments } from "../session/controller";
import type { Problem } from "../session/problems";
import {
  C,
  comment,
  confirm,
  deleteFirst,
  own,
  P,
  press,
  renderComments,
  renderOwn,
  world,
  write,
} from "../testing/comments";
import { inSentence } from "../testing/fixtures";
import { deferred, memoryApi, OWN, refused } from "../testing/memoryApi";

const en = MESSAGES.en;

async function announced(text: string) {
  await waitFor(() => expect(screen.getByTestId("announcements")).toHaveTextContent(text));
}

it("sends a comment, says so while it sends, and shows it waiting among the own comments", async () => {
  const memory = memoryApi(world());
  const answer = deferred<Outcome<"waiting">>();
  memory.queue("sendComment", answer.promise);
  await renderComments(memory);
  await write("  A fine harbour.  ");
  await press(en["comments.send"]);
  expect(screen.getByRole("button", { name: en["comments.sending"] })).toBeDisabled();
  answer.resolve({ ok: true, value: "waiting" });
  const own = await screen.findByTestId("own-comment");
  expect(own).toHaveTextContent(`${en["comments.state.waiting"]}A fine harbour.`);
  expect(screen.getByLabelText(en["comments.label"])).toHaveProp("value", "");
  expect(screen.getByTestId("announcements")).toHaveTextContent(en["comments.sent"]);
  expect(memory.count("GET /comments/mine")).toBe(2);
});

it("keeps the text after a lost answer and sends the same signed comment again", async () => {
  const memory = memoryApi(world());
  memory.queue("sendComment", refused({ kind: "unreachable" }));
  await renderComments(memory);
  await write("Once only.");
  await press(en["comments.send"]);
  expect(await screen.findByTestId("comment-problem")).toHaveTextContent(en["problem.unreachable"]);
  expect(screen.getByLabelText(en["comments.label"])).toHaveProp("value", "Once only.");
  expect(screen.getByTestId("announcements")).toHaveTextContent("");
  await press(en["comments.sendAgain"]);
  expect(await screen.findByTestId("own-comment")).toHaveTextContent(
    `${en["comments.state.waiting"]}Once only.`,
  );
  expect(memory.sentComments).toEqual(["comment-1", "comment-1"]);
});

// The signed comment is dropped only after a refusal that holds for any
// comment with this text. A refusal of the request alone, such as the
// clock, keeps it: an earlier try may have reached the hub.
it.each<[string, Problem, string, string]>([
  [
    "too many waiting",
    { kind: "too_many_waiting" },
    en["comments.error.tooManyWaiting"],
    en["comments.sendAgain"],
  ],
  ["the rate limit", { kind: "rate_limited" }, en["problem.rateLimited"], en["comments.sendAgain"]],
  ["a clock the hub refuses", { kind: "clock" }, en["problem.clock"], en["comments.sendAgain"]],
  ["a post that is gone", { kind: "post_gone" }, en["problem.postGone"], en["comments.send"]],
  [
    "a comment it held and deleted",
    { kind: "comment_deleted" },
    en["comments.error.deleted"],
    en["comments.send"],
  ],
  [
    "a deleted account",
    { kind: "account_deleted" },
    en["problem.accountDeleted"],
    en["comments.send"],
  ],
])(
  "says in a sentence that the hub refused the comment for %s",
  async (_, problem, sentence, button) => {
    const memory = memoryApi(world());
    memory.queue("sendComment", refused(problem));
    await renderComments(memory);
    await write("Refused.");
    await press(en["comments.send"]);
    expect(await screen.findByTestId("comment-problem")).toHaveTextContent(sentence);
    expect(screen.getByRole("button", { name: button })).toBeEnabled();
  },
);

it("refuses a comment over the limit before it signs, in the composer's words", async () => {
  const memory = memoryApi(world());
  await renderComments(memory);
  await write("a".repeat(2001));
  expect(
    await screen.findByText("1 character too many. Make the comment shorter."),
  ).toBeOnTheScreen();
  expect(screen.getByRole("button", { name: en["comments.send"] })).toBeDisabled();
  expect(memory.sentComments).toEqual([]);
});

it("shows each own comment that others do not see with its state and reason, and no count", async () => {
  const memory = memoryApi(world());
  memory.queue("readOwnComments", {
    ok: true,
    value: {
      comments: [
        own("o1", "waiting"),
        own("o2", "rephrase", "mockery"),
        own("o3", "held", "threat"),
        own("o4", "unreviewable"),
        own("o5", "hidden"),
        own("o6", "unknown"),
      ],
      failed: true,
    },
  });
  await renderComments(memory);
  await screen.findByText("Words of o1.");
  expect(screen.getByRole("heading", { name: en["comments.ownRule"] })).toBeOnTheScreen();
  expect(screen.getByTestId("own-comments-failed")).toHaveTextContent(en["comments.ownFailed"]);
  const texts = screen.getAllByTestId("own-comment").map((panel) =>
    within(panel)
      .getAllByText(/./)
      .map((node) => node.props["children"]),
  );
  expect(texts).toEqual([
    [en["comments.state.waiting"], "Words of o1."],
    [
      en["comments.state.rephrase"],
      en["comments.rephrase"],
      en["comments.appeal"],
      en["comments.reason.mockery"],
      "Words of o2.",
    ],
    [
      en["comments.state.held"],
      en["comments.appeal"],
      en["comments.reason.threat"],
      "Words of o3.",
    ],
    [en["comments.state.unreviewable"], en["comments.resend"], "Words of o4."],
    [en["comments.state.hidden"], "Words of o5."],
    [en["comments.state.unknown"], "Words of o6."],
  ]);
});

it("keeps a comment just sent when another is deleted before the read of the own comments returns", async () => {
  const memory = await renderOwn(own("o1", "waiting"));
  const read = deferred<Outcome<OwnComments>>();
  memory.queue("readOwnComments", read.promise);
  await write("New one.");
  await press(en["comments.send"]);
  await announced(en["comments.sent"]);
  // What the hub held when the read began: the new comment and o1.
  const held = [...(memory.world.ownComments.get(P) ?? [])];
  await deleteFirst();
  await announced(en["commentMenu.deleted"]);
  read.resolve({ ok: true, value: { comments: held, failed: false } });
  expect(await screen.findByText("New one.")).toBeOnTheScreen();
  expect(screen.queryByText("Words of o1.")).toBeNull();
});

it.each([
  ["one that others do not see", "own"],
  ["a published one", "published"],
])("deletes an own comment, %s, after a question", async (_, where) => {
  const memory = memoryApi({
    ...world(),
    comments: new Map([[P, [comment("k1", C, "Not mine."), comment("k9", OWN, "Mine.")]]]),
    ownComments: new Map([
      [P, [{ id: "o1", text: "Mine.", state: "waiting", reason: null, appeal: null }]],
    ]),
  });
  await renderComments(memory);
  await screen.findByText("Not mine.");
  // The own comment above the list and the own one in it have a menu;
  // another writer's comment has none.
  const menus = screen.getAllByRole("button", { name: en["commentMenu.label"] });
  expect(menus).toHaveLength(2);
  const [above, inList] = menus;
  const menu = where === "own" ? above : inList;
  if (menu === undefined) throw new Error("no menu");
  await fireEvent.press(menu);
  await press(en["commentMenu.delete"]);
  expect(screen.getByText(en["commentMenu.confirm"])).toBeOnTheScreen();
  await confirm(en["commentMenu.delete"]);
  expect(await screen.findAllByText("Mine.")).toHaveLength(1);
  expect(memory.requests).toContain(`DELETE /comments/${where === "own" ? "o1" : "k9"}`);
  expect(screen.getByTestId("announcements")).toHaveTextContent(en["commentMenu.deleted"]);
});

it.each([
  ["empty", "", "Words of o1."],
  ["white space alone", "   ", "Words of o1."],
  ["words the person wrote", "My new wording.", "My new wording."],
])("starts replacing a comment with the field %s", async (_, before, after) => {
  await renderOwn(own("o1", "rephrase", "mockery"));
  await write(before);
  await fireEvent.press(screen.getByTestId("replace-comment"));
  expect(screen.getByLabelText(en["comments.label"])).toHaveProp("value", after);
  expect(screen.getByText(en["comments.replacing"])).toBeOnTheScreen();
  expect(screen.getByTestId("replacing-mark")).toHaveTextContent(en["comments.replacingMark"]);
  expect(screen.queryByTestId("replace-comment")).toBeNull();
  await announced(en["comments.replacingAnnounce"]);
});

it("names the replaced comment on the first send and on Try sending again", async () => {
  const memory = await renderOwn(own("o1", "rephrase", "mockery"));
  memory.queue("sendComment", refused({ kind: "unreachable" }));
  await fireEvent.press(screen.getByTestId("replace-comment"));
  await press(en["comments.send"]);
  expect(await screen.findByTestId("comment-problem")).toHaveTextContent(en["problem.unreachable"]);
  await press(en["comments.sendAgain"]);
  await announced(en["comments.replaced"]);
  expect(memory.sentComments).toEqual(["comment-1", "comment-1"]);
  expect(memory.sentReplaces).toEqual(["o1", "o1"]);
});

it.each([
  ["can no longer be replaced", "not_replaceable", en["comments.error.notReplaceable"]],
  ["was replaced by one deleted since", "comment_deleted", en["comments.error.deleted"]],
] as const)(
  "says that a comment %s, reads again, and sends the text as a new one",
  async (_, kind, sentence) => {
    const memory = await renderOwn(own("o1", "rephrase", "mockery"));
    memory.queue("sendComment", refused({ kind }));
    const reads = memory.count("GET /comments/mine");
    await fireEvent.press(screen.getByTestId("replace-comment"));
    await press(en["comments.send"]);
    expect(await screen.findByTestId("comment-problem")).toHaveTextContent(sentence);
    expect(screen.queryByTestId("replacing-notice")).toBeNull();
    expect(screen.getByLabelText(en["comments.label"])).toHaveProp("value", "Words of o1.");
    expect(memory.count("GET /comments/mine")).toBe(reads + 1);
    await press(en["comments.send"]);
    await announced(en["comments.sent"]);
    expect(memory.sentReplaces).toEqual(["o1", undefined]);
  },
);

it("leaves replacing on cancel, drops the signed comment, and keeps the text", async () => {
  const memory = await renderOwn(own("o1", "rephrase", "mockery"));
  memory.queue("sendComment", refused({ kind: "unreachable" }));
  await fireEvent.press(screen.getByTestId("replace-comment"));
  await press(en["comments.send"]);
  await screen.findByTestId("comment-problem");
  await fireEvent.press(screen.getByTestId("cancel-replace"));
  expect(screen.queryByTestId("replacing-notice")).toBeNull();
  expect(screen.getByLabelText(en["comments.label"])).toHaveProp("value", "Words of o1.");
  await press(en["comments.send"]);
  await announced(en["comments.sent"]);
  expect(memory.sentReplaces).toEqual(["o1", undefined]);
});

it.each([
  ["while it is sent", true],
  ["after no answer came", false],
])("keeps the signed comment when the one it replaces is deleted %s", async (_, during) => {
  const memory = await renderOwn(own("o1", "rephrase", "mockery"), own("o2", "unreviewable"));
  const answer = deferred<Outcome<"waiting">>();
  memory.queue("sendComment", answer.promise);
  await press(en["comments.rephraseName"].replace("{text}", inSentence("Words of o1.")));
  await press(en["comments.send"]);
  expect(screen.getByRole("button", { name: en["comments.sending"] })).toBeDisabled();
  // No other replacing starts while a send runs.
  expect(screen.getByTestId("replace-comment")).toBeDisabled();
  if (during) await deleteFirst();
  answer.resolve(refused({ kind: "unreachable" }));
  expect(await screen.findByText(en["problem.unreachable"])).toBeOnTheScreen();
  if (!during) await deleteFirst();
  expect(screen.queryByTestId("replacing-notice")).toBeNull();
  // The hub may hold the first try: the same request goes out again.
  await press(en["comments.sendAgain"]);
  expect(await screen.findByTestId("comment-problem")).toHaveTextContent(
    en["comments.error.notReplaceable"],
  );
  expect(memory.sentComments).toEqual(["comment-1", "comment-1"]);
  expect(memory.sentReplaces).toEqual(["o1", "o1"]);
});

it("names the control by the start of the text, cut at a whole character, on one line", async () => {
  const flag = "\u{1F1E9}\u{1F1EA}";
  const text = `${"a".repeat(38)}\n${flag}bbbbb`;
  await renderOwn({ ...own("o1", "rephrase", "mockery"), text });
  const start = inSentence(`${"a".repeat(38)}…`);
  expect(
    screen.getByRole("button", { name: en["comments.rephraseName"].replace("{text}", start) }),
  ).toBeOnTheScreen();
});

it.each([
  ["open", en["comments.appealOpen"], 0],
  ["rejected", en["comments.appealRejected"], 1],
  ["unknown", null, 0],
] as const)("offers no second appeal while one is %s", async (appeal, sentence, links) => {
  await renderOwn(own("o1", "held", "threat", appeal));
  expect(screen.queryByTestId("appeal-comment")).toBeNull();
  for (const id of ["comments.appealOpen", "comments.appealRejected"] as const) {
    expect(screen.queryAllByText(en[id])).toHaveLength(en[id] === sentence ? 1 : 0);
  }
  expect(screen.queryAllByRole("link", { name: en["comments.appealDecisionsLink"] })).toHaveLength(
    links,
  );
});

it("sends one appeal after a question, and says that a moderator will look", async () => {
  const memory = await renderOwn(own("o1", "held", "threat"));
  const answer = deferred<Outcome<null>>();
  memory.queue("appealComment", answer.promise);
  // The list read after it fails, and the appeal still shows.
  memory.queue("readOwnComments", refused({ kind: "unreachable" }));
  await fireEvent.press(screen.getByTestId("appeal-comment"));
  expect(screen.getByText(en["comments.appealConfirmDelete"])).toBeOnTheScreen();
  await confirm(en["comments.appeal"]);
  expect(screen.getByRole("button", { name: en["comments.appeal"] })).toBeDisabled();
  answer.resolve({ ok: true, value: null });
  expect(await screen.findByTestId("appeal-open")).toHaveTextContent(en["comments.appealOpen"]);
  expect(screen.queryByTestId("appeal-comment")).toBeNull();
  expect(memory.count("POST /moderation/appeals")).toBe(1);
  await announced(en["comments.appealOpen"]);
});

it.each([
  ["says that a sent-back comment can still be put in other words", P, true],
  ["promises no other words under a post that is gone", `01${"f".repeat(64)}`, false],
])("asks before an appeal, %s, and sends none on cancel", async (_, post, promised) => {
  const memory = memoryApi({
    ...world(),
    ownComments: new Map([[post, [own("o1", "rephrase", "mockery")]]]),
  });
  await renderComments(memory, post);
  await screen.findByText("Words of o1.");
  expect(screen.queryAllByTestId("replace-comment")).toHaveLength(promised ? 1 : 0);
  await fireEvent.press(screen.getByTestId("appeal-comment"));
  expect(
    screen.getByText(en[`comments.appealConfirm${promised ? "Replace" : "Delete"}`]),
  ).toBeOnTheScreen();
  await confirm(en["common.cancel"]);
  expect(screen.queryByTestId("confirm")).toBeNull();
  expect(memory.count("POST /moderation/appeals")).toBe(0);
});

it.each([
  ["no longer lists the comment", { ok: true, value: { comments: [], failed: false } }, true],
  ["still lists it", null, false],
  ["fails", refused({ kind: "unreachable" }), false],
] as const)(
  "reads again when the comment can no longer be appealed, and the read %s",
  async (_, reread, left) => {
    const memory = await renderOwn(own("o1", "held", "threat"));
    memory.queue("appealComment", refused({ kind: "appeal_gone" }));
    const reads = memory.count("GET /comments/mine");
    if (reread !== null) memory.queue("readOwnComments", reread);
    await fireEvent.press(screen.getByTestId("appeal-comment"));
    await confirm(en["comments.appeal"]);
    // Once: at the comment, or announced when the control left with it.
    expect(await screen.findAllByText(en["comments.appealGone"])).toHaveLength(1);
    expect(screen.queryAllByText("Words of o1.")).toHaveLength(left ? 0 : 1);
    expect(screen.getByTestId("announcements")).toHaveTextContent(
      left ? en["comments.appealGone"] : "",
    );
    expect(screen.queryByRole("button", { name: en["common.tryAgain"] })).toBeNull();
    expect(memory.count("GET /comments/mine")).toBe(reads + 1);
  },
);

it.each<[string, Problem, string, number]>([
  ["no connection", { kind: "unreachable" }, en["problem.unreachable"], 1],
  ["the rate limit", { kind: "rate_limited" }, en["problem.rateLimited"], 1],
  ["a deleted account", { kind: "account_deleted" }, en["problem.accountDeleted"], 0],
])(
  "says why an appeal failed for %s, with a retry where it can help",
  async (_, problem, sentence, retries) => {
    const memory = await renderOwn(own("o1", "held", "threat"));
    memory.queue("appealComment", refused(problem));
    await fireEvent.press(screen.getByTestId("appeal-comment"));
    await confirm(en["comments.appeal"]);
    expect(await screen.findByText(sentence)).toBeOnTheScreen();
    expect(screen.queryAllByRole("button", { name: en["common.tryAgain"] })).toHaveLength(retries);
    expect(screen.getByText("Words of o1.")).toBeOnTheScreen();
  },
);
