// The account's notifications (notifications README): each a pointer to
// what happened, which the app says in one sentence and links to where the
// person reads it.

import type { MessageId } from "@whitespace/i18n";
import type { Href } from "expo-router";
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

/** What an entry says, by message id, and where its links lead. */
type EntryWords = {
  readonly sentence: MessageId;
  readonly links: ReadonlyArray<{ readonly label: MessageId; readonly href: Href }>;
};

/** The words of one kind, with the members of it this version knows. */
type KindWords = EntryWords & { readonly members: ReadonlySet<string> };

/**
 * The kinds this version has words for. Each link leads to a page, not to
 * the one statement or report: neither page has an address for one, and an
 * id in the address would stay in the browser's history.
 */
const KINDS: ReadonlyMap<string, KindWords> = new Map([
  [
    "post_removed",
    {
      members: new Set(["kind", "case_id"]),
      sentence: "notifications.postRemoved",
      links: [{ label: "statements.link", href: "/decisions" }],
    },
  ],
  [
    "comment_removed",
    {
      members: new Set(["kind", "case_id"]),
      sentence: "notifications.commentRemoved",
      links: [{ label: "statements.link", href: "/decisions" }],
    },
  ],
  [
    "story_removed",
    {
      members: new Set(["kind", "case_id"]),
      sentence: "notifications.storyRemoved",
      links: [{ label: "statements.link", href: "/decisions" }],
    },
  ],
  [
    "profile_removed",
    {
      members: new Set(["kind", "case_id"]),
      sentence: "notifications.profileRemoved",
      links: [{ label: "statements.link", href: "/decisions" }],
    },
  ],
  [
    "organisation_removed",
    {
      members: new Set(["kind", "case_id"]),
      sentence: "notifications.organisationRemoved",
      links: [{ label: "statements.link", href: "/decisions" }],
    },
  ],
  [
    "account_suspended",
    {
      members: new Set(["kind", "case_id"]),
      sentence: "notifications.accountSuspended",
      links: [{ label: "statements.link", href: "/decisions" }],
    },
  ],
  [
    "account_closed",
    {
      members: new Set(["kind", "case_id"]),
      sentence: "notifications.accountClosed",
      links: [{ label: "statements.link", href: "/decisions" }],
    },
  ],
  [
    "report_decided",
    {
      members: new Set(["kind", "report_id"]),
      sentence: "notifications.reportDecided",
      links: [{ label: "reports.link", href: "/reports" }],
    },
  ],
  [
    "complaint_decided",
    {
      members: new Set(["kind", "complaint_id"]),
      sentence: "notifications.complaintDecided",
      links: [
        { label: "statements.link", href: "/decisions" },
        { label: "reports.link", href: "/reports" },
      ],
    },
  ],
]);

const UNKNOWN: EntryWords = { sentence: "notifications.unknown", links: [] };

/**
 * What an entry says. A kind this version has no words for, a member of a
 * known kind it does not know, or a known kind without the id its members
 * name says that the app cannot show it, with no link: never another
 * kind's sentence.
 */
export function notificationSentence(notification: Notification): EntryWords {
  // Read as unknown: a newer hub may send what the generated types do not name.
  const about: unknown = notification.about;
  if (
    typeof about !== "object" ||
    about === null ||
    !("kind" in about) ||
    typeof about.kind !== "string"
  ) {
    return UNKNOWN;
  }
  const words = KINDS.get(about.kind);
  if (words === undefined || !onlyKnownMembers(about, words.members)) return UNKNOWN;
  const values = new Map<string, unknown>(Object.entries(about));
  const whole = [...words.members].every((member) => {
    const value = values.get(member);
    return typeof value === "string" && value !== "";
  });
  return whole ? words : UNKNOWN;
}
