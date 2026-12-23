import { Panel, PillButton, Text, useTheme } from "@whitespace/ui";
import { useIntl } from "react-intl";
import { StyleSheet, View } from "react-native";
import { ActionScreen } from "../components/ActionScreen";
import { ProblemNotice } from "../components/ProblemNotice";
import type { SessionState } from "../session/controller";
import { dateOf } from "../statements/sentences";

/** Why the hub takes nothing from this device any more. */
export type Stopped =
  /** Another device blocked it. `until` is when that signs it out for good. */
  | { readonly kind: "paused"; readonly until: number }
  /** It is signed out for good. `replaced`: because the words were replaced without it. */
  | { readonly kind: "ended"; readonly replaced: boolean };

/** In place of the app on a paused or ended device: what happened, and the way out. */
export function StoppedDevice({
  stopped,
  state,
  signOut,
}: {
  stopped: Stopped;
  state: Extract<SessionState, { status: "signed_in" }>;
  signOut: () => void;
}) {
  const intl = useIntl();
  const theme = useTheme();
  const busy = state.busy !== null;
  return (
    <View style={{ ...StyleSheet.absoluteFill, backgroundColor: theme.colors.frame }}>
      <ActionScreen
        testID="stopped-device"
        actions={
          <PillButton
            variant={stopped.kind === "paused" ? "outline" : "primary"}
            label={intl.formatMessage({ id: busy ? "account.signingOut" : "account.signOut" })}
            onPress={signOut}
            disabled={busy}
          />
        }
      >
        <Panel gap="lg">
          <Text variant="title" level={1}>
            {intl.formatMessage({ id: "stopped.title" })}
          </Text>
          {stopped.kind === "paused" ? (
            <>
              <Text role="alert">{intl.formatMessage({ id: "stopped.blocked" })}</Text>
              <Text>
                {intl.formatMessage({ id: "stopped.blockedHelp" }, { date: dateOf(stopped.until) })}
              </Text>
            </>
          ) : (
            <Text role="alert">
              {intl.formatMessage({
                id: stopped.replaced ? "stopped.replaced" : "problem.deviceNotAccepted",
              })}
            </Text>
          )}
          {state.problem !== null && <ProblemNotice problem={state.problem} />}
        </Panel>
      </ActionScreen>
    </View>
  );
}
