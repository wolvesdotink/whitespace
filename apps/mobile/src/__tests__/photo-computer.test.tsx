import { createApiClient } from "@whitespace/api-client";
import { MESSAGES } from "@whitespace/i18n";
import { fireEvent, screen, within } from "expo-router/testing-library";
import vectors from "../../../../crates/ws-protocol/tests/vectors/connection-v1.json";
import OrganisationComputerRoute from "../app/organisation-computer/[organisation]";
import PhotoComputerRoute from "../app/photo-computer";
import { readConnectCode } from "../node/connectCode";
import { PhotoComputerPanel, PhotoComputerScreen } from "../node/PhotoComputer";
import type { Role } from "../organisations/api";
import type { OwnNode } from "../session/controller";
import { problemOf } from "../session/problems";
import { deferred, memoryApi, OWN, OWN_NODE, refused } from "../testing/memoryApi";
import { renderScreens } from "../testing/screens";

let mockOpen = true;
jest.mock("../node/open", () => ({
  get OWN_COMPUTER_OPEN() {
    return mockOpen;
  },
}));

const en = MESSAGES.en;
const { text: CODE, expected } = vectors.connect_code;
const HUB = vectors.hub_root_key_ids["hub-root"];
const NODE: OwnNode = {
  ...OWN_NODE,
  provider_id: expected.provider_id,
  base_url: expected.base_url,
  answering: true,
};
const button = (id: keyof typeof en) => screen.findByRole("button", { name: en[id] });
const paste = async (text: string) =>
  fireEvent.changeText(await screen.findByTestId("connect-code"), text);

/** Shows the screen to the account and at the hub that the vector's code names. */
async function open(node: OwnNode | null = null, account = expected.account, keyId = HUB) {
  const memory = memoryApi();
  memory.queue("readNode", { ok: true, value: node });
  const api = {
    ...memory.api,
    account,
    hub: { address: "https://hub.example", keyId },
  };
  await renderScreens(api, { index: () => <PhotoComputerScreen api={api} /> });
  return memory;
}

it("finds the code in all that the terminal showed, and nothing in what holds no whole code", () => {
  const shown = [
    `$ ws-node --connect ${HUB} ${expected.account} ${expected.base_url}`,
    CODE.replace(/(.{76})/g, "$1\n"),
    `ws-node: this node now serves the account ${expected.account}. Paste the connect code in the app.`,
  ];
  expect(readConnectCode(shown.join("\n"))).toEqual({
    text: CODE,
    provider: expected.provider_id,
    hub: HUB,
    account: expected.account,
    address: expected.base_url,
  });
  // The fifth to eighth character hold a letter, the version and the structure type.
  const other = `${CODE.slice(0, 4)}cAEB${CODE.slice(8)}`;
  for (const text of ["", "hello", CODE.slice(0, -8), other, CODE.slice(0, 80)]) {
    expect(readConnectCode(text)).toBeNull();
  }
});

it("shows what a code names before anything is sent, then connects once", async () => {
  const memory = await open();
  await paste(CODE);
  expect(await screen.findByText(/node\.example\.com/)).toBeOnTheScreen();
  expect(screen.getByText("Its key starts with 8445 f92f 605a b059.")).toBeOnTheScreen();
  expect(memory.requests).toEqual(["GET /media/nodes"]);

  const answer = deferred<{ ok: true; value: OwnNode }>();
  memory.queue("connectNode", answer.promise);
  await fireEvent.press(await button("computer.connect"));
  await fireEvent.press(await button("computer.connect"));
  expect(screen.getByText(en["computer.connecting"])).toBeOnTheScreen();
  answer.resolve({ ok: true, value: NODE });
  expect(await screen.findByText(/^It answered the last check/)).toBeOnTheScreen();
  expect(screen.queryByTestId("connect-code")).toBeNull();
  expect(memory.requests).toEqual(["GET /media/nodes", "POST /media/nodes"]);
});

it.each([
  ["account", "ab".repeat(16), HUB, "computer.error.account"],
  ["hub", expected.account, "ab".repeat(32), "computer.error.hub"],
] as const)(
  "offers no way to send a code for another %s, and says why",
  async (_, account, keyId, id) => {
    await open(null, account, keyId);
    await paste(CODE);
    expect(await screen.findByText(en[id])).toBeOnTheScreen();
    expect(screen.queryByRole("button", { name: en["computer.connect"] })).toBeNull();
  },
);

it("asks the hub after a lost answer, and shows a refusal only if the computer is not connected", async () => {
  const memory = await open();
  await paste(CODE);
  memory.queue("connectNode", refused({ kind: "unreachable" }));
  await fireEvent.press(await button("computer.connect"));
  expect(await screen.findByTestId("photo-computer-problem")).toBeOnTheScreen();

  memory.queue("connectNode", refused({ kind: "unreachable" }));
  memory.queue("readNode", { ok: true, value: NODE });
  await fireEvent.press(await button("computer.connect"));
  expect(await screen.findByTestId("photo-computer-state")).toBeOnTheScreen();
  expect(screen.queryByTestId("photo-computer-problem")).toBeNull();

  // The hub knew it before, and no answer since says that it checked the new code.
  await fireEvent.press(await button("computer.renew"));
  await paste(CODE);
  memory.queue("connectNode", refused({ kind: "unreachable" }));
  memory.queue("readNode", { ok: true, value: NODE });
  await fireEvent.press(await button("computer.connect"));
  expect(await screen.findByTestId("photo-computer-problem")).toBeOnTheScreen();
});

it("shows the computer that another tab connected, beside the refusal of this one", async () => {
  const memory = await open();
  await paste(CODE);
  memory.queue("connectNode", refused({ kind: "node", code: "node_conflict" }));
  memory.queue("readNode", { ok: true, value: OWN_NODE });
  await fireEvent.press(await button("computer.connect"));
  expect(await screen.findByText(OWN_NODE.base_url)).toBeOnTheScreen();
  expect(screen.getByText(en["computer.error.conflict"])).toBeOnTheScreen();
});

it("disconnects only after the question about the photos there", async () => {
  const memory = await open(OWN_NODE);
  await fireEvent.press(await button("computer.disconnect"));
  expect(screen.getByText(en["computer.disconnectAsk"])).toBeOnTheScreen();
  expect(memory.requests).toEqual(["GET /media/nodes"]);
  memory.queue("disconnectNode", refused({ kind: "server" }));
  memory.queue("readNode", { ok: true, value: OWN_NODE });
  await fireEvent.press(await button("computer.disconnect"));
  const state = within(screen.getByTestId("photo-computer-state"));
  expect(await state.findByTestId("photo-computer-problem")).toBeOnTheScreen();
  await fireEvent.press(await button("computer.disconnect"));
  expect(await screen.findByTestId("connect-code")).toBeOnTheScreen();
  expect(memory.requests.at(-1)).toBe("DELETE /media/nodes");
});

it("says until when the photos last on a computer that refuses the account, or that they ended", async () => {
  const refusedUntil = (year: number) => ({
    ...NODE,
    refused_until: Date.UTC(year, 0, 20, 12) / 1000,
  });
  await open(refusedUntil(2200));
  expect(await screen.findByText(/All of them end by January 20, 2200/)).toBeOnTheScreen();
  await screen.unmount();
  await open(refusedUntil(2020));
  expect(await screen.findByText(/photos it kept ended by January 20, 2020/)).toBeOnTheScreen();
  await screen.unmount();
  await open(NODE);
  expect(await screen.findByText(/^It answered the last check/)).toBeOnTheScreen();
  expect(screen.queryByText(/refuses to keep/)).toBeNull();
});

it("reads the hub's answers about a code apart from those about the request", async () => {
  const kind = async (status: number, code: string, wait = "60") => {
    const headers = { "Content-Type": "application/problem+json", "Retry-After": wait };
    const hub = createApiClient({
      baseUrl: "https://hub.example",
      fetch: async () => new Response(JSON.stringify({ code }), { status, headers }),
    });
    const answer = await hub.get("/profiles/{handle}", { path: { handle: "quill" } });
    return answer.ok ? "ok" : problemOf(answer.error, "node").kind;
  };
  expect(await kind(422, "expired")).toBe("node");
  expect(await kind(401, "expired")).toBe("clock");
  expect(await kind(503, "unavailable")).toBe("node");
  expect(await kind(429, "rate_limited")).toBe("node_wait");
});

describe("the computer of an organisation", () => {
  const NORTH = expected.account;
  const asked = (method: string) => `${method} /media/nodes?organisation=${NORTH}`;
  async function openVoice(role: Role, node: OwnNode | null) {
    const members = [{ account: OWN, role }];
    const memory = memoryApi({
      organisations: new Map([
        [NORTH, { name: "North", description: "", members, invitations: [] }],
      ]),
    });
    memory.queue("readNode", { ok: true, value: node });
    const api = { ...memory.api, hub: { address: "https://hub.example", keyId: HUB } };
    const index = () => <PhotoComputerScreen api={api} organisation={NORTH} />;
    await renderScreens(api, { index });
    return () => memory.requests.filter((request) => request.includes("/media/nodes"));
  }

  it("is an owner's to connect with a code for it, and to disconnect", async () => {
    const requests = await openVoice("owner", null);
    await paste(CODE);
    expect(screen.getByText(`ws-node --connect ${HUB} ${NORTH} https://`)).toBeOnTheScreen();
    expect(screen.getByText(NORTH)).toBeOnTheScreen();
    await fireEvent.press(await button("computer.connect"));
    expect(await screen.findByText(en["computer.error.unreachable"])).toBeOnTheScreen();
    await screen.unmount();
    const later = await openVoice("owner", NODE);
    expect(await screen.findByText(en["computer.voice.yours"])).toBeOnTheScreen();
    expect(screen.queryByText(/\byou(r|rs)? (photos|posts?|account|chose)\b/i)).toBeNull();
    await fireEvent.press(await button("computer.disconnect"));
    await fireEvent.press(await button("computer.disconnect"));
    expect(await screen.findByTestId("connect-code")).toBeOnTheScreen();
    expect(requests()).toEqual([asked("GET"), asked("POST")]);
    expect(later()).toEqual([asked("GET"), asked("DELETE")]);
  });

  it("is an admin's to look at alone", async () => {
    await openVoice("admin", NODE);
    expect(await screen.findByText(/^It answered the last check/)).toBeOnTheScreen();
    expect(screen.getByText(en["computer.voice.owners"])).toBeOnTheScreen();
    expect(screen.queryByRole("button", { name: en["computer.renew"] })).toBeNull();
    expect(screen.queryByRole("button", { name: en["computer.disconnect"] })).toBeNull();
    await screen.unmount();
    await openVoice("admin", null);
    expect(await screen.findByText(en["computer.voice.none"])).toBeOnTheScreen();
    expect(screen.queryByTestId("connect-code")).toBeNull();
  });
});

it("hides every way in until the hub sends photos there", async () => {
  mockOpen = jest.requireActual("../node/open").OWN_COMPUTER_OPEN;
  const { api, requests } = memoryApi();
  const index = () => <PhotoComputerPanel disabled={false} />;
  const routes = {
    index,
    "photo-computer": PhotoComputerRoute,
    "organisation-computer/[organisation]": OrganisationComputerRoute,
  };
  for (const path of ["/photo-computer", `/organisation-computer/${OWN}`]) {
    await renderScreens(api, routes, path);
    expect(await screen.findByText(en["notFound.body"])).toBeOnTheScreen();
    await screen.unmount();
  }
  await renderScreens(api, { index });
  expect(screen.queryByText(en["computer.title"])).toBeNull();
  expect(requests).toEqual([]);
  mockOpen = true;
});
