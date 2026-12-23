// The account's notifications: what an entry says for each kind and where
// it links, the page with its link to the statements, and the account
// page's mark for something new, which the remembered id takes away.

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
const REPORT = "7".repeat(32);
const COMPLAINT = "5".repeat(32);

function notification(id: number, about: Record<string, unknown> | null): Notification {
  const base: Notification = {
    id,
    made_at: 1_800_000_000,
    about: { kind: "post_removed", case_id: CASE },
  };
  // A newer hub's kinds and members, which the generated types do not name.
  return Object.assign(base, { about });
}

const removal = (id: number) => notification(id, { kind: "post_removed", case_id: CASE });

it.each<[string, Record<string, unknown> | null, MessageId, string[]]>([
  [
    "a decided report",
    { kind: "report_decided", report_id: REPORT },
    "notifications.reportDecided",
    ["/reports"],
  ],
  [
    "a decided report with a member it does not know",
    { kind: "report_decided", report_id: REPORT, outcome: "removed" },
    "notifications.unknown",
    [],
  ],
  [
    "a removal with a member it does not know",
    { kind: "post_removed", case_id: CASE, post_id: "p" },
    "notifications.unknown",
    [],
  ],
  [
    "a removed comment",
    { kind: "comment_removed", case_id: CASE },
    "notifications.commentRemoved",
    ["/decisions"],
  ],
  [
    "a removed comment with a member it does not know",
    { kind: "comment_removed", case_id: CASE, comment_id: "c" },
    "notifications.unknown",
    [],
  ],
  [
    "a suspension",
    { kind: "account_suspended", case_id: CASE },
    "notifications.accountSuspended",
    ["/decisions"],
  ],
  [
    "a closed account",
    { kind: "account_closed", case_id: CASE },
    "notifications.accountClosed",
    ["/decisions"],
  ],
  [
    "a removed story",
    { kind: "story_removed", case_id: CASE },
    "notifications.storyRemoved",
    ["/decisions"],
  ],
  [
    "a removed profile",
    { kind: "profile_removed", case_id: CASE },
    "notifications.profileRemoved",
    ["/decisions"],
  ],
  [
    "a removed page of an organisation",
    { kind: "organisation_removed", case_id: CASE },
    "notifications.organisationRemoved",
    ["/decisions"],
  ],
  [
    "a decided complaint",
    { kind: "complaint_decided", complaint_id: COMPLAINT },
    "notifications.complaintDecided",
    ["/decisions", "/reports"],
  ],
  [
    "a decided complaint with a member it does not know",
    { kind: "complaint_decided", complaint_id: COMPLAINT, outcome: "upheld" },
    "notifications.unknown",
    [],
  ],
  [
    "a decided complaint without its id",
    { kind: "complaint_decided", complaint_id: "" },
    "notifications.unknown",
    [],
  ],
  ["a notification that says nothing of what it is about", null, "notifications.unknown", []],
])("an entry for %s says what its kind and members allow", (_, about, sentence, hrefs) => {
  const words = notificationSentence(notification(1, about));
  expect([words.sentence, words.links.map((l) => String(l.href))]).toEqual([sentence, hrefs]);
});

it("shows each notification under its time, and links a removal to the statements", async () => {
  const memory = memoryApi({
    notifications: [notification(2, { kind: "comment_liked" }), removal(1)],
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
