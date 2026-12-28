import { PillButton, Text } from "@whitespace/ui";
import { useCallback, useState } from "react";
import { type IntlShape, useIntl } from "react-intl";
import { partsPath } from "../collaborations/routes";
import { isolate } from "../i18n/isolate";
import { NAMED_LABELS } from "../i18n/namedLabels";
import { useLinkTo } from "../navigation/useLinkTo";
import type { AccountApi } from "../session/controller";
import { DecisionsPage } from "../statements/DecisionsPage";
import { dateOf } from "../statements/sentences";
import { euros } from "./amount";
import type { PartPayment } from "./api";
import { fullName, type Other } from "./other";
import { arrival, Receipt } from "./Receipt";
import { PaymentPanel, useList } from "./SupportLists";
import { useRead } from "./useRead";

const WORDS = {
  title: "money.paid.title",
  intro: "money.paid.intro",
  empty: "money.paid.empty",
  rule: null,
  loading: "money.list.loading",
  more: "money.list.more",
  loadingMore: "money.list.loadingMore",
} as const;

/** What the payment was for. An older hub sends no `work`, and `null` means that no words are left. */
function workOf(intl: IntlShape, { work, is_month }: PartPayment): string {
  const known = work === undefined ? "Unnamed" : work === null ? "Gone" : "";
  return intl.formatMessage(
    { id: `money.paid.${is_month ? "month" : "part"}${known}` },
    { title: isolate(work?.title ?? ""), shows: isolate(work?.shows ?? "") },
  );
}

/** Whether money went back, and how much as far as the hub says it. */
function backOf(intl: IntlShape, { state, given_back }: PartPayment): string {
  const back = given_back == null ? "unknown" : euros(intl, given_back);
  return intl.formatMessage({ id: "money.paid.back" }, { state, back });
}

function linesOf(intl: IntlShape, payment: PartPayment, from: string, to: Other, asOf: number) {
  const { id } = payment;
  return [
    ...arrival(intl, payment),
    to === null
      ? intl.formatMessage({ id: "money.paid.whoDeleted" }, { from })
      : intl.formatMessage({ id: "money.paid.who" }, { from, to: fullName(intl, to) }),
    workOf(intl, payment),
    intl.formatMessage(
      { id: "money.receipt.asOf" },
      { date: dateOf(asOf), state: backOf(intl, payment) },
    ),
    intl.formatMessage({ id: "money.receipt.number" }, { id }),
    intl.formatMessage({ id: "money.paid.noInvoice" }),
  ];
}

/** What an organisation paid for agreed work, with a receipt for each payment. For its owners. */
export function PaidScreen({ api, organisation }: { api: AccountApi; organisation: string }) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const [read] = useState(() => api.money.paidBy(organisation));
  const list = useList(api, read, (payment: PartPayment) => payment.other);
  const [page] = useRead(
    useCallback(() => api.organisations.read(organisation), [api, organisation]),
  );
  const payer = page?.ok ? isolate(`${page.value.name} (${organisation})`) : organisation;
  return (
    <DecisionsPage list={list} words={WORDS} testID="paid">
      {({ id, payment, other, asOf }) => (
        <PaymentPanel
          key={id}
          {...{ payment, other, nobody: "money.list.deleted", at: payment.paid_at }}
        >
          <Text>{workOf(intl, payment)}</Text>
          <Text>{backOf(intl, payment)}</Text>
          <Receipt {...{ api, payment }} lines={linesOf(intl, payment, payer, other, asOf)} />
          <PillButton
            label={intl.formatMessage({ id: NAMED_LABELS.paidParts.label })}
            name={intl.formatMessage(
              { id: NAMED_LABELS.paidParts.name },
              { amount: euros(intl, payment.amount), date: dateOf(payment.paid_at ?? 0) },
            )}
            {...linkTo(partsPath(payment.request, organisation))}
          />
        </PaymentPanel>
      )}
    </DecisionsPage>
  );
}
