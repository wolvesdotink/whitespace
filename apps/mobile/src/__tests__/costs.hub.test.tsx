// The cost page against the real hub: a ledger with two months and a
// correction, read by a signed-in device through the account screen. The
// page holds what the hub serves, and its request names no reader. Run
// with `pnpm test:hub`.

import type { FetchFunction } from "@whitespace/api-client";
import * as core from "@whitespace/crypto";
import { startHub, stopAllHubs, type TestHub } from "@whitespace/crypto/test-hub";
import { MESSAGES } from "@whitespace/i18n";
import { fireEvent, renderRouter, screen } from "expo-router/testing-library";
import { IDBFactory } from "fake-indexeddb";
import type { ReactNode } from "react";
import { parseCostPage } from "../costs/months";
import { publicCosts } from "../costs/store";
import { SessionEnvironmentContext } from "../session/SessionProvider";
import type { WireMonths } from "../testing/costs";
import { nodeFetch } from "../testing/nodeFetch";
import { ROUTES } from "../testing/routes";

// This project runs with the native preset, which would pick
// environment.native.ts. The web build's file is named in full.
const { defaultEnvironment } = jest.requireActual<typeof import("../session/environment")>(
  "../session/environment.ts",
);

let mockSettings: { url?: string; rootKey?: string } = {};
jest.mock("../session/config", () => ({
  ...jest.requireActual("../session/config"),
  buildHubSettings: () => mockSettings,
}));

jest.mock("expo-localization", () => ({
  useLocales: () => [{ languageTag: "en-US" }],
}));

const en = MESSAGES.en;
const WAIT = { timeout: 15_000 };

// Two closed months with a month between them that nobody entered, and a
// correction of the first. The months lie before any day the database's
// clock can read, so the take-in lets them in.
const ENTRIES = [
  {
    id: "servers",
    month: "2025-03",
    category: "infrastructure",
    amount: "182.40",
    currency: "EUR",
  },
  { id: "review", month: "2025-03", category: "comment_review", amount: "220.00", currency: "EUR" },
  { id: "credit", corrects: "servers", amount: "-20.00", currency: "EUR" },
  { id: "fees", month: "2025-05", category: "payment_fees", amount: "12.34", currency: "EUR" },
];

/** A request as the hub received it. */
type Sent = { url: string; method: string; credentials: unknown; headers: Record<string, string> };

let hub: TestHub | undefined;
const sent: Sent[] = [];

const globals = globalThis as { indexedDB?: unknown; fetch?: unknown; BroadcastChannel?: unknown };
const original = { ...globals };

const recording: FetchFunction = (input, init) => {
  const headers: Record<string, string> = {};
  new Headers(init.headers).forEach((value, key) => {
    headers[key] = value;
  });
  sent.push({ url: input, method: init.method ?? "GET", credentials: init.credentials, headers });
  return nodeFetch(input, init);
};

beforeAll(async () => {
  hub = await startHub({
    env: { WS_TEST_HUB_COSTS: ENTRIES.map((entry) => JSON.stringify(entry)).join("\n") },
  });
  mockSettings = { url: hub.url, rootKey: Buffer.from(hub.rootKey).toString("base64url") };
  globals.fetch = recording;
  globals.BroadcastChannel = undefined;
});

afterAll(async () => {
  Object.assign(globals, original);
  await stopAllHubs();
});

/** The web build's environment in a browser profile of its own. */
function environment(indexedDB: IDBFactory) {
  globals.indexedDB = indexedDB;
  const env = defaultEnvironment();
  if (env.kind !== "available") throw new Error(`the environment is ${env.reason}`);
  return { ...env, loadCore: async () => core };
}

const heading = (name: string | RegExp) => screen.findByRole("heading", { name }, WAIT);
const button = (name: string | RegExp) => screen.findByRole("button", { name }, WAIT);

it("shows a signed-in device the months the hub serves, read without its account", async () => {
  if (hub === undefined) throw new Error("no hub");
  const env = environment(new IDBFactory());
  const wrapper = ({ children }: { children: ReactNode }) => (
    <SessionEnvironmentContext value={() => env}>{children}</SessionEnvironmentContext>
  );
  await renderRouter(ROUTES, { initialUrl: "/", wrapper });
  jest.useRealTimers();
  await fireEvent.press(await button(en["welcome.create"]));
  await heading(en["recovery.title"]);
  await fireEvent.press(screen.getByRole("checkbox", { name: en["recovery.confirm"] }));
  await fireEvent.press(screen.getByRole("button", { name: en["recovery.continue"] }));
  await heading(en["profileSetup.title"]);
  await fireEvent.changeText(
    await screen.findByLabelText(en["profileForm.handle"], {}, WAIT),
    "cost.reader",
  );
  await fireEvent.changeText(screen.getByLabelText(en["profileForm.name"]), "Cost Reader");
  await fireEvent.press(screen.getByRole("button", { name: en["profileSetup.save"] }));
  await heading(en["feed.emptyTitle"]);
  await fireEvent.press(await button(/^Profile, tab/));
  await fireEvent.press(await button(en["ownProfile.account"]));
  await heading(en["account.title"]);

  await fireEvent.press(screen.getByRole("link", { name: en["costs.link"] }));
  await heading(/^March 2025/);
  expect(await heading(/^May 2025/)).toBeOnTheScreen();
  expect(screen.getByText("No costs were entered for April 2025.")).toBeOnTheScreen();

  // The page holds what the hub serves, month by month.
  const raw: WireMonths = await (await nodeFetch(`${hub.url}/costs/months`, {})).json();
  expect(raw).toMatchObject({
    currency: "EUR",
    currency_digits: 2,
    next_before: null,
    months: [
      { month: "2025-05", total_cost_minor: "1234", accounts_at_close: null },
      {
        month: "2025-03",
        total_cost_minor: "38240",
        entered: [
          { category: "infrastructure", kind: "cost", amount_minor: "18240", entries: 1 },
          { category: "comment_review", kind: "cost", amount_minor: "22000", entries: 1 },
          { category: "infrastructure", kind: "correction", amount_minor: "-2000", entries: 1 },
        ],
      },
    ],
  });
  const served = parseCostPage(raw);
  if (served === null) throw new Error("the hub's answer did not parse");
  const held = publicCosts().getSnapshot();
  expect(held.first).toEqual({ kind: "ready", ledger: "open" });
  expect(held.months).toEqual(served.months);
  expect(held.more).toEqual({ kind: "end" });

  // The device signed its own requests, and not this one.
  expect(sent.some((request) => "whitespace-signature" in request.headers)).toBe(true);
  const costs = sent.filter((request) => new URL(request.url).pathname === "/costs/months");
  expect(costs).toEqual([
    {
      url: `${hub.url}/costs/months`,
      method: "GET",
      credentials: "omit",
      headers: { accept: "application/json, application/problem+json" },
    },
  ]);
});
