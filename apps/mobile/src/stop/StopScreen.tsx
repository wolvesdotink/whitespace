import { Panel, PillButton, Text, useTheme } from "@whitespace/ui";
import { useCallback, useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { ActionScreen } from "../components/ActionScreen";
import { type FocusTarget, refocus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { isolate } from "../i18n/isolate";
import { useLeave } from "../people/useLeave";
import type { Problem } from "../session/problems";
import { type Recovery, readStopLink, stopByLink } from "./link";
import { useStopToken } from "./token";

/**
 * Stops a way back by mail for whoever has the link from the mail. It is
 * public: it signs nothing, and stops nothing before the press.
 */
export function StopScreen() {
  const intl = useIntl();
  const leave = useLeave();
  const token = useStopToken();
  return (
    <ActionScreen testID="stop" back={leave}>
      <Text variant="headline" level={1}>
        {intl.formatMessage({ id: "stop.title" })}
      </Text>
      {token === null ? (
        <Text>{intl.formatMessage({ id: "stop.noLink" })}</Text>
      ) : (
        <Request key={token} token={token} />
      )}
      <Text tone="muted">{intl.formatMessage({ id: "stop.never" })}</Text>
    </ActionScreen>
  );
}

function Request({ token }: { token: string }) {
  const intl = useIntl();
  const theme = useTheme();
  const [found, setFound] = useState<Recovery | "reading" | "stopped" | "over">("reading");
  const [problem, setProblem] = useState<Problem | null>(null);
  const [stopping, setStopping] = useState(false);
  const state = useRef<FocusTarget>(null);
  // One request at a time: a second press comes before the button is off, and
  // its answer would say "over" of what the first one stopped.
  const asking = useRef(false);
  const read = useCallback(async () => {
    if (asking.current) return;
    asking.current = true;
    setProblem(null);
    const answer = await readStopLink(token);
    asking.current = false;
    if (answer.ok) setFound(answer.value ?? "over");
    else setProblem(answer.problem);
  }, [token]);
  useEffect(() => void read(), [read]);
  const stop = async () => {
    if (asking.current) return;
    asking.current = true;
    setProblem(null);
    setStopping(true);
    const answer = await stopByLink(token);
    asking.current = false;
    setStopping(false);
    if (answer.ok) setFound(answer.value ?? "over");
    else setProblem(answer.problem);
  };
  const ended = found === "stopped" || found === "over";
  useEffect(() => {
    // The button that was pressed is gone.
    if (ended) refocus(state.current);
  }, [ended]);
  if (found === "reading" && problem !== null) {
    const again = { label: intl.formatMessage({ id: "common.tryAgain" }), onPress: read };
    return <ProblemNotice problem={problem} action={again} />;
  }
  return (
    <>
      <View ref={state} tabIndex={-1} aria-live="polite" style={{ gap: theme.space.lg }}>
        <Text>
          {typeof found === "string"
            ? intl.formatMessage({ id: `stop.${found}` })
            : intl.formatMessage(
                { id: found.opens_at * 1000 > Date.now() ? "stop.waits" : "stop.ready" },
                { began: found.started_at * 1000, opens: found.opens_at * 1000 },
              )}
        </Text>
        {typeof found === "object" && found.handle !== null && (
          <Text>
            {intl.formatMessage({ id: "stop.whose" }, { handle: isolate(`@${found.handle}`) })}
          </Text>
        )}
      </View>
      {ended && <Text>{intl.formatMessage({ id: "stop.mailbox" })}</Text>}
      {found === "stopped" && <Text>{intl.formatMessage({ id: "stop.again" })}</Text>}
      {typeof found === "object" && (
        <Panel gap="lg">
          <Text>{intl.formatMessage({ id: "stop.before" })}</Text>
          {problem !== null && <ProblemNotice problem={problem} />}
          <View style={{ flexDirection: "row" }}>
            <PillButton
              variant="primary"
              label={intl.formatMessage({ id: "stop.press" })}
              disabled={stopping}
              onPress={() => void stop()}
            />
          </View>
        </Panel>
      )}
    </>
  );
}
