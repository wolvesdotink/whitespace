import type { MessageId } from "@whitespace/i18n";
import { Text } from "@whitespace/ui";
import { type ReactNode, useCallback, useEffect, useState } from "react";
import { useIntl } from "react-intl";
import { ActionScreen } from "../components/ActionScreen";
import { ProblemNotice } from "../components/ProblemNotice";
import type { Outcome } from "../session/controller";

/** A screen that asks the hub, by `read`, for what it shows, each time it opens. */
export function Opening<T>({
  testID,
  back,
  read,
  loading = "places.loading",
  children,
}: {
  testID: string;
  back: () => void;
  /** The same function while the screen is open. */
  read: () => Promise<Outcome<T>>;
  loading?: MessageId;
  children: (value: T) => ReactNode;
}) {
  const intl = useIntl();
  const [answer, setAnswer] = useState<Outcome<T> | null>(null);
  const load = useCallback(async () => {
    setAnswer(null);
    setAnswer(await read());
  }, [read]);
  useEffect(() => void load(), [load]);
  if (answer?.ok) return children(answer.value);
  return (
    <ActionScreen testID={testID} back={back}>
      {answer === null ? (
        <Text tone="muted" aria-live="polite">
          {intl.formatMessage({ id: loading })}
        </Text>
      ) : (
        <ProblemNotice
          problem={answer.problem}
          {...(answer.problem.kind !== "post_gone" && {
            action: {
              label: intl.formatMessage({ id: "common.tryAgain" }),
              onPress: () => void load(),
            },
          })}
        />
      )}
    </ActionScreen>
  );
}
