// Another tab can put another account in place without a sign-out this tab
// saw (`session-end-images.test.tsx`), while a route stays open. What the
// route read for the first account must leave with it.

import { MESSAGES } from "@whitespace/i18n";
import { fireEvent, renderRouter, screen, waitFor } from "expo-router/testing-library";
import { act, type ComponentType, type ReactNode } from "react";
import ExploreTab from "../app/(tabs)/explore";
import BlockedAccountsScreen from "../app/blocked-accounts";
import DecisionsScreen from "../app/decisions";
import DeleteAccountScreen from "../app/delete-account";
import FollowersScreen from "../app/followers";
import FollowingScreen from "../app/following";
import FootprintRoute from "../app/footprint";
import HiddenCommentsRoute from "../app/hidden-comments/[post]";
import InboxRoute from "../app/inbox";
import LikersRoute from "../app/likes/[post]";
import OrganisationRoute from "../app/organisation/[organisation]";
import PostCommentsRoute from "../app/post-comments/[post]";
import ReportsRoute from "../app/reports";
import OrganisationsRoute from "../app/your-organisations";
import type { AccountApi, SessionState } from "../session/controller";
import { storesFor } from "../state/accountStores";
import { memoryApi } from "../testing/memoryApi";
import { noMessages } from "../testing/noMessages";
import { ROUTES } from "../testing/routes";
import { renderScreens } from "../testing/screens";

const mockSession: { api: AccountApi | null; changed: () => void } = {
  api: null,
  changed: () => {},
};
function mockAccountApi() {
  return jest.requireActual<typeof import("react")>("react").useSyncExternalStore(
    (changed) => {
      mockSession.changed = changed;
      return () => {};
    },
    () => mockSession.api,
  );
}
function mockSignedIn(api: AccountApi): SessionState {
  const { account } = api;
  const rest = {
    step: "done",
    phraseDue: true,
    storageKept: null,
    busy: null,
    problem: null,
  } as const;
  return { status: "signed_in", record: `record of ${account}`, account, api, ...rest };
}
jest.mock("../session/SessionProvider", () => ({
  ...jest.requireActual("../session/SessionProvider"),
  SessionProvider: ({ children }: { children: ReactNode }) => children,
  useAccountApi: () => mockAccountApi(),
  useReaderApi: () => mockAccountApi(),
  useSession: () => {
    const api = mockAccountApi();
    return { state: api === null ? { status: "none" } : mockSignedIn(api), actions: {} };
  },
}));

jest.mock("expo-localization", () => ({ useLocales: () => [{ languageTag: "en-US" }] }));
jest.mock("../messages/offered", () => ({ MESSAGES_OFFERED: true }));

const POST = `01${"a".repeat(64)}`;
const ORGANISATION = "0".repeat(32);

it.each<[string, ComponentType, string]>([
  ["index", FootprintRoute, "GET /costs/usage"],
  ["index", ExploreTab, "GET /posts/explore"],
  ["index", BlockedAccountsScreen, "GET /social/blocks"],
  ["index", FollowersScreen, "GET /social/followers"],
  ["index", FollowingScreen, "GET /social/following"],
  ["index", DecisionsScreen, "GET /moderation/statements"],
  ["index", ReportsRoute, "GET /moderation/reports"],
  ["index", InboxRoute, "GET /notifications/mine"],
  ["index", OrganisationsRoute, "GET /organisations/invitations"],
  ["organisation/[organisation]", OrganisationRoute, `GET /organisations/${ORGANISATION}`],
  ["likes/[post]", LikersRoute, `GET /social/post-likes/${POST}/likers`],
  ["post-comments/[post]", PostCommentsRoute, `GET /comments/by-post/${POST}`],
  ["hidden-comments/[post]", HiddenCommentsRoute, `GET /comments/by-post/${POST}/hidden`],
])(
  "%s: %p reads again for the account that took the place of the first",
  async (path, Route, request) => {
    const first = memoryApi();
    const second = memoryApi();
    mockSession.api = first.api;
    await renderScreens(
      first.api,
      { [path]: Route },
      path === "index"
        ? "/"
        : `/${path.replace("[post]", POST).replace("[organisation]", ORGANISATION)}`,
    );
    await waitFor(() => expect(first.count(request)).toBe(1));
    mockSession.api = { ...second.api, account: "f".repeat(32) };
    await act(async () => mockSession.changed());
    expect(second.count(request)).toBe(1);
  },
);

it("closes the question that deletes an account when another takes its place", async () => {
  const en = MESSAGES.en;
  const first = memoryApi({ holdsRootKey: true });
  mockSession.api = first.api;
  await renderScreens(first.api, { index: DeleteAccountScreen });
  await fireEvent.press(await screen.findByRole("button", { name: en["deleteAccount.delete"] }));
  expect(screen.getByTestId("delete-confirm-field")).toBeOnTheScreen();
  mockSession.api = { ...memoryApi({ holdsRootKey: true }).api, account: "f".repeat(32) };
  await act(async () => mockSession.changed());
  expect(screen.queryByTestId("delete-confirm-field")).toBeNull();
});

it("leaves the messages of the next account alone when it takes the place of one that a way back ended", async () => {
  const en = MESSAGES.en;
  const recovered = { kept: [], endedAt: null, recoveredAt: 1_800_000_000 };
  const first = memoryApi({ replacements: { ...recovered, endedByWayBack: true } });
  const holds = { holdsMessages: async () => true, openMessages: async () => noMessages };
  mockSession.api = { ...first.api, ...holds };
  await renderRouter({ ...ROUTES, index: () => null }, { initialUrl: "/" });
  await fireEvent.press(await screen.findByRole("button", { name: en["stopped.readMessages"] }));
  expect(screen.getByTestId("kept-messages")).toBeOnTheScreen();

  const sync = jest.fn(async () => null);
  const next = {
    ...{ ...memoryApi().api, ...holds, account: "f".repeat(32) },
    openMessages: async () => ({ ...noMessages, sync }),
  };
  mockSession.api = next;
  await act(async () => mockSession.changed());
  expect(screen.queryByTestId("kept-messages")).toBeNull();
  await act(() => storesFor(next).conversations.look());
  expect(sync).toHaveBeenCalledTimes(1);
});
