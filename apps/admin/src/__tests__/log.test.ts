import { ADMIN_MESSAGES } from "@whitespace/i18n/admin";
import { createIntl } from "react-intl";
import { entrySentence, type LogEntry, logTime, olderThan } from "../log/words";

const intl = {
  en: createIntl({ locale: "en", timeZone: "UTC", messages: ADMIN_MESSAGES.en }),
  de: createIntl({ locale: "de", timeZone: "UTC", messages: ADMIN_MESSAGES.de }),
};
const A = "5f0c9a3e8d7b41c2a6e0f1d2c3b4a596";
const R = "9a3e8d7b41c2a6e0f1d2c3b4a5965f0c";

function entry(seq: number, action: string, actor: string | null = A): LogEntry {
  // A newer hub can send an action this version does not know.
  const sent: unknown = { seq, at: 1767225600, actor, action, resource: R, hash: "c1".repeat(32) };
  return sent as LogEntry;
}

test.each([
  [
    "enrol_first_owner",
    A,
    `Member ${A} enrolled the first owner, ${R}.`,
    `Mitglied ${A} hat den ersten Owner ${R} eingetragen.`,
  ],
  [
    "enrol_first_owner",
    null,
    `The hub enrolled the first owner, ${R}.`,
    `Der Hub hat den ersten Owner ${R} eingetragen.`,
  ],
  [
    "enrol_member",
    A,
    `Member ${A} enrolled member ${R}.`,
    `Mitglied ${A} hat das Mitglied ${R} eingetragen.`,
  ],
  [
    "add_key",
    A,
    `Member ${A} added key ${R}.`,
    `Mitglied ${A} hat den Schlüssel ${R} hinzugefügt.`,
  ],
  [
    "set_roles",
    A,
    `Member ${A} set the roles of member ${R}.`,
    `Mitglied ${A} hat die Rollen des Mitglieds ${R} gesetzt.`,
  ],
  [
    "revoke_key",
    A,
    `Member ${A} revoked key ${R}.`,
    `Mitglied ${A} hat den Schlüssel ${R} widerrufen.`,
  ],
  [
    "revoke_member",
    A,
    `Member ${A} revoked member ${R}.`,
    `Mitglied ${A} hat das Mitglied ${R} widerrufen.`,
  ],
  ["case_read", A, `Member ${A} opened case ${R}.`, `Mitglied ${A} hat den Fall ${R} geöffnet.`],
  [
    "case_decide",
    A,
    `Member ${A} decided case ${R}.`,
    `Mitglied ${A} hat den Fall ${R} entschieden.`,
  ],
  [
    "media_delist",
    A,
    `A decision of member ${A} delisted the media of case ${R}.`,
    `Eine Entscheidung von Mitglied ${A} hat die Medien des Falls ${R} delistet.`,
  ],
  [
    "media_delist",
    null,
    `A decision of the hub delisted the media of case ${R}.`,
    `Eine Entscheidung des Hubs hat die Medien des Falls ${R} delistet.`,
  ],
  [
    "account_suspend",
    A,
    `A decision of member ${A} suspended the author of the content of case ${R}.`,
    `Eine Entscheidung von Mitglied ${A} hat das Konto hinter dem Inhalt des Falls ${R} gesperrt.`,
  ],
  [
    "suspension_end",
    A,
    `Member ${A} ended the suspension by the decision of case ${R} early.`,
    `Mitglied ${A} hat die Sperre durch die Entscheidung des Falls ${R} vorzeitig beendet.`,
  ],
  [
    "account_close",
    A,
    `A decision of member ${A} closed the account behind the content of case ${R}, after an earlier suspension.`,
    `Eine Entscheidung von Mitglied ${A} hat das Konto hinter dem Inhalt des Falls ${R} nach einer früheren Sperre geschlossen.`,
  ],
  [
    "account_close_grave",
    A,
    `A decision of member ${A} closed the account behind the content of case ${R}, since the content was too grave for a warning.`,
    `Eine Entscheidung von Mitglied ${A} hat das Konto hinter dem Inhalt des Falls ${R} geschlossen, weil der Inhalt für eine Verwarnung zu schwerwiegend war.`,
  ],
  [
    "handle_remove",
    A,
    `A decision of member ${A} removed the handle in case ${R}, which hides the whole profile.`,
    `Eine Entscheidung von Mitglied ${A} hat im Fall ${R} den Handle entfernt, was das ganze Profil verbirgt.`,
  ],
  [
    "display_name_remove",
    A,
    `A decision of member ${A} removed the name on the profile in case ${R}.`,
    `Eine Entscheidung von Mitglied ${A} hat im Fall ${R} den Namen im Profil entfernt.`,
  ],
  [
    "bio_remove",
    A,
    `A decision of member ${A} removed the bio in case ${R}.`,
    `Eine Entscheidung von Mitglied ${A} hat im Fall ${R} den Text über sich entfernt.`,
  ],
  [
    "goal_remove",
    A,
    `A decision of member ${A} removed what the person collects money for in case ${R}.`,
    `Eine Entscheidung von Mitglied ${A} hat im Fall ${R} entfernt, wofür die Person Geld sammelt.`,
  ],
  [
    "links_remove",
    A,
    `A decision of member ${A} removed the links in case ${R}.`,
    `Eine Entscheidung von Mitglied ${A} hat im Fall ${R} die Links entfernt.`,
  ],
  [
    "title_remove",
    A,
    `A decision of member ${A} removed the title in case ${R}.`,
    `Eine Entscheidung von Mitglied ${A} hat im Fall ${R} den Titel entfernt.`,
  ],
  [
    "legal_notice_remove",
    A,
    `A decision of member ${A} removed the legal notice in case ${R}.`,
    `Eine Entscheidung von Mitglied ${A} hat im Fall ${R} das Impressum entfernt.`,
  ],
  [
    "picture_remove",
    A,
    `A decision of member ${A} removed the picture of a page in case ${R}.`,
    `Eine Entscheidung von Mitglied ${A} hat im Fall ${R} das Bild einer Seite entfernt.`,
  ],
  [
    "complaint_decide",
    A,
    `Member ${A} decided a complaint about case ${R}.`,
    `Mitglied ${A} hat eine Beschwerde zum Fall ${R} entschieden.`,
  ],
  [
    "server_reboot",
    A,
    `Member ${A} asked for a reboot of the server with the hexadecimal id ${R}.`,
    `Mitglied ${A} hat den Neustart des Servers mit der hexadezimalen Id ${R} angefordert.`,
  ],
  [
    "costs_enter",
    A,
    `Member ${A} entered cost entries into the ledger.`,
    `Mitglied ${A} hat Kosteneinträge in das Kassenbuch eingetragen.`,
  ],
  [
    "account_export",
    A,
    `Member ${A} exported account ${R} on the server.`,
    `Mitglied ${A} hat das Konto ${R} auf dem Server exportiert.`,
  ],
  [
    "account_delete",
    A,
    `Member ${A} deleted account ${R} on the server.`,
    `Mitglied ${A} hat das Konto ${R} auf dem Server gelöscht.`,
  ],
  [
    "kept_export",
    A,
    `Member ${A} opened on the server what case ${R} keeps of terrorist content.`,
    `Mitglied ${A} hat auf dem Server geöffnet, was der Fall ${R} von einem terroristischen Inhalt aufbewahrt.`,
  ],
  [
    "kept_extend",
    A,
    `Member ${A} set a later end on the server for what case ${R} keeps of terrorist content.`,
    `Mitglied ${A} hat auf dem Server verlängert, wie lange der Fall ${R} einen terroristischen Inhalt aufbewahrt.`,
  ],
  [
    "order_enter",
    A,
    `Member ${A} entered order ${R} of an authority.`,
    `Mitglied ${A} hat die Anordnung ${R} einer Behörde eingetragen.`,
  ],
  [
    "order_answer",
    A,
    `Member ${A} closed order ${R}: the authority has the answer, or no authority ordered it. The page "Orders of authorities" says which.`,
    `Mitglied ${A} hat die Anordnung ${R} abgeschlossen: Die Behörde hat die Antwort, oder keine Behörde hat das angeordnet. Was davon gilt, steht auf der Seite „Anordnungen von Behörden“.`,
  ],
  [
    "payment_refund",
    A,
    `Member ${A} asked for a refund of payment ${R}.`,
    `Mitglied ${A} hat eine Erstattung der Zahlung ${R} angefordert.`,
  ],
  [
    "refund_settle",
    A,
    `Member ${A} noted that the failed refund of payment ${R} is paid in another way.`,
    `Mitglied ${A} hat vermerkt, dass die gescheiterte Erstattung der Zahlung ${R} auf anderem Weg ausgezahlt wird.`,
  ],
  [
    "transfer_send",
    A,
    `Member ${A} asked to send the refused transfer of payment ${R} again.`,
    `Mitglied ${A} hat angefordert, die abgelehnte Überweisung der Zahlung ${R} erneut zu senden.`,
  ],
  [
    "transfer_reverse",
    A,
    `Member ${A} asked again to take back the transfer of payment ${R}.`,
    `Mitglied ${A} hat erneut angefordert, die Überweisung der Zahlung ${R} zurückzuholen.`,
  ],
  [
    "transfers_suspend",
    A,
    `Member ${A} held back all transfers to the recipient of payment ${R}.`,
    `Mitglied ${A} hat alle Überweisungen an die Person angehalten, die Zahlung ${R} erhält.`,
  ],
  [
    "transfers_resume",
    A,
    `Member ${A} let the transfers to the recipient of payment ${R} go on.`,
    `Mitglied ${A} hat die Überweisungen an die Person wieder freigegeben, die Zahlung ${R} erhält.`,
  ],
  [
    "payment_close",
    A,
    `Member ${A} closed the case of payment ${R}.`,
    `Mitglied ${A} hat den Fall zur Zahlung ${R} geschlossen.`,
  ],
  [
    "transparency_publish",
    A,
    `Member ${A} published the transparency numbers of ${R}.`,
    `Mitglied ${A} hat die Transparenzzahlen von ${R} veröffentlicht.`,
  ],
  [
    "from_a_newer_hub\u202E",
    A,
    `Member ${A}: “from_a_newer_hub[U+202E]” on ${R}. This version of the admin app does not know this action.`,
    `Mitglied ${A}: „from_a_newer_hub[U+202E]“ an ${R}. Diese Version der Admin-App kennt diese Aktion nicht.`,
  ],
])("the entry %j by %s says who did what to which id", (action, actor, en, de) => {
  expect(entrySentence(intl.en, entry(1, action, actor))).toBe(en);
  expect(entrySentence(intl.de, entry(1, action, actor))).toBe(de);
});

test("an entry's time shows the date and the time to the second", () => {
  expect(logTime(intl.en, 1767225601)).toBe("Jan 1, 2026, 12:00:01 AM UTC");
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
