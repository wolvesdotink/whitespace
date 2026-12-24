// Who supports somebody, for everybody: the giver's choice and the way back,
// the recipient's switch, and the list on their page.

import { MESSAGES } from "@whitespace/i18n";
import { fireEvent, screen, waitFor } from "expo-router/testing-library";
import { type GivenPayment, moneyApi, type Receiving, storedPayment } from "../money/api";
import { ReceiveScreen } from "../money/ReceiveScreen";
import { SupportersScreen } from "../money/Supporters";
import { GivenScreen } from "../money/SupportLists";
import { SupportScreen } from "../money/SupportScreen";
import { clientAnswering, problem } from "../testing/fakeHub";
import { memoryApi, OWN, profileOf, refused } from "../testing/memoryApi";
import { renderScreens } from "../testing/screens";

const en = MESSAGES.en;
const MIRA = "b".repeat(32);
const TOM = "c".repeat(32);
const NOON = 1_800_014_400;
const answer = <T,>(value: T) => ({ ok: true, value }) as const;
const page = <T,>(...items: T[]) => answer({ items, nextCursor: null });

jest.mock("../legal/useLegalText", () => ({
  readLegalText: async () => ({
    kind: "ready",
    text: { applies_from: "2027-01-01", language: "en", blocks: [] },
  }),
}));

const memory = () =>
  memoryApi({
    profiles: new Map([
      [MIRA, profileOf(MIRA, "mira", "Mira")],
      [TOM, profileOf(TOM, "tom", "Tom")],
    ]),
  });
const button = (name: string | RegExp) => screen.findByRole("button", { name });
const press = async (name: string | RegExp) => fireEvent.press(await button(name));

it("offers to let everybody know only where the list is shown, and says so before the money goes", async () => {
  const terms = { minimum: 200, maximum: 25_000, commission: 825, monthly: false };
  for (const supporters of [false, true]) {
    const { api, queue, requests } = memory();
    queue("readTerms", answer({ ...terms, supporters }));
    await renderScreens(api, { index: () => <SupportScreen api={api} handle="mira" /> });
    expect(await button(en["money.give.recipient"])).toBeSelected();
    if (supporters) {
      await press(en["money.give.public"]);
      expect(
        screen.getByText(/^.?Mira.? learns that it was you.*Everybody can read it/),
      ).toBeOnTheScreen();
      await fireEvent.changeText(screen.getByTestId("amount"), "10");
      await fireEvent.press(screen.getByRole("checkbox", { name: en["money.adult"] }));
      await press(en["money.toProvider"]);
      await waitFor(() =>
        expect(requests).toContainEqual(expect.stringMatching(`${MIRA} 1000 public once`)),
      );
    } else {
      expect(screen.queryByRole("button", { name: en["money.give.public"] })).toBeNull();
    }
    await screen.unmount();
  }
});

it("takes the giver's name off everything they gave to one account, after a question", async () => {
  const { api, queue, requests } = memory();
  const gift: GivenPayment = {
    ...{ recipient: MIRA, visibility: "public", amount: 1000, commission: 100, platform: false },
    ...{ state: "paid", terms: "t", opened_at: NOON, expires_at: NOON, paid_at: NOON, id: "1" },
  };
  const others = [
    { ...gift, id: "2" },
    { ...gift, id: "3", recipient: TOM },
  ];
  queue(
    "readGiven",
    page<GivenPayment>(gift, ...others, { ...gift, id: "4", visibility: "unnamed" }),
  );
  queue("leaveSupporters", refused({ kind: "unreachable" }), answer(null));
  await renderScreens(api, { index: () => <GivenScreen api={api} /> });
  const off = /^Take my name off the list of .?Mira/;
  expect(await screen.findAllByRole("button", { name: off })).toHaveLength(2);
  const [first] = screen.getAllByRole("button", { name: off });
  if (first) await fireEvent.press(first);
  expect(requests.filter((sent) => sent.startsWith("DELETE"))).toEqual([]);
  await press(en["money.supporters.takeOff"]);
  await waitFor(() => expect(requests).toContain(`DELETE /payments/supporters/${MIRA}`));
  expect(screen.queryByText(/^Your name is off/)).toBeNull();
  await press(en["money.supporters.takeOff"]);
  expect(
    await screen.findByText(/^Your name is off the list of who supports .?Mira/),
  ).toBeOnTheScreen();
  expect(screen.queryAllByRole("button", { name: off })).toEqual([]);
  expect(await button(/^Take my name off the list of .?Tom/)).toBeOnTheScreen();
});

it("asks who receives whether everybody may see the list, on a hub that is open for one", async () => {
  const { api, queue, requests } = memory();
  const receiving = (supporters: boolean | null): Receiving => ({
    ...{ state: "enabled", countries: ["DE"], supporters },
  });
  queue(
    "readReceiving",
    answer(receiving(null)),
    ...[false, true].map((on) => answer(receiving(on))),
  );
  await renderScreens(api, { index: () => <ReceiveScreen api={api} /> });
  await screen.findByTestId("payouts");
  expect(screen.queryByTestId("show-supporters")).toBeNull();
  await screen.unmount();
  await renderScreens(api, { index: () => <ReceiveScreen api={api} /> });
  expect(await screen.findByText(en["money.supporters.question"])).toBeOnTheScreen();
  expect(await button(en["money.no"])).toBeSelected();
  await press(en["money.yes"]);
  await waitFor(async () => expect(await button(en["money.yes"])).toBeSelected());
  expect(requests).toContain(`PUT /payments/supporters/${OWN} true`);
});

it("leads from an account's page to the names, and to nothing where there are none", async () => {
  const { api, queue } = memory();
  const link = { name: en["money.supporters.title"] };
  await renderScreens(api, {}, "/u/mira");
  await screen.findByTestId("timeline-start");
  expect(screen.queryByRole("link", link)).toBeNull();
  await screen.unmount();
  queue("readSupporters", page({ id: TOM }), page({ id: TOM }));
  const list = () => <SupportersScreen api={api} account={MIRA} />;
  await renderScreens(api, { "supporters/[account]": list }, "/u/mira");
  await fireEvent.press(await screen.findByRole("link", link));
  expect(await screen.findByTestId("supporter")).toHaveTextContent(/^Tom/);
  expect(screen).toHavePathname(`/supporters/${MIRA}`);

  const hub = clientAnswering(problem(404, "nothing_shown"), problem(503, "payments_off"));
  const money = moneyApi(hub, storedPayment(undefined).of(OWN), { versionOf: () => "" });
  expect(await money.readSupporters(MIRA, null)).toEqual(page());
  expect(await money.readSupporters(MIRA, null)).toEqual(page());
});
