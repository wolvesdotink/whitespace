import { Text } from "@whitespace/ui";
import { useIntl } from "react-intl";
import { ProblemNotice } from "../components/ProblemNotice";
import { isolate } from "../i18n/isolate";
import type { Outcome } from "../session/controller";

/** What a screen about the account with `handle` says while it has no account to show. */
export function HandleNotice({
  answer,
  handle,
  again,
}: {
  /** What the read answered: nothing yet, a problem, or that nobody has the handle. */
  answer: Outcome<unknown> | null;
  handle: string;
  again: () => unknown;
}) {
  const intl = useIntl();
  if (answer === null) {
    return (
      <Text tone="muted" aria-live="polite">
        {intl.formatMessage({ id: "accountPage.loading" })}
      </Text>
    );
  }
  if (answer.ok) {
    return (
      <Text>
        {intl.formatMessage({ id: "accountPage.missingBody" }, { handle: isolate(handle) })}
      </Text>
    );
  }
  return (
    <ProblemNotice
      problem={answer.problem}
      action={{
        label: intl.formatMessage({ id: "common.tryAgain" }),
        onPress: () => void again(),
      }}
    />
  );
}
