// The terms of an accepted request: what the screen says of the words, of
// what changed, of who signed and of which version holds.

import {
  type CollaborationTerms,
  type TermsPart,
  type TermsRead,
  type TermsVersion,
  unixSecondsFromMillis,
} from "@whitespace/crypto";
import { MESSAGES } from "@whitespace/i18n";
import { fireEvent, screen, waitFor, within } from "expo-router/testing-library";
import { Text } from "react-native";
import { RequestsScreen } from "../collaborations/RequestsScreen";
import { TermsScreen } from "../collaborations/TermsScreen";
import { inSentence } from "../testing/fixtures";
import { memoryApi, OWN, profileOf, refused } from "../testing/memoryApi";
import { renderScreens } from "../testing/screens";

const en = MESSAGES.en;
const MIRA = "b".repeat(32);
const REQUEST = "1".repeat(32);

const PART: TermsPart = {
  kind: "post",
  by: "second",
  lastDay: 20_834,
  shows: "The loft at night.",
  price: null,
};
const TERMS: CollaborationTerms = {
  termsIdText: "",
  requestText: REQUEST,
  number: 1,
  accounts: { first: MIRA, second: OWN },
  owner: "first",
  answerDays: 3,
  changeRounds: 2,
  publicDays: 30,
  sharesFigures: true,
  title: "Night Shift",
  agreed: "",
  parts: [PART],
  payment: null,
  monthly: null,
};

const NOBODY = { first: "missing", second: "missing" } as const;
const BOTH = { first: "verified", second: "verified" } as const;

/** Version `number`, by Mira unless `of` says otherwise, with `changes` in its words. */
function version(
  number: number,
  changes: Partial<CollaborationTerms> | null = {},
  of: Partial<TermsVersion> = {},
): TermsVersion {
  return {
    number,
    writtenBy: "first",
    writtenAt: Date.UTC(2027, 0, 10 + number) / 1000,
    note: "",
    bytes: new Uint8Array(),
    terms: changes && { ...TERMS, number, ...changes },
    signatures: NOBODY,
    signers: { first: null, second: null },
    cameBackAt: { first: null, second: null },
    ...of,
  };
}

function hub(versions: TermsVersion[], of: Partial<TermsRead> = {}) {
  return memoryApi({
    profiles: new Map([
      [OWN, profileOf(OWN, "quill", "Quill")],
      [MIRA, profileOf(MIRA, "mira", "Mira")],
    ]),
    collaborations: {
      received: [
        {
          id: REQUEST,
          account: MIRA,
          title: "Night Shift",
          brief: "",
          state: "accepted",
          sent_at: 1_800_000_000,
          expires_at: 1_802_592_000,
        },
      ],
      sent: [],
    },
    terms: new Map([
      [
        REQUEST,
        {
          side: "second",
          versions,
          holds: null,
          project: null,
          removed: false,
          organisations: { first: false, second: false },
          ...of,
        },
      ],
    ]),
  });
}

async function open(memory: ReturnType<typeof hub>) {
  await renderScreens(memory.api, {
    index: () => <TermsScreen api={memory.api} request={REQUEST} />,
    "project/[project]": () => <Text>the project</Text>,
  });
  await screen.findByRole("heading", { name: en["collaborations.terms.title"] });
  await waitFor(() => expect(screen.queryByText(en["collaborations.terms.loading"])).toBeNull());
}

const state = () => screen.getByTestId("terms-state");
const changes = () => screen.getByTestId("terms-changes");
const marks = () => screen.queryAllByTestId("terms-before");
const press = async (name: string) => fireEvent.press(await screen.findByRole("button", { name }));
const follow = async (name: string) => fireEvent.press(await screen.findByRole("link", { name }));

it("leads from an accepted request to its terms, and shows what a signature would cover", async () => {
  const memory = hub([version(1, { agreed: "Mira brings the lamps." }, { note: "A first try" })]);
  await renderScreens(memory.api, {
    index: () => <RequestsScreen api={memory.api} />,
    "request-terms/[request]": () => <TermsScreen api={memory.api} request={REQUEST} />,
  });
  await follow(`Read the terms: ${inSentence("Night Shift")}`);
  const lines = await screen.findByTestId("terms-lines");
  for (const said of [
    /Night Shift/,
    /Mira.*\(@.*mira.*\)/,
    /3 days to answer/,
    /changes up to 2 times/,
    /public for at least 30 days/,
    /shares its likes and views/,
    /Mira brings the lamps\./,
  ])
    expect(lines).toHaveTextContent(said);
  // Day 20834, whatever the zone of the reader.
  const end = "by the end of January 16, 2027";
  expect(screen.getByTestId("terms-part")).toHaveTextContent(
    new RegExp(`Post by you.*The loft at night.*${end}`),
  );
  expect(state()).toHaveTextContent(/Version 1, written by .*Mira.* on January 11, 2027/);
  expect(state()).toHaveTextContent(/Note, which nobody signs.*A first try/);
  expect(state()).toHaveTextContent(new RegExp(en["collaborations.terms.holdsNothing"]));
  expect(screen.queryByTestId("terms-changes")).toBeNull();
  expect(marks()).toHaveLength(0);
});

it("says who pays, the commission and what is left of a price before anybody signs", async () => {
  const terms = {
    parts: [
      { ...PART, price: 50_000 },
      { ...PART, by: "first" },
    ] as const,
    payment: { payer: "first", commissionRate: 500 } as const,
  };
  await open(hub([version(2, terms), version(1)]));
  const lines = screen.getByTestId("terms-lines");
  expect(lines).toHaveTextContent(
    /Every part that has a price is paid by .*Mira.* keeps 5% of it as its commission, any VAT included.* the project becomes public/,
  );
  expect(lines).toHaveTextContent(/Before: .*No part has a price\./);
  const [paid, free, ...others] = screen.getAllByTestId("terms-part");
  expect(paid).toHaveTextContent(
    /^Price: none, now €500\.00Post .*Price: €500\.00\. .* keeps €25\.00 .*Your side gets the rest: €475\.00 less the fee/,
  );
  expect(free).toHaveTextContent(/^New or changed/);
  expect(free).not.toHaveTextContent(/Price/);
  // The first is the part of before with a price, so nothing is gone.
  expect(others).toHaveLength(0);
  await press("Sign version 2");
  expect(screen.getByTestId("confirm-question")).toHaveTextContent(
    /private project.* It becomes public once the first part with a price goes live\./,
  );
  // The hub takes no prices now, and a version without them would drop these.
  expect(screen.queryByRole("button", { name: en["collaborations.write.new"] })).toBeNull();
});

it.each([
  ["who pays", "owner", "second", /check it first.*You can sign before that is done/],
  ["who pays, as an admin", "admin", "second", /One of its owners sets that up/],
  ["who is paid", "owner", "first", null],
  ["whom no price concerns", "owner", null, null],
] as const)(
  "says above the signature that an organisation has to be set up to pay: %s",
  async (_, role, payer, words) => {
    const north = "c".repeat(32);
    const accounts = { first: MIRA, second: north };
    const payment = payer && { payer, commissionRate: 500 };
    const organisations = { first: false, second: true };
    const { api, world, queue } = hub([version(1, { accounts, payment })], { organisations });
    world.organisations.set(north, {
      ...{ name: "Studio North", description: "", invitations: [] },
      members: [{ account: OWN, role }],
    });
    queue("readReceiving", {
      ok: true,
      value: { state: "not_begun", countries: [], supporters: null },
    });
    await renderScreens(api, {
      index: () => <TermsScreen api={api} request={REQUEST} organisation={north} />,
    });
    expect(await screen.findByRole("button", { name: "Sign version 1" })).toBeEnabled();
    if (words === null) expect(screen.queryByTestId("payer-set-up")).toBeNull();
    else expect(await screen.findByTestId("payer-set-up")).toHaveTextContent(words);
  },
);

it("says of a partnership what each month costs and brings, and how it ends, before anybody signs", async () => {
  const partnership = (number: number, lastStart: number | null) =>
    version(number, {
      ...{ owner: "first", answerDays: 0, changeRounds: 0 },
      parts: [{ ...PART, lastDay: 0, price: null }],
      payment: { payer: "first", commissionRate: 500 },
      monthly: { fee: 30_000, lastStart },
    });
  await open(hub([partnership(2, 20_900), partnership(1, null)]));
  const lines = screen.getByTestId("terms-lines");
  expect(lines).toHaveTextContent(
    /Mira.* pays €300\.00 for each month, in advance\..* keeps €15\.00 .*\(5%, any VAT included\).* rest: €285\.00 less the fee/,
  );
  expect(lines).toHaveTextContent(/last month begins by the end of March 23, 2027/);
  expect(lines).toHaveTextContent(/Before: .*No last month is agreed/);
  expect(lines).toHaveTextContent(
    /Both sides can end .* to the end of the paid month\..*Mira.* has 7 days to object.*confirmed/,
  );
  for (const none of [/draft/, /owns the project/]) expect(lines).not.toHaveTextContent(none);
  expect(screen.getByTestId("terms-part")).not.toHaveTextContent(/Goes live by/);
  await press("Sign version 2");
  expect(screen.getByTestId("confirm-question")).not.toHaveTextContent(/project/);
});

it("shows a part whose price changed or is gone once, with both prices", async () => {
  const terms = {
    parts: [
      { ...PART, price: 50_000 },
      { ...PART, price: 90_000 },
    ] as const,
    payment: { payer: "first", commissionRate: 500 } as const,
  };
  // One of two alike keeps its price, and the other has none any more.
  await open(hub([version(2, { parts: [PART, { ...PART, price: 90_000 }] }), version(1, terms)]));
  const [without, same, ...others] = screen.getAllByTestId("terms-part");
  expect(without).toHaveTextContent(/^Price: €500\.00, now nonePost by you/);
  expect(same).toHaveTextContent(/^Post by you/);
  expect(others).toHaveLength(0);
});

it("says of no newer version which one holds while nobody can check who signed that", async () => {
  const signatures = { first: "gone", second: "verified" } as const;
  const newer = version(2, { agreed: "Two lamps." });
  await open(hub([newer, version(1, {}, { signatures })], { holds: 1 }));
  expect(state()).toHaveTextContent(/Version 2/);
  expect(changes()).toHaveTextContent(/What changed since version 1 is marked\./);
  expect(state()).not.toHaveTextContent(/version 1 holds/i);
  expect(
    screen.getByRole("button", { name: "Show version 1, which holds by what Whitespace says" }),
  ).toBeOnTheScreen();
});

const UNPROVEN = { signatures: { first: "verified", second: "gone" } } as const;

it("does not say that older terms hold while newer ones run on the word of the hub", async () => {
  const proven = version(1, {}, { signatures: BOTH });
  await open(hub([version(2, { agreed: "Two lamps." }, UNPROVEN), proven], { holds: 1 }));
  expect(state()).toHaveTextContent(/Version 2/);
  expect(state()).not.toHaveTextContent(/holds/);
  expect(screen.queryByRole("button", { name: /Show version 1/ })).toBeNull();
});

it("shows the terms that run on the word of the hub, and begins a new version with their words", async () => {
  const runs = version(1, { title: "Old Name" }, UNPROVEN);
  await open(hub([version(2), runs]));
  await press("Show version 1, which holds by what Whitespace says");
  expect(screen.getByTestId("terms-lines")).toHaveTextContent(/^TitleOld Name/);
  await press(en["collaborations.write.new"]);
  expect(await screen.findByDisplayValue("Old Name")).toBeOnTheScreen();
  expect(screen.queryByTestId("terms-newer")).toBeNull();
});

it("marks what changed against the version that holds, not against the one before", async () => {
  const newest = version(4, {
    answerDays: 1,
    parts: [
      { ...PART, by: "first" },
      { ...PART, kind: "story" },
      { ...PART, lastDay: 20_835 },
    ],
  });
  const between = version(3, { answerDays: 1 });
  await open(hub([newest, between, version(2, {}, { signatures: BOTH })], { holds: 2 }));
  expect(changes()).toHaveTextContent("What changed since version 2, which holds, is marked.");
  expect(marks().map((mark) => mark.children.join(""))).toEqual([
    `Before: ${inSentence("Whoever gets a draft has 3 days to answer. No answer by then counts as a yes.")}`,
  ]);
  const [first, second, later, gone] = screen.getAllByTestId("terms-part");
  expect(first).toHaveTextContent(/New or changed.*Post by .*Mira/);
  expect(second).toHaveTextContent(/New or changed.*Story by you/);
  expect(later).toHaveTextContent(/New or changed.*Post by you/);
  expect(gone).toHaveTextContent(/^Post by you/);
  expect(screen.getByText(en["collaborations.terms.partsGone"])).toBeOnTheScreen();
  expect(state()).toHaveTextContent(/Until both of you sign this version, version 2 holds\./);
});

it("warns that the version before came from the same side too", async () => {
  const parts = [PART, { ...PART, shows: "The street." }];
  await open(hub([version(3), version(2, { parts })]));
  expect(changes()).toHaveTextContent(/What changed since version 2 is marked\./);
  expect(changes()).toHaveTextContent(/Version 2 was written by .*Mira.* too\./);
});

const BY_READER = { writtenBy: "second" } as const;
it.each([
  ["the reader wrote the one before", {}, BY_READER, {}],
  ["the reader wrote both", BY_READER, BY_READER, {}],
  ["the one before holds", {}, { signatures: BOTH }, { holds: 2 }],
])("does not warn when %s", async (_, newest, before, of) => {
  await open(hub([version(3, {}, newest), version(2, {}, before)], of));
  expect(changes()).toHaveTextContent(/^Nothing changed in the terms since version 2[^.]*\.$/);
});

it("compares the version that holds with nothing", async () => {
  await open(hub([version(2, {}, { signatures: BOTH }), version(1)], { holds: 2 }));
  expect(state()).toHaveTextContent(new RegExp(en["collaborations.terms.holds"]));
  expect(screen.queryByTestId("terms-changes")).toBeNull();
});

it("counts a part that stands there twice, and not the order of the parts", async () => {
  const other = { ...PART, shows: "The street." };
  await open(
    hub([version(2, { parts: [other, PART, { ...PART }] }), version(1, { parts: [PART, other] })]),
  );
  expect(changes()).toHaveTextContent(/What changed since version 1/);
  expect(screen.getAllByText(en["collaborations.terms.partNew"])).toHaveLength(1);
  expect(screen.getAllByTestId("terms-part")).toHaveLength(3);
});

it("shows the version that holds on request, and leads to the project", async () => {
  const holding = version(1, { title: "Old Name" }, { signatures: BOTH });
  await open(hub([version(2), holding], { holds: 1, project: "d".repeat(32) }));
  expect(changes()).toHaveTextContent("What changed since version 1, which holds, is marked.");
  await press("Show version 1, which holds");
  expect(state()).toHaveTextContent(new RegExp(en["collaborations.terms.holds"]));
  expect(screen.getByTestId("terms-lines")).toHaveTextContent(/^TitleOld Name/);
  expect(screen.queryByTestId("terms-changes")).toBeNull();
  await press(en["collaborations.terms.showNewest"]);
  expect(marks()).toHaveLength(1);
  await follow(en["collaborations.terms.project"]);
  expect(await screen.findByText("the project")).toBeOnTheScreen();
});

it("does not promise how long a post stays when no part is one", async () => {
  await open(hub([version(1, { parts: [{ ...PART, kind: "story" }] })]));
  expect(screen.getByTestId("terms-lines")).toHaveTextContent(/No part is a post\./);
});

it("does not call a signature true that this device could not confirm", async () => {
  await open(hub([version(1, {}, { signatures: { first: "failed", second: "verified" } })]));
  expect(state()).toHaveTextContent(/You signed this version\./);
  expect(state()).toHaveTextContent(/Mira.* but your device cannot confirm it\. Do not rely on it/);
  expect(state()).toHaveTextContent(new RegExp(en["collaborations.terms.holdsNothing"]));
});

it("says beside a signature that its account got a new key by email, and the terms hold", async () => {
  const cameBackAt = { first: unixSecondsFromMillis(Date.UTC(2027, 2, 3, 12)), second: null };
  await open(hub([version(1, {}, { signatures: BOTH, cameBackAt })], { holds: 1 }));
  expect(state()).toHaveTextContent(
    /Mira[^.]* signed this version\.[^.]*Mira[^.]* got a new key by email on March 3, 2027\./,
  );
  expect(screen.getAllByText(/got a new key by email/)).toHaveLength(1);
  expect(state()).toHaveTextContent(new RegExp(en["collaborations.terms.holds"]));
});

it("says of a deleted account what only the hub says, and not whether the terms hold", async () => {
  const memory = hub([version(1, {}, { signatures: { first: "gone", second: "verified" } })]);
  memory.world.profiles.delete(MIRA);
  await open(memory);
  expect(state()).toHaveTextContent(
    /“The other side” signed this version\. The account is deleted/,
  );
  expect(state()).not.toHaveTextContent(/hold/);
});

it("says that it cannot show a version, and marks nothing against it", async () => {
  const memory = hub([version(2, null), version(1)]);
  await open(memory);
  expect(screen.getByText(/This app cannot show version 2 of the terms/)).toBeOnTheScreen();
  expect(screen.queryByTestId("terms-lines")).toBeNull();
  expect(screen.queryByTestId("terms-changes")).toBeNull();
});

it("says that it cannot compare with a version it cannot show", async () => {
  await open(hub([version(2), version(1, null)]));
  expect(changes()).toHaveTextContent(/cannot say what changed.*Read the whole text/);
  expect(marks()).toHaveLength(0);
});

it("says that nobody has written terms yet", async () => {
  await open(hub([]));
  expect(screen.getByText(en["collaborations.terms.none"])).toBeOnTheScreen();
});

const report = () => screen.queryByRole("link", { name: /^Report the request/ });

it("keeps what both signed after a removal, with one sentence and nothing to write or sign", async () => {
  await open(hub([version(1, {}, { signatures: BOTH })], { holds: 1, removed: true }));
  expect(screen.getByText(en["collaborations.removed"])).toBeOnTheScreen();
  expect(screen.getByTestId("terms-lines")).toHaveTextContent(/Night Shift/);
  expect(state()).toHaveTextContent(new RegExp(en["collaborations.terms.holds"]));
  expect(screen.queryByRole("button", { name: en["collaborations.write.new"] })).toBeNull();
  expect(report()).toBeNull();
});

it("says only that a request was removed if both signed nothing", async () => {
  await open(hub([], { removed: true }));
  expect(screen.getByText(en["collaborations.removed"])).toBeOnTheScreen();
  expect(screen.queryByText(en["collaborations.terms.none"])).toBeNull();
  expect(screen.queryByRole("button", { name: en["collaborations.write.first"] })).toBeNull();
});

it.each([
  ["the other side sent the request", "second", "second", true],
  ["the other side wrote terms", "first", "second", true],
  ["the other side wrote nothing", "first", "first", false],
] as const)("offers a report if there is something to report: %s", async (_, side, by, offered) => {
  const accounts = { first: side === "first" ? OWN : MIRA, second: side === "first" ? MIRA : OWN };
  await open(hub([version(1, { accounts }, { writtenBy: by })], { side }));
  expect(report() !== null).toBe(offered);
});

it("offers to read again after no answer, but not for a request that is gone", async () => {
  const memory = hub([version(1)]);
  memory.queue("readTerms", refused({ kind: "unreachable" }));
  await open(memory);
  memory.world.terms.clear();
  await press(en["common.tryAgain"]);
  expect(await screen.findByText(en["collaborations.error.gone"])).toBeOnTheScreen();
  expect(screen.queryByRole("button", { name: en["common.tryAgain"] })).toBeNull();
});

const signature = `POST /collaborations/requests/${REQUEST}/signatures`;
const sign = async (number: number) => {
  await press(`Sign version ${number}`);
  const question = screen.getByTestId("confirm-question");
  return { question, confirm: () => pressIn("confirm", en["collaborations.sign.sign"]) };
};
const pressIn = async (testID: string, name: string) =>
  fireEvent.press(within(screen.getByTestId(testID)).getByRole("button", { name }));
const canSign = () => screen.queryByRole("button", { name: /^Sign version/ }) !== null;

it("signs after a question that says what the signature binds to", async () => {
  const memory = hub([version(1, {}, { signatures: { first: "verified", second: "missing" } })]);
  await open(memory);
  const { question, confirm } = await sign(1);
  expect(question).toHaveTextContent(/Mira.* signed it already.*hold as soon as you sign/);
  expect(question).toHaveTextContent(/private project.*Nobody can take a signature back/);
  expect(memory.count("POST")).toBe(0);
  await confirm();
  await waitFor(() => expect(state()).toHaveTextContent(/You signed this version/));
  expect(state()).toHaveTextContent(new RegExp(en["collaborations.terms.holds"]));
  expect(canSign()).toBe(false);
  expect(screen.getByRole("link", { name: en["collaborations.terms.project"] })).toBeOnTheScreen();
  expect(memory.count(`${signature} 1`)).toBe(1);
});

it("says that the terms wait for the other side, and of no second project", async () => {
  await open(hub([version(3), version(2, {}, { signatures: BOTH })], { holds: 2, project: "d" }));
  const { question } = await sign(3);
  expect(question).toHaveTextContent(/hold once .*Mira.* signs them too/);
  expect(question).not.toHaveTextContent(/project/);
  await press("Show version 2, which holds");
  expect(screen.queryByTestId("confirm")).toBeNull();
  expect(canSign()).toBe(false);
});

it("shows a newer version instead of signing it, and asks anew", async () => {
  const memory = hub([version(1)]);
  await open(memory);
  const { confirm } = await sign(1);
  memory.queue("signTerms", refused({ kind: "collaboration", code: "terms_changed" }));
  const newer = version(2, { title: "Day Shift" });
  memory.world.terms.set(REQUEST, {
    side: "second",
    versions: [newer, version(1)],
    holds: null,
    project: null,
    removed: false,
    organisations: { first: false, second: false },
  });
  await confirm();
  expect(await screen.findByText(en["collaborations.error.termsChanged"])).toBeOnTheScreen();
  expect(screen.getByTestId("terms-lines")).toHaveTextContent(/Day Shift/);
  expect(screen.queryByTestId("confirm")).toBeNull();
  expect(screen.queryByRole("button", { name: en["common.tryAgain"] })).toBeNull();
  expect(memory.count(`${signature} 2`)).toBe(0);
  expect(canSign()).toBe(true);
});

it("keeps the words on the page after a lost answer, and signs the same again", async () => {
  const memory = hub([version(1)]);
  await open(memory);
  const { confirm } = await sign(1);
  memory.queue("signTerms", refused({ kind: "unreachable" }));
  memory.queue("readTerms", refused({ kind: "unreachable" }));
  await confirm();
  await screen.findByRole("button", { name: en["common.tryAgain"] });
  expect(screen.queryByTestId("confirm")).toBeNull();
  expect(screen.getByTestId("terms-lines")).toHaveTextContent(/Night Shift/);
  await press(en["common.tryAgain"]);
  await waitFor(() => expect(state()).toHaveTextContent(/You signed this version/));
  expect(screen.queryByTestId("change-failed")).toBeNull();
  expect(memory.count(`${signature} 1`)).toBe(2);
});

it.each(["failed", "gone"] as const)("offers no signing when the other's is %s", async (first) => {
  await open(hub([version(1, {}, { signatures: { first, second: "missing" } })]));
  expect(screen.getByText(en["collaborations.sign.unconfirmed"])).toBeOnTheScreen();
  expect(canSign()).toBe(false);
});
