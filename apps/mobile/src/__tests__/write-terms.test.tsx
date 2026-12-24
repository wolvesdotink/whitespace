// Writing a version of the terms: what the form begins with, what it asks
// for, what it sends, and what becomes of a draft when something else happens.

import type { CollaborationTerms, TermsRead, TermsVersion } from "@whitespace/crypto";
import { MESSAGES } from "@whitespace/i18n";
import { fireEvent, screen, waitFor, within } from "expo-router/testing-library";
import type { TermsInput } from "../collaborations/api";
import { RequestsScreen } from "../collaborations/RequestsScreen";
import { TermsScreen } from "../collaborations/TermsScreen";
import { memoryApi, OWN, profileOf, refused } from "../testing/memoryApi";
import { renderScreens } from "../testing/screens";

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
    ...of,
  };
};

function hub(versions: TermsVersion[], of: Partial<TermsRead> = {}) {
  const memory = memoryApi({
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
    index: () => <TermsScreen api={memory.api} request={REQUEST} />,
  });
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

it("keeps the draft on the way back, and drops it on cancel", async () => {
  await open(hub([version()]));
  await enter("terms-title", "My title");
  await press(en["common.back"]);
  expect(screen.queryByTestId("terms-form")).toBeNull();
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
