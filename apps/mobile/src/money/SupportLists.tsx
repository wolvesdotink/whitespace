import type { MessageId } from "@whitespace/i18n";
import { Panel, PillButton, Text } from "@whitespace/ui";
import { type ReactNode, useState } from "react";
import { useIntl } from "react-intl";
import { isolate } from "../i18n/isolate";
import { useLinkTo } from "../navigation/useLinkTo";
import { organisationPageHref } from "../organisations/routes";
import { BylineView } from "../page/Timeline";
import { bylineOf } from "../people/PeopleList";
import { pageHref } from "../people/routes";
import type { AccountApi } from "../session/controller";
import { PagedList, type PageReader } from "../state/pagedList";
import { DecisionsPage } from "../statements/DecisionsPage";
import { dateOf } from "../statements/sentences";
import { euros } from "./amount";
import type { GivenPayment, ReceivedPayment } from "./api";
import { type Other, otherName, othersOf, projectsOf } from "./other";
import { giftLines, Receipt } from "./Receipt";
import { MONTHLY_PATH } from "./routes";
import { ShownName } from "./ShownName";
import { givenState, receivedState } from "./state";
import { useReceiving } from "./useReceiving";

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

const WORDS_OF = {
  organisation: {
    title: "money.organisation.received",
    intro: "money.organisation.receivedIntro",
  },
  project: { title: "money.project.received", intro: "money.project.receivedIntro" },
} as const;

type Entry<T> = {
  readonly id: string;
  readonly payment: T;
  readonly other: Other;
  /** The project it is for, if any. */
  readonly project: Other;
  /** When the hub was asked, in Unix seconds. */
  readonly asOf: number;
};

/** A list of payments or monthly supports, each with the account that `otherOf` finds on its other side, and its project. */
export function useList<T extends { readonly id: string; readonly project?: string | null }>(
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
      const ids = page.value.items.flatMap(({ project }) => project ?? []);
      const [others, projects] = await Promise.all([othersOf(api, accounts), projectsOf(api, ids)]);
      const items = page.value.items.map((payment) => {
        const other = others.get(otherOf(payment) ?? "") ?? null;
        const project = projects.get(payment.project ?? "") ?? null;
        return { id: payment.id, payment, other, project, asOf };
      });
      return { ok: true, value: { ...page.value, items } };
    });
  });
  return list;
}

/**
 * What this account got, or an organisation it owns, or a project it belongs
 * to: how much of each payment is the reader's own, and where that is.
 */
export function ReceivedScreen({
  api,
  organisation,
  project,
}: {
  api: AccountApi;
  organisation?: string;
  project?: string;
}) {
  const intl = useIntl();
  const money = useReceiving(api, organisation);
  const [read] = useState(() =>
    project === undefined ? money.readReceived : api.money.receivedBy(project),
  );
  const list = useList(api, read, (payment: ReceivedPayment) => payment.giver);
  const words = wordsOf("received");
  return (
    <DecisionsPage
      list={list}
      words={{
        ...words,
        ...(organisation !== undefined && WORDS_OF.organisation),
        ...(project !== undefined && WORDS_OF.project),
      }}
      testID="received"
    >
      {({ id, payment, other, project: from }) => {
        const { amount, fee, commission, share, fund, visibility } = payment;
        const back = payment.state === "going_back";
        const nobody = visibility === "unnamed" ? "money.received.unnamed" : "money.list.deleted";
        return (
          <PaymentPanel key={id} {...{ payment, other, nobody, at: payment.paid_at }}>
            {from !== null && project === undefined && (
              <Text>
                {from.kind === "project" && from.name == null
                  ? otherName(from, intl)
                  : intl.formatMessage(
                      { id: "money.project.for" },
                      { name: isolate(otherName(from, intl)) },
                    )}
              </Text>
            )}
            {(share > 0 || (fund ?? 0) > 0) && !back && (
              <Text>
                {intl.formatMessage(
                  { id: from === null ? "money.received.shares" : "money.project.shares" },
                  {
                    amount: euros(intl, amount),
                    fee: euros(intl, fee),
                    commission: euros(intl, commission),
                    share: euros(intl, share),
                  },
                )}
              </Text>
            )}
            {fund != null && fund > 0 && !back && (
              <Text>
                {intl.formatMessage({ id: "money.project.fund" }, { fund: euros(intl, fund) })}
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
  /** The hub names the giver no more for anything they gave to `of`. */
  const taken = (of: string) => {
    for (const { id, payment } of list.getSnapshot().items) {
      if (payment.recipient !== of && payment.project !== of) continue;
      if (payment.visibility !== "public") continue;
      list.update(id, (entry) => ({ ...entry, payment: { ...payment, visibility: "recipient" } }));
    }
  };
  return (
    <DecisionsPage list={list} words={wordsOf("given")} testID="given" action={monthly}>
      {({ id, payment, other: account, project, asOf }) => {
        const other = account ?? project;
        return (
          <PaymentPanel
            key={id}
            {...{ payment, other, at: payment.paid_at ?? payment.opened_at }}
            nobody={payment.platform ? "money.platform.name" : "money.list.deleted"}
          >
            <Text>{givenState(intl, payment)}</Text>
            {payment.paid_at != null && (
              <Receipt {...{ api, payment }} lines={giftLines(intl, payment, other, asOf)} />
            )}
            {payment.paid_at != null && other !== null && (
              <ShownName
                {...{ api, other }}
                shown={payment.visibility === "public" && payment.state !== "given_back"}
                onTaken={() => taken(other.id)}
              />
            )}
          </PaymentPanel>
        );
      }}
    </DecisionsPage>
  );
}

export function PaymentPanel({
  payment,
  at,
  ...panel
}: {
  payment: Pick<GivenPayment, "amount">;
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
      ) : other.kind === "project" ? (
        <BylineView byline={{ name: otherName(other, intl) }} />
      ) : (
        <BylineView
          byline={bylineOf(
            other.byline,
            intl,
            (handle) => linkTo(pageHref(handle, other.id)),
            (organisation) => linkTo(organisationPageHref(organisation)),
          )}
        />
      )}
      {children}
    </Panel>
  );
}
