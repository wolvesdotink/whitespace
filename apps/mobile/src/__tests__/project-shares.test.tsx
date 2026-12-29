// The shares of a project's money: what every member reads, how one accepts
// their own, and how the owner sets them.

import { createApiClient } from "@whitespace/api-client";
import { MESSAGES } from "@whitespace/i18n";
import { fireEvent, screen, waitFor } from "expo-router/testing-library";
import { moneyApi, type ProjectSplit, storedPayment } from "../money/api";
import { SharesScreen } from "../money/SharesScreen";
import { ProjectScreen } from "../projects/ProjectScreen";
import { storesFor } from "../state/accountStores";
import { memoryApi, OWN, profileOf, refused } from "../testing/memoryApi";
import type { StoredProject } from "../testing/memoryPages";
import { renderScreens } from "../testing/screens";

const en = MESSAGES.en;
const ID = "1".repeat(32);
const MIRA = "b".repeat(32);
const HARBOUR = "c".repeat(32);
/** Quill was offered 1 of 4, Mira accepted 2 of 4, and the fund has 1 of 4. */
const SPLIT: ProjectSplit = {
  ...{ fund: 1, of: 4, hidden: false, held: false, purpose_missing: false },
  fund_record: { purpose: "", entries: [] },
  shares: [
    { member: OWN, share: 1, accepted: false },
    { member: MIRA, share: 2, accepted: true },
  ],
};
const ACCEPTED: ProjectSplit = {
  ...SPLIT,
  shares: SPLIT.shares.map((share) => ({ ...share, accepted: true })),
};

/** The 15th, or the 16th in the time zones furthest east. */
const NOON = Date.UTC(2027, 0, 15, 12) / 1000;
const answer = <T,>(value: T) => ({ ok: true, value }) as const;
const code = (code: "receive_first" | "split_changed" | "not_a_member") =>
  refused({ kind: "payment", code });
const button = (name: string) => screen.findByRole("button", { name });
const press = async (name: string) => fireEvent.press(await button(name));

function hub(role: StoredProject["members"][number]["role"], ...splits: ProjectSplit[]) {
  // Who else is in the project: the organisation, where a share is its.
  const isHarbours = splits.some(({ shares }) => shares.some(({ member }) => member === HARBOUR));
  const owner = isHarbours ? HARBOUR : MIRA;
  const memory = memoryApi({
    profiles: new Map([
      [OWN, profileOf(OWN, "quill", "Quill")],
      [MIRA, profileOf(MIRA, "mira", "Mira")],
    ]),
    // Without a proven website it has no public page.
    organisations: new Map([
      [
        HARBOUR,
        {
          ...{ name: "Harbour Museum", description: "", invitations: [] },
          members: [{ account: OWN, role: "owner" }],
        },
      ],
    ]),
    projects: new Map([
      [
        ID,
        {
          ...{ name: "Night Atlas", description: "", invitations: [] },
          members: [
            { account: OWN, role },
            { account: owner, role: role === "owner" ? "contributor" : "owner" },
          ],
        },
      ],
    ]),
  });
  memory.queue("readSplit", ...splits.map(answer));
  return memory;
}

async function open(memory: ReturnType<typeof hub>) {
  await renderScreens(memory.api, {
    index: () => <SharesScreen api={memory.api} project={ID} />,
  });
  await screen.findByTestId("divided");
}

it("shows a member who gets which part, and takes their yes to the share they read", async () => {
  const memory = hub("contributor", SPLIT, ACCEPTED);
  memory.queue("acceptShare", answer(ACCEPTED));
  await open(memory);
  const divided = screen.getByTestId("divided");
  expect(divided).toHaveTextContent(/Quill: 25%, not accepted yetMira: 50%The project's fund: 25%/);
  expect(screen.getByText(en["money.shares.isShown"])).toBeOnTheScreen();
  expect(screen.queryByText(en["money.shares.held"])).toBeNull();
  expect(screen.queryByTestId("shares-form")).toBeNull();
  const own = screen.getByTestId("own-share");
  expect(own).toHaveTextContent(/offers you 25%.* 60 days after the payment/);
  await press(en["money.shares.accept"]);
  await waitFor(() => expect(own).toHaveTextContent(/You accepted your share of 25%/));
  expect(memory.requests).toContain("POST split 1 of 4");
  expect(screen.queryByRole("button", { name: en["money.shares.accept"] })).toBeNull();
  expect(divided).toHaveTextContent(/Quill: 25%Mira/);
});

it("shows the share anew when the owner changed it, and leads to receiving money first", async () => {
  const changed = { ...SPLIT, of: 5, fund: 2 };
  const memory = hub("contributor", SPLIT, changed, changed);
  memory.queue("acceptShare", code("split_changed"), code("receive_first"));
  await open(memory);
  await press(en["money.shares.accept"]);
  expect(await screen.findByText(en["money.error.splitChanged"])).toBeOnTheScreen();
  expect(screen.getByTestId("own-share")).toHaveTextContent(/offers you 20%/);
  const receive = { name: en["money.receive.title"] };
  expect(screen.queryByRole("link", receive)).toBeNull();
  await press(en["money.shares.accept"]);
  expect(await screen.findByRole("link", receive)).toBeOnTheScreen();
  expect(memory.requests).toContain("POST split 1 of 5");
});

it("lets the owners of an organisation divide the money of its project in its name", async () => {
  const shares = [
    { member: OWN, share: 1, accepted: false },
    { member: HARBOUR, share: 2, accepted: false },
  ];
  const memory = hub("contributor", { ...SPLIT, shares }, { ...SPLIT, shares });
  const splitOf = jest.spyOn(memory.api.money, "splitOf");
  memory.queue("acceptShare", code("receive_first"));
  await renderScreens(memory.api, {
    index: () => <SharesScreen api={memory.api} project={ID} organisation={HARBOUR} />,
    "organisation-money/[organisation]": () => null,
  });
  // The account itself is a contributor and has a share of 25%.
  expect(await screen.findByTestId("own-share")).toHaveTextContent(/offers you 50%/);
  expect(splitOf).toHaveBeenCalledWith(HARBOUR);
  expect(memory.requests).toContain(`GET /projects/${ID}?organisation=${HARBOUR}`);
  expect(screen.getByText(/^This is about .*Harbour Museum/)).toBeOnTheScreen();
  expect(screen.getByTestId("divided")).toHaveTextContent(/Harbour Museum.*50%/);
  expect(screen.getByTestId("shares-form")).toBeOnTheScreen();
  expect(screen.getByTestId("fund-purpose")).toBeOnTheScreen();
  await press(en["money.shares.accept"]);
  await fireEvent.press(await screen.findByRole("link", { name: en["money.receive.title"] }));
  await waitFor(() => expect(screen).toHavePathname(`/organisation-money/${HARBOUR}`));
});

it("names who left without a yes, and a share too small to show", async () => {
  const shares = [
    { member: OWN, share: 10_000, accepted: false },
    { member: MIRA, share: 1, accepted: true },
    { share: 2499, accepted: false },
  ];
  await open(hub("owner", { ...SPLIT, fund: 12_500, of: 25_000, shares }));
  const divided = screen.getByTestId("divided");
  expect(divided).toHaveTextContent(/Mira: less than 1%Somebody who left the project: 10%The/);
  // The fund is the owner's too, so their part cannot go to it.
  const own = screen.getByTestId("own-share");
  expect(own).toHaveTextContent(new RegExp(en["money.shares.ownerWaits"]));
});

it("shows every member what the project raises, and lets its owner alone change it", async () => {
  const goal = { id: MIRA, amount: 50_000, words: "A press.", public: true, removed: false };
  const raising = {
    ...{ goal: { ...goal, raised: 21_234 }, goals_open: true, total: 30_000, total_public: true },
    shown: null,
  };
  const changes = [en["money.goal.change"], en["money.goal.end"]];
  for (const role of ["contributor", "owner"] as const) {
    const memory = hub(role, SPLIT);
    memory.queue("readRaising", answer(raising));
    await open(memory);
    expect(await screen.findByTestId("goal")).toHaveTextContent(
      /The project's goalA press\..*€212/,
    );
    // The project is private, so nobody else sees the goal.
    expect(screen.getByText(/Nobody outside the project sees this goal now/)).toBeOnTheScreen();
    expect(screen.getByText("People gave the project €300.00 in all.")).toBeOnTheScreen();
    for (const name of changes) {
      expect(screen.queryAllByRole("button", { name })).toHaveLength(role === "owner" ? 1 : 0);
    }
    expect(screen.queryAllByTestId("total")).toHaveLength(role === "owner" ? 1 : 0);
    await screen.unmount();
  }
});

it("says why nothing was accepted, also when the share is gone", async () => {
  const memory = hub("contributor", SPLIT, { ...SPLIT, fund: 4, shares: [] });
  memory.queue("acceptShare", code("split_changed"));
  await open(memory);
  await press(en["money.shares.accept"]);
  expect(await screen.findByText(en["money.error.splitChanged"])).toBeOnTheScreen();
  expect(screen.queryByTestId("own-share")).toBeNull();
});

it("lets the owner give each member and the fund a number, and hide them all", async () => {
  const memory = hub("owner", SPLIT, SPLIT, SPLIT);
  memory.queue("declareSplit", code("not_a_member"), answer(SPLIT));
  await open(memory);
  const mira = screen.getByTestId(`share-${MIRA}`);
  expect(mira).toHaveDisplayValue("2");
  const save = { name: en["money.shares.save"] };
  await fireEvent.changeText(mira, "10001");
  expect(screen.getByText(en["money.shares.wrong"])).toBeOnTheScreen();
  expect(screen.getByRole("button", save)).toBeDisabled();
  for (const id of [MIRA, OWN, "fund"]) {
    await fireEvent.changeText(screen.getByTestId(`share-${id}`), "");
  }
  expect(screen.getByRole("button", save)).toBeDisabled();
  await fireEvent.changeText(mira, "3");
  await fireEvent.changeText(screen.getByTestId("share-fund"), "1");
  expect(screen.getByText("75% of the money")).toBeOnTheScreen();
  await fireEvent.press(screen.getByRole("checkbox", { name: en["money.shares.hide"] }));
  await press(en["money.shares.save"]);
  expect(await screen.findByText(en["money.error.memberLeft"])).toBeOnTheScreen();
  await press(en["money.shares.save"]);
  await waitFor(() => expect(screen.queryByTestId("save-problem")).toBeNull());
  const wish = { fund: 1, shares: [{ member: MIRA, share: 3 }], hidden: true };
  const sent = memory.requests.filter((request) => request.startsWith("PUT split"));
  expect(sent).toEqual(Array(2).fill(`PUT split ${JSON.stringify(wish)}`));
});

it("says from which day a new device can accept a share and set them, instead of taking either", async () => {
  const memory = hub("owner", SPLIT);
  const recent = { id: "own", own: true, signedInAt: 0, newUntil: NOON };
  memory.world.devices.push({ ...recent, pausedUntil: null, endedAt: null });
  await storesFor(memory.api).devices.load();
  await open(memory);
  for (const part of ["own-share", "shares-wait"])
    expect(screen.getByTestId(part)).toHaveTextContent(/only from January 1[56], 2027/);
  expect(screen.queryByRole("button", { name: en["money.shares.accept"] })).toBeNull();
  expect(screen.queryByTestId("shares-form")).toBeNull();
});

it("says that staff hold the money back, and that supporters see no shares", async () => {
  await open(hub("contributor", { ...SPLIT, hidden: true, held: true }));
  expect(screen.getByText(en["money.shares.held"])).toBeOnTheScreen();
  expect(screen.getByText(en["money.shares.isHidden"])).toBeOnTheScreen();
});

it("tells a member on the project's page of a share that waits for their yes", async () => {
  const { api } = hub("contributor", { ...SPLIT, purpose_missing: true }, ACCEPTED);
  const index = () => <ProjectScreen api={api} id={ID} />;
  await renderScreens(api, { index });
  expect(await screen.findByText(en["money.shares.waitsForYou"])).toBeOnTheScreen();
  expect(screen.getByText(en["money.fund.missing"])).toBeOnTheScreen();
  expect(screen.getByRole("link", { name: en["money.shares.title"] })).toBeOnTheScreen();
  await screen.unmount();
  await renderScreens(api, { index });
  await screen.findByTestId("project-money");
  expect(screen.queryByText(en["money.fund.missing"])).toBeNull();
  expect(screen.queryByText(en["money.shares.waitsForYou"])).toBeNull();
});

it.each([
  ["for the account", undefined, ""],
  ["for an organisation", MIRA, `?organisation=${MIRA}`],
])(
  "asks the hub about the split %s, and says apart that who accepts has to receive money first",
  async (_, organisation, query) => {
    const sent: string[] = [];
    const client = createApiClient({
      baseUrl: "https://hub.test",
      fetch: async (url, init) => {
        const body = init?.body instanceof Uint8Array ? new TextDecoder().decode(init.body) : "";
        const { pathname, search } = new URL(`${url}`);
        sent.push(`${init?.method} ${pathname}${search} ${body}`.trim());
        if (sent.length < 3) return Response.json(SPLIT);
        if (sent.length < 6) return Response.json(SPLIT.fund_record);
        return new Response(JSON.stringify({ status: 409, code: "cannot_receive" }), {
          status: 409,
          headers: { "Content-Type": "application/problem+json" },
        });
      },
      signer: () => "AAAA",
    });
    const own = moneyApi(client, storedPayment(undefined).of(OWN), { versionOf: () => "" });
    const money = organisation === undefined ? own : own.splitOf(organisation);
    expect(await money.readSplit(ID)).toEqual(answer(SPLIT));
    const wish = { fund: 1, shares: [], hidden: false };
    await money.declareSplit(ID, wish);
    const spent = { spent_on: "2026-05-31", amount: 1, words: "Paint" };
    await money.sayPurpose(ID, "Paint", "");
    await money.addSpent(ID, MIRA, spent);
    await money.takeSpentBack(ID, MIRA);
    expect(await money.acceptShare(ID, { share: 1, of: 4 })).toEqual(code("receive_first"));
    const raising = money.raisingOf(ID);
    await raising.readRaising();
    const none = { goal: null, total_public: false };
    expect(await raising.raise(none)).toEqual(refused({ kind: "payment", code: "no_goal" }));
    expect(sent.splice(-2)).toEqual([
      `GET /payments/projects/${ID}/goal${query}`,
      `PUT /payments/projects/${ID}/goal${query} ${JSON.stringify(none)}`,
    ]);
    const path = `/payments/projects/${ID}/split`;
    const fund = `/projects/${ID}/fund`;
    expect(sent).toEqual([
      `GET ${path}${query}`,
      `PUT ${path}${query} ${JSON.stringify(wish)}`,
      `PUT ${fund}${query} ${JSON.stringify({ purpose: "Paint", replaces: "" })}`,
      `PUT ${fund}/entries/${MIRA}${query} ${JSON.stringify(spent)}`,
      `DELETE ${fund}/entries/${MIRA}${query}`,
      `POST ${path}/acceptance${query} ${JSON.stringify({ share: 1, of: 4 })}`,
    ]);
  },
);
