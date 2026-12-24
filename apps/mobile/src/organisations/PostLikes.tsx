import { Panel, Text } from "@whitespace/ui";
import { useCallback, useEffect, useState } from "react";
import { useIntl } from "react-intl";
import { ActionScreen } from "../components/ActionScreen";
import { ProblemNotice } from "../components/ProblemNotice";
import { useLeave } from "../people/useLeave";
import type { AccountApi, LikersPage, Outcome } from "../session/controller";

/**
 * How many people like a post in the voice of an organisation, for its
 * members. The hub tells them no more than the number, so it says that too.
 */
export function PostLikes({
  api,
  post,
  organisation,
}: {
  api: AccountApi;
  post: string;
  organisation: string;
}) {
  const intl = useIntl();
  const leave = useLeave();
  const [answer, setAnswer] = useState<Outcome<LikersPage | null> | null>(null);
  const load = useCallback(async () => {
    setAnswer(null);
    setAnswer(await api.readLikers(post, null, organisation));
  }, [api, post, organisation]);
  useEffect(() => void load(), [load]);
  return (
    <ActionScreen testID="post-likes" back={leave}>
      <Text variant="title" role="heading">
        {intl.formatMessage({ id: "likers.howMany" })}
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
          <Text variant="label" aria-live="polite">
            {answer === null
              ? intl.formatMessage({ id: "likers.loading" })
              : answer.value === null
                ? intl.formatMessage({ id: "likers.goneForMembers" })
                : answer.value.total === 0
                  ? intl.formatMessage({ id: "likers.emptyTitle" })
                  : intl.formatMessage({ id: "likers.total" }, { count: answer.value.total })}
          </Text>
          {answer?.value !== null && (
            <Text variant="caption" tone="muted">
              {intl.formatMessage({ id: "likers.forMembers" })}
            </Text>
          )}
        </Panel>
      )}
    </ActionScreen>
  );
}
