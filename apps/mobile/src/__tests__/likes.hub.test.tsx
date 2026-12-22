// Two accounts against the real hub: the author posts, the other account
// likes the post through the screens, its next read shows the like, the
// author's list shows the liker and the total, and taking the like back
// takes both away. Run with `pnpm test:hub`.

import * as core from "@whitespace/crypto";
import { startHub, stopAllHubs, type TestHub } from "@whitespace/crypto/test-hub";
import { MESSAGES } from "@whitespace/i18n";
import { fireEvent, renderRouter, screen, within } from "expo-router/testing-library";
import { IDBFactory } from "fake-indexeddb";
import type { ReactNode } from "react";
import { SessionController } from "../session/controller";
import { SessionEnvironmentContext } from "../session/SessionProvider";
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

const selected = (element: { props: unknown }) =>
  (element.props as { accessibilityState?: { selected?: boolean } }).accessibilityState?.selected;

it("likes another account's post, which the author sees with the total, and takes it back", async () => {
  // The author, in a browser of its own, through the session the app uses.
  const author = new SessionController(environment(new IDBFactory()));
  await author.start();
  await author.create();
  const authorState = author.getState();
  if (authorState.status !== "signed_in") throw new Error(authorState.status);
  const authorApi = authorState.api;
  expect(
    await authorApi.saveProfile({ handle: "liked.one", display_name: "Liked One", bio: null }),
  ).toMatchObject({ ok: true });
  const postId = await publishText(authorApi, "Worth a like.");
  expect(await authorApi.readLikers(postId, null)).toEqual({
    ok: true,
    value: { total: 0, accounts: [], nextCursor: null },
  });

  // The liker, through the screens.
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
    "liker.one",
  );
  await fireEvent.changeText(screen.getByLabelText(en["profileForm.name"]), "Liker One");
  await fireEvent.press(screen.getByRole("button", { name: en["profileSetup.save"] }));
  await heading(en["feed.emptyTitle"]);

  const openPage = async () => {
    await fireEvent.press(await button("Explore, tab, 2 of 5"));
    await fireEvent.changeText(screen.getByLabelText(en["search.label"]), "@liked.one");
    await fireEvent.press(screen.getByRole("button", { name: en["search.go"] }));
    expect(await screen.findByTestId("search-results")).toBeOnTheScreen();
    await fireEvent.press(within(screen.getByTestId("search-results")).getAllByRole("link")[0] as never);
    expect(await heading("Liked One")).toBeOnTheScreen();
    await text("Worth a like.");
    return button(en["like.toggle"]);
  };

  // The page reads the like with the posts, and the liker likes the post.
  const control = await openPage();
  expect(selected(control)).toBe(false);
  await fireEvent.press(control);
  expect(await text(en["like.added"])).toBeOnTheScreen();

  // The author sees the liker and the total.
  const likers = await authorApi.readLikers(postId, null);
  if (!likers.ok || likers.value === null) throw new Error("the author's list did not read");
  expect(likers.value.total).toBe(1);
  const [liker] = likers.value.accounts;
  if (liker === undefined) throw new Error("no liker");
  expect(await authorApi.readProfileOf(liker)).toMatchObject({
    ok: true,
    value: { handle: "liker.one" },
  });

  // The liker's next read, after the page closed and opened again, shows the like.
  await fireEvent.press(screen.getByRole("button", { name: en["common.back"] }));
  const again = await openPage();
  expect(selected(again)).toBe(true);

  // Taking it back takes both away.
  await fireEvent.press(again);
  expect(await text(en["like.removed"])).toBeOnTheScreen();
  expect(await authorApi.readLikers(postId, null)).toEqual({
    ok: true,
    value: { total: 0, accounts: [], nextCursor: null },
  });
  await fireEvent.press(screen.getByRole("button", { name: en["common.back"] }));
  expect(selected(await openPage())).toBe(false);

  author.dispose();
});
