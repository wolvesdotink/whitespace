// The footprint against the real hub: a signed read of GET /costs/usage
// that answers with the shape the app expects. The test hub has no metered
// day, so the empty answer is the case. Run with `pnpm test:hub`.

import type { FetchFunction } from "@whitespace/api-client";
import * as core from "@whitespace/crypto";
import { startHub, stopAllHubs, type TestHub } from "@whitespace/crypto/test-hub";
import { MESSAGES } from "@whitespace/i18n";
import { fireEvent, renderRouter, screen } from "expo-router/testing-library";
import { IDBFactory } from "fake-indexeddb";
import type { ReactNode } from "react";
import { SessionEnvironmentContext } from "../session/SessionProvider";
import { nodeFetch } from "../testing/nodeFetch";
import { ROUTES } from "../testing/routes";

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

type Sent = { url: string; method: string; headers: Record<string, string> };

let hub: TestHub | undefined;
const sent: Sent[] = [];

const globals = globalThis as { indexedDB?: unknown; fetch?: unknown; BroadcastChannel?: unknown };
const original = { ...globals };

const recording: FetchFunction = (input, init) => {
  const headers: Record<string, string> = {};
  new Headers(init.headers).forEach((value, key) => {
    headers[key] = value;
  });
  sent.push({ url: input, method: init.method ?? "GET", headers });
  return nodeFetch(input, init);
};

beforeAll(async () => {
  hub = await startHub({});
  mockSettings = { url: hub.url, rootKey: Buffer.from(hub.rootKey).toString("base64url") };
  globals.fetch = recording;
  globals.BroadcastChannel = undefined;
});

afterAll(async () => {
  Object.assign(globals, original);
  await stopAllHubs();
});

function environment(indexedDB: IDBFactory) {
  globals.indexedDB = indexedDB;
  const env = defaultEnvironment();
  if (env.kind !== "available") throw new Error(`the environment is ${env.reason}`);
  return { ...env, loadCore: async () => core };
}

const heading = (name: string | RegExp) => screen.findByRole("heading", { name }, WAIT);
const button = (name: string | RegExp) => screen.findByRole("button", { name }, WAIT);

it("reads the signed-in account's usage from the real hub as an empty page", async () => {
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
    "foot.reader",
  );
  await fireEvent.changeText(screen.getByLabelText(en["profileForm.name"]), "Foot Reader");
  await fireEvent.press(screen.getByRole("button", { name: en["profileSetup.save"] }));
  await heading(en["feed.emptyTitle"]);
  await fireEvent.press(await button(/^Profile, tab/));
  await fireEvent.press(await button(en["ownProfile.account"]));
  await heading(en["account.title"]);

  await fireEvent.press(screen.getByRole("button", { name: en["footprint.link"] }));
  await screen.findByText(en["footprint.empty"], {}, WAIT);

  // The request was signed.
  const usage = sent.filter((request) => new URL(request.url).pathname === "/costs/usage");
  expect(usage.length).toBe(1);
  expect(usage[0]?.headers["whitespace-signature"]).toBeDefined();
});
