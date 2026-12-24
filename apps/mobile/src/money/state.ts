import type { IntlShape } from "react-intl";
import { dateOf } from "../statements/sentences";
import type { GivenPayment, ReceivedPayment } from "./api";

/** Whether nobody can pay an open payment any more. The hub waits for the provider to say how it ended. */
export const isOver = ({ state, expires_at }: GivenPayment) =>
  state === "open" && expires_at * 1000 <= Date.now();

/** Why money of a payment goes or went back, after a space, or nothing. */
const reason = (intl: IntlShape, { gone_back }: GivenPayment | ReceivedPayment) =>
  gone_back == null ? "" : ` ${intl.formatMessage({ id: `money.gone_back.${gone_back}` })}`;

/** Where a payment stands, as its giver reads it. */
export function givenState(intl: IntlShape, payment: GivenPayment, over = isOver(payment)): string {
  const { state, gone_back, expires_at } = payment;
  const back = state === "paid" && gone_back != null;
  const id = back
    ? "money.payment.goingBack"
    : state === "paid" && payment.platform
      ? "money.platform.paid"
      : (`money.payment.${over ? "over" : state}` as const);
  return intl.formatMessage({ id }, { until: dateOf(expires_at) }) + reason(intl, payment);
}

/** Where the money is, as its recipient reads it. */
export function receivedState(intl: IntlShape, payment: ReceivedPayment): string {
  const date = dateOf(payment.due_at ?? 0);
  return (
    intl.formatMessage({ id: `money.received.${payment.state}` }, { date }) + reason(intl, payment)
  );
}
