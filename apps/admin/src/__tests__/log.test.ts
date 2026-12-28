import { ADMIN_MESSAGES } from "@whitespace/i18n/admin";
import { createIntl } from "react-intl";
import { entrySentence, type LogEntry, logTime, olderThan } from "../log/words";

const intl = createIntl({ locale: "en", timeZone: "UTC", messages: ADMIN_MESSAGES.en });
const A = "5f0c9a3e8d7b41c2a6e0f1d2c3b4a596";
const R = "9a3e8d7b41c2a6e0f1d2c3b4a5965f0c";

function entry(seq: number, action: string, actor: string | null = A): LogEntry {
  // A newer hub can send an action this version does not know.
  const sent: unknown = { seq, at: 1767225600, actor, action, resource: R, hash: "c1".repeat(32) };
  return sent as LogEntry;
}

test.each([
  ["enrol_first_owner", A, `Member ${A} enrolled the first owner, ${R}.`],
  ["enrol_first_owner", null, `The hub enrolled the first owner, ${R}.`],
  ["enrol_member", A, `Member ${A} enrolled member ${R}.`],
  ["add_key", A, `Member ${A} added key ${R}.`],
  ["set_roles", A, `Member ${A} set the roles of member ${R}.`],
  ["revoke_key", A, `Member ${A} revoked key ${R}.`],
  ["revoke_member", A, `Member ${A} revoked member ${R}.`],
  ["case_read", A, `Member ${A} opened case ${R}.`],
  ["case_decide", A, `Member ${A} decided case ${R}.`],
  ["media_delist", A, `A decision of member ${A} delisted the media of case ${R}.`],
  ["media_delist", null, `A decision of the hub delisted the media of case ${R}.`],
  [
    "account_suspend",
    A,
    `A decision of member ${A} suspended the author of the content of case ${R}.`,
  ],
  ["suspension_end", A, `Member ${A} ended the suspension by the decision of case ${R} early.`],
  ["decision_take_back", A, `Member ${A} took back the decision of case ${R}.`],
  [
    "account_close",
    A,
    `A decision of member ${A} closed the account behind the content of case ${R}, after an earlier suspension.`,
  ],
  [
    "account_close_grave",
    A,
    `A decision of member ${A} closed the account behind the content of case ${R}, since the content was too grave for a warning.`,
  ],
  [
    "handle_remove",
    A,
    `A decision of member ${A} removed the handle in case ${R}, which hides the whole profile.`,
  ],
  [
    "display_name_remove",
    A,
    `A decision of member ${A} removed the name on the profile in case ${R}.`,
  ],
  ["bio_remove", A, `A decision of member ${A} removed the bio in case ${R}.`],
  [
    "goal_remove",
    A,
    `A decision of member ${A} removed what the person collects money for in case ${R}.`,
  ],
  ["links_remove", A, `A decision of member ${A} removed the links in case ${R}.`],
  ["title_remove", A, `A decision of member ${A} removed the title in case ${R}.`],
  ["legal_notice_remove", A, `A decision of member ${A} removed the legal notice in case ${R}.`],
  ["picture_remove", A, `A decision of member ${A} removed the picture of a page in case ${R}.`],
  ["complaint_decide", A, `Member ${A} decided a complaint about case ${R}.`],
  [
    "server_reboot",
    A,
    `Member ${A} asked for a reboot of the server with the hexadecimal id ${R}.`,
  ],
  ["costs_enter", A, `Member ${A} entered cost entries into the ledger.`],
  ["account_export", A, `Member ${A} exported account ${R} on the server.`],
  ["account_delete", A, `Member ${A} deleted account ${R} on the server.`],
  ["kept_export", A, `Member ${A} opened on the server the copy that case ${R} keeps.`],
  [
    "kept_extend",
    A,
    `Member ${A} set a later end on the server for the copy that case ${R} keeps.`,
  ],
  ["order_enter", A, `Member ${A} entered order ${R} of an authority.`],
  [
    "order_answer",
    A,
    `Member ${A} closed order ${R}: the authority has the answer, or no authority ordered it. The page "Orders of authorities" says which.`,
  ],
  [
    "order_silence",
    A,
    `Member ${A} changed until when an authority forbids telling the person of order ${R}. The page "Orders of authorities" has the reference of its letter.`,
  ],
  [
    "order_end",
    A,
    `Member ${A} noted that order ${R} no longer holds. The page "Orders of authorities" says why. What was removed for it alone is shown again.`,
  ],
  ["crime_report", A, `Member ${A} noted what the police were told about case ${R}.`],
  [
    "information_enter",
    A,
    `Member ${A} entered order ${R} of an authority for information about a person.`,
  ],
  [
    "information_answer",
    A,
    `Member ${A} closed order ${R} for information: the authority has the answer, or no authority ordered it. The page "Orders for information" says which.`,
  ],
  [
    "information_silence",
    A,
    `Member ${A} changed until when an authority forbids telling the person of order ${R} for information. The page "Orders for information" has the reference of its letter.`,
  ],
  ["information_tell", A, `Member ${A} told the people whose data was given out for order ${R}.`],
  ["payment_refund", A, `Member ${A} asked for a refund of payment ${R}.`],
  [
    "refund_settle",
    A,
    `Member ${A} noted that the failed refund of payment ${R} is paid in another way.`,
  ],
  ["transfer_send", A, `Member ${A} asked to send the refused transfer of payment ${R} again.`],
  ["transfer_reverse", A, `Member ${A} asked again to take back the transfer of payment ${R}.`],
  ["transfers_suspend", A, `Member ${A} held back all transfers to the recipient of payment ${R}.`],
  ["transfers_resume", A, `Member ${A} let the transfers to the recipient of payment ${R} go on.`],
  ["payment_close", A, `Member ${A} closed the case of payment ${R}.`],
  ["books_read", A, `Member ${A} read the accounts of the month ${R}.`],
  ["objection_read", A, `Member ${A} read objection ${R} to a part or a month of a collaboration.`],
  ["objection_decide", A, `Member ${A} decided about the money in objection ${R}.`],
  ["transparency_publish", A, `Member ${A} published the transparency numbers of ${R}.`],
  [
    "from_a_newer_hub\u202E",
    A,
    `Member ${A}: “from_a_newer_hub[U+202E]” on ${R}. This version of the admin app does not know this action.`,
  ],
])("the entry %j by %s says who did what to which id", (action, actor, en) => {
  expect(entrySentence(intl, entry(1, action, actor))).toBe(en);
});

test("an entry about a post in a collection names both", () => {
  const post = `01${"ab".repeat(32)}`;
  const add = { ...entry(1, "collection_add"), resource: R + post };
  expect(entrySentence(intl, add)).toBe(`Member ${A} put post ${post} into collection ${R}.`);
  const take = { ...entry(1, "collection_take"), resource: R + post };
  expect(entrySentence(intl, take)).toBe(`Member ${A} took post ${post} out of collection ${R}.`);
});

test("an entry's time shows the date and the time to the second", () => {
  expect(logTime(intl, 1767225601)).toBe("Jan 1, 2026, 12:00:01 AM UTC");
});

test.each<[string, LogEntry[], number | null]>([
  [
    "a page that ends before the first entry",
    [entry(201, "case_read"), entry(102, "case_read")],
    102,
  ],
  [
    "a page that ends with the first entry",
    [entry(2, "enrol_member"), entry(1, "enrol_first_owner", null)],
    null,
  ],
  ["an empty page", [], null],
])(
  "after %s the next page is the one before its last seq, or none once the first entry shows",
  (_, page, expected) => {
    expect(olderThan(page)).toBe(expected);
  },
);
