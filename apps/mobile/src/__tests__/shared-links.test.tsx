// A shared address on a device without an account, through the whole app:
// what a visitor reads, what it leaves behind, and where an account made
// from there leads. The hub's answers are signed as the real hub signs them.

import { loadCrypto, type WhitespaceCrypto } from "@whitespace/crypto";
import { MESSAGES } from "@whitespace/i18n";
import { router } from "expo-router";
import { act, fireEvent, screen, waitFor } from "expo-router/testing-library";
import { Linking, StyleSheet } from "react-native";
import { NO_PUSH, type PushPlatform } from "../push/push";
import type { SessionChannel } from "../session/environment-types";
import {
  createAccount,
  fillProfile,
  finishProfile,
  keepWords,
  openAppAt,
  press,
} from "../testing/app";
import { type FakeHub, fakeHub, problem } from "../testing/fakeHub";
import { deferred } from "../testing/memoryApi";
import { confirmSignOut, putPhraseOff, typePhrase } from "../testing/phrase";
import { PHONE } from "../testing/screens";
import {
  environmentFor,
  memoryChannels,
  newDevice,
  startedController,
  type TestDevice,
} from "../testing/session";
import {
  AUTHOR,
  HUB_ROOT_KEY,
  ROOT_KEY_STATEMENT,
  SIGNED_AT,
  signedPage,
  TEXT,
} from "../testing/signedPosts";

// Each test walks the whole app through many screens: under two seconds on
// a quiet machine, and close to Jest's limit of five beside other work.
jest.setTimeout(20_000);

jest.mock("expo-localization", () => ({ useLocales: () => [{ languageTag: "en-US" }] }));
jest.mock("../collaborations/offered", () => ({ COLLABORATIONS_OFFERED: true }));
jest.mock("../legal/useLegalText", () => ({
  useLegalText: () => ({ state: { kind: "none" }, retry: () => {} }),
}));

const en = MESSAGES.en;
const PAGE = "/u/aurelia";
const BY_ACCOUNT = "GET /profiles/by-account/{account}";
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
    removed_fields: [],
    next_handle_change_at: null,
  });
  return hub;
}

function open(
  url: string,
  hub = hubWithAuthor(),
  device = newDevice(),
  channel: SessionChannel = memoryChannels().open(),
  push: PushPlatform = NO_PUSH,
) {
  return openAppAt(url, environmentOf(hub, device, channel, push));
}

const environmentOf = (hub: FakeHub, device: TestDevice, channel: SessionChannel, push = NO_PUSH) =>
  environmentFor(
    device,
    { fetch: hub.fetch, hubRootKey: HUB_ROOT_KEY },
    { now: () => SIGNED_AT * 1000, channel, push },
  );

it.each([
  ["an account's page", PAGE, "GET /profiles/aurelia"],
  ["the account behind an old handle", `/u/old.name?account=${AUTHOR}`, BY_ACCOUNT],
  ["what an account published", PAGE, "GET /posts/by-account/{account}"],
  ["a post", POST, "GET /posts/{post_id}"],
])("says that %s is for people who are signed in, without a retry", async (_, url, route) => {
  const hub = hubWithAuthor();
  hub.queue(route, problem(401, "sign_in_required"));
  await open(url, hub);
  expect(await screen.findByText(en["visitor.signedInOnly"])).toBeOnTheScreen();
  expect(screen.getByTestId("visitor-line")).toBeOnTheScreen();
  expect(screen.queryByRole("button", { name: en["common.tryAgain"] })).toBeNull();
});

it("asks nobody for an account who comes from the page that stops a way back", async () => {
  await open("/stop", hubWithAuthor());
  await screen.findByText(en["stop.noLink"]);
  await press("button", en["common.back"]);
  expect(await screen.findByRole("heading", { name: en["welcome.title"] })).toBeOnTheScreen();
  expect(screen.queryByText(en["welcome.pageNeedsAccount"])).toBeNull();
});

it("leads a visitor to who supports an account, without a signature", async () => {
  const hub = hubWithAuthor();
  const other = "d".repeat(32);
  const author = hub.profiles.get(AUTHOR);
  if (author) hub.profiles.set(other, { ...author, account: other, display_name: "Mira" });
  const supporters = { status: 200, body: { accounts: [other], next_cursor: null } };
  hub.queue("GET /payments/supporters/{account}", supporters, supporters, supporters);
  const first = await open(PAGE, hub);
  await press("link", en["money.supporters.title"]);
  expect(await screen.findByTestId("supporter")).toHaveTextContent(/^Mira/);
  expect(screen).toHavePathname(`/supporters/${AUTHOR}`);
  expect(hub.requests.filter((request) => request.signed)).toEqual([]);
  await first.unmount();

  await open(`/supporters/${AUTHOR}`, hub);
  expect(await screen.findByTestId("supporter")).toBeOnTheScreen();
  await press("button", en["common.back"]);
  expect(await screen.findByRole("heading", { name: en["welcome.title"] })).toBeOnTheScreen();
  expect(screen.queryByText(en["welcome.pageNeedsAccount"])).toBeNull();
});

it("offers no report of a profile the form could not find", async () => {
  const hub = hubWithAuthor();
  hub.queue("GET /profiles/aurelia", problem(401, "sign_in_required"));
  await open(PAGE, hub);
  expect(await screen.findByText(en["visitor.signedInOnly"])).toBeOnTheScreen();
  expect(screen.queryByRole("link", { name: en["visitor.report"] })).toBeNull();
});

it("shows a visitor an account's page and a post, keeps nothing of it, and leads back once they have an account", async () => {
  const hub = hubWithAuthor();
  const device = newDevice();
  const kept = [jest.spyOn(device.store, "set"), jest.spyOn(device.store, "replace")];
  const first = await open(PAGE, hub, device);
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

  await press("link", "create an account");
  await createAccount(en);
  await finishProfile(en, "quill", "Quill");
  expect(await screen.findByTestId("comment-writer")).toBeOnTheScreen();
  expect(screen).toHavePathname(POST);
  await first.unmount();

  // The next start, slow to read what this device holds, never takes them for a visitor.
  const held = deferred<void>();
  const get = device.store.get.bind(device.store);
  const reads = jest.spyOn(device.store, "get").mockImplementation(async (key) => {
    await held.promise;
    return get(key);
  });
  const before = hub.requests.length;
  await open(PAGE, hub, device);
  await waitFor(() => expect(reads).toHaveBeenCalled());
  await act(async () => router.setParams({ account: AUTHOR }));
  expect(hub.requests).toHaveLength(before);
  await act(async () => held.resolve());
  await putPhraseOff(en);
  expect(await screen.findByText(TEXT)).toBeOnTheScreen();
  expect(screen.queryByTestId("visitor-line")).toBeNull();
});

it.each([
  ["a tab", "/explore", en["explore.empty"]],
  [
    "an organisation's public page",
    `/organisation-page/${"0f".repeat(16)}`,
    en["organisationPage.missing"],
  ],
])("says that %s needs an account, and leads there", async (_, url, shown) => {
  await open(url);
  expect(await screen.findByText(en["welcome.pageNeedsAccount"])).toBeOnTheScreen();
  await createAccount(en);
  await finishProfile(en, "quill", "Quill");
  expect(await screen.findByText(shown)).toBeOnTheScreen();
  expect(screen).toHavePathname(url);
});

it.each([
  `/organisation-page/${"0f".repeat(16)}`,
  `/project-page/${"0f".repeat(16)}`,
  `/account-stories/${AUTHOR}?story=01${"ab".repeat(32)}`,
])("offers a stranger the report of %s, with its address filled in", async (url) => {
  Object.assign(process.env, { EXPO_PUBLIC_WEB_APP_URL: "https://app.example.org" });
  await open(url);
  await press("link", en["visitor.report"]);
  expect(await screen.findByLabelText(en["openReport.address"])).toHaveDisplayValue(
    `https://app.example.org${url}`,
  );
});

it("says that the deletion needs an account, promises no way there, and leads home", async () => {
  await open("/delete-account");
  expect(await screen.findByText(en["welcome.formNeedsAccount"])).toBeOnTheScreen();
  expect(screen.queryByRole("link", { name: en["visitor.report"] })).toBeNull();
  await createAccount(en);
  await finishProfile(en, "quill", "Quill");
  expect(await screen.findByText(en["feed.emptyTitle"])).toBeOnTheScreen();
  expect(screen).toHavePathname("/");
});

it("forgets the page once the visitor goes back from it, and once a session ends during onboarding", async () => {
  await open("/following");
  await createAccount(en);
  await act(() => router.navigate("/account"));
  await press("button", en["account.signOut"]);
  await confirmSignOut(en);
  await press("button", en["signedOut.remove"]);
  await press("button", en["signedOut.confirmRemove"]);
  await screen.findByRole("heading", { name: en["welcome.title"] });
  expect(screen.queryByText(en["welcome.pageNeedsAccount"])).toBeNull();

  await act(() => router.replace(PAGE));
  await screen.findByText(TEXT);
  await press("button", en["common.back"]);
  await createAccount(en);
  await finishProfile(en, "quill", "Quill");
  await waitFor(() => expect(screen).toHavePathname("/"));
});

it("gives the reason instead of a visitor's page when another tab ends the session", async () => {
  const hub = hubWithAuthor();
  const device = newDevice();
  const channels = memoryChannels();
  await open(PAGE, hub, device, channels.open());
  await press("link", "create an account");
  await createAccount(en);
  await keepWords(en, "quill", "Quill");
  await screen.findByTestId("follow-control");
  const other = await startedController(environmentOf(hub, device, channels.open()));
  await act(() => other.signOut());
  expect(await screen.findByTestId("welcome-ended")).toBeOnTheScreen();
  expect(screen.queryByTestId("visitor-line")).toBeNull();
  other.dispose();
});

it("keeps a link that reaches the running app while the 24 words are still to confirm", async () => {
  Object.assign(process.env, { EXPO_PUBLIC_WEB_APP_URL: "https://app.example.org" });
  const links = jest.spyOn(Linking, "addEventListener");
  const hub = hubWithAuthor();
  hub.askForAccount({ started_at: 1, opens_at: 2, ends_at: 3 });
  await open("/", hub);
  await createAccount(en);
  await fillProfile(en, "quill", "Quill");
  await screen.findByTestId("recovery");
  // Whoever takes the account over does not wait for the words.
  expect(await screen.findByTestId("takeover")).toBeOnTheScreen();
  await act(async () => {
    for (const [, opened] of links.mock.calls) opened({ url: `https://app.example.org${PAGE}` });
  });
  await typePhrase(en);
  await press("button", en["recovery.finish"]);
  expect(await screen.findByText(TEXT)).toBeOnTheScreen();
  expect(screen).toHavePathname(PAGE);
});

describe("on a device with an account", () => {
  /** Makes an account that kept its words, then starts the app again at `url`. */
  async function reload(url: string, push?: PushPlatform) {
    const hub = hubWithAuthor();
    const device = newDevice();
    const first = await open("/", hub, device);
    await createAccount(en);
    await keepWords(en, "quill", "Quill");
    await screen.findByText(en["feed.emptyTitle"]);
    await first.unmount();
    await open(url, hub, device, undefined, push);
  }

  it.each([
    ["/export-data", en["exportData.title"]],
    ["/inbox", en["notifications.title"]],
    ["/your-organisations", en["organisations.title"]],
    ["/working-together", en["collaborations.title"]],
  ])("a reload of %s opens it again, with the way back to the account", async (url, title) => {
    await reload(url);
    expect(await screen.findByRole("heading", { name: title })).toBeOnTheScreen();
    expect(screen).toHavePathname(url);
    await press("button", en["common.back"]);
    expect(await screen.findByRole("heading", { name: en["account.title"] })).toBeOnTheScreen();
  });

  it.each([
    ["/edit-profile", "profile-name"],
    ["/new-story", "story-writer"],
    ["/new-recovery-words", "replace-words"],
    [`/report/profile/${AUTHOR}`, "report"],
    ["/ask/aurelia", "ask-title"],
    [`/report/request/${AUTHOR}`, "report"],
  ])("a reload of the form %s opens it again", async (url, form) => {
    await reload(url);
    expect(await screen.findByTestId(form)).toBeOnTheScreen();
    expect(screen).toHavePathname(url);
  });

  it.each([
    ["the deletion", "/delete-account"],
    // This build has the requests to work together, and no messages.
    ["the messages about a request", `/request-messages/${"1".repeat(32)}`],
  ])("a reload of %s lands on the home tab", async (_, url) => {
    await reload(url);
    expect(await screen.findByText(en["feed.emptyTitle"])).toBeOnTheScreen();
    expect(screen).toHavePathname("/");
  });

  it("leaves the top edge of the phone free once, with a notice above the screen and without", async () => {
    await reload("/export-data", { ...NO_PUSH, permission: async () => "default" });
    await screen.findByTestId("push-offer");
    const [edges] = screen.container.queryAll((view) => "onInsetsChange" in view.props);
    if (edges === undefined) throw new Error("nothing reads the edges");
    await fireEvent(edges, "insetsChange", { nativeEvent: PHONE });
    const top = () => {
      const tops = screen
        .getByTestId("export-data")
        .queryAll((view) => "contentContainerStyle" in view.props)
        .map((list) => StyleSheet.flatten(list.props["contentContainerStyle"]).paddingTop);
      return tops.find((space) => space !== undefined);
    };
    const below = top();
    await press("button", en["push.later"]);
    expect(top()).toBe(PHONE.insets.top + below);
  });
});
