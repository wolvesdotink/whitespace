// The cost page as a route of the app: it opens by its address while the
// session still loads, and a second visit shows what the tab read without
// reading again.

import { MemorySecretStore } from "@whitespace/crypto";
import { MemoryMessageStore } from "@whitespace/crypto/message-store";
import { MESSAGES } from "@whitespace/i18n";
import { router } from "expo-router";
import { act, fireEvent, renderRouter, screen } from "expo-router/testing-library";
import type { PropsWithChildren } from "react";
import { COSTS_PATH } from "../costs/routes";
import { storedDismissed } from "../devices/devices";
import { storedTakeover } from "../devices/takeover";
import { storedAddress } from "../email/known";
import { storedFeedSeen } from "../feed/rules";
import { FREE_SOFTWARE_PATH, legalHref, TRANSPARENCY_PATH } from "../legal/routes";
import { storedPayment } from "../money/api";
import { storedSeen } from "../notifications/seen";
import { storedKnown } from "../passkeys/known";
import { storedWish } from "../passkeys/wish";
import { storedPushChoice } from "../push/push";
import type { SessionEnvironment } from "../session/environment-types";
import { memoryProgress } from "../session/progress";
import { SessionEnvironmentContext } from "../session/SessionProvider";
import { storedNodes } from "../state/nodeChoices";
import { storedQuality } from "../state/quality";
import { STOP_PATH } from "../stop/token";
import { storedOpened } from "../stories/opened";
import { november, page } from "../testing/costs";
import { ROUTES } from "../testing/routes";

jest.mock("../session/config", () => ({
  ...jest.requireActual("../session/config"),
  buildHubSettings: () => ({ url: "https://hub.example", rootKey: "AAAA" }),
}));

jest.mock("expo-localization", () => ({
  useLocales: () => [{ languageTag: "en-US" }],
}));

const en = MESSAGES.en;

/** A device whose client core never arrives, so the session stays loading. */
const loading: SessionEnvironment = {
  kind: "available",
  loadCore: () => new Promise<never>(() => {}),
  store: {
    get: async () => null,
    set: async () => {},
    delete: async () => {},
    replace: async () => false,
  },
  messages: new MemoryMessageStore(),
  archive: new MemorySecretStore(),
  progress: memoryProgress(),
  opened: storedOpened(undefined),
  seen: storedSeen(undefined),
  feedSeen: storedFeedSeen(undefined),
  nodes: storedNodes(undefined),
  quality: storedQuality(undefined),
  dismissed: storedDismissed(undefined),
  knownPasskeys: storedKnown(undefined),
  knownAddress: storedAddress(undefined),
  passkeyWish: storedWish(undefined),
  takeover: storedTakeover(undefined),
  pushChoice: storedPushChoice(undefined),
  payment: storedPayment(undefined),
  hub: {
    baseUrl: "https://hub.example",
    hubRootKey: new Uint8Array(),
    allowCleartextSigning: false,
  },
  fetch: () => Promise.reject(new TypeError("the session sends nothing here")),
};

const wrapper = ({ children }: PropsWithChildren) => (
  <SessionEnvironmentContext value={() => loading}>{children}</SessionEnvironmentContext>
);

const globals = globalThis as { fetch?: unknown };
const original = globals.fetch;
const reads: string[] = [];

beforeEach(() => {
  reads.length = 0;
  globals.fetch = async (input: string) => {
    reads.push(input);
    return new Response(JSON.stringify(page([november()])), {
      headers: { "Content-Type": "application/json" },
    });
  };
});

afterEach(() => {
  globals.fetch = original;
});

it("opens by its address while the session loads, and shows the months again without a read", async () => {
  await renderRouter(ROUTES, { initialUrl: COSTS_PATH, wrapper });
  // A real answer's body needs real timers to arrive.
  jest.useRealTimers();
  expect(await screen.findByTestId("cost-month-2026-11")).toBeOnTheScreen();
  expect(screen.queryByTestId("session-loading")).toBeNull();
  expect(reads).toEqual(["https://hub.example/costs/months"]);

  // Away to the start, which the cover holds while the session loads, and back.
  await fireEvent.press(screen.getByRole("button", { name: en["common.back"] }));
  expect(await screen.findByTestId("session-loading")).toBeOnTheScreen();
  await act(() => router.push(COSTS_PATH));
  expect(await screen.findByTestId("cost-month-2026-11")).toBeOnTheScreen();
  expect(screen.queryByTestId("session-loading")).toBeNull();
  expect(reads).toHaveLength(1);

  // The other public pages need no session either.
  globals.fetch = () => Promise.reject(new TypeError("connection reset"));
  await act(() => router.push(legalHref("contact")));
  expect(await screen.findByRole("heading", { name: en["legal.contact"] })).toBeOnTheScreen();
  expect(screen.queryByTestId("session-loading")).toBeNull();
  await act(() => router.push(FREE_SOFTWARE_PATH));
  expect(await screen.findByRole("heading", { name: en["freeSoftware.title"] })).toBeOnTheScreen();
  expect(screen.queryByTestId("session-loading")).toBeNull();
  await act(() => router.push(TRANSPARENCY_PATH));
  expect(await screen.findByRole("heading", { name: en["transparency.title"] })).toBeOnTheScreen();
  expect(screen.queryByTestId("session-loading")).toBeNull();
  await act(() => router.push(STOP_PATH));
  expect(await screen.findByRole("heading", { name: en["stop.title"] })).toBeOnTheScreen();
  expect(screen.queryByTestId("session-loading")).toBeNull();
});
