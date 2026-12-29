import type { OwnWayBack } from "@whitespace/crypto";
import { Text } from "@whitespace/ui";
import { useCallback, useEffect, useState } from "react";
import { useIntl } from "react-intl";
import { ActionScreen } from "../components/ActionScreen";
import { ProblemNotice } from "../components/ProblemNotice";
import type { Outcome } from "../session/controller";
import { AskForAccount } from "./AskForAccount";
import type { WayBackApi } from "./api";
import { OwnRequests } from "./OwnRequests";

/**
 * For somebody who can sign in with nothing: asks for the account by mail, and
 * then says each time when this device can go on.
 */
export function WayBackScreen({ api, onBack }: { api: WayBackApi; onBack: () => void }) {
  const intl = useIntl();
  const [own, setOwn] = useState<Outcome<readonly OwnWayBack[]> | null>(null);
  const [asks, setAsks] = useState(false);
  const read = useCallback(async () => {
    setOwn(await api.list());
    setAsks(false);
  }, [api]);
  useEffect(() => void read(), [read]);
  if (own === null) return null;
  if (!own.ok) {
    const again = { label: intl.formatMessage({ id: "common.tryAgain" }), onPress: read };
    return (
      <ActionScreen testID="way-back" back={onBack}>
        <Text variant="title" level={1}>
          {intl.formatMessage({ id: "wayBack.title" })}
        </Text>
        <ProblemNotice problem={own.problem} action={again} />
      </ActionScreen>
    );
  }
  return asks || own.value.length === 0 ? (
    <AskForAccount
      api={api}
      own={own.value}
      onBegun={() => void read()}
      onBack={asks ? () => setAsks(false) : onBack}
    />
  ) : (
    <OwnRequests
      api={api}
      own={own.value}
      onForgotten={() => void read()}
      onAsk={() => setAsks(true)}
      onBack={onBack}
    />
  );
}
