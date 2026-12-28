// The orders of authorities that name what a case is about, as a moderator
// copied them from the authority's mail.

import { systemClock } from "@whitespace/crypto";
import { Panel, Text } from "@whitespace/ui";
import { useEffect, useState } from "react";
import { useIntl } from "react-intl";
import { useText } from "../i18n";
import { Quoted } from "./content";
import { type OrderView, timeLeft, when, word } from "./words";

/** How often the time left is counted again, in milliseconds. */
const TICK = 20_000;

/** How long after its receipt another country's order can be brought before our own authority, in seconds. */
const EXAMINATION = 48 * 3600;

/** The orders on a case. While it is `open`, each that holds and has a deadline says how much time is left. */
export function CaseOrders({ orders, open }: { orders: readonly OrderView[]; open: boolean }) {
  const t = useText();
  const [now, setNow] = useState(systemClock);
  const holding = orders.filter(({ ended }) => open && ended == null);
  const counts = holding.some(({ order }) => order.deadline_at != null);
  useEffect(() => {
    if (!counts) return;
    const timer = setInterval(() => setNow(systemClock()), TICK);
    return () => clearInterval(timer);
  }, [counts]);
  if (orders.length === 0) return null;
  return (
    <>
      <Text variant="title" level={2}>
        {t("order.title")}
      </Text>
      {holding.length > 0 && <Text>{t("order.not_yours_to_judge")}</Text>}
      {orders.map((view) => (
        <OrderPanel key={view.order_id} view={view} now={holding.includes(view) ? now : null} />
      ))}
    </>
  );
}

/** One order: what it asks and by when, then the authority's own words. `now` is `null` when no time is left to count. */
export function OrderPanel({ view, now }: { view: OrderView; now: number | null }) {
  const t = useText();
  const intl = useIntl();
  const { order } = view;
  const deadline = order.deadline_at ?? null;
  const silence = view.silent_until ?? null;
  return (
    <Panel>
      <Text>
        {t("order.about", { kind: order.kind, received: when(intl, order.received_at) })}
        {order.category != null &&
          ` ${t("order.category", { category: word(t, "category", order.category) })}`}
      </Text>
      <Text>
        {deadline === null
          ? t("order.no_deadline")
          : t("order.deadline", { due: when(intl, deadline) })}
        {deadline !== null && now !== null && ` ${timeLeft(intl, deadline, now)}`}
      </Text>
      {view.ended != null && (
        <Text>
          {t("order.ended", {
            ended: view.ended,
            at: when(intl, view.ended_at ?? 0),
            staff: view.ended_by ?? "",
          })}
        </Text>
      )}
      {silence !== null && !view.not_an_order && (
        <Text>
          {t(silence > systemClock() ? "order.silence" : "order.silence_over", {
            until: when(intl, silence),
          })}
        </Text>
      )}
      {view.silence_reference != null && (
        <Quoted label={t("order.silence_reference")} text={view.silence_reference} />
      )}
      <Quoted label={t("order.authority")} text={`${order.authority} (${order.country})`} />
      {order.cross_border && <Text>{t("order.cross_border")}</Text>}
      {order.cross_border && order.kind === "terrorist" && view.ended == null && (
        <Text>
          {t("order.examination", { until: when(intl, order.received_at + EXAMINATION) })}
        </Text>
      )}
      <Quoted label={t("order.reference")} text={order.reference} />
      <Quoted label={t("order.legal_basis")} text={order.legal_basis} />
      <Quoted label={t("order.territory")} text={order.territory} />
      <Quoted label={t("order.redress")} text={order.redress} />
      <Text variant="caption">
        {t("order.entered", { entered: when(intl, view.entered_at), staff: view.staff })}
      </Text>
    </Panel>
  );
}
