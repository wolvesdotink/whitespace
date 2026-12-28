// Money to a project: what somebody reads who gives to it, and what its
// members read of what came in.

import { createApiClient } from "@whitespace/api-client";
import { MESSAGES } from "@whitespace/i18n";
import { fireEvent, screen, waitFor, within } from "expo-router/testing-library";
import {
  type GivenPayment,
  type MonthlySupport,
  moneyApi,
  type Raised,
  type ReceivedPayment,
  type Split,
  storedPayment,
} from "../money/api";
import { MonthlyScreen } from "../money/MonthlyScreen";
import { PaymentScreen } from "../money/PaymentPart";
import { GivenScreen, ReceivedScreen } from "../money/SupportLists";
import { SupportScreen } from "../money/SupportScreen";
import { ProjectPageScreen } from "../projects/ProjectPageScreen";
import { ProjectScreen } from "../projects/ProjectScreen";
import { memoryApi, OWN, profileOf, refused } from "../testing/memoryApi";
import { memoryStorage } from "../testing/memoryStorage";
import { renderScreens } from "../testing/screens";

jest.mock("../legal/useLegalText", () => ({
  readLegalText: async () => ({
    kind: "ready",
    text: { applies_from: "2027-01-01", language: "en", blocks: [] },
  }),
  useLegalText: () => ({ state: { kind: "none" }, retry: () => {} }),
}));

const en = MESSAGES.en;
const ID = "1".repeat(32);
const MIRA = "b".repeat(32);
const PAYMENT = "9".repeat(32);
const TERMS = { minimum: 200, maximum: 25_000, commission: 825, monthly: true, supporters: false };
/** Mira accepted 1 of 4, somebody the hub does not name 1 of 4, and the fund gets the rest. */
const SPLIT: Split = {
  of: 4,
  fund: 2,
  not_accepted: 1,
  shares: [{ member: MIRA, share: 1 }, { share: 1 }],
  fund_record: { purpose: "", entries: [] },
};

const GOAL = { id: "7".repeat(32), amount: 50_000, words: "A press.", percent: 40 };

const answer = <T,>(value: T) => ({ ok: true, value }) as const;
const press = async (name: string) => fireEvent.press(await screen.findByRole("button", { name }));

function hub(isPublic = true, storage = memoryStorage()) {
  return memoryApi(
    {
      profiles: new Map([
        [OWN, profileOf(OWN, "quill", "Quill")],
        [MIRA, profileOf(MIRA, "mira", "Mira")],
      ]),
      projects: new Map([
        [
          ID,
          {
            ...{ name: "Night Atlas", description: "", isPublic, invitations: [] },
            members: [{ account: OWN, role: "contributor" }],
          },
        ],
      ]),
    },
    { storage },
  );
}

const given = (state: GivenPayment["state"]): GivenPayment => ({
  ...{ id: PAYMENT, project: ID, visibility: "recipient", amount: 1000, commission: 100 },
  ...{ state, platform: false, terms: "t", opened_at: 1, expires_at: 4_000_000_000, paid_at: 1 },
});
const got = (more: Partial<ReceivedPayment>): ReceivedPayment => ({
  ...{ id: PAYMENT, project: ID, giver: MIRA, visibility: "recipient", state: "arriving" },
  ...{ amount: 1000, fee: 50, commission: 100, share: 212, due_at: 1, paid_at: 1 },
  ...more,
});

async function openForm(split: Split | null, goal: Raised["goal"] = null) {
  const memory = hub();
  memory.queue("readRaised", answer(goal && { goal, total_at_least: null }));
  memory.queue("readProjectTerms", answer({ ...TERMS, split }));
  const { api } = memory;
  await renderScreens(api, { index: () => <SupportScreen api={api} kind="project" of={ID} /> });
  await screen.findByTestId("amount");
  return memory;
}

it("says who gets which part, that every member learns who gave, and counts it for the goal", async () => {
  const { queue, requests } = await openForm(SPLIT, GOAL);
  expect(screen.getByTestId("towards")).toHaveTextContent(/Night Atlas.? wants to collect €500/);
  const divided = screen.getByTestId("divided");
  expect(divided).toHaveTextContent(/Mira: 25%A member who is not shown: 25%/);
  expect(divided).toHaveTextContent(/The project's fund: 50%/);
  expect(divided).toHaveTextContent(en["money.project.fundMeans"], { exact: false });
  const who = screen.getByTestId("visibility");
  expect(who).toHaveTextContent(/every member of .?Night Atlas.? learns .* join later/);
  await fireEvent.press(within(who).getByRole("button", { name: en["money.give.unnamed"] }));
  expect(who).toHaveTextContent(
    /Every member of .?Night Atlas.? sees the amount, the time and whether it counts/,
  );
  await fireEvent.press(screen.getByRole("checkbox", { name: en["money.adult"] }));
  await fireEvent.changeText(screen.getByTestId("amount"), "10");
  queue("pay", refused({ kind: "unreachable" }));
  await press(en["money.toProvider"]);
  await screen.findByTestId("money-problem");
  expect(requests.filter((sent) => sent.startsWith("POST"))).toEqual([
    expect.stringContaining(` project ${ID} 1000 unnamed once for ${GOAL.id} `),
  ]);
});

it("says that the fund gets all of it without shares, and when the owner hides them", async () => {
  const record = { purpose: "Paint and brushes.", entries: [] };
  await openForm({ of: 0, fund: 0, not_accepted: 0, shares: [], fund_record: record });
  expect(screen.getByTestId("divided")).toHaveTextContent(/The project's fund: 100%/);
  expect(screen.getByTestId("fund")).toHaveTextContent(/Paint and brushes\..*does not compare/);
  await screen.unmount();
  await openForm(null);
  expect(screen.getByText(en["money.project.hidden"])).toBeOnTheScreen();
  expect(screen.queryByTestId("fund")).toBeNull();
  expect(screen.queryByTestId("divided")).toBeNull();
});

it("refuses without a reason, and tells a project without a page apart", async () => {
  const { api } = hub();
  await renderScreens(api, { index: () => <SupportScreen api={api} kind="project" of={ID} /> });
  expect(await screen.findByText(en["money.error.cannotReceive"])).toBeOnTheScreen();
  await screen.unmount();
  const closed = hub(false).api;
  await renderScreens(closed, {
    index: () => <SupportScreen api={closed} kind="project" of={ID} />,
  });
  expect(await screen.findByText(en["projectPage.missing"])).toBeOnTheScreen();
});

it("shows the goal on the public page, and leads to the form where the hub says that this account can give to the project", async () => {
  const { api, queue } = hub();
  queue("readProjectTerms", answer({ ...TERMS, split: null }));
  queue("readRaised", answer({ goal: GOAL, total_at_least: null }));
  await renderScreens(api, {
    index: () => <ProjectPageScreen api={api} id={ID} />,
    "support-project/[project]": () => null,
  });
  expect(await screen.findByTestId("raised")).toHaveTextContent(/A press\..*About 40 percent of/);
  await fireEvent.press(await screen.findByRole("link", { name: en["money.support"] }));
  expect(screen).toHavePathname(`/support-project/${ID}`);
});

it("names the project in the list of what somebody gave, under way and each month, and goes on with it", async () => {
  const storage = memoryStorage();
  storedPayment(storage).of(OWN).write(PAYMENT);
  const { api, queue, requests } = hub(true, storage);
  queue("readGiven", answer({ items: [given("paid")], nextCursor: null }));
  queue("readPayment", answer(given("open")), answer(given("open")));
  const support = {
    ...{ id: PAYMENT, project: ID, visibility: "recipient", amount: 1000, state: "active" },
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
  await waitFor(() => expect(screen.getAllByText("Night Atlas")).toHaveLength(2));
  const stop = { name: /^Stop €10\.00 each month for .?Night Atlas/ };
  expect(screen.getByRole("button", stop)).toBeOnTheScreen();
  await fireEvent.press(screen.getByRole("button", { name: /^Receipt: €10\.00/ }));
  expect(screen.getByText(new RegExp(`A gift to .?Night Atlas \\(${ID}\\)`))).toBeOnTheScreen();
  expect(await screen.findByText(/^€10\.00 for .?Night Atlas/)).toBeOnTheScreen();
  await press(en["money.payment.goOn"]);
  await waitFor(() =>
    expect(requests).toContainEqual(expect.stringContaining(`${PAYMENT} project ${ID} 1000`)),
  );
});

it("tells a member their own part of a payment to a project, the owner the fund, and where a part goes that waits", async () => {
  const { api, queue } = hub();
  const items = [
    got({}),
    got({ id: "2".repeat(32), share: 0, fund: 425 }),
    got({ id: "3".repeat(32), state: "cannot_receive" }),
    got({ id: "4".repeat(32), state: "held" }),
    got({ id: "5".repeat(32), state: "cannot_receive", share: 0, fund: 425 }),
  ];
  queue("readReceived", answer({ items, nextCursor: null }));
  await renderScreens(api, { index: () => <ReceivedScreen api={api} /> });
  const [own, fund, waits, held, fundWaits] = await screen.findAllByTestId("payment");
  expect(own).toHaveTextContent(/For the project .?Night Atlas/);
  expect(own).toHaveTextContent(/Your part as a member of the project: €2\.12\./);
  expect(own).not.toHaveTextContent(/fund/);
  expect(fund).toHaveTextContent(/fund, which is paid to its owner: €4\.25\./);
  expect(waits).toHaveTextContent(/60 days after the payment, it goes to the project's fund\./);
  expect(held).toHaveTextContent(new RegExp(en["money.project.held"]));
  expect(fundWaits).toHaveTextContent(new RegExp(en["money.project.fundWaits"]));
});

it("calls a project not public only when the hub says so", async () => {
  const { api, queue } = hub(false);
  queue("readReceived", answer({ items: [got({})], nextCursor: null }));
  await renderScreens(api, { index: () => <ReceivedScreen api={api} /> });
  expect(await screen.findByText(en["money.list.project"])).toBeOnTheScreen();
  await screen.unmount();
  queue("readReceived", answer({ items: [got({})], nextCursor: null }));
  queue("projects.readPublicPage", refused({ kind: "unreachable" }));
  await renderScreens(api, { index: () => <ReceivedScreen api={api} /> });
  expect(await screen.findByText(en["money.list.unreadProject"])).toBeOnTheScreen();
});

it("leads every member to what came in, unless the hub takes no payments", async () => {
  const { api, queue } = hub();
  queue("readSplit", answer({ fund: 0, of: 0, shares: [], hidden: false, held: false }));
  queue("receivedBy", answer({ items: [got({})], nextCursor: null }));
  const project = () => <ProjectScreen api={api} id={ID} />;
  await renderScreens(api, {
    index: project,
    "project-support/[project]": () => <ReceivedScreen api={api} project={ID} />,
  });
  await fireEvent.press(await screen.findByRole("link", { name: en["money.project.received"] }));
  expect(await screen.findByText(en["money.project.receivedIntro"])).toBeOnTheScreen();
  expect(await screen.findByTestId("payment")).not.toHaveTextContent(/For the project /);
  await screen.unmount();
  await renderScreens(api, { index: project });
  await screen.findByText("Quill");
  expect(screen.queryByTestId("project-money")).toBeNull();
});

it("asks the hub about the project, and pays it by its id", async () => {
  const sent: string[] = [];
  const terms = {
    ...{ minimum: 200, maximum: 25_000, commission_basis_points: 825, monthly: true },
    ...{ supporters_shown: false, split: SPLIT },
  };
  const answers = [
    { ...terms, can_receive: true },
    { ...terms, can_receive: false },
    { payments: [] },
    { url: "https://pay.test/1" },
  ];
  const client = createApiClient({
    baseUrl: "https://hub.test",
    fetch: async (url, init) => {
      const body = init?.body instanceof Uint8Array ? new TextDecoder().decode(init.body) : "";
      sent.push(`${new URL(`${url}`).pathname} ${body}`.trim());
      return Response.json(answers.shift());
    },
    signer: () => "AAAA",
  });
  const money = moneyApi(client, storedPayment(undefined).of(OWN), { versionOf: () => "" });
  expect(await money.readProjectTerms(ID)).toEqual(answer({ ...TERMS, split: SPLIT }));
  expect(await money.readProjectTerms(ID)).toEqual(answer(null));
  await money.receivedBy(ID)(null);
  const gift = { id: PAYMENT, amount: 1000, visibility: "unnamed", monthly: false } as const;
  await money.pay({ ...gift, to: { project: ID }, terms: "t", goal: null });
  const about = `/payments/projects/${ID}`;
  expect(sent.slice(0, 3)).toEqual([`${about}/terms`, `${about}/terms`, `${about}/received`]);
  expect(sent[3]).toMatch(new RegExp(`^/payments/support .*"project":"${ID}"`));
  expect(sent[3]).not.toMatch(/"to"|recipient/);
});
