// What the Payments section says about a payment and what it sends, as pure
// functions of the hub's answers. A reason or an action is taken as a
// string, since a newer hub can send one this version has no words for.

import type { ApiError, components } from "@whitespace/api-client";
import type { AdminMessageId } from "@whitespace/i18n/admin";
import type { IntlShape } from "react-intl";
import { type Sent, sentWith } from "../moderation/decision";
import { caseIdIn, isMessageId, plain, when } from "../moderation/words";

export type PaymentView = components["schemas"]["PaymentCaseView"];
export type PaymentAction = components["schemas"]["PaymentAction"];
export type PaymentActionInput = components["schemas"]["PaymentActionInput"];

/** One payment of the list, with every reason the hub names for it. */
export interface Row {
  readonly payment: string;
  readonly reasons: readonly string[];
}

/** The hub's list, which holds a payment once for each reason, with one row for each payment. */
export function rowsOf(cases: readonly components["schemas"]["PaymentCase"][]): Row[] {
  const rows = new Map<string, string[]>();
  for (const { payment, reason } of cases) {
    rows.set(payment, [...(rows.get(payment) ?? []), reason]);
  }
  return [...rows].map(([payment, reasons]) => ({ payment, reasons }));
}

/** The payment id in `text`, also with the hyphens the payment provider shows it with, or `null`. */
export function paymentIdIn(text: string): string | null {
  return caseIdIn(text.replaceAll("-", ""));
}

/** What a reason code of the hub means and what helps. */
export function reasonText(intl: IntlShape, code: string): string {
  const id = `payments.reason.${code}`;
  return isMessageId(id)
    ? intl.formatMessage({ id })
    : intl.formatMessage({ id: "payments.reason_unknown" }, { code: plain(code) });
}

/** Where the payment stands as its supporter reads it, or `null` before the money is there. */
export function supporterText(intl: IntlShape, view: PaymentView): string | null {
  const { supporter, actions } = view;
  // Whoever reads this has to know that the note itself paid nobody.
  const note = actions.findLast(({ action }) => action === "settle_refund");
  if (supporter === "paid" && note !== undefined) {
    return intl.formatMessage({ id: "payments.supporter.noted" }, { date: when(intl, note.at) });
  }
  const id = `payments.supporter.${supporter}`;
  return isMessageId(id) ? intl.formatMessage({ id }) : null;
}

/** What a button for `action` says, or `null` for one this version does not know. */
export function actionLabel(action: string): AdminMessageId | null {
  const id = `payments.do.${action}`;
  return isMessageId(id) ? id : null;
}

/** An amount of the hub, in the smallest unit of a currency that has a hundred of them. */
export function money(intl: IntlShape, amount: number, currency: string): string {
  return intl.formatNumber(amount / 100, { style: "currency", currency });
}

/** What the words about holding money back need: whether it is the money of a project. */
export const wordsFor = (view: PaymentView) => ({ project: `${view.to_project}` });

/** The question before `action`: what it does to whom, with the amount it is about. */
export function questionOf(intl: IntlShape, view: PaymentView, action: PaymentAction): string {
  const amount = action === "settle_refund" ? view.refund_owed : view.amount;
  return intl.formatMessage(
    { id: `payments.ask.${action}` },
    {
      ...wordsFor(view),
      amount: money(intl, amount, view.currency),
      deleted: `${view.recipient_deleted}`,
      suspended: `${view.suspended}`,
    },
  );
}

/** `action` with its `reason`, under a new id that a repeat keeps. */
export function inputOf(action: PaymentAction, reason: string): PaymentActionInput {
  return { id: crypto.randomUUID().replaceAll("-", ""), action, reason };
}

/**
 * What the hub's answer to an action means: `first` when the payment does
 * not allow it any more. The hub knows a repeat by its id before it asks
 * that, so then nothing was done, on a retry too.
 */
export function sentOf(error: ApiError): Sent<never> {
  return sentWith(error, (problem) =>
    problem.is("action_not_possible") ? { kind: "first" } : null,
  );
}
