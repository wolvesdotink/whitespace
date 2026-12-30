import type { OwnWayBack } from "@whitespace/crypto";
import { Panel, PillButton, Text } from "@whitespace/ui";
import { useCallback, useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { Platform, View } from "react-native";
import { ActionScreen } from "../components/ActionScreen";
import { type FocusTarget, focus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import type { Problem } from "../session/problems";
import type { WayBackApi } from "./api";
import type { Ready } from "./TakeBack";
import { useWhose } from "./useWhose";

/** The requests that this device began, each with the day from which it can go on, or the way on. */
export function OwnRequests({
  api,
  own,
  onForgotten,
  onReady,
  onTaken,
  onAsk,
  onBack,
}: {
  api: WayBackApi;
  own: readonly OwnWayBack[];
  onForgotten: () => void;
  onReady: (ready: Ready) => void;
  onTaken: () => void;
  onAsk: () => void;
  onBack: () => void;
}) {
  const intl = useIntl();
  const head = useRef<FocusTarget>(null);
  // The button that led here, or that removed one, is gone.
  // biome-ignore lint/correctness/useExhaustiveDependencies: each new list takes the focus.
  useEffect(() => focus(head.current), [own]);
  return (
    <ActionScreen testID="way-back" back={onBack}>
      <View ref={head} tabIndex={-1}>
        <Text variant="headline" level={1}>
          {intl.formatMessage({ id: "wayBack.title" })}
        </Text>
      </View>
      {own.map((request) => (
        <Request
          key={request.account}
          api={api}
          request={request}
          onForgotten={onForgotten}
          onReady={onReady}
          onTaken={onTaken}
        />
      ))}
      <PillButton label={intl.formatMessage({ id: "wayBack.another" })} onPress={onAsk} />
    </ActionScreen>
  );
}

function Request({
  api,
  request: { account, handle, times: known },
  onForgotten,
  onReady,
  onTaken,
}: {
  api: WayBackApi;
  request: OwnWayBack;
  onForgotten: () => void;
  onReady: (ready: Ready) => void;
  onTaken: () => void;
}) {
  const intl = useIntl();
  const whose = useWhose()(handle);
  const [times, setTimes] = useState(known);
  const [address, setAddress] = useState<string | null>(null);
  const [over, setOver] = useState(false);
  const [problem, setProblem] = useState<Problem | null>(null);
  const taken = useRef(onTaken);
  const read = useCallback(async () => {
    setProblem(null);
    const answer = await api.read(account);
    if (!answer.ok) return setProblem(answer.problem);
    if (answer.value.taken) return taken.current();
    setTimes(answer.value.times);
    setAddress(answer.value.address);
    setOver(answer.value.times === null);
  }, [api, account]);
  useEffect(() => void read(), [read]);
  // Nothing can bring the account back here then, and nobody else would end it.
  const isUseless = over || (problem?.kind === "email" && problem.why === "unavailable");
  const forget = async () => {
    const gone = await api.forget(account);
    if (gone.ok) onForgotten();
    else setProblem(gone.problem);
  };
  return (
    <Panel gap="lg">
      <Text aria-live="polite">
        {over
          ? intl.formatMessage({ id: "wayBack.over" }, { whose })
          : times === null
            ? intl.formatMessage({ id: "wayBack.unsure" }, { whose })
            : intl.formatMessage(
                { id: address === null ? "wayBack.waits" : "wayBack.ready" },
                {
                  whose,
                  began: times.startedAt * 1000,
                  opens: times.opensAt * 1000,
                  ends: times.endsAt * 1000,
                },
              )}
      </Text>
      {!over && (
        <Text>
          {intl.formatMessage({ id: Platform.OS === "web" ? "wayBack.browser" : "wayBack.app" })}
        </Text>
      )}
      {problem !== null && (
        <ProblemNotice
          problem={problem}
          action={{ label: intl.formatMessage({ id: "common.tryAgain" }), onPress: read }}
        />
      )}
      {!over && address !== null && (
        <PillButton
          variant="primary"
          label={intl.formatMessage({ id: "wayBack.take" })}
          onPress={() => onReady({ account, handle, address })}
        />
      )}
      {isUseless && (
        <PillButton
          label={intl.formatMessage({ id: "wayBack.forget" })}
          onPress={() => void forget()}
        />
      )}
    </Panel>
  );
}
