// Another tab can put another account in place without a sign-out this tab
// saw (`session-end-images.test.tsx`), while a route stays open. What the
// route read for the first account must leave with it.

import { waitFor } from "expo-router/testing-library";
import { act, type ComponentType } from "react";
import ExploreTab from "../app/(tabs)/explore";
import BlockedAccountsScreen from "../app/blocked-accounts";
import FootprintRoute from "../app/footprint";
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

it.each<[string, ComponentType, string]>([
  ["the footprint", FootprintRoute, "GET /costs/usage"],
  ["the explore sample", ExploreTab, "GET /posts/explore"],
  ["the blocked accounts", BlockedAccountsScreen, "GET /social/blocks"],
])("reads %s again for the account that took the place of the first", async (_, Route, request) => {
  const first = memoryApi();
  const second = memoryApi();
  mockSession.api = first.api;
  await renderScreens(first.api, { index: Route });
  await waitFor(() => expect(first.count(request)).toBe(1));
  mockSession.api = { ...second.api, account: "f".repeat(32) };
  await act(async () => mockSession.changed());
  expect(second.count(request)).toBe(1);
});
