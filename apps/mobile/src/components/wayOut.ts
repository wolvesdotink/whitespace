import { router } from "expo-router";
import type { IntlShape } from "react-intl";
import type { Problem } from "../session/problems";

/**
 * The way to the decision that keeps the person's account suspended or
 * closed, which no other try changes, or null for any other `problem`.
 */
export function decisionBehind(problem: Problem, intl: IntlShape) {
  if (problem.kind !== "account_suspended" && problem.kind !== "account_closed") return null;
  return {
    label: intl.formatMessage({ id: "statements.link" }),
    onPress: () => router.push("/decisions"),
  };
}

/** What the person can do about `problem`: `retry`, or reading the decision behind it. */
export function wayOut<A extends { readonly label: string; readonly onPress: () => void }>(
  problem: Problem,
  retry: A,
  intl: IntlShape,
): A {
  return { ...retry, ...decisionBehind(problem, intl) };
}
