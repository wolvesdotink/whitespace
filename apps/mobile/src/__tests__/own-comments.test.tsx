// The account's own comments on the comments screen: writing one and what
// the hub's refusals leave, the own comments others do not see with their
// states, deleting one, replacing one, and the appeal.

import { MESSAGES } from "@whitespace/i18n";
import { act, fireEvent, screen, waitFor, within } from "expo-router/testing-library";
import { AppState, type AppStateStatus } from "react-native";
import type { AppealReceived, Outcome, OwnComment, OwnComments } from "../session/controller";
import type { Problem } from "../session/problems";
import { storesFor } from "../state/accountStores";
import { Announcer } from "../state/announcer";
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
import { APPEAL_RECEIVED, deferred, memoryApi, OWN, refused } from "../testing/memoryApi";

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
  ["a clock the hub refuses", { kind: "clock" }, en["problem.clock"], en["comments.sendAgain"]],
  ["a post that is gone", { kind: "post_gone" }, en["problem.postGone"], en["comments.send"]],
  [
    "a comment it held and deleted",
    { kind: "comment_deleted" },
    en["comments.error.deleted"],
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

it("reads the own comments again once the block of this device is over", async () => {
  const times = { signedInAt: 1, newUntil: null, pausedUntil: null, endedAt: null };
  const memory = memoryApi({
    ...world(),
    ownComments: new Map([[P, [own("o1", "held", "threat")]]]),
    devices: [{ id: "own", own: true, ...times }],
  });
  memory.queue("readOwnComments", refused({ kind: "device_paused" }));
  await renderComments(memory);
  await screen.findByText(en["problem.devicePaused"]);
  await act(() => storesFor(memory.api).devices.refresh());
  expect(await screen.findByText("Words of o1.")).toBeOnTheScreen();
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
      en["comments.appealDecisionsLink"],
      en["comments.reason.mockery"],
      "Words of o2.",
    ],
    [
      en["comments.state.held"],
      en["comments.appeal"],
      en["comments.appealDecisionsLink"],
      en["comments.reason.threat"],
      "Words of o3.",
    ],
    [
      en["comments.state.unreviewable"],
      en["comments.resend"],
      en["comments.appeal"],
      en["comments.appealDecisionsLink"],
      "Words of o4.",
    ],
    [en["comments.state.hidden"], "Words of o5."],
    [en["comments.state.unknown"], "Words of o6."],
  ]);
});

describe("a comment that waits for review", () => {
  const asked = (memory: ReturnType<typeof memoryApi>) => memory.count("GET /comments/mine");
  const pass = (seconds: number) => act(() => jest.advanceTimersByTimeAsync(seconds * 1000));
  const turn = (to: AppStateStatus) =>
    act(async () => {
      for (const [, changed] of jest.mocked(AppState.addEventListener).mock.calls) changed(to);
    });
  let said: jest.SpyInstance;

  beforeEach(() => {
    jest.useFakeTimers();
    said = jest.spyOn(Announcer.prototype, "say");
  });
  afterEach(() => {
    said.mockRestore();
    jest.useRealTimers();
  });

  it("moves into the list once it is published, said once, and takes no comment off the screen", async () => {
    const memory = memoryApi(
      { ...world(), ownComments: new Map([[P, [own("o1", "waiting"), own("o2", "waiting")]]]) },
      { pageSize: 2 },
    );
    await renderComments(memory);
    await fireEvent.press(await screen.findByRole("button", { name: en["comments.loadMore"] }));
    expect(await screen.findByText("No profile here.")).toBeOnTheScreen();
    memory.world.comments.get(P)?.push(comment("o1", OWN, "Words of o1."));
    memory.world.ownComments.set(P, [own("o2", "held", "mockery")]);
    await pass(3);
    expect(screen.getAllByText("Words of o1.")).toHaveLength(1);
    expect(screen.getByTestId("own-comment")).toHaveTextContent(/Words of o2\.$/);
    expect(screen.getByText("No profile here.")).toBeOnTheScreen();
    expect(said.mock.calls).toEqual([["comments.reviewed"]]);
    // Nobody the list named already is asked for again.
    expect(memory.count(`GET /profiles/by-account/${C}`)).toBe(1);
    const before = asked(memory);
    await pass(600);
    expect(asked(memory)).toBe(before);
  });

  it("moves into the list also when its review is over before the first read after the send", async () => {
    const memory = memoryApi(world());
    await renderComments(memory);
    await write("New one.");
    memory.queue("readOwnComments", { ok: true, value: { comments: [], failed: false } });
    const send = memory.api.sendComment;
    memory.api.sendComment = async (signed, ...rest) => {
      const answer = await send(signed, ...rest);
      memory.world.comments.get(P)?.push(comment(signed.commentIdText, OWN, "New one."));
      return answer;
    };
    await press(en["comments.send"]);
    expect(await screen.findByText("New one.")).toBeOnTheScreen();
    expect(screen.queryByTestId("own-comment")).toBeNull();
    expect(said.mock.calls).toEqual([["comments.sent"], ["comments.published"]]);
  });

  /** The own comment `o1`, waiting when the screen opens, whose review is over while the list shows 2 of 3 or 4 comments. */
  async function reviewed(end: "published" | "deleted", ...beside: OwnComment[]) {
    const memory = memoryApi(
      { ...world(), ownComments: new Map([[P, [own("o1", "waiting"), ...beside]]]) },
      { pageSize: 2 },
    );
    await renderComments(memory);
    await screen.findByText("Words of o1.");
    memory.world.ownComments.set(P, beside);
    if (end === "published") {
      memory.world.comments.get(P)?.push(comment("o1", OWN, "Words of o1."));
    }
    return memory;
  }
  const card = () => screen.queryByTestId("published-comment");

  it("stands above the list once it is published on a page not read yet, until the list holds it", async () => {
    await reviewed("published");
    await pass(3);
    expect(screen.queryByTestId("own-comment")).toBeNull();
    expect(card()).toHaveTextContent(
      `${en["comments.state.published"]}${en["comments.seen"]}Words of o1.`,
    );
    expect(said.mock.calls).toEqual([["comments.published"]]);
    await press(en["comments.loadMore"]);
    expect(await screen.findByText("No profile here.")).toBeOnTheScreen();
    expect(screen.getAllByText("Words of o1.")).toHaveLength(1);
    expect(card()).toBeNull();
  });

  it("says no more that it stands further down once the list ends without it", async () => {
    const memory = await reviewed("published");
    await pass(3);
    expect(card()).toBeOnTheScreen();
    memory.world.comments.get(P)?.pop();
    await press(en["comments.loadMore"]);
    expect(await screen.findByText("No profile here.")).toBeOnTheScreen();
    expect(card()).toBeNull();
  });

  it("leaves the place above the list once the person read that it is published", async () => {
    await reviewed("published");
    await pass(3);
    await press(en["comments.seenName"].replace("{text}", inSentence("Words of o1.")));
    expect(card()).toBeNull();
    expect(screen.queryByText("Words of o1.")).toBeNull();
  });

  it.each([
    ["published", [], "comments.published"],
    [
      "rejected",
      [{ ...own("o1", "held", "threat"), appeal: "rejected" }],
      "comments.appealRejected",
    ],
  ] as const)("says once that a moderator decided its appeal: %s", async (end, left, sentence) => {
    const memory = memoryApi(
      { ...world(), ownComments: new Map([[P, [own("o1", "held", "threat")]]]) },
      { pageSize: 2 },
    );
    await renderComments(memory);
    await fireEvent.press(await screen.findByTestId("appeal-comment"));
    await confirm(en["comments.appeal"]);
    await screen.findByTestId("appeal-open");
    expect(said.mock.calls).toEqual([["comments.appealOpen"]]);
    memory.world.ownComments.set(P, [...left]);
    if (end === "published") {
      memory.world.comments.get(P)?.push(comment("o1", OWN, "Words of o1."));
    }
    for (const text of ["Another.", "One more."]) {
      await write(text);
      await press(en["comments.send"]);
    }
    expect(said.mock.calls.filter(([id]) => id === sentence)).toHaveLength(1);
    expect(screen.queryAllByTestId("published-comment")).toHaveLength(end === "published" ? 1 : 0);
  });

  it("leaves without a word when it was deleted on another device", async () => {
    await reviewed("deleted");
    await pass(3);
    expect(screen.queryByText("Words of o1.")).toBeNull();
    expect(said).not.toHaveBeenCalled();
  });

  it("is asked for again with the next read after no answer came", async () => {
    const memory = await reviewed("published");
    memory.queue("readPublishedComment", refused({ kind: "unreachable" }));
    await pass(3);
    expect(card()).toBeNull();
    await write("Another.");
    await press(en["comments.send"]);
    expect(card()).toHaveTextContent(/Words of o1\.$/);
  });

  it("stands above the list once when it is sent again after a lost answer", async () => {
    const memory = await reviewed("published", own("comment-1", "waiting"));
    memory.queue("sendComment", refused({ kind: "unreachable" }));
    await write("Once only.");
    await press(en["comments.send"]);
    memory.world.ownComments.set(P, []);
    memory.world.comments.get(P)?.push(comment("comment-1", OWN, "Once only."));
    await pass(3);
    expect(screen.getAllByTestId("published-comment")).toHaveLength(2);
    memory.queue("readOwnComments", { ok: true, value: { comments: [], failed: false } });
    await press(en["comments.sendAgain"]);
    await pass(1);
    expect(memory.count("GET /comments/comment-1")).toBe(2);
    expect(screen.getAllByTestId("published-comment")).toHaveLength(2);
  });

  it("no longer says that it is published once the hub lists it as hidden", async () => {
    const memory = await reviewed("published");
    await pass(3);
    expect(card()).toBeOnTheScreen();
    memory.world.ownComments.set(P, [own("o1", "hidden")]);
    await write("Another.");
    await press(en["comments.send"]);
    expect(screen.getByText(en["comments.state.hidden"])).toBeOnTheScreen();
    expect(card()).toBeNull();
  });

  it.each([
    ["from above the list", false],
    ["while the hub is asked for it", true],
  ])("leaves for good when it is deleted %s, and so does another", async (_, during) => {
    const memory = await reviewed("published", own("o2", "waiting"));
    const answer = deferred<Outcome<{ id: string; text: string }>>();
    if (during) memory.queue("readPublishedComment", answer.promise);
    await pass(3);
    await deleteFirst();
    await deleteFirst();
    answer.resolve({ ok: true, value: { id: "o1", text: "Words of o1." } });
    await pass(1);
    expect(screen.queryByText(/^Words of/)).toBeNull();
  });

  it("is asked for less and less often, only in front, and then no more", async () => {
    const memory = await renderOwn(own("o1", "waiting"));
    const start = asked(memory);
    const after: number[] = [];
    for (const wait of [3, 7, 3, 30, 60, 120, 600]) {
      await pass(wait);
      after.push(asked(memory) - start);
    }
    expect(after).toEqual([1, 1, 2, 3, 4, 5, 5]);
    await turn("active");
    await pass(3);
    expect(asked(memory) - start).toBe(6);
    // As iOS says it, on the way to the back.
    await turn("inactive");
    await pass(600);
    expect(asked(memory) - start).toBe(6);
    await turn("background");
    await pass(600);
    expect(asked(memory) - start).toBe(6);
    expect(said).not.toHaveBeenCalled();
  });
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
  ["open", en["comments.appealOpen"]],
  ["rejected", en["comments.appealRejected"]],
  ["unknown", null],
] as const)(
  "offers no second appeal while one is %s, and leads to the decision",
  async (appeal, sentence) => {
    await renderOwn(own("o1", "held", "threat", appeal));
    expect(screen.queryByTestId("appeal-comment")).toBeNull();
    for (const id of ["comments.appealOpen", "comments.appealRejected"] as const) {
      expect(screen.queryAllByText(en[id])).toHaveLength(en[id] === sentence ? 1 : 0);
    }
    expect(
      screen.getByRole("link", { name: en["comments.appealDecisionsLink"] }),
    ).toBeOnTheScreen();
  },
);

it("sends one appeal after a question, and says that a moderator will look", async () => {
  const memory = await renderOwn(own("o1", "held", "threat"));
  const answer = deferred<Outcome<AppealReceived>>();
  memory.queue("appealComment", answer.promise);
  // The list read after it fails, and the appeal still shows.
  memory.queue("readOwnComments", refused({ kind: "unreachable" }));
  await fireEvent.press(screen.getByTestId("appeal-comment"));
  expect(screen.getByText(en["comments.appealConfirmDelete"])).toBeOnTheScreen();
  await confirm(en["comments.appeal"]);
  expect(screen.getByRole("button", { name: en["comments.appeal"] })).toBeDisabled();
  answer.resolve({ ok: true, value: APPEAL_RECEIVED });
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
