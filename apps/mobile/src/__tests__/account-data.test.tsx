// The export and the deletion as a person reaches them: the whole app with a
// session on a device in memory and a hub in memory. The export screen's
// saved state needs an export that opens: it runs with an account API in
// memory at the end, and against the real hub in `flow.hub.test.tsx`.

import { createApiClient } from "@whitespace/api-client";
import { loadCrypto, readAccountRecord, type WhitespaceCrypto } from "@whitespace/crypto";
import type { OpenedPasskey } from "@whitespace/crypto/passkey";
import { MESSAGES } from "@whitespace/i18n";
import { router } from "expo-router";
import { act, fireEvent, renderRouter, screen, waitFor, within } from "expo-router/testing-library";
import { type ReactNode, useState } from "react";
import { AccessibilityInfo, AppState } from "react-native";
import { DeleteScreen, typedMatches } from "../account/DeleteScreen";
import { ExportScreen } from "../account/ExportScreen";
import { isolate } from "../i18n/isolate";
import { organisationsApi } from "../organisations/api";
import type { ExportFile } from "../session/accountExport";
import type { Outcome, SessionState } from "../session/controller";
import { SessionEnvironmentContext } from "../session/SessionProvider";
import { StoryArchive } from "../state/storyArchive";
import { STOP_PATH } from "../stop/token";
import { type FakeHub, fakeHub, problem } from "../testing/fakeHub";
import { deferred, memoryApi, OWN, refused } from "../testing/memoryApi";
import { confirmSignOut, putPhraseOff } from "../testing/phrase";
import { ROUTES } from "../testing/routes";
import { renderScreens } from "../testing/screens";
import {
  type EnvironmentExtras,
  environmentFor,
  newDevice,
  type TestDevice,
} from "../testing/session";

// Each test walks the whole app through many screens: under two seconds on
// a quiet machine, and over Jest's limit of five beside other work.
jest.setTimeout(20_000);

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

type SignedIn = Extract<SessionState, { status: "signed_in" }>;

const en = MESSAGES.en;
const de = MESSAGES.de;

async function renderApp(
  device: TestDevice,
  hub: FakeHub,
  { tag = "en-US", extras = {} }: { tag?: string; extras?: EnvironmentExtras } = {},
) {
  mockLanguageTags = [tag];
  const env = environmentFor(device, { fetch: hub.fetch, hubRootKey }, extras);
  const wrapper = ({ children }: { children: ReactNode }) => (
    <SessionEnvironmentContext value={() => env}>{children}</SessionEnvironmentContext>
  );
  return renderRouter(ROUTES, { initialUrl: "/", wrapper });
}

const heading = (name: string) => screen.findByRole("heading", { name });
const button = (name: string) => screen.findByRole("button", { name });

/** Creates an account, with a profile unless `handle` is null, and opens its account screen. */
async function accountScreen(
  handle: string | null,
  { tag = "en-US", extras = {} }: { tag?: string; extras?: EnvironmentExtras } = {},
) {
  const device = newDevice();
  const hub = fakeHub(crypto);
  await renderApp(device, hub, { tag, extras });
  const m = tag.startsWith("de") ? de : en;
  await fireEvent.press(await button(m["welcome.create"]));
  await heading(m["profileSetup.title"]);
  if (handle === null) {
    // Profile setup offers the account screen before there is a profile.
    await fireEvent.press(await button(m["account.title"]));
  } else {
    await fireEvent.changeText(await screen.findByLabelText(m["profileForm.handle"]), handle);
    await fireEvent.changeText(await screen.findByLabelText(m["profileForm.name"]), "Quill");
    await fireEvent.press(await button(m["profileSetup.save"]));
    await putPhraseOff(m);
    await fireEvent.press(await screen.findByRole("button", { name: /^(Profile|Profil), Tab/i }));
    await fireEvent.press(await button(m["ownProfile.account"]));
  }
  await heading(m["account.title"]);
  return { device, hub };
}

/** The texts a screen reader announces as alerts, in the order of the screen. */
function alertTexts(): string[] {
  return screen.getAllByRole("alert").map((alert) => {
    const { children }: { children?: unknown } = alert.props;
    return typeof children === "string" ? children : "";
  });
}

async function openDeletion(m = en) {
  await fireEvent.press(await button(m["account.delete"]));
  await heading(m["deleteAccount.title"]);
  await fireEvent.press(await button(m["deleteAccount.delete"]));
}

it("looks again whether somebody asks for the account after the page of the link in the mail", async () => {
  const { hub } = await accountScreen("quill");
  hub.askForAccount({ started_at: 1, opens_at: 2, ends_at: 3 });
  await act(async () => {
    for (const [, changed] of jest.mocked(AppState.addEventListener).mock.calls) changed("active");
  });
  expect(await screen.findByTestId("takeover")).toBeOnTheScreen();
  await act(() => router.push(STOP_PATH));
  expect(screen.getByTestId("takeover")).toBeOnTheScreen();
  hub.askForAccount(null);
  await act(() => router.back());
  await waitFor(() => expect(screen.queryByTestId("takeover")).toBeNull());
});

it("a blocked device shows that in place of the app, until the block is lifted or it signs out", async () => {
  const { device, hub } = await accountScreen("quill");
  const toFront = () =>
    act(async () => {
      for (const [, changed] of jest.mocked(AppState.addEventListener).mock.calls)
        changed("active");
    });
  hub.pause(1_800_000_000);
  await toFront();
  expect(await screen.findByText(en["stopped.blocked"])).toBeOnTheScreen();
  expect(screen.getByText(en["stopped.blockedWayBack"])).toBeOnTheScreen();
  // Nothing of the app is left for a screen reader.
  expect(screen.queryByRole("heading", { name: en["account.title"] })).toBeNull();
  // It created the account, so it is not new and can replace the words.
  await fireEvent.press(await button(en["replace.title"]));
  await heading(en["replace.title"]);
  await fireEvent.press(await button(en["common.back"]));
  expect(await screen.findByText(en["stopped.blocked"])).toBeOnTheScreen();
  // Whoever a thief blocked still stops what the thief asked for.
  await act(() => router.push(STOP_PATH));
  expect(await heading(en["stop.title"])).toBeOnTheScreen();
  expect(screen.queryByText(en["stopped.blocked"])).toBeNull();
  await fireEvent.press(await button(en["common.back"]));
  expect(await screen.findByText(en["stopped.blocked"])).toBeOnTheScreen();
  hub.pause(null);
  await toFront();
  expect(await heading(en["account.title"])).toBeOnTheScreen();
  expect(screen.queryByText(en["stopped.blocked"])).toBeNull();
  hub.pause(1_800_000_000);
  await toFront();
  await fireEvent.press(await button(en["account.signOut"]));
  await heading(en["signedOut.title"]);
  expect(await readAccountRecord(device.store)).toMatchObject({ state: "signed_out" });
});

it("says before a deletion and a sign-out that the stories on this device go", async () => {
  const { device } = await accountScreen("quill");
  const account = (await readAccountRecord(device.store))?.account ?? "";
  const archive = new StoryArchive(account, device.archive);
  await archive.turn(true);
  const kept = { at: 1, text: "Fog.", language: null, paidPartnership: false, photo: null };
  await archive.keep({ ...kept, id: "a" }, async () => new Uint8Array());
  await openDeletion();
  const goes = en["account.confirmKept"];
  const asked = await screen.findByTestId("confirm-question");
  expect(asked).toHaveTextContent(`${en["deleteAccount.confirm"]} ${goes}`);
  await fireEvent.press(await button(en["common.cancel"]));
  await fireEvent.press(await button(en["common.back"]));
  await fireEvent.press(await button(en["account.signOut"]));
  expect(await screen.findByTestId("confirm-question")).toHaveTextContent(
    `${en["account.confirm"]} ${goes} ${en["account.confirmDue"]}`,
  );
});

describe("deleting the account", () => {
  it("asks for the handle, deletes, and ends on the signed-out screen", async () => {
    const { device, hub } = await accountScreen("quill");
    await openDeletion();
    expect(screen.getByText(en["deleteAccount.confirm"])).toBeOnTheScreen();
    const field = await screen.findByLabelText(
      en["deleteAccount.typeHandle"].replace("{handle}", "\u2068@quill\u2069"),
    );
    const confirm = () => screen.getByRole("button", { name: en["deleteAccount.confirmDelete"] });
    expect(confirm()).toBeDisabled();
    await fireEvent.changeText(field, "quil");
    expect(confirm()).toBeDisabled();
    await fireEvent.press(confirm());
    expect(hub.deleted.size).toBe(0);

    await fireEvent.changeText(field, " @Quill ");
    expect(confirm()).toBeEnabled();
    await fireEvent.press(confirm());
    await heading(en["signedOut.deletionTitle"]);
    expect(screen.getByText(en["signedOut.deletionBody"])).toBeOnTheScreen();
    expect(screen.queryByText(en["signedOut.title"])).toBeNull();
    expect(hub.deleted.size).toBe(1);
    expect((await readAccountRecord(device.store))?.state).toBe("signed_out");
  });

  it("says from which day a new device can, and offers no button", async () => {
    const { hub } = await accountScreen("quill");
    hub.countAsNewUntil(1_799_150_400);
    await fireEvent.press(await button(en["account.delete"]));
    expect(await screen.findByText(/January 5, 2027/)).toBeOnTheScreen();
    expect(screen.queryByRole("button", { name: en["deleteAccount.delete"] })).toBeNull();
  });

  it("asks for the word when the account has no profile", async () => {
    const { hub } = await accountScreen(null);
    await openDeletion();
    const field = await screen.findByLabelText(
      en["deleteAccount.typeWord"].replace("{word}", en["deleteAccount.word"]),
    );
    await fireEvent.changeText(field, "Delete");
    await fireEvent.press(screen.getByRole("button", { name: en["deleteAccount.confirmDelete"] }));
    await heading(en["signedOut.deletionTitle"]);
    expect(hub.deleted.size).toBe(1);
  });

  it("asks for the word when the profile does not load", async () => {
    const { hub } = await accountScreen("quill");
    hub.queue("GET /profiles/me", problem(503, "unavailable"));
    await openDeletion();
    expect(
      await screen.findByLabelText(
        en["deleteAccount.typeWord"].replace("{word}", en["deleteAccount.word"]),
      ),
    ).toBeOnTheScreen();
  });

  it("asks for the German word in German", async () => {
    await accountScreen(null, { tag: "de-DE" });
    await openDeletion(de);
    const field = await screen.findByLabelText(
      de["deleteAccount.typeWord"].replace("{word}", de["deleteAccount.word"]),
    );
    await fireEvent.changeText(field, "löschen");
    expect(screen.getByRole("button", { name: de["deleteAccount.confirmDelete"] })).toBeEnabled();
  });

  it("says that a lost answer may have deleted the account, and deletes on a retry", async () => {
    const { hub } = await accountScreen("quill");
    hub.queue("POST /identity/accounts/{account}/deletion", "lost");
    await openDeletion();
    await fireEvent.changeText(await screen.findByLabelText(/Type your handle/), "quill");
    await fireEvent.press(screen.getByRole("button", { name: en["deleteAccount.confirmDelete"] }));
    expect(await screen.findByText(en["deleteAccount.unknown"])).toBeOnTheScreen();
    expect(screen.getByText(en["problem.unreachable"])).toBeOnTheScreen();
    await fireEvent.press(screen.getByRole("button", { name: en["deleteAccount.confirmDelete"] }));
    await heading(en["signedOut.deletionTitle"]);
  });

  it("says that the hub is busy with the account, and that nothing was deleted", async () => {
    const { hub } = await accountScreen("quill");
    hub.queue("POST /identity/accounts/{account}/deletion", problem(409, "account_busy"));
    await openDeletion();
    await fireEvent.changeText(await screen.findByLabelText(/Type your handle/), "quill");
    await fireEvent.press(screen.getByRole("button", { name: en["deleteAccount.confirmDelete"] }));
    expect(await screen.findByText(en["problem.accountBusy"])).toBeOnTheScreen();
    expect(screen.queryByText(en["deleteAccount.unknown"])).toBeNull();
    expect(hub.count("POST /identity/accounts/{account}/deletion")).toBe(1);
  });

  it("announces what happened when the hub cannot be reached, and deletes nothing", async () => {
    const { hub, device } = await accountScreen("quill");
    hub.queue("POST /identity/accounts/{account}/deletion", "lost");
    await openDeletion();
    await fireEvent.changeText(await screen.findByLabelText(/Type your handle/), "quill");
    await fireEvent.press(screen.getByRole("button", { name: en["deleteAccount.confirmDelete"] }));
    await waitFor(() =>
      expect(alertTexts()).toEqual([
        en["problem.unreachable"],
        en["deleteAccount.unknown"],
        en["deleteAccount.confirm"],
      ]),
    );
    expect(hub.deleted.size).toBe(0);
    expect((await readAccountRecord(device.store))?.state).toBe("finalized");
  });

  it("sends one deletion when the person taps twice", async () => {
    const { hub } = await accountScreen("quill");
    let answer = () => {};
    hub.queue("POST /identity/accounts/{account}/deletion", {
      wait: new Promise<void>((resolve) => {
        answer = resolve;
      }),
    });
    await openDeletion();
    await fireEvent.changeText(await screen.findByLabelText(/Type your handle/), "quill");
    const confirm = screen.getByRole("button", { name: en["deleteAccount.confirmDelete"] });
    await fireEvent.press(confirm);
    await fireEvent.press(
      await screen.findByRole("button", { name: en["deleteAccount.deleting"] }),
    );
    answer();
    await heading(en["signedOut.deletionTitle"]);
    expect(hub.count("POST /identity/accounts/{account}/deletion")).toBe(1);
  });

  it("does not show a sign-out's problem as the deletion's", async () => {
    const { hub } = await accountScreen("quill");
    hub.queue("POST /identity/accounts/{account}/sign-outs", "lost");
    await fireEvent.press(await button(en["account.signOut"]));
    await confirmSignOut(en);
    expect(await screen.findByText(en["problem.unreachable"])).toBeOnTheScreen();
    await openDeletion();
    expect(screen.queryByText(en["problem.unreachable"])).toBeNull();
  });

  it("names the deletion, not a sign-out, on the account screen while it runs", async () => {
    const { hub } = await accountScreen("quill");
    const held = deferred<void>();
    hub.queue("POST /identity/accounts/{account}/deletion", { wait: held.promise });
    await openDeletion();
    await fireEvent.changeText(
      await screen.findByLabelText(
        en["deleteAccount.typeHandle"].replace("{handle}", "\u2068@quill\u2069"),
      ),
      "quill",
    );
    await fireEvent.press(screen.getByRole("button", { name: en["deleteAccount.confirmDelete"] }));
    expect(await button(en["deleteAccount.deleting"])).toBeDisabled();
    await fireEvent.press(screen.getByRole("button", { name: en["common.back"] }));
    await heading(en["account.title"]);
    expect(await button(en["account.deleting"])).toBeDisabled();
    expect(screen.queryByText(en["account.signingOut"])).toBeNull();
    expect(screen.queryByText(en["account.signOut"])).toBeNull();
    await act(async () => held.resolve());
    expect(hub.deleted.size).toBe(1);
  });

  it("offers the export first", async () => {
    await accountScreen("quill");
    await fireEvent.press(await button(en["account.delete"]));
    expect(screen.getByText(en["deleteAccount.exportFirst"])).toBeOnTheScreen();
    await fireEvent.press(await button(en["deleteAccount.delete"]));
    await fireEvent.changeText(await screen.findByTestId("delete-confirm-field"), "quill");
    await fireEvent.press(await button(en["account.export"]));
    await heading(en["exportData.title"]);
    // The screen below keeps no question with typed words in it.
    expect(
      screen.queryByTestId("delete-confirm-field", { includeHiddenElements: true }),
    ).toBeNull();
  });

  it("starts every question afresh, also when another tab confirmed the phrase", async () => {
    const { api, forgetKey } = memoryApi({ holdsRootKey: true });
    let change: (next: Partial<SignedIn>) => void = () => {};
    const index = () => {
      const [state, setState] = useState<SignedIn>({
        ...{ status: "signed_in", record: "r", account: "a", step: "done", phraseDue: true },
        ...{ api, storageKept: null, busy: null, problem: null },
      });
      change = (next) => setState({ ...state, ...next });
      return <DeleteScreen state={state} onDelete={async () => {}} />;
    };
    await renderScreens(api, { index });
    await fireEvent.press(await button(en["deleteAccount.delete"]));
    await fireEvent.changeText(await screen.findByTestId("delete-confirm-field"), "delete");
    await act(async () => {
      forgetKey();
      change({ phraseDue: false });
    });
    expect(screen.queryByTestId("confirm")).toBeNull();

    await fireEvent.press(await button(en["deleteAccount.delete"]));
    expect(screen.getByTestId("phrase")).toHaveProp("value", "");
    await fireEvent.changeText(screen.getByTestId("phrase"), "wrong words");
    await fireEvent.press(await button(en["deleteAccount.confirmDelete"]));
    await act(async () => change({ problem: { kind: "phrase", fault: { kind: "wrong_count" } } }));
    expect(screen.getByText(en["signIn.error.wrong_count"])).toBeOnTheScreen();
    await fireEvent.press(await button(en["common.cancel"]));
    await fireEvent.press(await button(en["deleteAccount.delete"]));
    expect(screen.getByTestId("phrase")).toHaveProp("value", "");
    expect(screen.queryByText(en["signIn.error.wrong_count"])).toBeNull();
  });
});

it("deletes the account with a passkey, whose sheet the last button opens", async () => {
  const passkey = {
    ...{ id: "p", credentialId: new Uint8Array([7]), name: "iPhone", madeAt: 0, opened: true },
    ...{ takenAt: null, takenBy: null },
  };
  const memory = memoryApi({ passkeys: [passkey] });
  const { api } = memory;
  const onDelete = jest.fn();
  const state: SignedIn = {
    ...{ status: "signed_in", record: "r", account: "a", step: "done", phraseDue: false },
    ...{ api, storageKept: null, busy: null, problem: null },
  };
  await renderScreens(api, { index: () => <DeleteScreen state={state} onDelete={onDelete} /> });
  expect(await screen.findByText(en["deleteAccount.passkey"])).toBeOnTheScreen();
  await fireEvent.press(await button(en["deleteAccount.delete"]));
  memory.queue("usePasskey", { ok: false, problem: { kind: "passkey", why: "dismissed" } });
  await fireEvent.press(await button(en["deleteAccount.confirmPasskey"]));
  expect(await screen.findByText(en["passkey.error.dismissed"])).toBeOnTheScreen();
  expect(onDelete).not.toHaveBeenCalled();
  const used = deferred<Outcome<OpenedPasskey>>();
  memory.queue("usePasskey", used.promise);
  await fireEvent.press(await button(en["deleteAccount.confirmPasskey"]));
  // A second press would open a second sheet.
  expect(await button(en["passkey.busy"])).toBeDisabled();
  const id = passkey.credentialId;
  const value = { ok: true, id, account: null, secret: new Uint8Array(32) } as const;
  await act(async () => used.resolve({ ok: true, value }));
  await waitFor(() =>
    expect(onDelete).toHaveBeenCalledWith(expect.objectContaining({ id: passkey.credentialId })),
  );
  expect(screen.queryByText(en["passkey.error.dismissed"])).toBeNull();
});

it("names the organisations and projects that end or change hands with the account, or says the rule when it cannot read them", async () => {
  const memory = memoryApi();
  const { api } = memory;
  const page = (names: readonly string[], fate: string | null, next_cursor: string | null) => ({
    organisations: names.map((name, index) => ({
      ...{ id: `${index}`.repeat(32), name, role: "owner" },
      ...(fate !== null && { on_account_deletion: fate }),
    })),
    next_cursor,
  });
  const pages = [
    page(["Loft", "Kiln"], "closes", "2"),
    page(["Press"], "passes_to_admin", "3"),
    page(["Shared"], null, null),
  ];
  const hub = createApiClient({
    baseUrl: "https://hub.test",
    fetch: async () =>
      new Response(JSON.stringify(pages.shift()), {
        headers: { "Content-Type": "application/json" },
      }),
    signer: () => "AAAA",
  });
  const project = (name: string, role: "owner" | "admin", archived = false) => ({
    ...{ name, description: "", archived, invitations: [], members: [{ account: OWN, role }] },
  });
  const state: SignedIn = {
    ...{ status: "signed_in", record: "r", account: "a", step: "done", phraseDue: true },
    ...{ storageKept: null, busy: null, problem: null },
    api: { ...api, organisations: organisationsApi(hub) },
  };
  memory.world.projects.set("a", project("Mural", "owner"));
  memory.world.projects.set("b", project("Choir", "admin"));
  memory.world.projects.set("c", project("Fair", "owner", true));
  const index = () => <DeleteScreen state={state} onDelete={async () => {}} />;
  const { unmount } = await renderScreens(api, { index });
  const goes = within(screen.getByTestId("delete-goes"));
  const [loft, kiln, press, mural] = ["Loft", "Kiln", "Press", "Mural"].map(isolate);
  expect(
    await goes.findByText(new RegExp(`^These organisations close .*: ${loft}, ${kiln}\\.`)),
  ).toBeOnTheScreen();
  expect(goes.getByText(new RegExp(`^This organisation goes .*: ${press}\\.`))).toBeOnTheScreen();
  expect(goes.getByText(new RegExp(`^The project you own goes .*: ${mural}\\.`))).toBeOnTheScreen();
  for (const rule of ["deleteAccount.organisationsRule", "deleteAccount.projectsRule"] as const)
    expect(goes.queryByText(en[rule])).toBeNull();
  await unmount();

  const lost = { ok: false, problem: { kind: "unreachable" } } as const;
  memory.queue("list", lost);
  memory.queue("projects.list", lost);
  await renderScreens(api, {
    index: () => <DeleteScreen state={{ ...state, api }} onDelete={async () => {}} />,
  });
  await waitFor(() => expect(memory.requests.at(-1)).toBe("GET /projects"));
  expect(screen.getByText(en["deleteAccount.organisationsRule"])).toBeOnTheScreen();
  expect(screen.getByText(en["deleteAccount.projectsRule"])).toBeOnTheScreen();
  expect(screen.getByRole("button", { name: en["deleteAccount.delete"] })).toBeEnabled();
});

describe("the typed confirmation", () => {
  it("takes the handle with or without @, in any case, with spaces around", () => {
    expect(typedMatches("quill", "quill", true)).toBe(true);
    expect(typedMatches(" @QUILL ", "quill", true)).toBe(true);
    expect(typedMatches("@delete", "delete", false)).toBe(false);
    expect(typedMatches("", "", true)).toBe(false);
    expect(typedMatches("@", "", true)).toBe(false);
    expect(typedMatches("quil", "quill", true)).toBe(false);
    // A keyboard may send an accent as a character of its own.
    expect(typedMatches("cafe\u0301", "Caf\u00e9", false)).toBe(true);
  });
});

describe("exporting the account", () => {
  it("keeps nothing and says so when the answer does not open", async () => {
    const files: ExportFile[] = [];
    await accountScreen("quill", {
      extras: {
        saveFile: async (file) => {
          files.push(file);
        },
      },
    });
    await fireEvent.press(await button(en["account.export"]));
    await fireEvent.press(await button(en["exportData.export"]));
    expect(await screen.findByText(en["problem.exportFailed"])).toBeOnTheScreen();
    expect(files).toEqual([]);
    // The button is there again for a new export.
    expect(screen.getByRole("button", { name: en["exportData.export"] })).toBeEnabled();
  });

  it("says what it saved, and says so out loud", async () => {
    const spoken = jest
      .spyOn(AccessibilityInfo, "announceForAccessibilityWithOptions")
      .mockImplementation();
    const memory = memoryApi();
    const answer = deferred<Awaited<ReturnType<typeof memory.api.exportAccount>>>();
    memory.queue("exportAccount", answer.promise);
    await renderScreens(memory.api, { index: () => <ExportScreen api={memory.api} /> });
    await fireEvent.press(await button(en["exportData.export"]));
    expect(screen.getByRole("button", { name: en["exportData.exporting"] })).toBeDisabled();
    expect(screen.getByText(en["exportData.wait"])).toBeOnTheScreen();
    await act(async () =>
      answer.resolve({
        ok: true,
        value: { name: "whitespace-export-x-2027-01-15.jsonl", records: 1, exportedAt: 0 },
      }),
    );
    expect(await screen.findByTestId("export-saved")).toHaveTextContent(
      "Your export is saved as whitespace-export-x-2027-01-15.jsonl, with 1 record.",
    );
    await waitFor(() =>
      expect(spoken).toHaveBeenCalledWith(
        "Your export is saved as whitespace-export-x-2027-01-15.jsonl.",
        { queue: true },
      ),
    );
    spoken.mockRestore();
  });

  it("announces what happened when the hub limits the requests, and saves nothing", async () => {
    const files: ExportFile[] = [];
    const { hub } = await accountScreen("quill", {
      extras: {
        saveFile: async (file) => {
          files.push(file);
        },
      },
    });
    hub.queue("POST /identity/accounts/{account}/export", {
      ...problem(429, "rate_limited"),
      headers: { "Retry-After": "120" },
    });
    await fireEvent.press(await button(en["account.export"]));
    await fireEvent.press(await button(en["exportData.export"]));
    const alert = en["problem.rateLimitedIn"].replace(/\{minutes.*\}\}/, "2 minutes");
    await waitFor(() => expect(alertTexts()).toEqual([alert]));
    expect(files).toEqual([]);
  });

  it("says neither saved nor failed when the person closes the file dialog", async () => {
    const memory = memoryApi();
    memory.queue("exportAccount", { ok: true, value: null });
    await renderScreens(memory.api, { index: () => <ExportScreen api={memory.api} /> });
    await fireEvent.press(await button(en["exportData.export"]));
    await waitFor(() => expect(memory.count("POST /identity/accounts/")).toBe(1));
    expect(await button(en["exportData.export"])).toBeEnabled();
    expect(screen.queryByTestId("export-saved")).toBeNull();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("says that another export runs", async () => {
    const memory = memoryApi();
    memory.queue("exportAccount", refused({ kind: "export_busy" }));
    await renderScreens(memory.api, { index: () => <ExportScreen api={memory.api} /> });
    await fireEvent.press(await button(en["exportData.export"]));
    expect(await screen.findByText(en["problem.exportBusy"])).toBeOnTheScreen();
    expect(memory.count("POST /identity/accounts/")).toBe(1);
  });

  it("stops the export when the person leaves", async () => {
    const memory = memoryApi();
    let stopped: AbortSignal | undefined;
    const exportAccount = memory.api.exportAccount;
    const api = {
      ...memory.api,
      exportAccount: (signal?: AbortSignal) => {
        stopped = signal;
        return exportAccount(signal);
      },
    };
    memory.queue("exportAccount", deferred<never>().promise);
    const { unmount } = await renderScreens(api, { index: () => <ExportScreen api={api} /> });
    await fireEvent.press(await button(en["exportData.export"]));
    expect(stopped?.aborted).toBe(false);
    await act(async () => unmount());
    expect(stopped?.aborted).toBe(true);
  });
});
