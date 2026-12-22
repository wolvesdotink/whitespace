// The app against the real hub: create an account, set up the profile,
// read it with a post, edit it and sign out, through the screens a person
// uses. The hub checks every signature. Run with `pnpm test:hub`.
//
// The app runs on the web build's own environment, `defaultEnvironment`:
// the hub settings go through the same parsing as a build's, the keys live
// in IndexedDB (fake-indexeddb, with the browser's transaction rules), and
// every request goes through the timed fetch over the global `fetch`.

import { createApiClient, type FetchFunction } from "@whitespace/api-client";
import * as core from "@whitespace/crypto";
import {
  loadCrypto,
  loadSession,
  MemorySecretStore,
  readAccountRecord,
  systemClock,
  type WhitespaceCrypto,
} from "@whitespace/crypto";
import { startHub, stopAllHubs, type TestHub } from "@whitespace/crypto/test-hub";
import { MESSAGES } from "@whitespace/i18n";
import { fireEvent, renderRouter, screen } from "expo-router/testing-library";
import { IDBFactory } from "fake-indexeddb";
import type { ReactNode } from "react";
import { SessionController } from "../session/controller";
import { IndexedDbSecretStore } from "../session/indexedDbStore";
import { SessionEnvironmentContext } from "../session/SessionProvider";
import { nodeFetch } from "../testing/nodeFetch";
import { confirmSignOut, typePhrase } from "../testing/phrase";
import { ROUTES } from "../testing/routes";

// This project runs with the native preset, which would pick
// environment.native.ts. The web build's file is named in full.
const { defaultEnvironment } = jest.requireActual<typeof import("../session/environment")>(
  "../session/environment.ts",
);

// Expo inlines EXPO_PUBLIC_ variables when it bundles. The test hands the
// settings a build would hold to the real parsing in readHubConfig.
let mockSettings: { url?: string; rootKey?: string } = {};
jest.mock("../session/config", () => ({
  ...jest.requireActual("../session/config"),
  buildHubSettings: () => mockSettings,
}));

jest.mock("expo-localization", () => ({
  useLocales: () => [{ languageTag: "en-US" }],
}));

const en = MESSAGES.en;
// Answers come over the network, so finding an element may take longer
// than the default second.
const WAIT = { timeout: 15_000 };

let hub: TestHub | undefined;
let crypto: WhitespaceCrypto;

const globals = globalThis as {
  indexedDB?: unknown;
  fetch?: unknown;
  BroadcastChannel?: unknown;
};
const original = { ...globals };

beforeAll(async () => {
  crypto = await loadCrypto();
  hub = await startHub();
  mockSettings = {
    url: hub.url,
    rootKey: Buffer.from(hub.rootKey).toString("base64url"),
  };
  // Under jest-expo the global fetch is Expo's, which needs a native module.
  globals.fetch = nodeFetch;
  // Node's channel would keep the test process alive; the tabs' channel has
  // its own test.
  globals.BroadcastChannel = undefined;
});

afterAll(async () => {
  Object.assign(globals, original);
  await stopAllHubs();
});

function running(): TestHub {
  if (hub === undefined) throw new Error("the hub did not start");
  return hub;
}

/** A browser profile: its own IndexedDB. */
type Browser = { indexedDB: IDBFactory };

function newBrowser(): Browser {
  return { indexedDB: new IDBFactory() };
}

/** The web build's environment, in `browser`. */
function environment(browser: Browser) {
  globals.indexedDB = browser.indexedDB;
  const env = defaultEnvironment();
  if (env.kind !== "available") throw new Error(`the environment is ${env.reason}`);
  expect(env.store).toBeInstanceOf(IndexedDbSecretStore);
  expect(env.hub).toMatchObject({ baseUrl: running().url, allowCleartextSigning: true });
  // Jest runs without --experimental-vm-modules, so the dynamic import that
  // makes the core its own chunk cannot run here. The same module comes in
  // statically; `pnpm export:web` checks the chunk.
  return { ...env, loadCore: async () => core };
}

async function startedController(browser: Browser) {
  const controller = new SessionController(environment(browser));
  await controller.start();
  return controller;
}

async function renderApp(browser: Browser, fetch?: FetchFunction) {
  const env = { ...environment(browser), ...(fetch !== undefined && { fetch }) };
  const wrapper = ({ children }: { children: ReactNode }) => (
    <SessionEnvironmentContext value={() => env}>{children}</SessionEnvironmentContext>
  );
  await renderRouter(ROUTES, { initialUrl: "/", wrapper });
  // renderRouter fakes the timers; the hub's answers need real time.
  jest.useRealTimers();
}

const heading = (name: string) => screen.findByRole("heading", { name }, WAIT);
const button = (name: string) => screen.findByRole("button", { name }, WAIT);

/**
 * A second copy of this device's session, as another tab would load it from
 * the same store. It publishes a post from outside the screens, and later
 * shows that the hub refuses the key the app signed out.
 */
async function copyOfSession(browser: Browser) {
  const copy = new MemorySecretStore();
  const record = await new IndexedDbSecretStore(browser.indexedDB).get("account");
  if (record === null) throw new Error("no account record");
  await copy.set("account", record);
  const session = await loadSession(crypto, copy, running().rootKey);
  if (session === null) throw new Error("no session");
  const client = createApiClient({
    baseUrl: running().url,
    fetch: nodeFetch,
    signer: session.signer(),
    allowCleartextSigning: true,
  });
  return { session, client };
}

it("creates an account, sets up and reads the profile with a post, edits it and signs out", async () => {
  const browser = newBrowser();
  await renderApp(browser);

  await fireEvent.press(await button(en["welcome.create"]));
  await heading(en["recovery.title"]);
  await typePhrase(en);
  await fireEvent.press(screen.getByRole("button", { name: en["recovery.finish"] }));
  // The step shows its heading while it reads the profile; the form follows.
  await heading(en["profileSetup.title"]);
  await fireEvent.changeText(
    await screen.findByLabelText(en["profileForm.handle"], {}, WAIT),
    "Flow.Test",
  );
  await fireEvent.changeText(screen.getByLabelText(en["profileForm.name"]), "Flow Test");
  await fireEvent.press(screen.getByRole("button", { name: en["profileSetup.save"] }));

  // Onboarding ends on the home tab.
  await fireEvent.press(await button("Profile, tab, 4 of 4"));
  expect(await heading("Flow Test")).toBeOnTheScreen();
  expect(screen.getByText("@flow.test")).toBeOnTheScreen();
  expect(await screen.findByText("0 people follow you · You follow 0", {}, WAIT)).toBeOnTheScreen();
  expect(await screen.findByText(en["timeline.emptyTitle"], {}, WAIT)).toBeOnTheScreen();

  // A post published by another copy of the session shows after a refresh,
  // verified against the account's own root key.
  const other = await copyOfSession(browser);
  const post = other.session.signPost(
    { blocks: [{ kind: "text", text: "Hello from the flow test." }], language: "en" },
    { createdAt: systemClock() },
  );
  const published = await other.client.put("/posts/{post_id}", {
    path: { post_id: post.postIdText },
    body: post.body,
  });
  expect(published.ok).toBe(true);
  await fireEvent.press(screen.getByRole("button", { name: en["ownProfile.refresh"] }));
  expect(await screen.findByText("Hello from the flow test.", {}, WAIT)).toBeOnTheScreen();

  await fireEvent.press(screen.getByRole("button", { name: en["ownProfile.edit"] }));
  await heading(en["editProfile.title"]);
  expect(await screen.findByDisplayValue("flow.test", {}, WAIT)).toBeOnTheScreen();
  await fireEvent.changeText(screen.getByLabelText(en["profileForm.bio"]), "Runs in CI.");
  await fireEvent.press(screen.getByRole("button", { name: en["editProfile.save"] }));
  expect(await screen.findByText("Runs in CI.", {}, WAIT)).toBeOnTheScreen();

  await fireEvent.press(screen.getByRole("button", { name: en["ownProfile.account"] }));
  await heading(en["account.title"]);
  await fireEvent.press(screen.getByRole("button", { name: en["account.signOut"] }));
  await confirmSignOut(en);
  expect(await screen.findByText(en["welcome.signedOut"], {}, WAIT)).toBeOnTheScreen();
  // The person has the words, so nothing of the account stays here.
  expect(await readAccountRecord(new IndexedDbSecretStore(browser.indexedDB))).toBeNull();

  // The hub took the sign-out: the device key is revoked for every copy.
  const refused = await other.client.get("/profiles/me");
  expect(!refused.ok && refused.error.kind === "problem" && refused.error.is("wrong_signer")).toBe(
    true,
  );
  other.session.dispose();
});

it("signs in with the words alone, without a profile and after a lost answer, and deletes the account with them", async () => {
  const first = await startedController(newBrowser());
  await first.create();
  const made = first.getState();
  if (made.status !== "signed_in") throw new Error(made.status);
  const phrase = await first.readPhrase();
  if (!phrase.ok) throw new Error(phrase.problem.kind);
  const words = phrase.value.join(" ");

  const browser = newBrowser();
  let lost = 0;
  await renderApp(browser, async (input, init) => {
    const answer = await nodeFetch(input, init);
    // The hub took the certificate, and this device never hears of it.
    if (String(input).endsWith("/certificates") && lost++ === 0) throw new TypeError("reset");
    return answer;
  });
  await fireEvent.press(await screen.findByRole("link", { name: en["welcome.signIn"] }, WAIT));
  await fireEvent.changeText(await screen.findByTestId("phrase"), words);
  await fireEvent.press(await button(en["signIn.submit"]));
  await heading(en["pending.signInTitle"]);
  await fireEvent.press(await button(en["pending.tryAgain"]));
  // The account has no profile yet, so the app asks for one.
  const handle = await screen.findByLabelText(en["profileForm.handle"], {}, WAIT);
  await fireEvent.changeText(handle, "walk.in");
  await fireEvent.changeText(screen.getByLabelText(en["profileForm.name"]), "Walk In");
  await fireEvent.press(await button(en["profileSetup.save"]));
  await fireEvent.press(await button("Profile, tab, 4 of 4"));
  expect(await heading("Walk In")).toBeOnTheScreen();
  const store = new IndexedDbSecretStore(browser.indexedDB);
  expect(await readAccountRecord(store)).toMatchObject({ rootKey: "phrase_only" });

  await fireEvent.press(await button(en["ownProfile.account"]));
  expect(await screen.findByText(en["account.phraseKept"], {}, WAIT)).toBeOnTheScreen();
  await fireEvent.press(await button(en["account.delete"]));
  await fireEvent.press(await button(en["deleteAccount.delete"]));
  await fireEvent.changeText(await screen.findByTestId("phrase"), words.replace(/^\w+/, "wrongly"));
  await fireEvent.press(await button(en["deleteAccount.confirmDelete"]));
  const wrong = en["signIn.error.wrong_word"].replace("{number}", "1");
  expect(await screen.findByText(wrong, {}, WAIT)).toBeOnTheScreen();
  await fireEvent.changeText(screen.getByTestId("phrase"), words);
  await fireEvent.press(await button(en["deleteAccount.confirmDelete"]));
  expect(await screen.findByText(en["welcome.deleted"], {}, WAIT)).toBeOnTheScreen();
  expect(await readAccountRecord(store)).toBeNull();
  // The other device hears it from the hub.
  await first.signOut();
  expect(first.getState()).toMatchObject({ status: "signed_out", gone: "account_deleted" });
  first.dispose();
});

it("turns a taken handle into a field problem", async () => {
  const first = await startedController(newBrowser());
  await first.create();
  const firstState = first.getState();
  if (firstState.status !== "signed_in") throw new Error(firstState.status);
  expect(
    await firstState.api.saveProfile({ handle: "same.handle", display_name: "One", bio: null }),
  ).toMatchObject({ ok: true });

  const second = await startedController(newBrowser());
  await second.create();
  const secondState = second.getState();
  if (secondState.status !== "signed_in") throw new Error(secondState.status);
  expect(
    await secondState.api.saveProfile({ handle: "same.handle", display_name: "Two", bio: null }),
  ).toEqual({ ok: false, problem: { kind: "field", field: "handle", code: "handle_taken" } });
  first.dispose();
  second.dispose();
});

it("publishes the same signed post once, however often it is sent, and never after a deletion", async () => {
  const browser = newBrowser();
  const statuses: number[] = [];
  const env = environment(browser);
  const controller = new SessionController({
    ...env,
    fetch: async (input, init) => {
      const answer = await env.fetch(input, init);
      if ((init.method ?? "GET").toUpperCase() === "PUT" && String(input).includes("/posts/")) {
        statuses.push(answer.status);
      }
      return answer;
    },
  });
  await controller.start();
  await controller.create();
  const state = controller.getState();
  if (state.status !== "signed_in") throw new Error(state.status);
  const store = state.api.pendingStore();
  const prepared = state.api.preparePost(
    { text: "Sent twice, published once.", language: "en", paidPartnership: false, photos: [] },
    null,
  );
  if (!prepared.ok) throw new Error(prepared.fault.code);
  store.put(prepared.pending);
  const run = () => {
    const pending = store.value;
    if (pending === null) throw new Error("the pending post is gone");
    return state.api.publishPost({
      pending,
      save: store.save,
      bytes: async () => {
        throw new Error("a text post asks for no bytes");
      },
    });
  };

  const first = await run();
  if (first.kind !== "published") throw new Error(first.kind);
  expect(await run()).toMatchObject({ kind: "published", postId: first.postId });
  // 201 for the first, 200 with the first record for the copy.
  expect(statuses).toEqual([201, 200]);
  const posts = await state.api.readPosts(null);
  expect(posts.ok && posts.value.posts.map((post) => post.id)).toEqual([first.postId]);

  // The explore route answers unsigned. The hub draws the sample from
  // [window_start, period_start) (store.rs, draw_explore), so the
  // post published seconds ago cannot appear: this hub has no earlier period.
  const explore = await state.api.readExplore(null);
  expect(explore.ok).toBe(true);
  if (explore.ok) {
    expect(explore.value.posts).toEqual([]);
    expect(explore.value.nextCursor).toBeNull();
  }

  expect(await state.api.deletePost(first.postId)).toEqual({ ok: true, value: null });
  expect(await run()).toMatchObject({ kind: "refused", refusal: { code: "post_deleted" } });
  controller.dispose();
});
