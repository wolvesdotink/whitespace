// The account's notifications (notifications README): each a pointer to
// what happened, which the app says in one sentence and links to where the
// person reads it.

import type { MessageId } from "@whitespace/i18n";
import type { AccountApi, Notification, Outcome } from "../session/controller";
import type { Page } from "../state/pagedList";
import { onlyKnownMembers } from "../statements/sentences";

export type NotificationEntry = {
  /** The notification's id, as a string for the list. */
  readonly id: string;
  readonly notification: Notification;
};

/** Reads one page of notifications, and tells `shown` the highest id of a first page. */
export async function readNotificationsPage(
  api: AccountApi,
  cursor: string | null,
  shown: (id: number) => void,
): Promise<Outcome<Page<NotificationEntry>>> {
  const answer = await api.readNotifications({ cursor, newerThan: null });
  if (!answer.ok) return answer;
  const { notifications, nextCursor } = answer.value;
  // Newest first: the first of a first page is the highest id.
  const newest = notifications[0];
  if (cursor === null && newest !== undefined) shown(newest.id);
  const items = notifications.map((notification) => ({
    id: String(notification.id),
    notification,
  }));
  return { ok: true, value: { items, nextCursor } };
}

/** The members of a removal this version has words for. */
const REMOVAL_MEMBERS: ReadonlySet<string> = new Set(["kind", "case_id"]);

/**
 * What an entry says, by message id. A kind this version has no words for,
 * or a removal with a member it does not know, says that the app cannot
 * show it: never another kind's sentence.
 */
export function notificationSentence(notification: Notification): {
  readonly id: MessageId;
  /** Whether the entry links to the statements of reasons. */
  readonly decisions: boolean;
} {
  // Read as unknown: a newer hub may send what the generated types do not name.
  const about: unknown = notification.about;
  return typeof about === "object" &&
    about !== null &&
    "kind" in about &&
    about.kind === "post_removed" &&
    onlyKnownMembers(about, REMOVAL_MEMBERS)
    ? { id: "notifications.postRemoved", decisions: true }
    : { id: "notifications.unknown", decisions: false };
}
