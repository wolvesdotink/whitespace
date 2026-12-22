// Another tab can put another account in place without a sign-out this tab
// saw (`session-end-images.test.tsx`), while a route stays open. What the
// route read for the first account must leave with it.

import { waitFor } from "expo-router/testing-library";
import { act, type ComponentType } from "react";
import ExploreTab from "../app/(tabs)/explore";
import BlockedAccountsScreen from "../app/blocked-accounts";
import DecisionsScreen from "../app/decisions";
import FollowersScreen from "../app/followers";
import FollowingScreen from "../app/following";
import FootprintRoute from "../app/footprint";
import HiddenCommentsRoute from "../app/hidden-comments/[post]";
import InboxRoute from "../app/inbox";
import LikersRoute from "../app/likes/[post]";
import PostCommentsRoute from "../app/post-comments/[post]";
import ReportsRoute from "../app/reports";
import type { AccountApi } from "../session/controller";
import { memoryApi } from "../testing/memoryApi";
import { renderScreens } from "../testing/screens";

const mockSession: { api: AccountApi | null; changed: () => void } = {
  api: null,
  changed: () => {},
};
jest.mock("../session/SessionProvider", () => ({
  useAccountApi: () =>
    jest.requireActual<typeof import("react")>("react").useSyncExternalStore(
      (changed) => {
        mockSession.changed = changed;
        return () => {};
      },
      () => mockSession.api,
    ),
}));

const POST = `01${"a".repeat(64)}`;

it.each<[string, ComponentType, string]>([
  ["index", FootprintRoute, "GET /costs/usage"],
  ["index", ExploreTab, "GET /posts/explore"],
  ["index", BlockedAccountsScreen, "GET /social/blocks"],
  ["index", FollowersScreen, "GET /social/followers"],
  ["index", FollowingScreen, "GET /social/following"],
  ["index", DecisionsScreen, "GET /moderation/statements"],
  ["index", ReportsRoute, "GET /moderation/reports"],
  ["index", InboxRoute, "GET /notifications/mine"],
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
      path === "index" ? "/" : `/${path.replace("[post]", POST)}`,
    );
    await waitFor(() => expect(first.count(request)).toBe(1));
    mockSession.api = { ...second.api, account: "f".repeat(32) };
    await act(async () => mockSession.changed());
    expect(second.count(request)).toBe(1);
  },
);
