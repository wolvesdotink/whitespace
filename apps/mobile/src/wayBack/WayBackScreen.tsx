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
import { type Ready, TakeBack } from "./TakeBack";
import { YouAreBack } from "./YouAreBack";

/**
 * For somebody who can sign in with nothing: asks for the account by mail, and
 * says each time when this device can go on, and takes the account then.
 */
export function WayBackScreen({ api, onBack }: { api: WayBackApi; onBack: () => void }) {
  const intl = useIntl();
  const [own, setOwn] = useState<Outcome<readonly OwnWayBack[]> | null>(null);
  const [asks, setAsks] = useState(false);
  const [ready, setReady] = useState<Ready | null>(null);
  const [isBack, setBack] = useState(false);
  const read = useCallback(async () => {
    setOwn(await api.list());
    setAsks(false);
    setReady(null);
  }, [api]);
  useEffect(() => void read(), [read]);
  if (isBack) return <YouAreBack onEnter={() => void api.enter()} />;
  if (own === null) return null;
  if (!own.ok) {
    const again = { label: intl.formatMessage({ id: "common.tryAgain" }), onPress: read };
    return (
      <ActionScreen testID="way-back" back={onBack}>
        <Text variant="headline" level={1}>
          {intl.formatMessage({ id: "wayBack.title" })}
        </Text>
        <ProblemNotice problem={own.problem} action={again} />
      </ActionScreen>
    );
  }
  if (ready !== null) {
    return (
      <TakeBack
        api={api}
        ready={ready}
        onTaken={() => setBack(true)}
        onNotNow={() => void read()}
        onBack={() => setReady(null)}
      />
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
      onReady={setReady}
      onTaken={() => setBack(true)}
      onAsk={() => setAsks(true)}
      onBack={onBack}
    />
  );
}
