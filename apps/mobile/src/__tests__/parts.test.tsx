// The parts of the terms that hold: what became of each draft, and the way
// from a part to its draft at the other side.

import {
  type CollaborationTerms,
  type TermsPart,
  type TermsRead,
  unixSecondsFromMillis,
} from "@whitespace/crypto";
import { MESSAGES } from "@whitespace/i18n";
import { act, fireEvent, screen, waitFor, within } from "expo-router/testing-library";
import type { DraftRead, HeldFiles, PartsStand } from "../collaborations/api";
import { DraftScreen } from "../collaborations/DraftScreen";
import { PartDraftScreen } from "../collaborations/PartDraftScreen";
import { PartsScreen } from "../collaborations/PartsScreen";
import { partKey } from "../collaborations/parts";
import type { PostRecording } from "../player/read";
import { storesFor } from "../state/accountStores";
import { inSentence } from "../testing/fixtures";
import { memoryApi, OWN, photo, profileOf, refused, videoOf } from "../testing/memoryApi";
import { renderScreens } from "../testing/screens";

jest.mock("../members/offered", () => ({ PLACES_OFFERED: true, VOICES_OFFERED: true }));
jest.mock("../player/RecordingPlayer", () => ({ RecordingPlayer: () => null }));
jest.mock("../player/media", () => ({ PLAYS: true }));
/** What a build plays: a phone build may have no player, and says so in `PLAYS`. */
const player = jest.requireMock<{ PLAYS: boolean }>("../player/media");

const en = MESSAGES.en;
const MIRA = "b".repeat(32);
const NORTH = "c".repeat(32);
const REQUEST = "1".repeat(32);
const PARTS = `GET /collaborations/requests/${REQUEST}/parts`;
/** When the terms were written and each draft sent, on the day before the last one of the parts. */
const WRITTEN = 1_800_000_000;

// After its last day a part takes no draft, on whatever day the tests run.
beforeEach(() => {
  jest.spyOn(Date, "now").mockReturnValue(WRITTEN * 1000);
});
afterAll(() => jest.restoreAllMocks());

const part = (shows: string, of: Partial<TermsPart> = {}): TermsPart => ({
  kind: "post",
  by: "second",
  lastDay: 20_834,
  shows,
  price: null,
  ...of,
});

type Drafts = PartsStand["parts"][number]["drafts"];

const waiting = { id: "draft-1", submitted_at: WRITTEN, answer_by: 4_000_000_000 };

const approved = { ...waiting, answer: "approved", answered_at: 1_800_086_400 } as const;

/** Terms that hold, of which the reader is the second side. */
function hub(
  parts: readonly [TermsPart, Drafts][],
  {
    rounds = 2,
    drafts = [],
    removed = false,
    isGone = false,
    isUnproven = false,
    images = new Map(),
  }: {
    rounds?: number;
    drafts?: readonly DraftRead[];
    removed?: boolean;
    isGone?: boolean;
    /** Whether only the hub says that the own side signed. */
    isUnproven?: boolean;
    images?: NonNullable<Parameters<typeof memoryApi>[0]>["images"];
  } = {},
) {
  const number = 1;
  const terms: CollaborationTerms = {
    termsIdText: "",
    requestText: REQUEST,
    number,
    accounts: { first: MIRA, second: OWN },
    owner: "first",
    answerDays: 3,
    changeRounds: rounds,
    publicDays: 30,
    sharesFigures: true,
    title: "Night Shift",
    agreed: "",
    parts: parts.map(([words]) => words),
    payment: parts.some(([{ price }]) => price !== null)
      ? { payer: "first", commissionRate: 500 }
      : null,
    monthly: null,
  };
  const read: TermsRead = {
    side: "second",
    versions: [
      {
        number,
        writtenBy: "first",
        writtenAt: WRITTEN,
        note: "",
        terms,
        bytes: new Uint8Array(),
        signatures: { first: "verified", second: isUnproven ? "gone" : "verified" },
        signers: { first: MIRA, second: OWN },
        cameBackAt: { first: null, second: null },
      },
    ],
    holds: isUnproven ? null : number,
    project: "d".repeat(32),
    removed,
    organisations: { first: false, second: false },
  };
  const world = {
    images,
    organisations: new Map([
      [
        NORTH,
        {
          ...{ name: "Studio North", description: "", invitations: [], verifiedAt: 1 },
          members: [{ account: OWN, role: "editor" } as const],
        },
      ],
    ]),
    profiles: new Map([
      [OWN, profileOf(OWN, "quill", "Quill")],
      ...(isGone ? [] : [[MIRA, profileOf(MIRA, "mira", "Mira")] as const]),
    ]),
    terms: new Map([[REQUEST, read]]),
    parts: new Map([
      [
        REQUEST,
        { paid_work_open: false, holds: number, parts: parts.map(([, drafts]) => ({ drafts })) },
      ],
    ]),
    drafts: new Map(drafts.map((draft) => [draft.id, draft])),
  };
  return memoryApi(world, {
    decodeImage: async ({ length: bytes }) => {
      return { uri: "memory:again", width: 1080, height: 1080, bytes, release: () => {} };
    },
  });
}

const open = (memory: ReturnType<typeof hub>) =>
  renderScreens(memory.api, {
    index: () => <PartsScreen api={memory.api} request={REQUEST} />,
    "new-draft/[request]": () => (
      <PartDraftScreen api={memory.api} request={REQUEST} at={0} organisation={null} />
    ),
  });
const states = () => screen.findAllByTestId("part-state");

it("says of each part whose turn it is, and offers a draft only to whoever delivers it", async () => {
  const own = part("The loft at night.");
  const hers = part("The way home.", { by: "first" });
  const changes = {
    ...waiting,
    answer: "changes",
    answered_at: 1_800_086_400,
    note: "Darker.",
  } as const;
  const silent = { ...waiting, answer: "approved_by_silence", answered_at: 1_800_259_200 } as const;
  await open(
    hub([
      [own, []],
      [own, [waiting]],
      [own, [changes, waiting]],
      [hers, [waiting]],
      [hers, []],
      [own, [{ ...silent, live_at: 1_800_345_600 }]],
      [{ ...own, kind: "story" }, []],
    ]),
  );
  const said = await states();
  for (const [at, words] of [
    /You have not submitted a draft yet/,
    /waits for an answer from .*Mira.* until .*No answer by then counts as a yes/,
    /Mira.* asked for changes on .*Darker\./,
    /waits for your answer until .*If you do not answer by then, it counts as approved/,
    /Mira.* has not submitted a draft yet/,
    /Published on/,
    /You have not submitted a draft yet/,
  ].entries())
    expect(said[at]).toHaveTextContent(words);
  // Parts 1 and 7, then part 3.
  expect(screen.getAllByRole("link", { name: en["collaborations.parts.write"] })).toHaveLength(2);
  expect(
    screen.getAllByRole("link", { name: en["collaborations.parts.writeAnother"] }),
  ).toHaveLength(1);
});

it("says of no part that nobody submitted a draft where the hub hides them", async () => {
  const [own, hers] = [part("The loft at night."), part("The way home.", { by: "first" })];
  const parts: Parameters<typeof hub>[0] = [
    [own, []],
    [hers, []],
  ];
  const removed = await open(hub(parts, { removed: true }));
  expect(await screen.findAllByTestId("part")).toHaveLength(2);
  expect(screen.queryByTestId("part-state")).toBeNull();
  await removed.unmount();
  // The account of the other side is deleted, and what the reader submitted would be there.
  await open(hub(parts, { isGone: true }));
  expect(await states()).toHaveLength(1);
  expect(screen.getByTestId("part-state")).toHaveTextContent(/You have not submitted a draft yet/);
});

it("says that the time to answer is over while the hub counts no yes", async () => {
  await open(hub([[part("The loft at night."), [{ ...waiting, answer_by: 1_700_000_000 }]]]));
  expect((await states())[0]).toHaveTextContent(/without an answer from .*not count as approved/);
});

it("shows the price of a part and what is left of it", async () => {
  await open(hub([[part("The loft at night.", { price: 50_000 }), []]]));
  expect(await screen.findByTestId("part")).toHaveTextContent(
    /Price: €500\.00\. Whitespace keeps €25\.00 of that\. Your side gets the rest: €475\.00/,
  );
});

const signed = (author: string, likes: number, views: number) => ({
  figures_at: 1_800_604_800,
  figures_record: JSON.stringify({
    of: `${author} draft-1`,
    likes,
    views,
    takenAt: 1_800_604_800,
  }),
});
const live = { ...approved, live_at: 1_800_100_000 };

it("shows both sides the figures of a part that this device verified, or why there are none", async () => {
  const [own, hers] = [part("The loft at night."), part("The way home.", { by: "first" })];
  await open(
    hub([
      [own, [{ ...live, ...signed(OWN, 1, 1200) }]],
      [hers, [{ ...live, ...signed(MIRA, 0, 0) }]],
      [hers, [{ ...live, ...signed(OWN, 7, 70) }]],
      [own, [{ ...live, figures_at: 1_800_604_800 }]],
      [own, [{ ...live, figures_due: 1_800_704_800 }]],
      [hers, [{ ...live, id: "draft-2", ...signed(MIRA, 7, 70) }]],
      [{ ...own, kind: "story" }, [{ ...live, figures_due: 1_800_186_400 }]],
      // Nobody shared these, and the terms do not ask for it.
      [hers, [live]],
      [{ ...own, kind: "story" }, [live]],
      [own, [approved]],
    ]),
  );
  const shown = await screen.findAllByTestId("part-figures");
  for (const [at, words] of [
    /1 like, 1,200 views.*counted on January 22, 2027 and signed the numbers/,
    /No likes, no views/,
    /could not verify the numbers/,
    /counted the likes and views on January 22, 2027, but cannot show them/,
    /If the post can be seen on January 23, 2027, Whitespace counts its likes and views/,
    /could not verify the numbers/,
    /If the story can be seen until it ends on January 17, 2027, Whitespace counts its likes and views/,
  ].entries())
    expect(shown[at]).toHaveTextContent(words);
  expect(shown).toHaveLength(7);
  expect(shown[2]).not.toHaveTextContent(/7/);
  expect(screen.queryByRole("button", { name: en["collaborations.figures.share"] })).toBeNull();
});

it("shares the figures of an own post after a question, and only once", async () => {
  const memory = hub([[part("The loft at night."), [live]]]);
  memory.queue("shareFigures", {
    ok: false,
    problem: { kind: "collaboration", code: "part_post_gone" },
  });
  // The hub takes them, and its answer is lost.
  memory.queue("shareFigures", { ok: false, problem: { kind: "unreachable" } });
  await open(memory);
  const share = () => screen.findByRole("button", { name: en["collaborations.figures.share"] });
  await fireEvent.press(await share());
  expect(screen.getByTestId("confirm-question")).toHaveTextContent(
    /Mira.* can then read .*pass on the numbers.*You cannot take this back/,
  );
  const sent = `POST /collaborations/requests/${REQUEST}/drafts/draft-1/figures`;
  expect(memory.requests).not.toContain(sent);
  await fireEvent.press(await share());
  expect(await screen.findByText(en["collaborations.error.partPostGone"])).toBeOnTheScreen();
  await fireEvent.press(await share());
  await fireEvent.press(await share());
  expect(await screen.findByText("1 like, 1,200 views")).toBeOnTheScreen();
  expect(screen.queryByText(en["problem.unreachable"])).toBeNull();
  expect(screen.queryByRole("button", { name: en["collaborations.figures.share"] })).toBeNull();
  expect(memory.requests.filter((one) => one === sent)).toHaveLength(2);
});

it.each([{ removed: true }, { isGone: true }, { isUnproven: true }])(
  "offers no figures to share if %o",
  async (over) => {
    await open(hub([[part("The loft at night."), [live]]], over));
    expect(await screen.findByTestId("part-state")).toBeOnTheScreen();
    expect(screen.queryByTestId("part-figures")).toBeNull();
  },
);

it("reads the terms again when the hub answers for another version", async () => {
  const memory = hub([[part("The loft at night."), [waiting]]]);
  memory.queue("readParts", { ok: true, value: { holds: 2, parts: [{ drafts: [] }] } });
  await open(memory);
  expect((await states())[0]).toHaveTextContent(/waits for an answer/);
});

it("submits a post to the other side alone, and keeps its words for another draft", async () => {
  const memory = hub([[part("The loft at night."), []]]);
  await open(memory);
  await fireEvent.press(
    await screen.findByRole("link", { name: en["collaborations.parts.write"] }),
  );
  const field = await screen.findByTestId("compose-text");
  expect(screen.getByTestId("draft-part")).toHaveTextContent(/The loft at night/);
  // Where it shows and who comments is no matter of the draft.
  expect(screen.queryByTestId("compose-comments")).toBeNull();
  await fireEvent.changeText(field, "Half past two.");
  const { partDrafts } = storesFor(memory.api);
  expect(partDrafts.getSnapshot()).toBe("words");
  await fireEvent.press(screen.getByRole("button", { name: en["collaborations.draft.submit"] }));
  await waitFor(async () => expect((await states())[0]).toHaveTextContent(/waits for an answer/));
  expect(memory.requests).toContain(`POST /collaborations/requests/${REQUEST}/drafts 1/0`);
  expect(memory.requests.filter((sent) => sent.startsWith("PUT /posts/"))).toEqual([]);
  expect(partDrafts.getSnapshot()).toBe("none");
  expect(partDrafts.all()[0]?.getSnapshot().text).toBe("Half past two.");
});

it.each([
  ["terms_changed", "termsChanged"],
  ["not_reachable", "draftNotReachable"],
] as const)("keeps the draft when the hub refuses it with %s, and says why", async (code, why) => {
  const memory = hub([[part("The loft at night."), [approved]]]);
  memory.publishSteps({ kind: "refused", code });
  await open(memory);
  expect(
    await screen.findByRole("link", { name: en["collaborations.parts.publish"] }),
  ).toBeOnTheScreen();
  await fireEvent.press(
    screen.getByRole("link", { name: en["collaborations.parts.writeAnother"] }),
  );
  expect(await screen.findByText(en["collaborations.draft.approvedBefore"])).toBeOnTheScreen();
  await fireEvent.changeText(await screen.findByTestId("compose-text"), "Half past two.");
  await fireEvent.press(screen.getByRole("button", { name: en["collaborations.draft.submit"] }));
  expect(await screen.findByText(en[`collaborations.error.${why}`])).toBeOnTheScreen();
  expect(screen.getByTestId("compose-text")).toHaveProp("value", "Half past two.");
});

it("speaks of a draft, and of no publication, when it could not be withdrawn", async () => {
  const memory = hub([[part("The loft at night."), []]]);
  memory.publishSteps({ kind: "hang" });
  memory.abandonSteps({ kind: "retry" });
  await open(memory);
  await fireEvent.press(
    await screen.findByRole("link", { name: en["collaborations.parts.write"] }),
  );
  await fireEvent.changeText(await screen.findByTestId("compose-text"), "Half past two.");
  await fireEvent.press(screen.getByRole("button", { name: en["collaborations.draft.submit"] }));
  await fireEvent.press(screen.getByRole("button", { name: en["compose.stop"] }));
  await waitFor(() => expect(screen.getByTestId("compose-text")).toBeEnabled());
  // What a sign-out does first.
  await act(async () => {
    const [draft] = storesFor(memory.api).partDrafts.all();
    expect(await draft?.beforeSignOut()).toMatchObject({ ok: false });
  });
  expect(screen.getByText(en["collaborations.draft.notWithdrawn"])).toBeOnTheScreen();
  await fireEvent.press(screen.getByRole("button", { name: en["collaborations.draft.edit"] }));
  await waitFor(() => expect(screen.getByTestId("compose-text")).toBeEnabled());
});

it("submits a story to the other side alone, and keeps it for another draft", async () => {
  const memory = hub([[part("The loft at night.", { kind: "story" }), []]]);
  await open(memory);
  expect(await screen.findByText(en["collaborations.terms.storyKept"])).toBeOnTheScreen();
  await fireEvent.press(screen.getByRole("link", { name: en["collaborations.parts.write"] }));
  await fireEvent.changeText(await screen.findByTestId("story-text"), "Half past two.");
  // Nobody reads it for a day only, and the terms say who delivers it.
  expect(screen.queryByTestId("story-expiry")).toBeNull();
  const { partStories } = storesFor(memory.api);
  expect(partStories.getSnapshot()).toBe("words");
  const send = (name: string) => fireEvent.press(screen.getByRole("button", { name }));
  memory.queue("publishStory", {
    ok: false,
    problem: { kind: "collaboration", code: "terms_changed" },
  });
  await send(en["collaborations.draft.submit"]);
  expect(await screen.findByText(en["collaborations.error.termsChanged"])).toBeOnTheScreen();
  await send(en["common.tryAgain"]);
  await waitFor(async () => expect((await states())[0]).toHaveTextContent(/waits for an answer/));
  expect(memory.requests).toContain(`POST /collaborations/requests/${REQUEST}/drafts 1/0`);
  expect(memory.requests.filter((sent) => sent.startsWith("PUT /stories/"))).toEqual([]);
  expect(partStories.getSnapshot()).toBe("none");
  expect(partStories.all()[0]?.getSnapshot().text).toBe("Half past two.");
});

it.each(["post", "story"] as const)(
  "labels the %s of a part with a price, whatever the person does",
  async (kind) => {
    const memory = hub([[part("The loft at night.", { kind, price: 50_000 }), []]]);
    const signed = [
      jest.spyOn(memory.api, "preparePost"),
      jest.spyOn(memory.api, "signStory"),
    ] as const;
    const refusal = { kind: "refused", code: "missing_partnership_label" } as const;
    if (kind === "post") memory.publishSteps(refusal);
    else memory.queue("publishStory", refused({ ...refusal, kind: "collaboration" }));
    await open(memory);
    const press = async (role: "link" | "button", name: string) =>
      fireEvent.press(await screen.findByRole(role, { name }));
    await press("link", en["collaborations.parts.write"]);
    await fireEvent.changeText(
      await screen.findByTestId(kind === "post" ? "compose-text" : "story-text"),
      "Half past two.",
    );
    const label = screen.getByRole("checkbox", {
      name: en[kind === "post" ? "compose.advertising" : "storyWriter.advertising"],
    });
    expect(label).toBeChecked();
    expect(label).toBeDisabled();
    expect(screen.getByText(/^This is ticked because the other side pays/)).toBeOnTheScreen();
    await press("button", en["collaborations.draft.submit"]);
    expect(await screen.findByText(en["collaborations.error.missingLabel"])).toBeOnTheScreen();
    await press("button", en["collaborations.draft.submit"]);
    await waitFor(async () => expect((await states())[0]).toHaveTextContent(/waits for an answer/));
    // The one without the label is not sent again.
    const [posts, stories] = signed.map(({ mock }) => mock.calls);
    expect(
      kind === "post"
        ? posts?.map(([post]) => post)
        : stories?.map(([, , paidPartnership]) => ({ paidPartnership })),
    ).toMatchObject([{ paidPartnership: true }, { paidPartnership: true }]);
  },
);

it("keeps the drafts of two parts apart that differ in their price alone", () => {
  const parts = [50_000, 90_000].map((price) => ({ part: part("The loft at night.", { price }) }));
  expect(partKey(REQUEST, parts, 0)).not.toBe(partKey(REQUEST, parts, 1));
});

it("opens no form for a part whose draft waits", async () => {
  const memory = hub([[part("The loft at night."), [waiting]]]);
  await renderScreens(memory.api, {
    index: () => <PartDraftScreen api={memory.api} request={REQUEST} at={0} organisation={null} />,
  });
  expect(await screen.findByText(en["collaborations.error.draftWaits"])).toBeOnTheScreen();
  expect(memory.requests).toContain(PARTS);
});

const shows: Extract<DraftRead, { kind: "text" }> = {
  id: "draft-1",
  kind: "text",
  author: MIRA,
  parts: [{ kind: "text", text: "Half past two." }],
  language: null,
  cameBackAt: null,
  paidPartnership: true,
  publishedAt: 1_800_000_000,
  envelope: "signed",
  playable: true,
  held: null,
};
const DRAFT = `/collaborations/requests/${REQUEST}/drafts/draft-1`;
const hers = part("The way home.", { by: "first" });
const openDraft = (memory: ReturnType<typeof hub>) =>
  renderScreens(memory.api, {
    index: () => (
      <DraftScreen api={memory.api} request={REQUEST} draft="draft-1" organisation={null} />
    ),
  });
const press = async (name: string) => fireEvent.press(await screen.findByRole("button", { name }));

it("approves the draft that it shows, after a question", async () => {
  const cup = { kind: "image", image: photo("cup", 1, "A cup.") } as const;
  const drafts = [{ ...shows, language: "de", parts: [...shows.parts, cup] }];
  const memory = hub([[hers, [waiting]]], { drafts });
  await openDraft(memory);
  expect(await screen.findByText("Half past two.")).toBeOnTheScreen();
  expect(screen.getByTestId("advertising")).toBeOnTheScreen();
  expect(screen.getByText("Language: German")).toBeOnTheScreen();
  expect(screen.getByText("Description of picture 1: \u2068A cup.\u2069")).toBeOnTheScreen();
  expect(memory.requests).toContain(`GET ${DRAFT} by ${MIRA}`);
  await press(en["collaborations.draft.approve"]);
  expect(memory.requests).not.toContain(`POST ${DRAFT}/approval`);
  await fireEvent.press(
    within(screen.getByTestId("confirm")).getByRole("button", {
      name: en["collaborations.draft.approve"],
    }),
  );
  await waitFor(() =>
    expect(screen.getByTestId("part-state")).toHaveTextContent(/You approved the draft/),
  );
  expect(memory.requests).toContain(`POST ${DRAFT}/approval`);
  expect(screen.queryByRole("button", { name: en["collaborations.draft.askChanges"] })).toBeNull();
});

it("sends what should change, and keeps the words after a lost answer", async () => {
  const memory = hub([[hers, [waiting]]], { drafts: [shows] });
  await openDraft(memory);
  await press(en["collaborations.draft.askChanges"]);
  expect(screen.getByText(/After this, your side .* 1 more time\./)).toBeOnTheScreen();
  await fireEvent.changeText(screen.getByTestId("draft-note"), "Darker, please.");
  memory.queue("askForChanges", { ok: false, problem: { kind: "clock" } });
  await press(en["collaborations.draft.sendChanges"]);
  expect(await screen.findByTestId("change-failed")).toBeOnTheScreen();
  expect(screen.getByTestId("draft-note")).toHaveProp("value", "Darker, please.");
  await press(en["collaborations.draft.sendChanges"]);
  await waitFor(() =>
    expect(screen.getByTestId("part-state")).toHaveTextContent(/asked for changes.*Darker/),
  );
  expect(memory.requests).toContain(`POST ${DRAFT}/changes Darker, please.`);
});

it("offers to ask for changes, but no draft and no approval, while only the hub says that the own side signed", async () => {
  const own = part("The loft at night.");
  const options = { drafts: [shows], isUnproven: true };
  const list = await open(hub([[own, []]], options));
  expect(await screen.findByText(/Until both sides sign the same terms again/)).toBeOnTheScreen();
  expect(screen.queryByRole("link", { name: en["collaborations.parts.write"] })).toBeNull();
  await list.unmount();
  const approved = await open(hub([[own, [{ ...waiting, answer: "approved" }]]], options));
  expect(
    await screen.findByRole("link", { name: en["collaborations.parts.read"] }),
  ).toBeOnTheScreen();
  expect(screen.queryByRole("link", { name: en["collaborations.parts.publish"] })).toBeNull();
  await approved.unmount();
  await openDraft(hub([[hers, [waiting]]], options));
  expect(
    await screen.findByRole("button", { name: en["collaborations.draft.askChanges"] }),
  ).toBeOnTheScreen();
  expect(screen.queryByRole("button", { name: en["collaborations.draft.approve"] })).toBeNull();
});

it("offers the approval once every photo of a set is there, also one nobody turned to", async () => {
  const photos = ["a", "b", "c", "d"].map(
    (name) => ({ kind: "image", image: photo(name) }) as const,
  );
  const images = new Map([["c", { kind: "failed", failure: "unreachable" } as const]]);
  const memory = hub([[hers, [waiting]]], { drafts: [{ ...shows, parts: photos }], images });
  await openDraft(memory);
  expect(await screen.findByText(en["collaborations.draft.notLoaded"])).toBeOnTheScreen();
  expect(
    screen.getByRole("button", { name: en["collaborations.draft.askChanges"] }),
  ).toBeOnTheScreen();
  await screen.findByRole("button", { name: en["common.tryAgain"] });
  expect(screen.queryByRole("button", { name: en["collaborations.draft.approve"] })).toBeNull();
  images.clear();
  await press(en["common.tryAgain"]);
  expect(
    await screen.findByRole("button", { name: en["collaborations.draft.approve"] }),
  ).toBeOnTheScreen();
  expect(screen.queryByText(en["collaborations.draft.notLoaded"])).toBeNull();
});

const recording: PostRecording = {
  ...{ medium: "video", original: "film", title: "", altText: "Rain.", ratio: 9 / 16, seconds: 9 },
  ...{ picture: photo("poster", 9 / 16, "Rain."), removed: false, open: "memory:film" },
};

it("approves a video or a sound once its picture is there and this device checked what plays it", async () => {
  const approve = { name: en["collaborations.draft.approve"] };
  const sound = { ...recording, medium: "sound", picture: null } as const;
  const song = { ...shows, parts: [{ kind: "recording", recording: sound }] } as const;
  const memory = hub([[hers, [waiting]]], { drafts: [song] });
  memory.queue("readDraft", { ok: true, value: { ...song, playable: false } });
  const { unmount } = await openDraft(memory);
  expect(await screen.findByText(en["collaborations.draft.notPlayed"])).toBeOnTheScreen();
  expect(screen.queryByRole("button", approve)).toBeNull();
  // The days run on, and what should change can still be said.
  expect(screen.getByTestId("part-state")).toHaveTextContent(/it counts as approved/);
  expect(
    screen.getByRole("button", { name: en["collaborations.draft.askChanges"] }),
  ).toBeOnTheScreen();
  await press(en["common.tryAgain"]);
  expect(await screen.findByRole("button", approve)).toBeOnTheScreen();
  await unmount();

  const images = new Map([["poster", { kind: "failed", failure: "unreachable" } as const]]);
  const film = { ...shows, parts: [{ kind: "recording", recording }] } as const;
  await openDraft(hub([[hers, [waiting]]], { drafts: [film], images }));
  expect(await screen.findByText(en["collaborations.draft.notLoaded"])).toBeOnTheScreen();
  expect(screen.queryByRole("button", approve)).toBeNull();
  images.clear();
  await press(en["common.tryAgain"]);
  expect(await screen.findByRole("button", approve)).toBeOnTheScreen();
});

it("offers no approval of what it cannot show, and no more rounds than agreed", async () => {
  const drafts = [{ ...shows, parts: [...shows.parts, { kind: "unsupported" } as const] }];
  const { unmount } = await openDraft(hub([[hers, [waiting]]], { rounds: 0, drafts }));
  expect(await screen.findByText(en["collaborations.draft.notWhole"])).toBeOnTheScreen();
  expect(screen.getByText(en["collaborations.draft.notShown"])).toBeOnTheScreen();
  expect(screen.getByText(en["collaborations.error.noRounds"])).toBeOnTheScreen();
  for (const name of ["approve", "askChanges"] as const)
    expect(screen.queryByRole("button", { name: en[`collaborations.draft.${name}`] })).toBeNull();
  await unmount();
  // A phone build plays none before `EXPO_PUBLIC_RECORDINGS` is on.
  player.PLAYS = false;
  await openDraft(
    hub([[hers, [waiting]]], { drafts: [{ ...shows, parts: [{ kind: "recording", recording }] }] }),
  );
  expect(await screen.findByText(en["collaborations.draft.notPlayedYet"])).toBeOnTheScreen();
  expect(screen.queryByRole("button", { name: en["collaborations.draft.approve"] })).toBeNull();
  player.PLAYS = true;
});

it("shows nothing of a draft that does not verify, and leads to a new main key of its author", async () => {
  const memory = hub([[hers, [waiting]]], { drafts: [{ id: "draft-1", kind: "unverified" }] });
  const { organisations, voice } = memory.api;
  jest
    .spyOn(organisations, "readFound")
    .mockImplementation(async (id) => ({ ok: true, value: { id, name: id, website: "" } }));
  const others = "a3".repeat(16);
  jest.spyOn(voice, "readOpenQuestions").mockResolvedValue({ ok: true, value: [others, MIRA] });
  await openDraft(memory);
  const text = en["mainKey.openDraft"].replace("{from}", inSentence(MIRA));
  expect(within(await screen.findByTestId("main-key-open")).getByText(text)).toBeOnTheScreen();
  expect(await screen.findByText(en["collaborations.draft.unverified"])).toBeOnTheScreen();
  // Silence would approve it, so the person can stop the time.
  expect(screen.queryByRole("button", { name: en["collaborations.draft.approve"] })).toBeNull();
  await press(en["collaborations.draft.askChanges"]);
  await fireEvent.changeText(screen.getByTestId("draft-note"), "I compare your new key first.");
  await press(en["collaborations.draft.sendChanges"]);
  await waitFor(() =>
    expect(screen.getByTestId("part-state")).toHaveTextContent(/I compare your new key first/),
  );
});

it("publishes the approved draft as it was signed, and only the newest", async () => {
  const own = part("The loft at night.");
  const drafts = [{ ...shows, author: OWN }];
  const memory = hub([[own, [approved]]], { drafts });
  const { unmount } = await openDraft(memory);
  await press(en["collaborations.draft.publish"]);
  await fireEvent.press(
    within(screen.getByTestId("confirm")).getByRole("button", {
      name: en["collaborations.draft.publish"],
    }),
  );
  await waitFor(() => expect(screen.getByTestId("part-state")).toHaveTextContent(/Published on/));
  expect(memory.requests).toContain("PUT /posts/draft-1 signed");
  expect(screen.getByRole("link", { name: en["collaborations.draft.open"] })).toBeOnTheScreen();
  await unmount();
  await openDraft(hub([[own, [{ ...waiting, id: "draft-2" }, approved]]], { drafts }));
  expect(await screen.findByText(en["collaborations.draft.older"])).toBeOnTheScreen();
  expect(screen.queryByRole("button", { name: en["collaborations.draft.publish"] })).toBeNull();
});

/** The draft of a story that mentions `mentioned`, or somebody whose account is gone. */
const tells = (author: string, mentioned: string | null): DraftRead => ({
  id: "draft-1",
  kind: "story",
  playable: true,
  held: null,
  content: { kind: "text", text: "At the door." },
  shows: {
    storyIdText: "draft-1",
    accountText: author,
    ...{ createdAt: at(1), receivedAt: at(1), publishedAt: at(1), expiresAt: at(1) },
    language: null,
    cameBackAt: null,
    paidPartnership: true,
    content: { kind: "text", text: "At the door." },
    words: null,
    mentioned,
    hasMention: true,
  },
});
const at = unixSecondsFromMillis;
const story = { kind: "story" } as const;

it("says on the draft of a story that its author got a new key by email, and leads to them", async () => {
  const draft = tells(MIRA, null);
  if (draft.kind !== "story") throw new Error("no story");
  const cameBackAt = unixSecondsFromMillis(Date.UTC(2027, 2, 3, 12));
  const shows = { ...draft.shows, cameBackAt };
  const hers = part("The way home.", { ...story, by: "first" });
  await openDraft(hub([[hers, [waiting]]], { drafts: [{ ...draft, shows }] }));
  const line = await screen.findByRole("link", { name: "New key by email on Mar 3, 2027" });
  await fireEvent.press(line);
  expect(screen).toHavePathname("/u/mira");
});

it("shows the draft of a story with whom it mentions, before and after it ran", async () => {
  const own = part("The loft at night.", story);
  const memory = hub([[own, [approved]]], { drafts: [tells(OWN, MIRA)] });
  await openDraft(memory);
  expect(await screen.findByText("At the door.")).toBeOnTheScreen();
  expect(screen.getByTestId("draft-story-advertising")).toBeOnTheScreen();
  expect(await screen.findByTestId("story-mention")).toHaveTextContent(/Mira/);
  await press(en["collaborations.draft.publish"]);
  const question = within(screen.getByTestId("confirm"));
  expect(question.getByText(en["collaborations.draft.publishAskStory"])).toBeOnTheScreen();
  await fireEvent.press(question.getByRole("button", { name: en["collaborations.draft.publish"] }));
  await waitFor(() => expect(screen.getByTestId("part-state")).toHaveTextContent(/Published on/));
  expect(memory.requests).toContain("PUT /stories/ as draft-1");
  // The story ends, and the draft stays.
  expect(screen.getByText("At the door.")).toBeOnTheScreen();
  expect(screen.queryByRole("button", { name: en["collaborations.draft.publish"] })).toBeNull();
});

it.each([
  ["approve", part("The way home.", { ...story, by: "first" }), waiting, MIRA],
  [
    "publish",
    part("The loft at night.", story),
    { ...waiting, answer: "approved", answered_at: 1_800_086_400 },
    OWN,
  ],
] as const)("offers nobody to %s a story whose name is gone", async (act, of, draft, author) => {
  await openDraft(hub([[of, [draft]]], { drafts: [tells(author, null)] }));
  expect(await screen.findByText(en["collaborations.draft.nameGone"])).toBeOnTheScreen();
  expect(screen.queryByRole("button", { name: en[`collaborations.draft.${act}`] })).toBeNull();
});

it.each(["photo", "name"])(
  "offers to approve a story once its %s is there too, with all of its words",
  async (missing) => {
    const words = { place: "top", text: "The door is open until nine." } as const;
    const failure = { kind: "failed", failure: "unreachable" } as const;
    const images = new Map(missing === "photo" ? [["door", failure]] : []);
    const content = { kind: "image", image: photo("door", 9 / 16, "A blue door."), words } as const;
    const draft = { ...tells(MIRA, "c".repeat(32)), content } as DraftRead;
    const hers = part("The way home.", { ...story, by: "first" });
    const memory = hub([[hers, [waiting]]], { drafts: [draft], images });
    if (missing === "name") {
      // The page reads the name of the other side first.
      memory.queue("readProfileOf", { ok: true, value: profileOf(MIRA, "mira", "Mira") });
      memory.queue("readProfileOf", { ok: false, problem: { kind: "unreachable" } });
    }
    await openDraft(memory);
    const again = { name: en["common.tryAgain"] };
    // A photo that failed offers one in its frame, too.
    await waitFor(() =>
      expect(screen.getAllByRole("button", again)).toHaveLength(missing === "photo" ? 2 : 1),
    );
    const waits = missing === "photo" ? "notLoaded" : "notNamed";
    expect(screen.getByText(en[`collaborations.draft.${waits}`])).toBeOnTheScreen();
    expect(screen.queryAllByText(en["collaborations.draft.nameMissing"])).toHaveLength(
      missing === "name" ? 1 : 0,
    );
    expect(screen.getByTestId("draft-words")).toHaveTextContent(/The door is open until nine\./);
    expect(
      screen.getByText("Description of picture 1: \u2068A blue door.\u2069"),
    ).toBeOnTheScreen();
    expect(screen.queryByRole("button", { name: en["collaborations.draft.approve"] })).toBeNull();
    images.clear();
    const ofPage = screen.getAllByRole("button", again).at(-1);
    if (ofPage !== undefined) await fireEvent.press(ofPage);
    expect(
      await screen.findByRole("button", { name: en["collaborations.draft.approve"] }),
    ).toBeOnTheScreen();
    expect(screen.getByTestId("story-mention")).toBeOnTheScreen();
  },
);

const asked = {
  ...waiting,
  answer: "changes",
  answered_at: 1_800_086_400,
  note: "Say when.",
} as const;
const heldBy = (...blocks: HeldFiles["blocks"]): HeldFiles => {
  return { provider: "e".repeat(64), signer: "key", blocks };
};
const FILM = {
  ...{ imageOriginal: "poster-film", aspectRatio: null },
  ...{ recordingOriginal: "film", recordingSize: 9, durationMs: 5000 },
};
const DOOR = { imageOriginal: "door", aspectRatio: 1 };
const door = photo("door", 1, "A blue door.");
const film = {
  kind: "recording",
  recording: { ...videoOf("film", "A walk."), open: { account: OWN, read: jest.fn() } },
} as const;
const last: DraftRead = {
  ...{ ...shows, author: OWN, paidPartnership: false },
  parts: [film, { kind: "image", image: door }, ...shows.parts],
  held: heldBy(FILM, DOOR),
};
const own = part("The loft at night.");
/** The form for another draft, as a tab opens it that knows nothing of the last one. */
const again = ({ api }: ReturnType<typeof hub>, organisation: string | null = null) =>
  renderScreens(api, {
    index: () => <PartDraftScreen api={api} request={REQUEST} at={0} organisation={organisation} />,
    "request-parts/[request]": () => <PartsScreen api={api} request={REQUEST} />,
  });
const submit = () =>
  fireEvent.press(screen.getByRole("button", { name: en["collaborations.draft.submit"] }));
const rights = () => screen.getByRole("checkbox", { name: en["compose.recording.rights"] });

it("begins another draft of a post after a reload with the last one, and uploads none of its files", async () => {
  const memory = hub([[own, [asked]]], { drafts: [last] });
  await again(memory);
  expect(await screen.findByTestId("compose-text")).toHaveProp("value", "Half past two.");
  expect(await screen.findByTestId("compose-recording-words")).toHaveProp("value", "A walk.");
  expect(screen.getByTestId("compose-alt-1")).toHaveProp("value", "A blue door.");
  expect(storesFor(memory.api).partDrafts.getSnapshot()).toBe("none");
  // The video stays at the storage, so the page says why it offers no other picture.
  const notHere = en["compose.recording.notHere"];
  expect(screen.getByText(notHere)).toBeOnTheScreen();
  expect(screen.queryByText(en["compose.recording.pictureHint"])).toBeNull();
  expect(rights()).not.toBeChecked();
  await fireEvent.press(rights());
  // The storage lost the video.
  jest.spyOn(memory.api, "publishPost").mockImplementationOnce(async ({ bytes }) => {
    await bytes("film");
    throw new Error("this device has no such file");
  });
  await submit();
  await waitFor(() => expect(screen.getAllByText(notHere)).toHaveLength(2));
  await submit();
  await waitFor(async () => expect((await states())[0]).toHaveTextContent(/waits for an answer/));
  expect(memory.requests.filter((sent) => sent.startsWith("POST /v1/uploads"))).toEqual([]);
  expect(memory.prepared.at(-1)?.blocks).toMatchObject([
    { image: { contentId: "door", size: door.size, aspectRatio: 1 } },
    { video: { contentId: "film", size: 9, durationMillis: 5000, poster: "poster-film" } },
    { text: "Half past two." },
  ]);
});

it.each(["image", "video"] as const)(
  "begins another draft of a story with its %s, its words and whom it mentions",
  async (kind) => {
    const words = { place: "top", text: "Five o'clock" } as const;
    const block = kind === "image" ? DOOR : FILM;
    const content =
      kind === "image"
        ? { kind, words, image: door }
        : { kind, words, recording: film.recording, signed: null };
    const draft = { ...tells(OWN, MIRA), content, held: heldBy(block) } as DraftRead;
    const memory = hub([[{ ...own, kind: "story" }, [asked]]], { drafts: [draft] });
    await again(memory);
    expect(await screen.findByTestId("story-words")).toHaveProp("value", "Five o'clock");
    expect(screen.getByTestId("story-mention")).toHaveTextContent(/Mira/);
    if (kind === "video") {
      await waitFor(() => expect(rights()).toBeOnTheScreen());
      await fireEvent.press(rights());
      jest.spyOn(memory.api, "publishVideoStory").mockImplementationOnce(async (run) => {
        await expect(run.bytes("film")).rejects.toThrow();
        return { ...run, kind: "refused", problem: { kind: "unexpected" } };
      });
      await submit();
      await waitFor(() =>
        expect(screen.getAllByText(en["compose.recording.notHere"])).toHaveLength(2),
      );
    }
    await submit();
    await waitFor(async () => expect((await states())[0]).toHaveTextContent(/waits for an answer/));
    const runs = kind === "image" ? memory.imageStoryRuns : memory.videoStoryRuns;
    const held = { step: "held" };
    expect(runs.at(-1)).toMatchObject({
      ...{ words, mention: MIRA },
      resumable: {
        ...{ signer: "key", provider: { id: "e".repeat(64) } },
        uploads: kind === "image" ? { door: held } : { film: held, "poster-film": held },
      },
    });
  },
);

it("says that a picture of the last draft did not load, and keeps the rest", async () => {
  const failure = { kind: "failed", failure: "missing" } as const;
  const images = new Map([
    ["door", failure],
    ["poster-film", failure],
  ]);
  await again(hub([[own, [asked]]], { drafts: [last], images }));
  expect(await screen.findAllByText(new RegExp(en["compose.refused.notLoaded"]))).not.toEqual([]);
  expect(screen.getByTestId("compose-text")).toHaveProp("value", "Half past two.");
  expect(screen.queryByTestId("compose-recording")).toBeNull();
  expect(screen.queryByTestId("compose-photo-1")).toBeNull();
});

it("leaves the form empty where the hub no longer gives the last draft out", async () => {
  await again(hub([[own, [asked]]]));
  expect(await screen.findByTestId("compose-text")).toHaveProp("value", "");
});

it("asks for the last draft again after a lost answer, and not once the person wrote something", async () => {
  const memory = hub([[own, [asked]]], { drafts: [last] });
  memory.queue("readDraft", { ok: false, problem: { kind: "unreachable" } });
  const { unmount } = await again(memory);
  await fireEvent.press(await screen.findByRole("button", { name: en["common.tryAgain"] }));
  await fireEvent.changeText(await screen.findByTestId("compose-text"), "Three.");
  await unmount();
  memory.queue("readDraft", { ok: false, problem: { kind: "unreachable" } });
  await again(memory);
  expect(await screen.findByTestId("compose-text")).toHaveProp("value", "Three.");
});

const line = /^The form starts with the last draft/;

it("keeps what the person writes in the form while the last draft is still read", async () => {
  const memory = hub([[own, [asked]]], { drafts: [last] });
  let answer = (_: { ok: true; value: DraftRead }) => {};
  memory.queue("readDraft", new Promise((resolve) => (answer = resolve)));
  await again(memory, NORTH);
  await waitFor(() => expect(memory.requests).toContain(`GET ${DRAFT} by ${OWN} for ${NORTH}`));
  // In another view of the same form.
  await act(async () => storesFor(memory.api).partDrafts.all()[0]?.setText("Three."));
  await act(async () => answer({ ok: true, value: last }));
  expect(await screen.findByTestId("compose-text")).toHaveProp("value", "Three.");
  expect(screen.queryByTestId("compose-recording")).toBeNull();
  expect(screen.queryByText(line)).toBeNull();
});

it("says for an organisation that another of its editors may have written the last draft", async () => {
  const memory = hub([[own, [asked]]], { drafts: [last] });
  const { unmount } = await again(memory);
  expect(await screen.findByTestId("compose-text")).toBeOnTheScreen();
  expect(screen.queryByText(line)).toBeNull();
  await unmount();
  await again(hub([[own, [asked]]], { drafts: [last] }), NORTH);
  expect(await screen.findByText(line)).toBeOnTheScreen();
});
