import { router } from "expo-router";
import type { IntlShape } from "react-intl";
import type { Problem } from "../session/problems";

/**
 * What the person can do about `problem`: `retry`, or, while a moderator's
 * decision keeps their account suspended or closed, which no other try
 * changes, reading that decision.
 */
export function wayOut<A extends { readonly label: string; readonly onPress: () => void }>(
  problem: Problem,
  retry: A,
  intl: IntlShape,
): A {
  if (problem.kind !== "account_suspended" && problem.kind !== "account_closed") return retry;
  return {
    ...retry,
    label: intl.formatMessage({ id: "statements.link" }),
    onPress: () => router.push("/decisions"),
  };
}
