// Who supports somebody, for everybody: the giver's choice and the way back,
// the recipient's switch, and the list on their page.

import { MESSAGES } from "@whitespace/i18n";
import { fireEvent, screen, waitFor } from "expo-router/testing-library";
import {
  type GivenPayment,
  moneyApi,
  type ProjectSplit,
  type Receiving,
  storedPayment,
} from "../money/api";
import { ReceiveScreen } from "../money/ReceiveScreen";
import { SharesScreen } from "../money/SharesScreen";
import { SupportersScreen } from "../money/Supporters";
import { GivenScreen } from "../money/SupportLists";
import { SupportScreen } from "../money/SupportScreen";
import { PublicPageScreen } from "../organisations/PublicPageScreen";
import { ProjectPageScreen } from "../projects/ProjectPageScreen";
import { clientAnswering, problem } from "../testing/fakeHub";
import { memoryApi, OWN, profileOf, refused } from "../testing/memoryApi";
import { renderScreens } from "../testing/screens";

const en = MESSAGES.en;
const MIRA = "b".repeat(32);
const TOM = "c".repeat(32);
const STUDIO = "1".repeat(32);
const ATLAS = "2".repeat(32);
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
    organisations: new Map([
      [
        STUDIO,
        {
          ...{ name: "Studio North", description: "", invitations: [], verifiedAt: 1 },
          ...{ members: [{ account: OWN, role: "owner" }], website: "https://north.example" },
          legalNotice: { entity: "Mira North", address: "1 Quay Street", contact: "+49 421 555" },
        },
      ],
    ]),
    projects: new Map([
      [
        ATLAS,
        {
          ...{ name: "Night Atlas", description: "", isPublic: true, invitations: [] },
          members: [{ account: OWN, role: "owner" }],
        },
      ],
    ]),
  });
const gift: GivenPayment = {
  ...{ recipient: MIRA, visibility: "public", amount: 1000, commission: 100, platform: false },
  ...{ state: "paid", terms: "t", opened_at: NOON, expires_at: NOON, paid_at: NOON, id: "1" },
};
const button = (name: string | RegExp) => screen.findByRole("button", { name });
const press = async (name: string | RegExp) => fireEvent.press(await button(name));

it("offers to let everybody know only where the list is shown, and says so before the money goes", async () => {
  const terms = { minimum: 200, maximum: 25_000, commission: 825, monthly: false };
  for (const supporters of [false, true]) {
    const { api, queue, requests } = memory();
    queue("readTerms", answer({ ...terms, supporters }));
    await renderScreens(api, { index: () => <SupportScreen api={api} kind="person" of="mira" /> });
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

describe.each([
  { kind: "organisation", id: STUDIO, all: /owners of .?Studio North/, sent: STUDIO },
  { kind: "project", id: ATLAS, all: /[Mm]embers? of .?Night Atlas/, sent: `project ${ATLAS}` },
] as const)("the list of the $kind", ({ kind, id, all, sent }) => {
  const isProject = kind === "project";

  it("is offered to who gives, with who learns of it beside everybody", async () => {
    const { api, queue, requests } = memory();
    const terms = { minimum: 200, maximum: 25_000, commission: 825, monthly: false };
    const open = { ...terms, supporters: true };
    if (isProject) queue("readProjectTerms", answer({ ...open, split: null }));
    else queue("readTerms", answer(open));
    await renderScreens(api, { index: () => <SupportScreen api={api} kind={kind} of={id} /> });
    await press(en["money.give.public"]);
    const means = screen.getByText(/Everybody can read it/);
    expect(means).toHaveTextContent(all);
    await fireEvent.changeText(screen.getByTestId("amount"), "10");
    await fireEvent.press(screen.getByRole("checkbox", { name: en["money.adult"] }));
    await press(en["money.toProvider"]);
    await waitFor(() =>
      expect(requests).toContainEqual(expect.stringContaining(`${sent} 1000 public once`)),
    );
  });

  it("loses the giver's name, after saying who still learns of it", async () => {
    const { api, queue, requests } = memory();
    const { recipient: _, ...rest } = gift;
    const to = isProject ? { project: id } : { recipient: id };
    queue("readGiven", page<GivenPayment>({ ...rest, ...to }, { ...rest, ...to, id: "2" }));
    await renderScreens(api, { index: () => <GivenScreen api={api} /> });
    const off = { name: /^Take my name off the list of/ };
    const [first, ...others] = await screen.findAllByRole("button", off);
    expect(others).toHaveLength(1);
    if (first) await fireEvent.press(first);
    expect(screen.getByText(/^Take your name off/)).toHaveTextContent(all);
    await press(en["money.supporters.takeOff"]);
    await waitFor(() => expect(screen.queryAllByRole("button", off)).toEqual([]));
    expect(requests).toContain(`DELETE /payments/supporters/${id}`);
  });

  it("is shown or hidden by its owner, where the hub is open for one", async () => {
    const { api, queue, requests } = memory();
    const answers = [null, false, true].map((supporters) => {
      const split: ProjectSplit = {
        ...{ fund: 1, of: 1, hidden: false, held: false, shares: [] },
        ...{ fund_record: { purpose: "Paint", entries: [] }, purpose_missing: false },
        supporters_shown: supporters,
      };
      return answer(isProject ? split : { state: "enabled", countries: ["DE"], supporters });
    });
    queue(isProject ? "readSplit" : "readReceiving", ...answers);
    const index = () =>
      isProject ? (
        <SharesScreen api={api} project={id} />
      ) : (
        <ReceiveScreen api={api} organisation={id} />
      );
    await renderScreens(api, { index });
    await screen.findByTestId(isProject ? "shares-form" : "payouts");
    expect(screen.queryByTestId("show-supporters")).toBeNull();
    await screen.unmount();
    await renderScreens(api, { index });
    expect(await button(en["money.no"])).toBeSelected();
    await press(en["money.yes"]);
    await waitFor(async () => expect(await button(en["money.yes"])).toBeSelected());
    expect(requests).toContain(`PUT /payments/supporters/${id} true`);
  });

  it("is a way from the public page once there is a name", async () => {
    const { api, queue } = memory();
    queue("readSupporters", page({ id: TOM }));
    await renderScreens(api, {
      index: () =>
        isProject ? (
          <ProjectPageScreen api={api} id={id} />
        ) : (
          <PublicPageScreen api={api} id={id} />
        ),
      "supporters/[account]": () => null,
    });
    await fireEvent.press(await screen.findByRole("link", { name: en["money.supporters.title"] }));
    expect(screen).toHavePathname(`/supporters/${id}`);
  });
});

it("asks only the owner of a project whether everybody may see its list", async () => {
  const { api, queue } = memory();
  const split: ProjectSplit = {
    ...{ fund: 1, of: 1, hidden: false, held: false, shares: [], supporters_shown: false },
    ...{ fund_record: { purpose: "Paint", entries: [] }, purpose_missing: false },
  };
  queue("readSplit", answer(split));
  const read: typeof api.projects.read = async (id) => {
    const project = await api.projects.read(id);
    return project.ok ? answer({ ...project.value, role: "contributor" }) : project;
  };
  const member = { ...api, projects: { ...api.projects, read } };
  await renderScreens(member, { index: () => <SharesScreen api={member} project={ATLAS} /> });
  await screen.findByTestId("divided");
  expect(screen.queryByTestId("show-supporters")).toBeNull();
});
