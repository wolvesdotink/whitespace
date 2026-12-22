// The whole app with a session on a device in memory and a hub in memory:
// onboarding, the profile tab, the edit screen and sign-out, as a person
// walks through them.

import { loadCrypto, readAccountRecord, type WhitespaceCrypto } from "@whitespace/crypto";
import { png } from "@whitespace/crypto/test-png";
import { MESSAGES } from "@whitespace/i18n";
import { router } from "expo-router";
import { act, fireEvent, renderRouter, screen, waitFor } from "expo-router/testing-library";
import type { ReactNode } from "react";
import type { SessionEnvironment } from "../session/environment-types";
import { memoryProgress } from "../session/progress";
import { SessionEnvironmentContext } from "../session/SessionProvider";
import { type FakeHub, fakeHub, problem } from "../testing/fakeHub";
import { deferred } from "../testing/memoryApi";
import { nodePhotoEncoder } from "../testing/nodePhotos";
import { confirmSignOut, putPhraseOff, typePhrase } from "../testing/phrase";
import { ROUTES } from "../testing/routes";
import { environmentFor, newDevice, type TestDevice } from "../testing/session";

let mockLanguageTags: string[] = ["en-US"];

jest.mock("expo-localization", () => ({
  useLocales: () => mockLanguageTags.map((languageTag) => ({ languageTag })),
}));

// The welcome screen reads the operator's terms, which `legal.test.tsx` covers.
jest.mock("../legal/useLegalText", () => ({
  useLegalText: () => ({ state: { kind: "none" }, retry: () => {} }),
}));

let crypto: WhitespaceCrypto;
let hubRootKey: Uint8Array;

beforeAll(async () => {
  crypto = await loadCrypto();
  const root = crypto.generateRootKey();
  hubRootKey = root.verifyingKey;
  root.dispose();
});

const en = MESSAGES.en;
const de = MESSAGES.de;

async function renderApp(
  device: TestDevice,
  hub: FakeHub,
  {
    url = "/",
    tag = "en-US",
    environment,
  }: { url?: string; tag?: string; environment?: SessionEnvironment } = {},
) {
  mockLanguageTags = [tag];
  const env = environment ?? environmentFor(device, { fetch: hub.fetch, hubRootKey });
  const wrapper = ({ children }: { children: ReactNode }) => (
    <SessionEnvironmentContext value={() => env}>{children}</SessionEnvironmentContext>
  );
  return renderRouter(ROUTES, { initialUrl: url, wrapper });
}

const heading = (name: string) => screen.findByRole("heading", { name });
const button = (name: string) => screen.findByRole("button", { name });

/** The question before a sign-out of `@quill`, who has not kept the phrase. */
const QUESTION = `${en["account.confirm"].replace("{handle}", "\u2068@quill\u2069")} ${en["account.confirmDue"]}`;
/** The question that also gives up an unfinished post. */
const UNSENT = `${QUESTION} ${en["account.confirmUnsent"]}`;

/** Walks from the welcome screen to the profile setup. */
async function createAccount() {
  await fireEvent.press(await button(en["welcome.create"]));
  await putPhraseOff(en);
  await heading(en["profileSetup.title"]);
}

/** Onboarding ends on the home tab; this opens the profile tab. */
async function openProfile() {
  await fireEvent.press(await button("Profile, tab, 5 of 5"));
}

async function fillProfile(handle: string, name: string) {
  await fireEvent.changeText(await screen.findByLabelText(en["profileForm.handle"]), handle);
  await fireEvent.changeText(await screen.findByLabelText(en["profileForm.name"]), name);
  await fireEvent.press(await button(en["profileSetup.save"]));
}

it("creates an account, sets up the profile, shows it and signs out", async () => {
  const device = newDevice();
  const hub = fakeHub(crypto);
  await renderApp(device, hub);
  await heading(en["welcome.title"]);
  // The welcome screen shows no tabs.
  expect(screen.queryByRole("button", { name: /Home, tab/ })).toBeNull();

  await createAccount();
  await fillProfile("taken", "Quill");
  expect(await screen.findByText(en["profileForm.error.handleTaken"])).toBeOnTheScreen();

  await fillProfile("Quill.Fern", "Quill Fern");
  await heading(en["feed.emptyTitle"]);
  await openProfile();
  expect(await heading("Quill Fern")).toBeOnTheScreen();
  expect(screen.getByText("@quill.fern")).toBeOnTheScreen();
  expect(await screen.findByText("3 people follow you · You follow 1")).toBeOnTheScreen();
  expect(screen.getByText(en["ownProfile.numbersPrivate"])).toBeOnTheScreen();
  expect(await screen.findByText(en["timeline.emptyTitle"])).toBeOnTheScreen();

  await fireEvent.press(await button(en["ownProfile.account"]));
  await heading(en["account.title"]);
  expect(screen.getByRole("link", { name: en["legal.contact"] })).toBeOnTheScreen();
  await fireEvent.press(await button(en["account.signOut"]));
  // The confirmation asks first; its own button signs out.
  await confirmSignOut(en);
  await heading(en["signedOut.title"]);
  expect(hub.count("POST /identity/accounts/{account}/sign-outs")).toBe(1);

  await fireEvent.press(await button(en["signedOut.remove"]));
  await fireEvent.press(await button(en["signedOut.confirmRemove"]));
  await heading(en["welcome.title"]);
});

it("comes back to the recovery step after a restart", async () => {
  const device = newDevice();
  const hub = fakeHub(crypto);
  const first = await renderApp(device, hub);
  await fireEvent.press(await button(en["welcome.create"]));
  await heading(en["recovery.title"]);
  await first.unmount();
  await renderApp(device, hub);
  expect(await heading(en["recovery.title"])).toBeOnTheScreen();
});

it("shows a creation whose answer was lost and finishes it on request", async () => {
  const device = newDevice();
  const hub = fakeHub(crypto);
  // The first try at start loses its answer, and so does the automatic
  // resume of the next start.
  hub.queue("POST /identity/accounts", "lost");
  const first = await renderApp(device, hub);
  await fireEvent.press(await button(en["welcome.create"]));
  expect(await heading(en["pending.title"])).toBeOnTheScreen();
  expect(screen.getByText(en["pending.bodySent"])).toBeOnTheScreen();
  expect(await screen.findByText(en["problem.unreachable"])).toBeOnTheScreen();
  await first.unmount();

  hub.queue("POST /identity/accounts", "lost");
  await renderApp(device, hub);
  expect(await heading(en["pending.title"])).toBeOnTheScreen();
  await fireEvent.press(await button(en["pending.tryAgain"]));
  expect(await heading(en["recovery.title"])).toBeOnTheScreen();
});

it("starts over from an unfinished creation after asking", async () => {
  const hub = fakeHub(crypto);
  hub.queue("POST /identity/accounts", "lost");
  await renderApp(newDevice(), hub);
  await fireEvent.press(await button(en["welcome.create"]));
  await heading(en["pending.title"]);
  await fireEvent.press(await button(en["pending.startOver"]));
  expect(await screen.findByText(en["pending.confirmSent"])).toBeOnTheScreen();
  await fireEvent.press(await button(en["pending.confirmDiscard"]));
  expect(await heading(en["welcome.title"])).toBeOnTheScreen();
});

it("explains a refusal at creation without codes", async () => {
  const hub = fakeHub(crypto);
  hub.queue("POST /identity/reservations", problem(503, "unavailable"));
  await renderApp(newDevice(), hub);
  await fireEvent.press(await button(en["welcome.create"]));
  expect(await screen.findByText(en["problem.server"])).toBeOnTheScreen();
  expect(screen.queryByText(/503|unavailable/)).toBeNull();
  expect(await heading(en["welcome.title"])).toBeOnTheScreen();
});

it("takes the code of an invitation link to the hub, and tells a member that it is still good", async () => {
  const hub = fakeHub(crypto);
  // The app cannot read here that this hub asks for a code, so the hub says it.
  hub.queue("POST /identity/reservations", problem(403, "invitation_unknown"));
  hub.queue("POST /identity/reservations", problem(503, "busy"));
  const link = "/invitation#10AB-CDEF-GH23";
  await renderApp(newDevice(), hub, { url: link });
  await fireEvent.press(await button(en["welcome.create"]));
  expect(await screen.findByText(en["problem.invitation.unknown"])).toBeOnTheScreen();
  // Another error on the next try takes neither the field nor the code away.
  await fireEvent.press(await button(en["welcome.create"]));
  await waitFor(() => expect(screen.queryByText(en["problem.invitation.unknown"])).toBeNull());
  await button(en["welcome.create"]);
  expect(screen.getByLabelText(en["welcome.invitation"])).toHaveDisplayValue("10AB-CDEF-GH23");
  await createAccount();
  expect(hub.invitations).toEqual(Array(3).fill("10AB-CDEF-GH23"));
  await fillProfile("quill", "Quill");
  await button("Home, tab, 1 of 5");
  await act(async () => router.push(link));
  expect(await heading(en["invitation.title"])).toBeOnTheScreen();
  await fireEvent.press(screen.getByRole("link", { name: en["notFound.home"] }));
  expect(await button("Home, tab, 1 of 5")).toBeOnTheScreen();
});

it("keeps the device signed in when the hub does not take the sign-out", async () => {
  const device = newDevice();
  const hub = fakeHub(crypto);
  await renderApp(device, hub);
  await createAccount();
  await fillProfile("quill", "Quill");
  await openProfile();
  await heading("Quill");
  await fireEvent.press(await button(en["ownProfile.account"]));
  await heading(en["account.title"]);
  hub.queue("POST /identity/accounts/{account}/sign-outs", "lost");
  await fireEvent.press(await button(en["account.signOut"]));
  await confirmSignOut(en);
  expect(await screen.findByText(en["problem.unreachable"])).toBeOnTheScreen();
  expect(screen.getByRole("heading", { name: en["account.title"] })).toBeOnTheScreen();
  // Only a copy of a post that may still arrive offers to sign out anyway.
  expect(screen.queryByRole("button", { name: en["account.signOutAnyway"] })).toBeNull();
});

it("gives an unfinished post up before signing out, and stays signed in while a copy may still arrive", async () => {
  const device = newDevice();
  const hub = fakeHub(crypto);
  // A device clock the test sets: the hub's Date below is a minute later.
  const now = () => 1_800_000_000_000;
  await renderApp(device, hub, {
    environment: environmentFor(device, { fetch: hub.fetch, hubRootKey }, { now }),
  });
  await createAccount();
  await fillProfile("quill", "Quill");
  await heading(en["feed.emptyTitle"]);
  await act(() => router.navigate("/create"));
  hub.queue("PUT /posts/{post_id}", "lost");
  await fireEvent.changeText(await screen.findByLabelText(en["compose.label"]), "Maybe sent");
  await fireEvent.press(await button(en["compose.post"]));
  await screen.findByText(en["compose.wait.network"]);
  await act(() => router.navigate("/account"));
  await heading(en["account.title"]);
  await fireEvent.press(await button(en["account.signOut"]));
  expect(await screen.findByText(UNSENT)).toBeOnTheScreen();
  expect(screen.queryByText(QUESTION)).toBeNull();
  // The hub has no such post, by its clock 60 seconds after the copy left:
  // a copy may still arrive for 371 seconds after it.
  hub.queue("GET /posts/{post_id}", {
    ...problem(404, "post_not_found"),
    headers: { Date: "Fri, 15 Jan 2027 08:01:00 GMT" },
  });
  await confirmSignOut(en);
  expect(await screen.findByText(/Try again in 6 minutes\./)).toBeOnTheScreen();
  expect(screen.getByRole("heading", { name: en["account.title"] })).toBeOnTheScreen();
  expect(hub.count("POST /identity/accounts/{account}/sign-outs")).toBe(0);

  // Waiting is not the only way: the person may sign out now, and is told
  // what that means.
  expect(screen.getByText(en["account.signOutAnywayBody"])).toBeOnTheScreen();
  const asked = hub.count("GET /posts/{post_id}");
  await fireEvent.press(await button(en["account.signOutAnyway"]));
  expect(await screen.findByTestId("signed-out")).toBeOnTheScreen();
  expect(hub.count("POST /identity/accounts/{account}/sign-outs")).toBe(1);
  // Nothing more was given up: the post was left as it was.
  expect(hub.count("GET /posts/{post_id}")).toBe(asked);
});

it("gives up a post with photos that nothing signed yet before signing out", async () => {
  const device = newDevice();
  const hub = fakeHub(crypto);
  // The grant never comes back: the post waits with its copy made and
  // nothing signed or uploaded.
  const environment = environmentFor(
    device,
    {
      hubRootKey,
      fetch: async (input, init) => {
        if (input.includes("/media/grants")) throw new TypeError("offline");
        return hub.fetch(input, init);
      },
    },
    {
      pickPhotos: async () => [{ name: "hill.png", blob: new Blob([png(160, 120, 1)]) }],
      encodePhoto: nodePhotoEncoder(),
    },
  );
  await renderApp(device, hub, { environment });
  await createAccount();
  await fillProfile("quill", "Quill");
  await heading(en["feed.emptyTitle"]);
  await act(() => router.navigate("/create"));
  await fireEvent.press(await button(en["compose.addPhotos"]));
  await screen.findByLabelText("Photo 1 of 1, no description yet");
  await fireEvent.press(await button(en["compose.post"]));
  await screen.findByText(en["compose.wait.network"]);
  await act(() => router.navigate("/account"));
  await heading(en["account.title"]);
  await fireEvent.press(await button(en["account.signOut"]));
  expect(await screen.findByText(UNSENT)).toBeOnTheScreen();
  await confirmSignOut(en);
  expect(await heading(en["signedOut.title"])).toBeOnTheScreen();
  expect(hub.count("POST /identity/accounts/{account}/sign-outs")).toBe(1);
  // Nothing was registered or posted, so giving it up asked the hub nothing.
  expect(
    hub.requests.filter(
      (r) =>
        r.path.startsWith("/media") || (r.path.startsWith("/posts/") && r.path !== "/posts/feed"),
    ),
  ).toEqual([]);
});

it("closes the sign-out question when the post at stake ends while it is open", async () => {
  const device = newDevice();
  const hub = fakeHub(crypto);
  const answered = deferred<void>();
  const environment = environmentFor(device, {
    hubRootKey,
    fetch: async (input, init) => {
      if ((init.method ?? "GET").toUpperCase() === "PUT" && input.includes("/posts/")) {
        await answered.promise;
        // Published once and deleted since: nothing is left to send.
        const deleted = problem(409, "post_deleted");
        return new Response(JSON.stringify(deleted.body), {
          status: deleted.status,
          headers: { "Content-Type": "application/problem+json" },
        });
      }
      return hub.fetch(input, init);
    },
  });
  await renderApp(device, hub, { environment });
  await createAccount();
  await fillProfile("quill", "Quill");
  await heading(en["feed.emptyTitle"]);
  await act(() => router.navigate("/create"));
  await fireEvent.changeText(await screen.findByLabelText(en["compose.label"]), "In flight");
  await fireEvent.press(await button(en["compose.post"]));
  await act(() => router.navigate("/account"));
  await heading(en["account.title"]);
  await fireEvent.press(await button(en["account.signOut"]));
  expect(await screen.findByText(UNSENT)).toBeOnTheScreen();
  await act(async () => answered.resolve());
  await waitFor(() => expect(screen.queryByText(UNSENT)).toBeNull());
  // The question does not turn into the other one under the person's finger.
  expect(screen.queryByText(QUESTION)).toBeNull();
  expect(screen.getAllByRole("button", { name: en["account.signOut"] })).toHaveLength(1);
  await fireEvent.press(await button(en["account.signOut"]));
  expect(await screen.findByText(QUESTION)).toBeOnTheScreen();
  expect(hub.count("POST /identity/accounts/{account}/sign-outs")).toBe(0);
});

it("signs out from the profile step when the hub no longer accepts the device", async () => {
  const device = newDevice();
  const hub = fakeHub(crypto);
  await renderApp(device, hub);
  await createAccount();
  // The hub does not know this device's key, as after a forged
  // acknowledgement or a deleted account.
  hub.queue("PUT /profiles/me", problem(401, "wrong_signer"));
  await fillProfile("quill", "Quill");
  expect(await screen.findByText(en["problem.deviceNotAccepted"])).toBeOnTheScreen();
  // The notice itself leads to the account screen, which signs out.
  await fireEvent.press(await button(en["account.signOut"]));
  await heading(en["account.title"]);
  await fireEvent.press(await button(en["account.signOut"]));
  await confirmSignOut(en);
  expect(await heading(en["signedOut.title"])).toBeOnTheScreen();
  expect(hub.count("POST /identity/accounts/{account}/sign-outs")).toBe(1);
  // The device may hold the only copy of the words, so it offers them once more.
  await fireEvent.press(await button(en["account.phraseWrite"]));
  await typePhrase(en);
  await fireEvent.press(await button(en["recovery.finish"]));
  expect(await screen.findByText(en["welcome.signedOut"])).toBeOnTheScreen();
  expect(await readAccountRecord(device.store)).toBeNull();
});

it("edits the profile, with a bio, and shows it on the tab", async () => {
  const device = newDevice();
  const hub = fakeHub(crypto);
  await renderApp(device, hub);
  await createAccount();
  await fillProfile("quill", "Quill");
  await openProfile();
  await heading("Quill");
  await fireEvent.press(await button(en["ownProfile.edit"]));
  await heading(en["editProfile.title"]);
  expect(await screen.findByDisplayValue("quill")).toBeOnTheScreen();
  await fireEvent.changeText(screen.getByLabelText(en["profileForm.name"]), "Quill Fern");
  await fireEvent.changeText(screen.getByLabelText(en["profileForm.bio"]), "Walks.\nWrites.");
  await fireEvent.press(await button(en["editProfile.save"]));
  expect(await heading("Quill Fern")).toBeOnTheScreen();
  expect(await screen.findByText("Walks.\nWrites.")).toBeOnTheScreen();
});

it("checks the form before it sends anything", async () => {
  const hub = fakeHub(crypto);
  await renderApp(newDevice(), hub);
  await createAccount();
  const before = hub.count("PUT /profiles/me");
  await fillProfile("a", "   ");
  expect(await screen.findByText(en["profileForm.error.handleTooShort"])).toBeOnTheScreen();
  expect(screen.getByText(en["profileForm.error.nameEmpty"])).toBeOnTheScreen();
  expect(hub.count("PUT /profiles/me")).toBe(before);
});

it("shows the damaged screen and removes the record after asking", async () => {
  const device = newDevice();
  await device.store.set("account", new Uint8Array([1, 2, 3]));
  await renderApp(device, fakeHub(crypto));
  expect(await heading(en["damaged.title"])).toBeOnTheScreen();
  await fireEvent.press(await button(en["damaged.remove"]));
  await fireEvent.press(await button(en["damaged.confirmRemove"]));
  expect(await heading(en["welcome.title"])).toBeOnTheScreen();
});

it("walks through onboarding in German", async () => {
  const hub = fakeHub(crypto);
  await renderApp(newDevice(), hub, { tag: "de-DE" });
  await fireEvent.press(await button(de["welcome.create"]));
  await heading(de["recovery.title"]);
  await typePhrase(de);
  await fireEvent.press(await button(de["recovery.finish"]));
  expect(await heading(de["profileSetup.title"])).toBeOnTheScreen();
  await act(async () => {});
});

it("covers the tabs while the session loads, so they do not flash before onboarding", async () => {
  const device = newDevice();
  const hub = fakeHub(crypto);
  const environment = environmentFor(device, { fetch: hub.fetch, hubRootKey });
  if (environment.kind !== "available") throw new Error("unreachable");
  let release = () => {};
  const held = new Promise<void>((resolve) => {
    release = resolve;
  });
  await renderApp(device, hub, {
    environment: {
      ...environment,
      loadCore: async () => {
        await held;
        return environment.loadCore();
      },
    },
  });
  expect(await screen.findByText(en["profile.body"])).toBeOnTheScreen();
  // The tabs lie under the cover, hidden from screen readers.
  expect(screen.queryByRole("button", { name: /Home, tab/ })).toBeNull();
  release();
  expect(await heading(en["welcome.title"])).toBeOnTheScreen();
  expect(screen.queryByTestId("session-loading")).toBeNull();
});

it("keeps a link to a page while the session loads, and names no tab in the meantime", async () => {
  const device = newDevice();
  const hub = fakeHub(crypto);
  const environment = environmentFor(device, { fetch: hub.fetch, hubRootKey });
  if (environment.kind !== "available") throw new Error("unreachable");
  let release = () => {};
  const held = new Promise<void>((resolve) => {
    release = resolve;
  });
  const loading = {
    ...environment,
    loadCore: async () => {
      await held;
      return environment.loadCore();
    },
  };
  await renderApp(device, hub, { url: "/u/alice", environment: loading });
  expect(await screen.findByText(en["profile.body"])).toBeOnTheScreen();
  expect(screen).toHavePathname("/u/alice");
  // Under the cover, the page says what it waits for, and with a way back.
  const hidden = { includeHiddenElements: true };
  expect(screen.getByRole("heading", { name: en["loading.title"], ...hidden })).toBeTruthy();
  expect(screen.getByRole("button", { name: en["common.back"], ...hidden })).toBeTruthy();
  release();
  expect(await heading(en["welcome.title"])).toBeOnTheScreen();
});

it("names no tab while the session loads", async () => {
  const device = newDevice();
  const hub = fakeHub(crypto);
  const environment = environmentFor(device, { fetch: hub.fetch, hubRootKey });
  if (environment.kind !== "available") throw new Error("unreachable");
  const never = { ...environment, loadCore: () => new Promise<never>(() => {}) };
  await renderApp(device, hub, { environment: never });
  const hidden = { includeHiddenElements: true };
  expect(screen.getByRole("heading", { name: en["loading.title"], ...hidden })).toBeTruthy();
  expect(screen.queryByText("Your profile", hidden)).toBeNull();
});

it("shows the store's failure, with no way to create an account, and reads again on request", async () => {
  const device = newDevice();
  const hub = fakeHub(crypto);
  let failing = true;
  const store = device.store;
  const environment = environmentFor(
    device,
    { fetch: hub.fetch, hubRootKey },
    {
      store: {
        get: (name) =>
          failing
            ? Promise.reject(Object.assign(new Error("x"), { name: "StorageError" }))
            : store.get(name),
        set: (name, value) => store.set(name, value),
        delete: (name) => store.delete(name),
        replace: (name, expected, next) => store.replace(name, expected, next),
      },
    },
  );
  await renderApp(device, hub, { environment });
  expect(await heading(en["storeFailed.title"])).toBeOnTheScreen();
  expect(screen.queryByRole("button", { name: en["welcome.create"] })).toBeNull();
  failing = false;
  await fireEvent.press(await button(en["common.tryAgain"]));
  expect(await heading(en["welcome.title"])).toBeOnTheScreen();
});

describe("the profile step", () => {
  /** A profile the account made earlier, as the hub holds it. */
  function existingProfile(hub: FakeHub, account: string) {
    hub.profiles.set(account, {
      account,
      handle: "fern",
      display_name: "Fern",
      bio: "Walks.",
      created_at: 1,
      updated_at: 1,
      held_handles: [],
      next_handle_change_at: null,
    });
  }

  /** The account the hub created last. */
  function lastAccount(hub: FakeHub): string {
    const account = [...hub.created].at(-1);
    if (account === undefined) throw new Error("no account was created");
    return account;
  }

  /** A fetch that holds every read of the own profile until `release`. */
  function holdingProfileReads(hub: FakeHub) {
    const held: (() => void)[] = [];
    const fetch: typeof hub.fetch = async (url, init) => {
      if ((init.method ?? "GET") === "GET" && new URL(url).pathname === "/profiles/me") {
        await new Promise<void>((resolve) => held.push(resolve));
      }
      return hub.fetch(url, init);
    };
    return {
      fetch,
      release: () => {
        for (const resolve of held.splice(0)) resolve();
      },
    };
  }

  async function toProfileStep() {
    await fireEvent.press(await button(en["welcome.create"]));
    await heading(en["recovery.title"]);
    await typePhrase(en);
  }

  it("ends onboarding when the account already has a profile, and sends nothing", async () => {
    const hub = fakeHub(crypto);
    await renderApp(newDevice(), hub);
    await toProfileStep();
    existingProfile(hub, lastAccount(hub));
    await fireEvent.press(await button(en["recovery.finish"]));
    expect(await heading(en["feed.emptyTitle"])).toBeOnTheScreen();
    expect(screen.getByRole("button", { name: /Home, tab/ })).toBeOnTheScreen();
    expect(screen.queryByText(en["profileSetup.title"])).toBeNull();
    expect(hub.count("PUT /profiles/me")).toBe(0);
    expect(hub.profiles.get(lastAccount(hub))?.bio).toBe("Walks.");
  });

  it("shows no form when the read fails, and reads again on request", async () => {
    const hub = fakeHub(crypto);
    await renderApp(newDevice(), hub);
    await toProfileStep();
    hub.queue("GET /profiles/me", "lost");
    await fireEvent.press(await button(en["recovery.finish"]));
    expect(await screen.findByText(en["problem.unreachable"])).toBeOnTheScreen();
    expect(screen.queryByLabelText(en["profileForm.handle"])).toBeNull();
    expect(screen.queryByRole("button", { name: en["profileSetup.save"] })).toBeNull();
    expect(screen.queryByRole("button", { name: /Home, tab/ })).toBeNull();
    await fireEvent.press(await button(en["common.tryAgain"]));
    // The hub has no profile for the account: now the form shows.
    expect(await heading(en["profileSetup.title"])).toBeOnTheScreen();
    expect(hub.count("GET /profiles/me")).toBe(2);
  });

  it("offers to sign out when the read says the hub no longer accepts the device", async () => {
    const hub = fakeHub(crypto);
    await renderApp(newDevice(), hub);
    await toProfileStep();
    hub.queue("GET /profiles/me", problem(401, "wrong_signer"));
    await fireEvent.press(await button(en["recovery.finish"]));
    expect(await screen.findByText(en["problem.deviceNotAccepted"])).toBeOnTheScreen();
    expect(screen.getByRole("heading", { name: en["profileSetup.title"] })).toBeOnTheScreen();
    expect(screen.queryByLabelText(en["profileForm.handle"])).toBeNull();
    await fireEvent.press(await button(en["account.signOut"]));
    expect(await heading(en["account.title"])).toBeOnTheScreen();
  });

  it("shows the screen at once and no form to save while the read is slow", async () => {
    const device = newDevice();
    const hub = fakeHub(crypto);
    const holding = holdingProfileReads(hub);
    await renderApp(device, hub, {
      environment: environmentFor(device, { fetch: holding.fetch, hubRootKey }),
    });
    await toProfileStep();
    existingProfile(hub, lastAccount(hub));
    await fireEvent.press(await button(en["recovery.finish"]));
    // The frame, the step's heading and the line show before the hub answers.
    expect(await screen.findByText(en["profileSetup.checking"])).toBeOnTheScreen();
    expect(screen.getByRole("heading", { name: en["profileSetup.title"] })).toBeOnTheScreen();
    expect(screen.getByTestId("profile-setup")).toBeOnTheScreen();
    expect(screen.queryByLabelText(en["profileForm.handle"])).toBeNull();
    expect(screen.queryByRole("button", { name: en["profileSetup.save"] })).toBeNull();
    await act(async () => holding.release());
    expect(await heading(en["feed.emptyTitle"])).toBeOnTheScreen();
    expect(hub.count("PUT /profiles/me")).toBe(0);
  });

  it("walks an account whose step was lost from the recovery screen to the home tab", async () => {
    const device = newDevice();
    const hub = fakeHub(crypto);
    const first = await renderApp(device, hub);
    await createAccount();
    await fillProfile("fern", "Fern");
    await heading(en["feed.emptyTitle"]);
    await first.unmount();
    const account = lastAccount(hub);
    const profile = hub.profiles.get(account);
    if (profile === undefined) throw new Error("no profile was saved");
    hub.profiles.set(account, { ...profile, bio: "Walks." });

    // The site's local storage was cleared, IndexedDB was not.
    const cleared = { ...device, progress: memoryProgress() };
    await renderApp(cleared, hub);
    expect(await heading(en["recovery.title"])).toBeOnTheScreen();
    await typePhrase(en);
    await fireEvent.press(await button(en["recovery.finish"]));
    expect(await heading(en["feed.emptyTitle"])).toBeOnTheScreen();
    expect(hub.count("PUT /profiles/me")).toBe(1);
    expect(hub.profiles.get(account)?.bio).toBe("Walks.");
    expect(cleared.progress.get(account)).toBe("done");
  });
});
