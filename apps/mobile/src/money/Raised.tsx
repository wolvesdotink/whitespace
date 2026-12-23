import { Panel, Text, useSurface, useTheme } from "@whitespace/ui";
import { useCallback } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import type { ReaderApi } from "../session/controller";
import { euros } from "./amount";
import type { Raised } from "./api";
import { useRead } from "./useRead";

/** What `account` collects money for, on its page. Nothing before the hub answered, or where it shows none. */
export function RaisedPanel({ api, account }: { api: ReaderApi; account: string }) {
  const read = useCallback(() => api.money.readRaised(account), [api, account]);
  const [answer] = useRead(read, false);
  if (!answer?.ok || answer.value === null) return null;
  return <RaisedView raised={answer.value} titled="money.raised.title" />;
}

/** The goal with its bar, and the total, as everybody reads them. Neither says how many people gave. */
export function RaisedView({
  raised: { goal, total_at_least: least },
  titled,
}: {
  raised: Raised;
  titled: "money.raised.title" | "money.raised.own";
}) {
  const intl = useIntl();
  const state =
    goal &&
    intl.formatMessage(
      { id: "money.raised.state" },
      { percent: goal.percent, amount: euros(intl, goal.amount) },
    );
  return (
    <Panel testID="raised">
      <Text variant="title" level={2}>
        {intl.formatMessage({ id: titled })}
      </Text>
      {goal && state && (
        <>
          <Text>{goal.words}</Text>
          <Bar percent={goal.percent} state={state} />
          <Text>{state}</Text>
        </>
      )}
      {least != null && (
        <Text>
          {intl.formatMessage({ id: "money.raised.sum" }, { least, amount: euros(intl, least) })}
        </Text>
      )}
      <Text variant="caption" tone="muted">
        {intl.formatMessage({ id: "money.raised.asOf" })}
      </Text>
    </Panel>
  );
}

/** Inside the panel, whose colours it takes. */
function Bar({ percent, state }: { percent: number; state: string }) {
  const intl = useIntl();
  const theme = useTheme();
  const { foreground } = useSurface();
  return (
    <View
      accessible
      role="progressbar"
      aria-label={intl.formatMessage({ id: "money.raised.bar" })}
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={percent}
      aria-valuetext={state}
      style={{
        height: theme.space.md,
        borderRadius: theme.radius.pill,
        borderWidth: theme.borderWidth.thin,
        borderColor: foreground,
        overflow: "hidden",
      }}
    >
      <View style={{ height: "100%", width: `${percent}%`, backgroundColor: foreground }} />
    </View>
  );
}
