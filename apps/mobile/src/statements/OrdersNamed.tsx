import { Text } from "@whitespace/ui";
import { useIntl } from "react-intl";
import type { Statement } from "../session/controller";
import { say, UNKNOWN_LANGUAGE } from "./DecisionsPage";
import { orderLines } from "./sentences";

/**
 * The orders of authorities that name what a statement is about: which each is,
 * where it holds and how to contest it there, the last two as a moderator noted
 * them from the authority's mail (moderation protocol section 6).
 */
export function OrdersNamed({ orders }: { orders: NonNullable<Statement["orders"]> }) {
  const intl = useIntl();
  return orders.map((view) => {
    const { country, received_at, redress, reference, territory } = view.order;
    const key = `${country} ${reference} ${received_at}`;
    return [
      <Text key={key} variant="label" level={3}>
        {intl.formatMessage({ id: "statements.orderTitle" })}
      </Text>,
      ...orderLines(view).map((line) => <Text key={`${key} ${line.id}`}>{say(intl, line)}</Text>),
      ...(
        [
          ["statements.orderTerritory", territory],
          ["statements.orderRedress", redress],
        ] as const
      ).flatMap(([label, words]) => [
        <Text key={`${key} ${label}`} tone="muted">
          {intl.formatMessage({ id: label })}
        </Text>,
        <Text key={`${key} ${label}.words`} {...UNKNOWN_LANGUAGE}>
          {words}
        </Text>,
      ]),
    ];
  });
}
