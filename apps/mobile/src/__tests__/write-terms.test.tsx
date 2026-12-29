// Writing a version of the terms: what the form begins with, what it asks
// for, what it sends, and what becomes of a draft when something else happens.

import type { CollaborationTerms, TermsPart, TermsRead, TermsVersion } from "@whitespace/crypto";
import { MESSAGES } from "@whitespace/i18n";
import { router } from "expo-router";
import { act, fireEvent, screen, waitFor, within } from "expo-router/testing-library";
import { Alert } from "react-native";
import type { TermsInput } from "../collaborations/api";
import { RequestsScreen } from "../collaborations/RequestsScreen";
import { TermsScreen } from "../collaborations/TermsScreen";
import { memoryApi, OWN, profileOf, refused } from "../testing/memoryApi";
import { renderScreens } from "../testing/screens";
import { systemBack } from "../testing/systemBack";

const en = MESSAGES.en;
const MIRA = "b".repeat(32);
const REQUEST = "1".repeat(32);
/** Today in the terms, January 10, 2027. */
const TODAY = 20_828;
const DAY = 86_400_000;

const TERMS: CollaborationTerms = {
  termsIdText: "",
  requestText: REQUEST,
  number: 1,
  accounts: { first: MIRA, second: OWN },
  owner: "second",
  answerDays: 3,
  changeRounds: 1,
  publicDays: 30,
  sharesFigures: false,
  title: "Night Shift",
  agreed: "Mira brings the lamps.",
  parts: [
    { kind: "post", by: "first", lastDay: TODAY + 6, shows: "The loft at night.", price: null },
  ],
  payment: null,
  monthly: null,
};

const version = (
  changes: Partial<CollaborationTerms> = {},
  of: Partial<TermsVersion> = {},
): TermsVersion => {
  const terms = { ...TERMS, ...changes };
  return {
    number: terms.number,
    writtenBy: "first",
    writtenAt: 1_800_000_000,
    note: "The note of before",
    bytes: new Uint8Array(),
    terms,
    signatures: { first: "missing", second: "missing" },
    signers: { first: null, second: null },
    cameBackAt: { first: null, second: null },
    ...of,
  };
};

/** With `commission` the hub is open for paid work. */
function hub(
  versions: TermsVersion[],
  of: Partial<TermsRead> = {},
  commission: number | null = null,
) {
  const memory = memoryApi({
    parts: new Map([
      [
        REQUEST,
        { paid_work_open: commission !== null, holds: of.holds ?? null, parts: [], commission },
      ],
    ]),
    profiles: new Map([
      [OWN, profileOf(OWN, "quill", "Quill")],
      [MIRA, profileOf(MIRA, "mira", "Mira")],
    ]),
    collaborations: {
      received: [
        {
          id: REQUEST,
          account: MIRA,
          title: "Slow Radio",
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
  const written: TermsInput[] = [];
  const { writeTerms } = memory.api.collaborations;
  memory.api.collaborations.writeTerms = (request, input) => {
    written.push(input);
    return writeTerms(request, input);
  };
  return { ...memory, written };
}

beforeEach(() => {
  jest.spyOn(Date, "now").mockReturnValue(TODAY * DAY + DAY / 2);
});
afterEach(() => jest.restoreAllMocks());

async function open(memory: ReturnType<typeof hub>, button = en["collaborations.write.new"]) {
  await renderScreens(memory.api, {
    index: () => null,
    account: () => <TermsScreen api={memory.api} request={REQUEST} />,
  });
  await act(() => router.push("/account"));
  await press(button);
}

const press = async (name: string) => fireEvent.press(await screen.findByRole("button", { name }));
const enter = async (testID: string, text: string) =>
  fireEvent.changeText(screen.getByTestId(testID), text);
const choose = async (fields: ReturnType<typeof within>, name: string | RegExp) =>
  fireEvent.press(fields.getByRole("button", { name }));
const sends = (number: number) => screen.queryByRole("button", { name: `Send version ${number}` });

it("begins with the words of the newest version, and sends them with what changed", async () => {
  const memory = hub([version()]);
  await open(memory);
  expect(screen.getByTestId("part-days")).toHaveDisplayValue("6");
  await enter("terms-answerDays", "5");
  await enter("terms-note", "Two more days");
  await press("Send version 2");
  expect(await screen.findByTestId("terms-changes")).toHaveTextContent(/since version 1/);
  expect(memory.written).toEqual([
    {
      number: 2,
      owner: "second",
      answer_days: 5,
      change_rounds: 1,
      public_days: 30,
      shares_figures: false,
      title: "Night Shift",
      agreed: "Mira brings the lamps.",
      parts: [{ kind: "post", by: "first", last_day: TODAY + 6, shows: "The loft at night." }],
      note: "Two more days",
    },
  ]);
  expect(screen.getByRole("button", { name: "Sign version 2" })).toBeOnTheScreen();
});

it("writes the first version from the request, once nothing is missing", async () => {
  const memory = hub([]);
  await renderScreens(memory.api, {
    index: () => <RequestsScreen api={memory.api} />,
    "request-terms/[request]": () => <TermsScreen api={memory.api} request={REQUEST} />,
  });
  await fireEvent.press(await screen.findByRole("link", { name: /^Read the terms/ }));
  await press(en["collaborations.write.first"]);
  expect(screen.getByTestId("terms-title")).toHaveDisplayValue("Slow Radio");
  expect(sends(1)).toBeDisabled();
  await enter("part-shows", "The first hour.");
  await enter("part-days", "0");
  // The day that is signed, a day in UTC, whatever the zone of the reader.
  expect(screen.getByTestId("part-fields")).toHaveTextContent(
    /by the end of January 10, 2027 \(UTC\)/,
  );
  await press(en["collaborations.write.addPart"]);
  const [, second] = screen.getAllByTestId("part-fields");
  if (second === undefined) throw new Error("no second part");
  const fields = within(second);
  await choose(fields, en["collaborations.write.story"]);
  await choose(fields, /Mira/);
  await fireEvent.changeText(fields.getByTestId("part-shows"), "How it was made.");
  await fireEvent.changeText(fields.getByTestId("part-days"), "3");
  await press("Send version 1");
  await waitFor(() => expect(memory.written).toHaveLength(1));
  expect(memory.written[0]).toMatchObject({
    number: 1,
    owner: "first",
    parts: [
      { kind: "post", by: "second", last_day: TODAY, shows: "The first hour." },
      { kind: "story", by: "first", last_day: TODAY + 3, shows: "How it was made." },
    ],
  });
});

it("removes a part, and asks for no public days when only stories are left", async () => {
  const story = { kind: "story", shows: "A story.", price: null } as const;
  const parts = [...TERMS.parts, { ...story, by: "first", lastDay: TODAY } as const];
  const memory = hub([version({ parts })]);
  await open(memory);
  await press("Remove part 1");
  expect(screen.queryByTestId("terms-publicDays")).toBeNull();
  expect(screen.queryByRole("button", { name: /^Remove part/ })).toBeNull();
  await press("Send version 2");
  await waitFor(() => expect(memory.written).toHaveLength(1));
  expect(memory.written[0]).toMatchObject({ public_days: 0, parts: [{ shows: "A story." }] });
});

it("keeps a part of what holds after its last day, and its owner", async () => {
  const done = {
    kind: "post",
    by: "first",
    lastDay: TODAY - 1,
    shows: "Done.",
    price: null,
  } as const;
  const both = { first: "verified", second: "verified" } as const;
  const holding = version({ parts: [done] }, { signatures: both });
  const memory = hub([holding], { holds: 1, project: "d".repeat(32) });
  await open(memory);
  expect(screen.queryByTestId("terms-owner")).toBeNull();
  expect(screen.getByText(en["collaborations.write.ownerStays"])).toBeOnTheScreen();
  expect(screen.getByTestId("part-days")).toHaveDisplayValue("");
  expect(sends(2)).toBeEnabled();
  await enter("part-shows", "Done, and more.");
  expect(screen.getByText(en["collaborations.write.late"])).toBeOnTheScreen();
  expect(sends(2)).toBeDisabled();
});

it("shows a version that came meanwhile above the words, and sends the next number", async () => {
  const memory = hub([version()]);
  await open(memory);
  await enter("terms-title", "My title");
  memory.queue("writeTerms", refused({ kind: "collaboration", code: "terms_changed" }));
  memory.world.terms.set(REQUEST, {
    side: "second",
    versions: [version({ number: 2, title: "Day Shift" }), version()],
    holds: null,
    project: null,
    removed: false,
    organisations: { first: false, second: false },
  });
  await press("Send version 2");
  const newer = await screen.findByTestId("terms-newer");
  expect(newer).toHaveTextContent(/Version 2 came while you were writing.*Day Shift.*Before: /);
  expect(screen.getByTestId("terms-title")).toHaveDisplayValue("My title");
  await press("Send version 3");
  await waitFor(() => expect(screen.queryByTestId("terms-form")).toBeNull());
  expect(memory.written.map(({ number, title }) => [number, title])).toEqual([
    [2, "My title"],
    [3, "My title"],
  ]);
});

it("closes the form once the request was removed, and says why", async () => {
  const memory = hub([version()]);
  await open(memory);
  await enter("terms-title", "My title");
  memory.queue("writeTerms", refused({ kind: "collaboration", code: "request_removed" }));
  memory.world.terms.set(REQUEST, {
    side: "second",
    versions: [],
    holds: null,
    project: null,
    removed: true,
    organisations: { first: false, second: false },
  });
  await press("Send version 2");
  expect(await screen.findByText(en["collaborations.error.removed"])).toBeOnTheScreen();
  expect(await screen.findByText(en["collaborations.removed"])).toBeOnTheScreen();
  expect(screen.queryByTestId("terms-form")).toBeNull();
});

it("sends the same again after a lost answer, and offers nothing else until something changes", async () => {
  const memory = hub([version()]);
  await open(memory);
  await enter("terms-title", "My title");
  memory.queue("writeTerms", refused({ kind: "unreachable" }));
  memory.queue("readTerms", refused({ kind: "unreachable" }));
  await press("Send version 2");
  await screen.findByRole("button", { name: en["common.tryAgain"] });
  expect(sends(2)).toBeDisabled();
  await enter("terms-title", "Another title");
  expect(screen.queryByRole("button", { name: en["common.tryAgain"] })).toBeNull();
  await enter("terms-title", "My title");
  await press("Send version 2");
  await waitFor(() => expect(screen.queryByTestId("terms-form")).toBeNull());
});

it("keeps the draft on the way back, asks before the page goes with it, and drops it on cancel", async () => {
  const back = systemBack();
  const alert = jest.spyOn(Alert, "alert").mockImplementation(() => {});
  await open(hub([version()]));
  await enter("terms-title", "My title");
  await back.swipe();
  expect(screen.queryByTestId("terms-form")).toBeNull();
  expect(alert).not.toHaveBeenCalled();
  await back.swipe();
  expect(alert).toHaveBeenCalledTimes(1);
  await press(en["collaborations.write.new"]);
  expect(screen.getByTestId("terms-title")).toHaveDisplayValue("My title");
  await press(en["common.cancel"]);
  await press(en["collaborations.write.new"]);
  expect(screen.getByTestId("terms-title")).toHaveDisplayValue("Night Shift");
});

it("offers no new version over one this app cannot show", async () => {
  const memory = hub([version({}, { terms: null, number: 2 }), version()]);
  await renderScreens(memory.api, {
    index: () => <TermsScreen api={memory.api} request={REQUEST} />,
  });
  await screen.findByText(/This app cannot show version 2/);
  expect(screen.queryByRole("button", { name: en["collaborations.write.new"] })).toBeNull();
});

/** Mira delivers, and the organisation for which the reader writes pays. */
const PAID = {
  parts: [{ ...TERMS.parts[0], price: 40_000 } as TermsPart],
  payment: { payer: "second", commissionRate: 500 } as const,
};
const PAYS = { organisations: { first: false, second: true } };

it.each([
  ["on a hub that takes none", PAYS, null],
  ["where nobody is an organisation", {}, 500],
] as const)("asks for no price %s", async (_, of, commission) => {
  await open(hub([version()], of, commission));
  expect(screen.queryByTestId("part-price")).toBeNull();
  expect(screen.queryByTestId("terms-commission")).toBeNull();
});

it("says what is kept of a price before it sends it", async () => {
  const memory = hub([version()], PAYS, 500);
  await open(memory);
  expect(screen.getByTestId("terms-commission")).toHaveTextContent(
    /^Your side pays.* keeps 5% of it as its commission, any VAT included\..* the project becomes public\..*7 days first\.$/,
  );
  await enter("part-price", "5");
  expect(screen.getByText(/Write an amount from €10\.00 to €2,000\.00/)).toBeOnTheScreen();
  expect(sends(2)).toBeDisabled();
  await enter("part-price", "400");
  expect(
    screen.getByText(/keeps €20\.00 of that.*Mira.*: €380\.00 less the fee/),
  ).toBeOnTheScreen();
  await press("Send version 2");
  await waitFor(() => expect(memory.written).toHaveLength(1));
  expect(memory.written[0]).toMatchObject({ payer: "second", parts: [{ price: 40_000 }] });
});

it("keeps the field of a price that the person takes out on a hub that closed meanwhile", async () => {
  const memory = hub([version(PAID)], PAYS, 500);
  await open(memory);
  memory.queue("writeTerms", refused({ kind: "collaboration", code: "paid_work_closed" }));
  const stand = memory.world.parts.get(REQUEST);
  if (stand === undefined) throw new Error("no parts");
  memory.world.parts.set(REQUEST, { ...stand, paid_work_open: false, commission: null });
  await press("Send version 2");
  await waitFor(() => expect(screen.queryByTestId("terms-commission")).toBeNull());
  await enter("part-price", "");
  expect(screen.getByTestId("part-price")).toBeOnTheScreen();
  await press("Send version 2");
  await waitFor(() => expect(memory.written).toHaveLength(2));
  expect(memory.written[1]?.parts[0]?.price).toBeUndefined();
});

it("sends no price for a part of the side that pays", async () => {
  const memory = hub([version(PAID)], PAYS, 500);
  await open(memory);
  expect(screen.getByTestId("part-price")).toHaveDisplayValue("400");
  await choose(within(screen.getByTestId("part-by")), en["collaborations.write.you"]);
  expect(screen.getByText(en["collaborations.write.noPrice"])).toBeOnTheScreen();
  await press("Send version 2");
  await waitFor(() => expect(memory.written).toHaveLength(1));
  expect(memory.written[0]?.payer).toBeUndefined();
  expect(memory.written[0]?.parts[0]?.price).toBeUndefined();
});

it("writes a partnership with a fee in place of prices, drafts and a project", async () => {
  const memory = hub([version()], PAYS, 500);
  await open(memory);
  await choose(within(screen.getByTestId("terms-kind")), en["collaborations.write.monthly"]);
  for (const gone of ["terms-owner", "terms-answerDays", "part-by", "part-days", "part-price"])
    expect(screen.queryByTestId(gone)).toBeNull();
  expect(sends(2)).toBeDisabled();
  await enter("terms-fee", "300");
  expect(
    screen.getByText(/keeps €15\.00 of that.*Mira.*: €285\.00 less the fee/),
  ).toBeOnTheScreen();
  await enter("terms-lastDays", "400");
  expect(sends(2)).toBeDisabled();
  await enter("terms-lastDays", "31");
  await press("Send version 2");
  await waitFor(() => expect(memory.written).toHaveLength(1));
  expect(memory.written[0]).toMatchObject({
    ...{ owner: "second", payer: "second", answer_days: 0, change_rounds: 0 },
    monthly: { fee: 30_000, last_start: TODAY + 31 },
    parts: [{ kind: "post", by: "first", last_day: 0, shows: "The loft at night." }],
  });
});

it.each([
  ["once parts are agreed", PAYS, 1, 500],
  ["where no person delivers", { organisations: { first: true, second: true } }, null, 500],
  ["on a hub that takes no paid work", PAYS, null, null],
] as const)("offers no partnership %s", async (_, of, holds, commission) => {
  await open(hub([version()], { ...of, holds }, commission));
  expect(screen.queryByTestId("terms-kind")).toBeNull();
});

it("lets the writer choose who pays between two organisations", async () => {
  const both = { organisations: { first: true, second: true } };
  const memory = hub([version()], both, 500);
  await open(memory);
  await choose(within(screen.getByTestId("part-by")), en["collaborations.write.you"]);
  await enter("part-price", "10,50");
  await choose(within(screen.getByTestId("terms-payer")), en["collaborations.write.you"]);
  expect(screen.queryByTestId("part-price")).toBeNull();
  await choose(within(screen.getByTestId("terms-payer")), en["collaborations.write.otherSide"]);
  await press("Send version 2");
  await waitFor(() => expect(memory.written).toHaveLength(1));
  expect(memory.written[0]).toMatchObject({ payer: "first", parts: [{ price: 1050 }] });
});

it("asks before it replaces prices that came while the person wrote", async () => {
  const memory = hub([version()], PAYS, 500);
  await open(memory);
  memory.queue("writeTerms", refused({ kind: "collaboration", code: "terms_changed" }));
  const read = memory.world.terms.get(REQUEST);
  if (read === undefined) throw new Error("no terms");
  const versions = [version({ ...PAID, number: 2 }), version()];
  memory.world.terms.set(REQUEST, { ...read, versions });
  await press("Send version 2");
  await screen.findByTestId("terms-newer");
  await press("Send version 3");
  expect(await screen.findByTestId("confirm-question")).toHaveTextContent(
    "Version 2 has a price that your version does not have: €400.00. Send yours without it?",
  );
  expect(memory.written).toHaveLength(1);
  // With the same price nothing is lost, so nothing asks.
  await enter("part-price", "400");
  expect(screen.queryByTestId("confirm-question")).toBeNull();
  await enter("part-price", "");
  await press("Send version 3");
  await press("Send version 3");
  await waitFor(() => expect(memory.written).toHaveLength(2));
  expect(memory.written[1]?.payer).toBeUndefined();
});

it("replaces no version that came meanwhile and that this app cannot show", async () => {
  const memory = hub([version()]);
  await open(memory);
  memory.queue("writeTerms", refused({ kind: "collaboration", code: "terms_changed" }));
  const read = memory.world.terms.get(REQUEST);
  if (read === undefined) throw new Error("no terms");
  const versions = [version({}, { terms: null, number: 2 }), version()];
  memory.world.terms.set(REQUEST, { ...read, versions });
  await press("Send version 2");
  await screen.findByTestId("terms-newer");
  expect(sends(3)).toBeDisabled();
});
