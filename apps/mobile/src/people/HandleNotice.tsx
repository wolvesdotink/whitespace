import { Text } from "@whitespace/ui";
import { useIntl } from "react-intl";
import { ProblemNotice } from "../components/ProblemNotice";
import { isolate } from "../i18n/isolate";
import type { Outcome } from "../session/controller";

const WORDS = {
  person: { loading: "accountPage.loading", missing: "accountPage.missingBody" },
  organisation: { loading: "organisation.loading", missing: "organisationPage.missing" },
  project: { loading: "project.loading", missing: "projectPage.missing" },
} as const;

/** What a screen about the account with `handle`, or about an organisation or a project, says while it has nobody to show. */
export function HandleNotice({
  answer,
  kind = "person",
  handle,
  again,
}: {
  /** What the read answered: nothing yet, a problem, or that nobody is there. */
  answer: Outcome<unknown> | null;
  kind?: keyof typeof WORDS;
  handle: string;
  again: () => unknown;
}) {
  const intl = useIntl();
  if (answer === null) {
    return (
      <Text tone="muted" aria-live="polite">
        {intl.formatMessage({ id: WORDS[kind].loading })}
      </Text>
    );
  }
  if (answer.ok) {
    return (
      <Text>{intl.formatMessage({ id: WORDS[kind].missing }, { handle: isolate(handle) })}</Text>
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
