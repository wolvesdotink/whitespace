import type { MessageId } from "@whitespace/i18n";
import { Panel, Text } from "@whitespace/ui";
import { type ReactNode, useState } from "react";
import { useIntl } from "react-intl";
import { useLinkTo } from "../navigation/useLinkTo";
import { BylineView } from "../page/Timeline";
import { bylineOf } from "../people/PeopleList";
import { pageHref } from "../people/routes";
import type { AccountApi } from "../session/controller";
import { type Byline, bylinesOf } from "../state/accountStores";
import { PagedList, type PageReader } from "../state/pagedList";
import { DecisionsPage } from "../statements/DecisionsPage";
import { dateOf } from "../statements/sentences";
import { euros } from "./amount";
import type { GivenPayment, ReceivedPayment } from "./api";
import { Receipt } from "./Receipt";
import { givenState, receivedState } from "./state";

const wordsOf = (side: "received" | "given") =>
  ({
    title: `money.${side}.title`,
    intro: `money.${side}.intro`,
    empty: `money.${side}.empty`,
    loading: "money.list.loading",
    more: "money.list.more",
    loadingMore: "money.list.loadingMore",
  }) as const;

/** The account on the other side of a payment, or `null` if the hub names none. */
type Other = { readonly account: string; readonly byline: Byline } | null;

type Entry<T> = {
  readonly id: string;
  readonly payment: T;
  readonly other: Other;
  /** When the hub was asked, in Unix seconds. */
  readonly asOf: number;
};

/** A list of payments, each with the account that `otherOf` finds on its other side. */
function useList<T extends { readonly id: string }>(
  api: AccountApi,
  read: PageReader<T>,
  otherOf: (payment: T) => string | null | undefined,
) {
  const [list] = useState(() => {
    return new PagedList<Entry<T>>(async (cursor) => {
      const asOf = Math.floor(Date.now() / 1000);
      const page = await read(cursor);
      if (!page.ok) return page;
      const accounts = page.value.items.flatMap((payment) => otherOf(payment) ?? []);
      const bylines = await bylinesOf(api, accounts);
      const items = page.value.items.map((payment) => {
        const account = otherOf(payment) ?? "";
        const byline = bylines.get(account);
        return { id: payment.id, payment, other: byline ? { account, byline } : null, asOf };
      });
      return { ok: true, value: { ...page.value, items } };
    });
  });
  return list;
}

/** What this account got: how much of each payment is its own, and where the money is. */
export function ReceivedScreen({ api }: { api: AccountApi }) {
  const intl = useIntl();
  const list = useList(api, api.money.readReceived, (payment: ReceivedPayment) => payment.giver);
  return (
    <DecisionsPage list={list} words={wordsOf("received")} testID="received">
      {({ id, payment, other }) => {
        const { amount, fee, commission, share, visibility } = payment;
        const nobody = visibility === "unnamed" ? "money.received.unnamed" : "money.list.deleted";
        return (
          <PaymentPanel key={id} {...{ payment, other, nobody, at: payment.paid_at }}>
            {share > 0 && payment.state !== "going_back" && (
              <Text>
                {intl.formatMessage(
                  { id: "money.received.shares" },
                  {
                    amount: euros(intl, amount),
                    fee: euros(intl, fee),
                    commission: euros(intl, commission),
                    share: euros(intl, share),
                  },
                )}
              </Text>
            )}
            <Text>{receivedState(intl, payment)}</Text>
          </PaymentPanel>
        );
      }}
    </DecisionsPage>
  );
}

/** What this account gave, and a receipt for each payment that arrived. */
export function GivenScreen({ api }: { api: AccountApi }) {
  const intl = useIntl();
  const list = useList(api, api.money.readGiven, (payment: GivenPayment) => payment.recipient);
  return (
    <DecisionsPage list={list} words={wordsOf("given")} testID="given">
      {({ id, payment, other, asOf }) => (
        <PaymentPanel
          key={id}
          {...{ payment, other, at: payment.paid_at ?? payment.opened_at }}
          nobody="money.list.deleted"
        >
          <Text>{givenState(intl, payment)}</Text>
          {payment.paid_at != null && (
            <Receipt {...{ api, payment, asOf }} to={other?.byline ?? null} />
          )}
        </PaymentPanel>
      )}
    </DecisionsPage>
  );
}

function PaymentPanel({
  payment,
  other,
  at,
  nobody,
  children,
}: {
  payment: GivenPayment | ReceivedPayment;
  other: Other;
  at: number | null | undefined;
  /** What stands in place of a name the hub does not give. */
  nobody: MessageId;
  children: ReactNode;
}) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  return (
    <Panel gap="md" testID="payment">
      <Text variant="title" level={2}>
        {intl.formatMessage(
          { id: "money.list.heading" },
          { price: euros(intl, payment.amount), date: dateOf(at ?? 0) },
        )}
      </Text>
      {other === null ? (
        <Text>{intl.formatMessage({ id: nobody })}</Text>
      ) : (
        <BylineView
          byline={bylineOf(other.byline, intl, (handle) => linkTo(pageHref(handle, other.account)))}
        />
      )}
      {children}
    </Panel>
  );
}
