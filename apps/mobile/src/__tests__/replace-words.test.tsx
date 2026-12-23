// Replacing the 24 words: which of its two papers a person is told to go
// by, after each answer and each interruption, and what the next step does.

import {
  ApiNetworkError,
  createApiClient,
  type ApiError as HubError,
} from "@whitespace/api-client";
import type { ReplacePhraseResult } from "@whitespace/crypto";
import { MESSAGES, type MessageId } from "@whitespace/i18n";
import { fireEvent, screen, waitFor } from "expo-router/testing-library";
import { Text } from "react-native";
import { AccountNotices } from "../devices/AccountNotices";
import type { Device } from "../devices/devices";
import { ReplaceWords } from "../devices/ReplaceWords";
import { answerOf, type ReplacementApi } from "../devices/replacement";
import type { AccountApi } from "../session/controller";
import { memoryApi } from "../testing/memoryApi";
import { memoryStorage } from "../testing/memoryStorage";
import { typePhrase } from "../testing/phrase";
import { renderScreens } from "../testing/screens";

const en = MESSAGES.en;
const AT = 1_800_000_000;
const device = (id: string, more: Partial<Device> = {}): Device => ({
  id,
  own: id === "own",
  signedInAt: AT,
  newUntil: null,
  pausedUntil: null,
  endedAt: null,
  ...more,
});
const words = (word: string) => Array(24).fill(word).join(" ");

/** An account whose hub answers `sent` to the changes, one after the other, and then takes one. */
function account(sent: ReplacePhraseResult[] = [], more: Partial<ReplacementApi> = {}) {
  const changes: Parameters<ReplacementApi["replace"]>[0][] = [];
  const devices = [
    device("own"),
    device("thief", { signedInAt: AT + 9, newUntil: AT + 99 }),
    device("tablet", { signedInAt: AT - 86_400 }),
    device("gone", { endedAt: AT }),
  ];
  const memory = memoryApi({ devices }, { storage: memoryStorage() });
  const made = ["newer", "newest"];
  const replacement: ReplacementApi = {
    ...memory.api.replacement,
    fresh: () => words(made.shift() ?? ""),
    replace: async (change) => {
      changes.push(change);
      const answer = answerOf(sent.shift() ?? { ok: true });
      if (answer.kind === "replaced") memory.world.replacements = { kept: [AT], endedAt: null };
      return answer;
    },
    ...more,
  };
  return { api: { ...memory.api, replacement } satisfies AccountApi, changes, memory };
}

const routes = (api: AccountApi) => ({
  index: () => <AccountNotices api={api} onShown={() => {}} onStopped={() => {}} />,
  "signed-in-devices": () => <Text>devices</Text>,
  "new-recovery-words": () => <ReplaceWords api={api} leave={() => {}} />,
});
const open = (api: AccountApi) => renderScreens(api, routes(api), "/new-recovery-words");
const press = async (id: MessageId) =>
  fireEvent.press(await screen.findByRole("button", { name: en[id] }));
const typeOld = async () => {
  await screen.findByText(en["replace.typeOld"]);
  await fireEvent.changeText(screen.getByTestId("phrase"), "old");
  await press("replace.next");
};
/** Every step up to the change that is sent. */
const walk = async () => {
  await typeOld();
  await screen.findAllByTestId("keep-device");
  await press("replace.next");
  await typePhrase(en);
  await press("replace.finish");
};

it("sends the change once the new words are typed back, and keeps only the devices the person ticked", async () => {
  const check = jest.fn<ReturnType<ReplacementApi["check"]>, [string]>(async () => null);
  check.mockResolvedValueOnce({ kind: "sign_in", why: "other_root_key" });
  const { api, changes } = account([], { check });
  await open(api);
  await typeOld();
  expect(await screen.findByText(en["signIn.error.other_root_key"])).toBeOnTheScreen();
  await press("replace.next");
  // The one that signed in long ago, then the new one. None is ticked for the person.
  const [tablet, thief] = await screen.findAllByTestId("keep-device");
  if (tablet === undefined || thief === undefined) throw new Error("a device is missing");
  expect(tablet).not.toBeChecked();
  expect(thief).not.toBeChecked();
  await fireEvent.press(tablet);
  await press("replace.next");
  await typePhrase(en);
  expect(changes).toEqual([]);
  await press("replace.finish");
  expect(await screen.findByText(en["replace.replaced"])).toBeOnTheScreen();
  expect(changes).toMatchObject([{ old: "old", fresh: words("newer"), keep: [{ id: "tablet" }] }]);
});

const offline: HubError = new ApiNetworkError(false);
let revoked: HubError;
beforeAll(async () => {
  const body = JSON.stringify({ type: "about:blank", status: 409, code: "revoked" });
  const headers = { "Content-Type": "application/problem+json" };
  const fetch = async () => new Response(body, { status: 409, headers });
  const answer = await createApiClient({ baseUrl: "https://hub.example", fetch }).get(
    "/directory/hub-keys",
  );
  if (answer.ok) throw new Error("the stand-in hub took the request");
  revoked = answer.error;
});
const no = { ok: false } as const;

/** What a person reads, and where the next step leads. */
type Row = [string, () => ReplacePhraseResult, MessageId[], MessageId, () => Promise<unknown>];
const outcome = (id: MessageId) => screen.findByText(en[id]);
it.each<Row>([
  [
    "no answer",
    () => ({ ...no, step: "waiting", error: offline }),
    ["replace.waiting", "replace.waitingHelp", "problem.unreachable"],
    "common.tryAgain",
    () => outcome("replace.replaced"),
  ],
  [
    "a refusal",
    () => ({ ...no, step: "waiting", error: revoked }),
    ["replace.waiting", "replace.refusedHelp"],
    "replace.typeAgain",
    async () => {
      await typeOld();
      await press("replace.next");
      expect(await screen.findByRole("heading", { name: en["replace.typeNew"] })).toBeTruthy();
      await fireEvent.changeText(screen.getByTestId("phrase"), words("newer"));
      await press("replace.next");
      return outcome("replace.replaced");
    },
  ],
  [
    "a change that came too late",
    () => ({ ...no, step: "expired" }),
    ["replace.expired", "replace.expiredHelp"],
    "replace.again",
    typeOld,
  ],
  [
    "another device that was first",
    () => ({ ...no, step: "replaced_elsewhere" }),
    ["replace.elsewhere", "replace.elsewhereHelp"],
    "devices.dismiss",
    async () => expect(screen.queryByText(en["devices.dismiss"])).toBeNull(),
  ],
  [
    "another window with words of its own",
    () => ({ ...no, step: "other_root_key", which: "new" }),
    ["replace.otherWindow", "replace.otherWindowHelp"],
    "devices.dismiss",
    async () => expect(screen.queryByText(en["devices.dismiss"])).toBeNull(),
  ],
  [
    "another window that was first",
    () => ({ ...no, step: "other_root_key", which: "old" }),
    ["replace.otherWindow", "replace.otherWindowHelp"],
    "devices.dismiss",
    async () => expect(screen.queryByText(en["devices.dismiss"])).toBeNull(),
  ],
  [
    "a network that failed before the change was stored",
    () => ({ ...no, step: "read", error: offline }),
    ["replace.nothingChanged", "replace.waiting", "problem.unreachable"],
    "common.tryAgain",
    () => outcome("replace.replaced"),
  ],
  [
    "devices that changed meanwhile",
    () => ({ ...no, step: "list_mismatch" }),
    ["replace.nothingChanged", "replace.waiting", "replace.listChanged"],
    "replace.chooseAgain",
    async () => {
      // The words are on paper already.
      await press("replace.next");
      return outcome("replace.replaced");
    },
  ],
  [
    "new words that somebody has",
    () => ({ ...no, step: "new_phrase_used" }),
    ["replace.nothingChanged", "replace.wordsUsed"],
    "replace.otherWords",
    async () => expect(await typePhrase(en)).toBe(words("newest")),
  ],
  [
    "a session that ended",
    () => ({ ...no, step: "not_signed_in" }),
    ["replace.nothingChanged", "problem.unexpected"],
    "common.tryAgain",
    () => outcome("replace.replaced"),
  ],
])("says after %s which words count, and what to do", async (_, sent, sentences, next, then) => {
  const { api } = account([sent()], { resume: jest.fn(async () => null) });
  await open(api);
  await walk();
  for (const id of sentences) expect(await screen.findByText(en[id])).toBeOnTheScreen();
  if (sentences.includes("replace.waitingHelp")) {
    jest.mocked(api.replacement.resume).mockResolvedValue({ kind: "replaced" });
  }
  await press(next);
  await then();
});

it("says at the next start which words count, and then no more of the own replacement", async () => {
  let answered = false;
  const resume = async () =>
    answered ? answerOf({ ok: true }) : answerOf({ ...no, step: "waiting", error: offline });
  const { api, memory } = account([], { resume });
  memory.world.devices = [device("own")];
  await renderScreens(api, routes(api));
  expect(await screen.findByText(en["replace.waiting"])).toBeOnTheScreen();
  answered = true;
  memory.world.replacements = { kept: [AT], endedAt: null };
  await press("common.tryAgain");
  expect(await screen.findByText(en["replace.replaced"])).toBeOnTheScreen();
  expect(screen.queryByTestId("account-notice")).toBeNull();
  await press("replace.done");
  await waitFor(() => expect(screen.queryByTestId("replacement-outcome")).toBeNull());
  expect(screen.queryByTestId("account-notice")).toBeNull();
});

it("says nothing more of a change that another window settled", async () => {
  const resume = jest.fn(async (): ReturnType<ReplacementApi["resume"]> => null);
  resume.mockResolvedValueOnce({ kind: "waiting", refused: false, problem: null });
  const { api } = account([], { resume });
  await renderScreens(api, routes(api));
  await press("common.tryAgain");
  await waitFor(() => expect(screen.queryByTestId("replacement-outcome")).toBeNull());
});

it("a new device says from which day it can, and leads to the devices until then", async () => {
  const until = Date.UTC(2027, 0, 29, 12) / 1000;
  const { api } = account([], { prepare: async () => ({ kind: "too_new", until }) });
  await open(api);
  expect(await screen.findByText(/It can replace the words from January 29, 2027/)).toBeVisible();
  await fireEvent.press(screen.getByRole("link", { name: en["devices.title"] }));
  expect(await screen.findByText("devices")).toBeOnTheScreen();
});
