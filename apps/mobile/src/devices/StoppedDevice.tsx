import { Panel, PillButton, Text, useTheme } from "@whitespace/ui";
import { useState } from "react";
import { useIntl } from "react-intl";
import { StyleSheet, View } from "react-native";
import { ActionScreen } from "../components/ActionScreen";
import { ProblemNotice } from "../components/ProblemNotice";
import type { SessionState } from "../session/controller";
import { storesFor, useSnapshot } from "../state/accountStores";
import { dateOf } from "../statements/sentences";
import { ReplacementOutcome } from "./ReplacementOutcome";
import { ReplaceWords } from "./ReplaceWords";

/** Why the hub takes nothing from this device any more. */
export type Stopped =
  /**
   * Another device blocked it. `until` is when that signs it out for good.
   * `replaces`: it is not new, so replacing the words here lifts that.
   */
  | { readonly kind: "paused"; readonly until: number; readonly replaces: boolean }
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
  const { replacement: store } = storesFor(state.api);
  const { said } = useSnapshot(store);
  const [replacing, setReplacing] = useState(false);
  const cover = { ...StyleSheet.absoluteFill, backgroundColor: theme.colors.frame };
  const replaces = stopped.kind === "paused" && stopped.replaces;
  if (replacing && replaces) {
    return (
      <View style={cover}>
        <ReplaceWords api={state.api} leave={() => setReplacing(false)} />
      </View>
    );
  }
  return (
    <View style={cover}>
      <ActionScreen
        testID="stopped-device"
        actions={
          <>
            <PillButton
              variant={stopped.kind === "paused" ? "outline" : "primary"}
              label={intl.formatMessage({ id: busy ? "account.signingOut" : "account.signOut" })}
              onPress={signOut}
              disabled={busy}
            />
            {replaces && said === null && (
              <PillButton
                variant="primary"
                label={intl.formatMessage({ id: "replace.title" })}
                onPress={() => setReplacing(true)}
                disabled={busy}
              />
            )}
          </>
        }
      >
        <Panel gap="lg">
          <Text variant="title" level={1}>
            {intl.formatMessage({ id: "stopped.title" })}
          </Text>
          {said !== null && (
            <ReplacementOutcome
              api={state.api}
              said={said}
              store={store}
              start={() => setReplacing(true)}
            />
          )}
          {stopped.kind === "paused" ? (
            <>
              <Text role="alert">{intl.formatMessage({ id: "stopped.blocked" })}</Text>
              <Text>
                {intl.formatMessage(
                  { id: stopped.replaces ? "stopped.replaceHelp" : "stopped.blockedHelp" },
                  { date: dateOf(stopped.until) },
                )}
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
