// The account's notifications: what an entry says for each kind, the page
// with its link to the statements, and the account page's mark for
// something new, which the remembered id takes away.

import { MESSAGES, type MessageId } from "@whitespace/i18n";
import { fireEvent, screen, within } from "expo-router/testing-library";
import { NotificationsScreen } from "../notifications/NotificationsScreen";
import { notificationSentence } from "../notifications/notifications";
import type { Notification } from "../session/controller";
import { storesFor } from "../state/accountStores";
import { memoryApi } from "../testing/memoryApi";
import { renderScreens } from "../testing/screens";

const en = MESSAGES.en;
const CASE = "9".repeat(32);

function notification(id: number, about: Record<string, unknown>): Notification {
  const base: Notification = {
    id,
    made_at: 1_800_000_000,
    about: { kind: "post_removed", case_id: CASE },
  };
  // A newer hub's kinds and members, which the generated types do not name.
  return Object.assign(base, { about });
}

const removal = (id: number) => notification(id, { kind: "post_removed", case_id: CASE });

it.each<[string, Record<string, unknown>, MessageId]>([
  ["a removal", { kind: "post_removed", case_id: CASE }, "notifications.postRemoved"],
  [
    "a kind this version does not know",
    { kind: "report_decided", case_id: CASE },
    "notifications.unknown",
  ],
  [
    "a removal with a member it does not know",
    { kind: "post_removed", case_id: CASE, post_id: "p" },
    "notifications.unknown",
  ],
])("an entry for %s says what the app knows of it", (_, about, id) => {
  expect(notificationSentence(notification(1, about)).id).toBe(id);
});

it("shows each notification under its time, and links a removal to the statements", async () => {
  const memory = memoryApi({
    notifications: [notification(2, { kind: "report_decided" }), removal(1)],
  });
  await renderScreens(memory.api, {
    index: () => <NotificationsScreen api={memory.api} />,
    decisions: () => null,
  });
  const [unknown, removed] = await screen.findAllByTestId("notification");
  if (unknown === undefined || removed === undefined) throw new Error("two notifications");
  for (const panel of [unknown, removed]) {
    expect(
      within(panel).getByRole("heading", { name: /^Notification of January 1[45], 2027, / }),
    ).toBeOnTheScreen();
  }
  expect(within(unknown).getByText(en["notifications.unknown"])).toBeOnTheScreen();
  expect(within(unknown).queryByRole("link")).toBeNull();
  expect(within(removed).getByText(en["notifications.postRemoved"])).toBeOnTheScreen();
  await fireEvent.press(within(removed).getByRole("link", { name: en["statements.link"] }));
  expect(screen).toHavePathname("/decisions");
});

it("marks something new until the list showed it, and asks with the highest id shown", async () => {
  const memory = memoryApi({ notifications: [] });
  const { newNotifications: mark, notifications: list } = storesFor(memory.api);
  await mark.check();
  expect(mark.getSnapshot()).toBe(false);
  memory.world.notifications.unshift(removal(1));
  await mark.check();
  expect(mark.getSnapshot()).toBe(true);
  await list.refresh();
  expect(mark.getSnapshot()).toBe(false);
  await mark.check();
  expect(mark.getSnapshot()).toBe(false);
  expect(memory.requests).toEqual([
    "GET /notifications/mine",
    "GET /notifications/mine",
    "GET /notifications/mine",
    "GET /notifications/mine?newer_than=1",
  ]);
});
