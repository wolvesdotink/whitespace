import { router } from "expo-router";
import type { IntlShape } from "react-intl";
import { DEVICES_PATH } from "../devices/devices";
import type { Problem } from "../session/problems";

/**
 * The way to the page that says what no other try changes: the decision that
 * keeps the person's account suspended or closed, or the account's devices,
 * whose read finds the block of this one. Null for any other `problem`.
 */
export function pageBehind(problem: Problem, intl: IntlShape) {
  switch (problem.kind) {
    case "account_suspended":
    case "account_closed":
      return {
        label: intl.formatMessage({ id: "statements.link" }),
        onPress: () => router.push("/decisions"),
      };
    case "device_paused":
      return {
        label: intl.formatMessage({ id: "devices.title" }),
        onPress: () => router.push(DEVICES_PATH),
      };
    default:
      return null;
  }
}

/**
 * What the person can do about `problem`: `retry`, or reading the decision
 * behind it. A blocked device keeps `retry`, which helps once the block ended.
 */
export function wayOut<A extends { readonly label: string; readonly onPress: () => void }>(
  problem: Problem,
  retry: A,
  intl: IntlShape,
): A {
  return problem.kind === "device_paused" ? retry : { ...retry, ...pageBehind(problem, intl) };
}
