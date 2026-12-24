import type { MessageId } from "@whitespace/i18n";
import { Panel, PillButton, Text } from "@whitespace/ui";
import { type ReactNode, useState } from "react";
import { useIntl } from "react-intl";
import { isolate } from "../i18n/isolate";
import { useLinkTo } from "../navigation/useLinkTo";
import { BylineView } from "../page/Timeline";
import { bylineOf, nameOf } from "../people/PeopleList";
import { pageHref } from "../people/routes";
import type { AccountApi } from "../session/controller";
import { type Byline, bylinesOf, type NameReader } from "../state/accountStores";
import { PagedList, type PageReader } from "../state/pagedList";
import { DecisionsPage } from "../statements/DecisionsPage";
import { dateOf } from "../statements/sentences";
import { euros } from "./amount";
import type { GivenPayment, ReceivedPayment } from "./api";
import { Receipt } from "./Receipt";
import { MONTHLY_PATH } from "./routes";
import { ShownName } from "./ShownName";
import { givenState, receivedState } from "./state";

const wordsOf = (side: "received" | "given") =>
  ({
    title: `money.${side}.title`,
    intro: `money.${side}.intro`,
    empty: `money.${side}.empty`,
    rule: null,
    loading: "money.list.loading",
    more: "money.list.more",
    loadingMore: "money.list.loadingMore",
  }) as const;

/** The account on the other side of a payment, or `null` if the hub names none. */
export type Other = { readonly account: string; readonly byline: Byline } | null;

type Entry<T> = {
  readonly id: string;
  readonly payment: T;
  readonly other: Other;
  /** When the hub was asked, in Unix seconds. */
  readonly asOf: number;
};

/** A list of payments, monthly supports or supporters, each with the account that `otherOf` finds on its other side. */
export function useList<T extends { readonly id: string }>(
  api: NameReader,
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
            {payment.goal != null && (
              <Text>
                {intl.formatMessage({ id: "money.received.goal" }, { goal: payment.goal })}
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
  const linkTo = useLinkTo();
  const list = useList(api, api.money.readGiven, (payment: GivenPayment) => payment.recipient);
  const monthly = (
    <PillButton
      label={intl.formatMessage({ id: "money.monthly.title" })}
      {...linkTo(MONTHLY_PATH)}
    />
  );
  /** The hub names the giver no more for anything they gave to `account`. */
  const taken = (account: string) => {
    for (const { id, payment } of list.getSnapshot().items) {
      if (payment.recipient !== account || payment.visibility !== "public") continue;
      list.update(id, (entry) => ({ ...entry, payment: { ...payment, visibility: "recipient" } }));
    }
  };
  return (
    <DecisionsPage list={list} words={wordsOf("given")} testID="given" action={monthly}>
      {({ id, payment, other, asOf }) => (
        <PaymentPanel
          key={id}
          {...{ payment, other, at: payment.paid_at ?? payment.opened_at }}
          nobody={payment.platform ? "money.platform.name" : "money.list.deleted"}
        >
          <Text>{givenState(intl, payment)}</Text>
          {payment.paid_at != null && (
            <Receipt {...{ api, payment, asOf }} to={other?.byline ?? null} />
          )}
          {payment.paid_at != null && other !== null && (
            <ShownName
              {...{ api, account: other.account, name: isolate(nameOf(other.byline, intl)) }}
              shown={payment.visibility === "public" && payment.state !== "given_back"}
              onTaken={() => taken(other.account)}
            />
          )}
        </PaymentPanel>
      )}
    </DecisionsPage>
  );
}

function PaymentPanel({
  payment,
  at,
  ...panel
}: {
  payment: GivenPayment | ReceivedPayment;
  at: number | null | undefined;
} & Omit<Parameters<typeof SidePanel>[0], "title" | "testID">) {
  const intl = useIntl();
  const price = euros(intl, payment.amount);
  const values = { price, date: dateOf(at ?? 0) };
  const title = intl.formatMessage({ id: "money.list.heading" }, values);
  return <SidePanel testID="payment" title={title} {...panel} />;
}

/** What went to or came from the account on the other side, under `title`. */
export function SidePanel({
  title,
  other,
  nobody,
  testID,
  children,
}: {
  title: string;
  other: Other;
  testID: string;
  /** What stands in place of a name the hub does not give. */
  nobody: MessageId;
  children: ReactNode;
}) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  return (
    <Panel gap="md" testID={testID}>
      <Text variant="title" level={2}>
        {title}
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
