import type { MessageId } from "@whitespace/i18n";
import { Panel, Text } from "@whitespace/ui";
import { type ReactNode, useCallback, useEffect, useState } from "react";
import { useIntl } from "react-intl";
import { ActionScreen } from "../components/ActionScreen";
import { ProblemNotice } from "../components/ProblemNotice";
import { useLeave } from "../people/useLeave";
import type { Outcome } from "../session/controller";

/**
 * One fact about what an organisation published, which the hub answers only
 * to its members or to some of them, with the sentence of who they are.
 */
export function ForMembers<T>({
  words,
  read,
  children,
  testID,
}: {
  words: Readonly<Record<"title" | "loading" | "gone" | "whom", MessageId>>;
  /** Reads the fact, or `null` if the hub has it not for this account. The same function while the screen is open. */
  read: () => Promise<Outcome<T | null>>;
  children: (fact: T) => ReactNode;
  testID: string;
}) {
  const intl = useIntl();
  const leave = useLeave();
  const [answer, setAnswer] = useState<Outcome<T | null> | null>(null);
  const load = useCallback(async () => {
    setAnswer(null);
    setAnswer(await read());
  }, [read]);
  useEffect(() => void load(), [load]);
  return (
    <ActionScreen testID={testID} back={leave}>
      <Text variant="title" role="heading">
        {intl.formatMessage({ id: words.title })}
      </Text>
      {answer?.ok === false ? (
        <ProblemNotice
          problem={answer.problem}
          action={{
            label: intl.formatMessage({ id: "common.tryAgain" }),
            onPress: () => void load(),
          }}
        />
      ) : (
        <Panel>
          {answer === null || answer.value === null ? (
            <Text variant="label" aria-live="polite">
              {intl.formatMessage({ id: answer === null ? words.loading : words.gone })}
            </Text>
          ) : (
            children(answer.value)
          )}
          {answer?.value !== null && (
            <Text variant="caption" tone="muted">
              {intl.formatMessage({ id: words.whom })}
            </Text>
          )}
        </Panel>
      )}
    </ActionScreen>
  );
}
