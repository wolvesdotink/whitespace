// A shared address on a device without an account, through the whole app:
// what a visitor reads, what it leaves behind, and where an account made
// from there leads. The hub's answers are signed as the real hub signs them.

import { loadCrypto, type WhitespaceCrypto } from "@whitespace/crypto";
import { MESSAGES } from "@whitespace/i18n";
import { router } from "expo-router";
import { act, fireEvent, renderRouter, screen, waitFor } from "expo-router/testing-library";
import type { ReactNode } from "react";
import { SessionEnvironmentContext } from "../session/SessionProvider";
import { fakeHub, problem } from "../testing/fakeHub";
import { deferred } from "../testing/memoryApi";
import { confirmSignOut, putPhraseOff } from "../testing/phrase";
import { ROUTES } from "../testing/routes";
import { type EnvironmentExtras, environmentFor, newDevice } from "../testing/session";
import {
  AUTHOR,
  HUB_ROOT_KEY,
  ROOT_KEY_STATEMENT,
  SIGNED_AT,
  signedPage,
  TEXT,
} from "../testing/signedPosts";

jest.mock("expo-localization", () => ({ useLocales: () => [{ languageTag: "en-US" }] }));
jest.mock("../legal/useLegalText", () => ({
  useLegalText: () => ({ state: { kind: "none" }, retry: () => {} }),
}));

const en = MESSAGES.en;
const PAGE = "/u/aurelia";
const POST = `/post-comments/${signedPage().posts[0]?.post_id}`;

let crypto: WhitespaceCrypto;
beforeAll(async () => {
  crypto = await loadCrypto();
});

/** A hub with one account and its one post. */
function hubWithAuthor() {
  const hub = fakeHub(crypto, SIGNED_AT);
  hub.rootKeys.set(AUTHOR, ROOT_KEY_STATEMENT);
  hub.pages.set(AUTHOR, signedPage());
  hub.profiles.set(AUTHOR, {
    account: AUTHOR,
    handle: "aurelia",
    display_name: "Aurelia",
    bio: null,
    created_at: SIGNED_AT,
    updated_at: SIGNED_AT,
    held_handles: [],
    next_handle_change_at: null,
  });
  return hub;
}

function open(
  url: string,
  hub = hubWithAuthor(),
  device = newDevice(),
  extras?: EnvironmentExtras,
) {
  const env = environmentFor(
    device,
    { fetch: hub.fetch, hubRootKey: HUB_ROOT_KEY },
    { now: () => SIGNED_AT * 1000, ...extras },
  );
  const wrapper = ({ children }: { children: ReactNode }) => (
    <SessionEnvironmentContext value={() => env}>{children}</SessionEnvironmentContext>
  );
  return renderRouter(ROUTES, { initialUrl: url, wrapper });
}

const press = async (role: "button" | "link", name: string) =>
  fireEvent.press(await screen.findByRole(role, { name }));

async function createAccount() {
  await press("button", en["welcome.create"]);
  await putPhraseOff(en);
  await fireEvent.changeText(await screen.findByLabelText(en["profileForm.handle"]), "quill");
  await fireEvent.changeText(await screen.findByLabelText(en["profileForm.name"]), "Quill");
  await press("button", en["profileSetup.save"]);
}

it("shows an account's page and a post to a visitor, unsigned, and keeps nothing on the device", async () => {
  const hub = hubWithAuthor();
  const device = newDevice();
  const kept = [jest.spyOn(device.store, "set"), jest.spyOn(device.store, "replace")];
  await open(PAGE, hub, device);
  expect(await screen.findByText(TEXT)).toBeOnTheScreen();
  expect(screen.getByTestId("visitor-line")).toBeOnTheScreen();
  expect(screen.queryByTestId("like-control")).toBeNull();
  expect(screen.queryByTestId("follow-control")).toBeNull();
  await press("link", en["comments.open"]);
  expect(await screen.findByText(en["comments.emptyTitle"])).toBeOnTheScreen();
  expect(screen).toHavePathname(POST);
  expect(screen.getByText(TEXT)).toBeOnTheScreen();
  expect(screen.queryByTestId("comment-writer")).toBeNull();
  expect(hub.requests.filter((request) => request.signed)).toEqual([]);
  for (const write of kept) expect(write).not.toHaveBeenCalled();
});

it.each([
  ["an account's page", PAGE, "GET /profiles/aurelia"],
  ["a post", POST, "GET /posts/{post_id}"],
])("says that %s is for people who are signed in, without a retry", async (_, url, route) => {
  const hub = hubWithAuthor();
  hub.queue(route, problem(401, "sign_in_required"));
  await open(url, hub);
  expect(await screen.findByText(en["visitor.signedInOnly"])).toBeOnTheScreen();
  expect(screen.getByTestId("visitor-line")).toBeOnTheScreen();
  expect(screen.queryByRole("button", { name: en["common.tryAgain"] })).toBeNull();
});

it("leads back to the page a visitor read once they have an account, and never shows it as a visitor's to them again", async () => {
  const hub = hubWithAuthor();
  const device = newDevice();
  const first = await open(PAGE, hub, device);
  await press("link", "create an account");
  await screen.findByRole("heading", { name: en["welcome.title"] });
  expect(screen.queryByText(en["welcome.pageNeedsAccount"])).toBeNull();
  await createAccount();
  expect(await screen.findByText(TEXT)).toBeOnTheScreen();
  expect(screen).toHavePathname(PAGE);
  expect(screen.queryByTestId("visitor-line")).toBeNull();
  await first.unmount();

  // The next start, slow to read what this device holds, asks for the phrase first.
  const held = deferred<void>();
  const { store } = device;
  const before = hub.requests.length;
  let reads = 0;
  await open(PAGE, hub, device, {
    store: {
      get: async (key) => {
        reads += 1;
        await held.promise;
        return store.get(key);
      },
      set: (key, value) => store.set(key, value),
      delete: (key) => store.delete(key),
      replace: (key, expected, next) => store.replace(key, expected, next),
    },
  });
  expect(await screen.findByTestId("session-loading")).toBeOnTheScreen();
  // Drawn again with the core there and the store still silent, the page reads nothing.
  await waitFor(() => expect(reads).toBeGreaterThan(0));
  await act(async () => router.setParams({ account: AUTHOR }));
  expect(hub.requests).toHaveLength(before);
  await act(async () => held.resolve());
  await putPhraseOff(en);
  expect(await screen.findByText(TEXT)).toBeOnTheScreen();
  expect(screen.queryByTestId("visitor-line")).toBeNull();
});

it.each([
  ["a tab", "/explore"],
  ["a page over the tabs", "/following"],
])("says that %s needs an account, leads there, and forgets it at the sign-out", async (_, url) => {
  await open(url);
  expect(await screen.findByText(en["welcome.pageNeedsAccount"])).toBeOnTheScreen();
  await createAccount();
  await waitFor(() => expect(screen).toHavePathname(url));
  await act(() => router.navigate("/account"));
  await press("button", en["account.signOut"]);
  await confirmSignOut(en);
  await press("button", en["signedOut.remove"]);
  await press("button", en["signedOut.confirmRemove"]);
  await screen.findByRole("heading", { name: en["welcome.title"] });
  expect(screen.queryByText(en["welcome.pageNeedsAccount"])).toBeNull();
});
