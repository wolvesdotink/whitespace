// Two accounts against the real hub: one follows the other through the
// screens, the other posts, and the first sees the post in its feed and on
// the author's page, unfollows, and the feed is empty again. The hub checks
// every signature, and the app verifies every post it shows. Run with
// `pnpm test:hub`.

import * as core from "@whitespace/crypto";
import { startHub, stopAllHubs, type TestHub } from "@whitespace/crypto/test-hub";
import { MESSAGES } from "@whitespace/i18n";
import { fireEvent, renderRouter, screen, within } from "expo-router/testing-library";
import { IDBFactory } from "fake-indexeddb";
import type { ReactNode } from "react";
import { SessionController } from "../session/controller";
import { SessionEnvironmentContext } from "../session/SessionProvider";
import { inSentence } from "../testing/fixtures";
import { nodeFetch } from "../testing/nodeFetch";
import { publishText } from "../testing/publish";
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

let hub: TestHub | undefined;

const globals = globalThis as { indexedDB?: unknown; fetch?: unknown; BroadcastChannel?: unknown };
const original = { ...globals };

beforeAll(async () => {
  hub = await startHub();
  mockSettings = { url: hub.url, rootKey: Buffer.from(hub.rootKey).toString("base64url") };
  globals.fetch = nodeFetch;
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

const heading = (name: string) => screen.findByRole("heading", { name }, WAIT);
const button = (name: string) => screen.findByRole("button", { name }, WAIT);
const text = (value: string) => screen.findByText(value, {}, WAIT);

it("follows an account, sees its post in the feed and on its page, and unfollows", async () => {
  // The author, in a browser of its own, through the session the app uses.
  const author = new SessionController(environment(new IDBFactory()));
  await author.start();
  await author.create();
  const authorState = author.getState();
  if (authorState.status !== "signed_in") throw new Error(authorState.status);
  const authorApi = authorState.api;
  expect(
    await authorApi.saveProfile({ handle: "poster.one", display_name: "Poster One", bio: null }),
  ).toMatchObject({ ok: true });

  // The reader, through the screens.
  const readerDb = new IDBFactory();
  const env = environment(readerDb);
  const wrapper = ({ children }: { children: ReactNode }) => (
    <SessionEnvironmentContext value={() => env}>{children}</SessionEnvironmentContext>
  );
  await renderRouter(ROUTES, { initialUrl: "/", wrapper });
  jest.useRealTimers();
  await fireEvent.press(await button(en["welcome.create"]));
  await heading(en["recovery.title"]);
  await fireEvent.press(screen.getByRole("checkbox", { name: en["recovery.confirm"] }));
  await fireEvent.press(screen.getByRole("button", { name: en["recovery.continue"] }));
  // The step shows its heading while it reads the profile; the form follows.
  await heading(en["profileSetup.title"]);
  await fireEvent.changeText(
    await screen.findByLabelText(en["profileForm.handle"], {}, WAIT),
    "reader.one",
  );
  await fireEvent.changeText(screen.getByLabelText(en["profileForm.name"]), "Reader One");
  await fireEvent.press(screen.getByRole("button", { name: en["profileSetup.save"] }));
  expect(await heading(en["feed.emptyTitle"])).toBeOnTheScreen();

  // Explore searches for the author's handle; the reader follows.
  await fireEvent.press(await button("Explore, tab, 2 of 5"));
  await fireEvent.changeText(screen.getByLabelText(en["search.label"]), "@poster.one");
  await fireEvent.press(screen.getByRole("button", { name: en["search.go"] }));
  expect(await screen.findByTestId("search-results")).toBeOnTheScreen();
  await fireEvent.press(within(screen.getByTestId("search-results")).getByText("@poster.one"));
  expect(await heading("Poster One")).toBeOnTheScreen();
  await fireEvent.press(await button(en["follow.follow"]));
  expect(await text(`You follow ${inSentence("Poster One")}.`)).toBeOnTheScreen();

  // The author posts, with the composer's own signing and publishing.
  await publishText(authorApi, "Hello, followers.");

  // The page shows it after a refresh, verified against the author's root key.
  await fireEvent.press(screen.getByRole("button", { name: en["accountPage.refresh"] }));
  expect(await text("Hello, followers.")).toBeOnTheScreen();

  // The follow made the feed stale, so the home tab reads it again.
  await fireEvent.press(screen.getByRole("button", { name: en["common.back"] }));
  await fireEvent.press(await button("Home, tab, 1 of 5"));
  expect(await text("Hello, followers.")).toBeOnTheScreen();
  expect(screen.getByText("Poster One")).toBeOnTheScreen();

  // The own numbers count the follow.
  await fireEvent.press(await button("Profile, tab, 5 of 5"));
  expect(await text("0 people follow you · You follow 1")).toBeOnTheScreen();

  // The author line leads to the page, where the reader unfollows.
  await fireEvent.press(await button("Home, tab, 1 of 5"));
  await fireEvent.press(
    await screen.findByRole(
      "link",
      { name: `${inSentence("Poster One")}, @${inSentence("poster.one")}, open their page` },
      WAIT,
    ),
  );
  expect(await heading("Poster One")).toBeOnTheScreen();
  expect(await text("Hello, followers.")).toBeOnTheScreen();
  await fireEvent.press(await button(en["follow.unfollow"]));
  expect(await button(en["follow.follow"])).toBeOnTheScreen();

  // The feed is empty again, and the hub agrees.
  await fireEvent.press(screen.getByRole("button", { name: en["common.back"] }));
  await fireEvent.press(await button("Home, tab, 1 of 5"));
  expect(await heading(en["feed.emptyTitle"])).toBeOnTheScreen();
  await fireEvent.press(screen.getByRole("button", { name: en["feed.refresh"] }));
  expect(await heading(en["feed.emptyTitle"])).toBeOnTheScreen();
  expect(screen.queryByText("Hello, followers.")).toBeNull();

  // Block the author through the reader's API: the read says blocked, the
  // follow is gone and a new one is refused, the list holds the account,
  // unblock, the read says not blocked.

  // Open the author's page and follow again, to show that the block ends it.
  await fireEvent.press(await button("Explore, tab, 2 of 5"));
  await fireEvent.changeText(screen.getByLabelText(en["search.label"]), "@poster.one");
  await fireEvent.press(screen.getByRole("button", { name: en["search.go"] }));
  expect(await screen.findByTestId("search-results")).toBeOnTheScreen();
  await fireEvent.press(within(screen.getByTestId("search-results")).getByText("@poster.one"));
  expect(await heading("Poster One")).toBeOnTheScreen();
  await fireEvent.press(await button(en["follow.follow"]));
  expect(await text(`You follow ${inSentence("Poster One")}.`)).toBeOnTheScreen();

  // The reader, through a second session on the same stored record: its
  // own device key, so the hub checks every signature.
  const reader = new SessionController(environment(readerDb));
  await reader.start();
  const rState = reader.getState();
  if (rState.status !== "signed_in") throw new Error(rState.status);
  const rApi = rState.api;

  const blockResult = await rApi.setBlock(authorApi.account, true);
  expect(blockResult).toMatchObject({ ok: true });

  const readBlock = await rApi.readBlock(authorApi.account);
  expect(readBlock).toMatchObject({ ok: true, value: true });

  const readFollow = await rApi.readFollow(authorApi.account);
  expect(readFollow).toMatchObject({ ok: true, value: false });

  const followBlocked = await rApi.setFollow(authorApi.account, true);
  expect(followBlocked).toMatchObject({ ok: false, problem: { kind: "refused" } });

  const blocks = await rApi.readBlocks(null);
  expect(blocks.ok && blocks.value.accounts).toContain(authorApi.account);

  const unblock = await rApi.setBlock(authorApi.account, false);
  expect(unblock).toMatchObject({ ok: true });

  const readAfter = await rApi.readBlock(authorApi.account);
  expect(readAfter).toMatchObject({ ok: true, value: false });

  reader.dispose();

  author.dispose();
});
