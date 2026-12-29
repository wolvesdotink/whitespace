// The money of an organisation: what its owners set up and read, and what
// somebody reads who gives to it.

import { createApiClient } from "@whitespace/api-client";
import { MESSAGES } from "@whitespace/i18n";
import { fireEvent, screen, waitFor, within } from "expo-router/testing-library";
import { Linking } from "react-native";
import FromProviderRoute from "../app/from-provider/receiving";
import { type GivenPayment, type MonthlySupport, moneyApi, storedPayment } from "../money/api";
import { MonthlyScreen } from "../money/MonthlyScreen";
import { PaymentScreen } from "../money/PaymentPart";
import { ReceiveScreen } from "../money/ReceiveScreen";
import { GivenScreen, ReceivedScreen } from "../money/SupportLists";
import { SupportScreen } from "../money/SupportScreen";
import type { Role } from "../organisations/api";
import { OrganisationScreen } from "../organisations/OrganisationScreen";
import { PublicPageScreen } from "../organisations/PublicPageScreen";
import type { AccountApi } from "../session/controller";
import { memoryApi, OWN, profileOf, refused } from "../testing/memoryApi";
import { memoryStorage } from "../testing/memoryStorage";
import { renderScreens } from "../testing/screens";

const mockSignedIn = jest.fn();
jest.mock("../session/SessionProvider", () => ({ useAccountApi: () => mockSignedIn() }));
jest.mock("../legal/useLegalText", () => ({
  readLegalText: async () => ({
    kind: "ready",
    text: { applies_from: "2027-01-01", language: "en", blocks: [] },
  }),
  useLegalText: () => ({ state: { kind: "none" }, retry: () => {} }),
}));

const en = MESSAGES.en;
const ID = "1".repeat(32);
const PAYMENT = "9".repeat(32);
const PAGE = "https://provider.example/setup/1";
const TERMS = { minimum: 200, maximum: 25_000, commission: 825, monthly: true, supporters: false };
const NOTICE = { entity: "Mira North", address: "1 Quay Street", contact: "+49 421 555" };

const NOTHING_RAISED = {
  ...{ goal: null, goals_open: true, total: 0, total_public: null, shown: null },
};
const GOAL = { id: "7".repeat(32), amount: 50_000, words: "A press.", percent: 40 };

const answer = <T,>(value: T) => ({ ok: true, value }) as const;
const receiving = (state: string) => answer({ state, countries: ["FR", "DE"], supporters: null });
const press = async (name: string) => fireEvent.press(await screen.findByRole("button", { name }));

const opened = jest.spyOn(Linking, "openURL");
beforeEach(() => {
  opened.mockReset().mockResolvedValue(undefined);
});

/** A hub with an organisation that has a public page, or none, and in which the own account has `role`. */
function hub(role: Role = "owner", verifiedAt: number | null = 1, storage = memoryStorage()) {
  const memory = memoryApi(
    {
      profiles: new Map([[OWN, profileOf(OWN, "quill", "Quill")]]),
      organisations: new Map([
        [
          ID,
          {
            ...{ name: "Studio North", description: "", members: [{ account: OWN, role }] },
            ...{ invitations: [], legalNotice: NOTICE, website: "https://north.example" },
            ...(verifiedAt && { verifiedAt }),
          },
        ],
      ]),
    },
    { storage },
  );
  // Only what is asked about the organisation gets the queued answers.
  const receivingOf = jest.fn(() => memory.api.money);
  const own = async () => answer({ state: "closed", countries: [], supporters: null } as const);
  const money = { ...memory.api.money, readReceiving: own, receivingOf };
  const api: AccountApi = { ...memory.api, money };
  return { ...memory, api, receivingOf };
}

const given = (more: Partial<GivenPayment> = {}): GivenPayment => ({
  ...{ id: PAYMENT, recipient: ID, visibility: "recipient", amount: 1000, commission: 100 },
  ...{
    state: "paid",
    platform: false,
    terms: "t",
    opened_at: 1,
    expires_at: 4_000_000_000,
    paid_at: 1,
  },
  ...more,
});

it("sets up an organisation with its own statement, and leaves for the provider", async () => {
  const { api, queue, requests, receivingOf } = hub();
  queue("readReceiving", receiving("not_begun"), receiving("pending"));
  queue("startReceiving", answer(PAGE));
  await renderScreens(api, { index: () => <ReceiveScreen api={api} organisation={ID} /> });
  expect(await screen.findByText(en["money.organisation.not_begun"])).toBeOnTheScreen();
  expect(screen.getByText(/^This is about .?Studio North/)).toBeOnTheScreen();
  expect(screen.getByText(en["money.organisation.country"])).toBeOnTheScreen();
  await press(en["money.receive.chooseCountry"]);
  await press("Germany");
  await fireEvent.press(screen.getByRole("checkbox", { name: en["money.organisation.mayAct"] }));
  expect(screen.getByRole("button", { name: en["money.toProvider"] })).toBeDisabled();
  await fireEvent.press(screen.getByRole("checkbox", { name: en["money.organisation.notice"] }));
  await press(en["money.toProvider"]);
  expect(await screen.findByText(en["money.receive.pending"])).toBeOnTheScreen();
  expect(opened.mock.calls).toEqual([[PAGE]]);
  expect(requests).toContain("POST /payments/onboarding DE");
  expect(receivingOf).toHaveBeenCalledWith(ID);
});

it("saves the years of an organisation under its id, lets its owners set a goal, and tells somebody who is no owner why they see nothing", async () => {
  const { api, queue } = hub();
  queue(
    "readReceiving",
    receiving("enabled"),
    refused({ kind: "payment", code: "organisation_not_found" }),
  );
  const total = { received: 1000, fees: 50, commission: 100, given_back: 0, transferred: 850 };
  queue("readYears", answer([{ year: 2027, total, months: [{ month: 1, moved: total }] }]));
  queue("readRaising", answer(NOTHING_RAISED));
  const saveFile = jest.fn();
  const saving = { ...api, money: { ...api.money, saveFile } };
  await renderScreens(api, { index: () => <ReceiveScreen api={saving} organisation={ID} /> });
  expect(await screen.findByText(en["money.organisation.enabled"])).toBeOnTheScreen();
  await press(en["money.years.save"].replace("{year}", "2027"));
  const table = new TextDecoder().decode(saveFile.mock.calls[0]?.[0].bytes);
  expect(table).toContain(`"${ID}"`);
  expect(await screen.findByRole("button", { name: en["money.goal.set"] })).toBeOnTheScreen();
  expect(
    screen.getByText(/only the owners of the organisation see the exact amounts/),
  ).toBeTruthy();
  await screen.unmount();
  await renderScreens(api, { index: () => <ReceiveScreen api={api} organisation={ID} /> });
  expect(await screen.findByText(en["money.error.notAnOwner"])).toBeOnTheScreen();
});

it.each([
  [
    1,
    false,
    /has checked the organisation\. It can pay for agreed work\. At the moment, people cannot/,
  ],
  [null, true, /can pay for agreed work once its page is public again/],
] as const)(
  "promises no support to an organisation that is set up to pay alone: verified %s",
  async (verifiedAt, supporters, words) => {
    const { api, queue } = hub("owner", verifiedAt);
    const only = { ...receiving("enabled").value, supporters, onlyPays: true };
    queue("readReceiving", answer(only));
    const total_public = supporters || null;
    queue("readRaising", answer({ ...NOTHING_RAISED, goal: { ...GOAL, raised: 0 }, total_public }));
    await renderScreens(api, { index: () => <ReceiveScreen api={api} organisation={ID} /> });
    expect(await screen.findByTestId("receiving")).toHaveTextContent(words);
    expect(await screen.findByRole("button", { name: en["money.goal.end"] })).toBeOnTheScreen();
    expect(screen.queryByRole("button", { name: en["money.goal.set"] })).toBeNull();
    // Only who said yes before still finds the questions, to take it back.
    expect(screen.queryByText(en["money.goal.sumTitle"]) !== null).toBe(supporters);
    expect(screen.queryByText(en["money.supporters.own"]) !== null).toBe(supporters);
  },
);

it("says that nobody sees the way to support while the page is not public", async () => {
  const { api, queue } = hub("owner", null);
  queue("readReceiving", receiving("enabled"));
  queue("readRaising", answer(NOTHING_RAISED));
  await renderScreens(api, { index: () => <ReceiveScreen api={api} organisation={ID} /> });
  expect(await screen.findByText(en["money.organisation.enabledHidden"])).toBeOnTheScreen();
  expect(await screen.findByText(en["money.goal.sumTitle"])).toBeOnTheScreen();
  expect(screen.queryByRole("button", { name: en["money.goal.set"] })).toBeNull();
});

it("asks the hub about the organisation, says that its owner may act, and tells its refusal apart", async () => {
  const sent: string[] = [];
  const answers: object[] = [
    { state: null, countries: [], takes_support: false },
    { url: PAGE },
    { url: PAGE },
    { next: null, enough: 2500, bank: null, payouts: [] },
    { payments: [] },
    { years: [] },
    NOTHING_RAISED,
    NOTHING_RAISED,
  ];
  const client = createApiClient({
    baseUrl: "https://hub.test",
    fetch: async (url, init) => {
      const { pathname, search } = new URL(`${url}`);
      const body = init?.body instanceof Uint8Array ? new TextDecoder().decode(init.body) : "";
      sent.push(`${pathname}${search} ${body}`.trim());
      const next = answers.shift();
      return next === undefined
        ? new Response(JSON.stringify({ status: 409, code: "cannot_receive" }), {
            status: 409,
            headers: { "Content-Type": "application/problem+json" },
          })
        : new Response(JSON.stringify(next), { headers: { "Content-Type": "application/json" } });
    },
    signer: () => "AAAA",
  });
  const device = { versionOf: () => "" };
  const all = moneyApi(client, storedPayment(undefined).of(OWN), device);
  const money = all.receivingOf(ID);
  expect(await money.readReceiving()).toMatchObject({ value: { onlyPays: true } });
  await money.startReceiving("DE");
  await money.continueReceiving();
  await money.readPayouts();
  await money.readReceived("next");
  await money.readYears();
  await money.readRaising();
  await money.raise({ goal: null, total_public: false });
  expect(sent.map((request) => request.split(" ")[0])).toEqual([
    `/payments/onboarding?organisation=${ID}`,
    `/payments/onboarding?organisation=${ID}`,
    `/payments/onboarding/link?organisation=${ID}`,
    `/payments/payouts?organisation=${ID}`,
    `/payments/received?organisation=${ID}&cursor=next`,
    `/payments/received/years?organisation=${ID}`,
    `/payments/goal?organisation=${ID}`,
    `/payments/goal?organisation=${ID}`,
  ]);
  expect(sent[1]).toContain('"may_act":true');
  expect(await money.startReceiving("DE")).toEqual(
    refused({ kind: "payment", code: "page_not_public" }),
  );
  await all.startReceiving("DE");
  expect(sent.at(-1)).toMatch(/^\/payments\/onboarding \{(?!.*may_act)/);
});

it("comes back from the provider to the organisation the tab left for, and else to the account", async () => {
  Object.defineProperty(globalThis, "sessionStorage", {
    configurable: true,
    value: memoryStorage(),
  });
  const { api, queue } = hub();
  const continueReceiving = async () => answer(PAGE);
  const readReceiving = async () => receiving("pending") as never;
  const own = { ...api, money: { ...api.money, readReceiving, continueReceiving } };
  mockSignedIn.mockReturnValue(own);
  queue("readReceiving", ...Array.from({ length: 4 }, () => receiving("pending")));
  queue("continueReceiving", answer(PAGE));
  const quill = answer({ ...profileOf(OWN, "quill", "Quill"), removed_fields: [] });
  queue("readProfile", quill, quill, quill);
  for (const organisation of [ID, undefined]) {
    await renderScreens(own, {
      index: () => <ReceiveScreen api={own} organisation={organisation} />,
    });
    await press(en["money.toProvider"]);
    await waitFor(() => expect(opened).toHaveBeenCalled());
    opened.mockClear();
    await screen.unmount();
    await renderScreens(own, { index: () => <FromProviderRoute /> });
    const about = organisation === undefined ? "@quill" : /^This is about .?Studio North/;
    expect(await screen.findByText(about)).toBeOnTheScreen();
    await screen.unmount();
  }
  Reflect.deleteProperty(globalThis, "sessionStorage");
});

it.each([
  ["owner", 1, "not_begun", [en["money.receive.title"]]],
  ["owner", null, "disabled", [en["money.receive.title"], en["money.organisation.received"]]],
  ["owner", null, "not_begun", []],
  ["owner", 1, "closed", []],
  ["admin", 1, "enabled", []],
] as const)(
  "leads an %s of a page verified at %s to its money while that is %s: %j",
  async (role, verifiedAt, state, links) => {
    const { api, queue } = hub(role, verifiedAt);
    queue("readReceiving", receiving(state));
    await renderScreens(api, { index: () => <OrganisationScreen api={api} id={ID} /> });
    await screen.findByText("Quill");
    if (links.length > 0) await screen.findByTestId("organisation-money");
    const panel = screen.queryByTestId("organisation-money");
    const found = panel === null ? [] : within(panel).getAllByRole("link");
    expect(found).toHaveLength(links.length);
    links.forEach((name, at) => {
      expect(found[at]).toHaveAccessibleName(name);
    });
  },
);

it("gives every month to an organisation from its page, towards the goal that stands there, and says that all its owners learn who gave", async () => {
  const { api, queue, requests } = hub();
  queue("readTerms", answer(TERMS), answer(TERMS));
  const raised = answer({ goal: GOAL, total_at_least: null });
  queue("readRaised", raised, raised);
  queue("pay", refused({ kind: "unreachable" }));
  await renderScreens(api, {
    index: () => <PublicPageScreen api={api} id={ID} />,
    "support-organisation/[organisation]": () => (
      <SupportScreen api={api} kind="organisation" of={ID} />
    ),
  });
  expect(await screen.findByTestId("raised")).toHaveTextContent(/A press\..*About 40 percent of/);
  await fireEvent.press(await screen.findByRole("link", { name: en["money.support"] }));
  await fireEvent.press(await screen.findByRole("checkbox", { name: en["money.adult"] }));
  expect(screen.getByTestId("towards")).toHaveTextContent(/Studio North.? wants to collect €500/);
  await press(en["money.give.monthly"]);
  const who = screen.getByTestId("visibility");
  expect(who).toHaveTextContent(/only the owners of .?Studio North.? learn that it was you, also/);
  await fireEvent.press(within(who).getByRole("button", { name: en["money.give.unnamed"] }));
  expect(who).toHaveTextContent(
    /The owners of .?Studio North.? see the amount, the time and whether it counts/,
  );
  await fireEvent.changeText(screen.getByTestId("amount"), "10");
  await press(en["money.toProvider"]);
  await screen.findByTestId("money-problem");
  expect(requests.filter((sent) => sent.startsWith("POST"))).toEqual([
    expect.stringMatching(new RegExp(` ${ID} 1000 unnamed monthly for ${GOAL.id} `)),
  ]);
});

it("says that no public page is there to give to", async () => {
  const { api } = hub("owner", null);
  await renderScreens(api, {
    index: () => <SupportScreen api={api} kind="organisation" of={ID} />,
  });
  expect(await screen.findByText(en["organisationPage.missing"])).toBeOnTheScreen();
});

it("names the organisation in the list of what somebody gave, on its receipt, under way and each month", async () => {
  const storage = memoryStorage();
  storedPayment(storage).of(OWN).write(PAYMENT);
  const { api, queue } = hub("member", 1, storage);
  queue("readGiven", answer({ items: [given()], nextCursor: null }));
  queue("readPayment", answer(given({ state: "open" })));
  const support = {
    ...{ id: PAYMENT, recipient: ID, visibility: "recipient", amount: 1000, state: "active" },
    ...{ commission_basis_points: 825, terms: "t", opened_at: 1, next_charge_at: 4_000_000_000 },
    ...{ terms_changed_at: null, last_payment: PAYMENT, last_paid_at: 1, platform: false },
  } satisfies MonthlySupport;
  queue("readMonthly", answer({ items: [support], nextCursor: null }));
  await renderScreens(api, {
    index: () => (
      <>
        <GivenScreen api={api} />
        <PaymentScreen api={api} />
        <MonthlyScreen api={api} />
      </>
    ),
  });
  const page = { name: /Studio North.*Organisation/ };
  await waitFor(() => expect(screen.getAllByRole("link", page)).toHaveLength(2));
  const stop = { name: /^Stop €10\.00 each month for .?Studio North/ };
  expect(screen.getByRole("button", stop)).toBeOnTheScreen();
  await fireEvent.press(screen.getByRole("button", { name: /^Receipt: / }));
  expect(screen.getByText(new RegExp(`A gift to .?Studio North \\(${ID}\\)`))).toBeOnTheScreen();
  expect(await screen.findByText(/^€10\.00 for .?Studio North/)).toBeOnTheScreen();
});

it("lists what the organisation got as its own, for its owners", async () => {
  const { api, queue, receivingOf } = hub();
  queue("readReceived", answer({ items: [], nextCursor: null }));
  await renderScreens(api, { index: () => <ReceivedScreen api={api} organisation={ID} /> });
  expect(await screen.findByText(en["money.organisation.receivedIntro"])).toBeOnTheScreen();
  expect(receivingOf).toHaveBeenCalledWith(ID);
});
