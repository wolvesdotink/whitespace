// What the staff log's screen says about an entry and where its pages end,
// as pure functions of the hub's answers, so the logic has cases of its
// own without a browser.

import type { components } from "@whitespace/api-client";
import type { AdminMessageId } from "@whitespace/i18n/admin";
import type { IntlShape } from "react-intl";
import { plain } from "../moderation/words";

export type LogEntry = components["schemas"]["LogEntry"];
type StaffAction = components["schemas"]["StaffAction"];

/**
 * The sentence of each action the hub logs (crates/modules/staff/README.md,
 * "The staff log"). Each takes `actor`, a staff id or `none` for the hub,
 * and `resource`, the id the action was done to. For a post in a collection that
 * is both ids, which come as `collection` and `post` as well.
 */
const SENTENCES: Record<StaffAction, AdminMessageId> = {
  enrol_first_owner: "log.action.enrol_first_owner",
  enrol_member: "log.action.enrol_member",
  add_key: "log.action.add_key",
  set_roles: "log.action.set_roles",
  revoke_key: "log.action.revoke_key",
  revoke_member: "log.action.revoke_member",
  case_read: "log.action.case_read",
  case_decide: "log.action.case_decide",
  media_delist: "log.action.media_delist",
  account_suspend: "log.action.account_suspend",
  suspension_end: "log.action.suspension_end",
  reports_set_aside: "log.action.reports_set_aside",
  account_close: "log.action.account_close",
  account_close_grave: "log.action.account_close_grave",
  handle_remove: "log.action.handle_remove",
  display_name_remove: "log.action.display_name_remove",
  bio_remove: "log.action.bio_remove",
  goal_remove: "log.action.goal_remove",
  links_remove: "log.action.links_remove",
  title_remove: "log.action.title_remove",
  legal_notice_remove: "log.action.legal_notice_remove",
  picture_remove: "log.action.picture_remove",
  complaint_decide: "log.action.complaint_decide",
  decision_take_back: "log.action.decision_take_back",
  server_reboot: "log.action.server_reboot",
  costs_enter: "log.action.costs_enter",
  account_export: "log.action.account_export",
  account_delete: "log.action.account_delete",
  kept_export: "log.action.kept_export",
  kept_extend: "log.action.kept_extend",
  payment_refund: "log.action.payment_refund",
  refund_settle: "log.action.refund_settle",
  transfer_send: "log.action.transfer_send",
  transfer_reverse: "log.action.transfer_reverse",
  transfers_suspend: "log.action.transfers_suspend",
  transfers_resume: "log.action.transfers_resume",
  payment_close: "log.action.payment_close",
  books_read: "log.action.books_read",
  objection_read: "log.action.objection_read",
  objection_decide: "log.action.objection_decide",
  order_enter: "log.action.order_enter",
  order_answer: "log.action.order_answer",
  order_silence: "log.action.order_silence",
  order_end: "log.action.order_end",
  crime_report: "log.action.crime_report",
  information_enter: "log.action.information_enter",
  information_answer: "log.action.information_answer",
  information_silence: "log.action.information_silence",
  information_tell: "log.action.information_tell",
  transparency_publish: "log.action.transparency_publish",
  match_tell: "log.action.match_tell",
  match_view: "log.action.match_view",
  collection_open: "log.action.collection_open",
  collection_edit: "log.action.collection_edit",
  collection_order: "log.action.collection_order",
  collection_close: "log.action.collection_close",
  collection_add: "log.action.collection_add",
  collection_take: "log.action.collection_take",
};

/**
 * A time of the hub, seconds since the Unix epoch, with the date, the time
 * to the second and the reader's time zone by name: two auditors in
 * different zones must be able to tell that they read the same instant.
 */
export function logTime(intl: IntlShape, seconds: number): string {
  return intl.formatDate(seconds * 1000, { dateStyle: "medium", timeStyle: "long" });
}

/**
 * What an entry says: who did what to which id. The action is taken as a
 * string, since a newer hub can log an action this version has no sentence
 * for; such an entry names the action as the hub sent it. Every string of
 * the entry shows its hidden characters (`plain`).
 */
export function entrySentence(intl: IntlShape, entry: LogEntry): string {
  const action: string = entry.action;
  const values = {
    // A staff id is 32 hex digits, so it is never `none`.
    actor: entry.actor == null ? "none" : plain(entry.actor),
    resource: plain(entry.resource),
    collection: plain(entry.resource.slice(0, 32)),
    post: plain(entry.resource.slice(32)),
    action: plain(action),
  };
  const id = known(action) ? SENTENCES[action] : "log.action_unknown";
  return intl.formatMessage({ id }, values);
}

function known(action: string): action is StaffAction {
  return Object.hasOwn(SENTENCES, action);
}

/**
 * The `before` of the page older than `entries`, or `null` once the oldest
 * entry is read: the protocol's next page is the one before the last seq
 * of a page, the log counts from 1, and an empty page is the end.
 */
export function olderThan(entries: readonly LogEntry[]): number | null {
  const last = entries.at(-1);
  return last === undefined || last.seq <= 1 ? null : last.seq;
}
