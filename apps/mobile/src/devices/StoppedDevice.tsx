import { Panel, PillButton, Text, useTheme } from "@whitespace/ui";
import { useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { StyleSheet, View } from "react-native";
import { ActionScreen } from "../components/ActionScreen";
import { type FocusTarget, focus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { KeptMessages } from "../messages/KeptMessages";
import { MESSAGES_OFFERED } from "../messages/offered";
import { Confirm, useConfirmation } from "../onboarding/Confirm";
import type { AccountApi, SessionState } from "../session/controller";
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
  | { readonly kind: "ended"; readonly replaced: boolean }
  /**
   * So is every device since somebody came back into the account by mail, `at`
   * by their clock. `reads`: nothing signed this one out before, so whoever
   * holds it can go on reading its messages. Another device that blocked it
   * may have done so because it was stolen.
   */
  | { readonly kind: "recovered"; readonly at: number; readonly reads: boolean };

/**
 * Whether this device holds messages of the account, which nobody can read
 * anywhere else after a way back by mail. `null` until it is read, and if it
 * cannot be.
 */
function useHoldsMessages(api: AccountApi, asks: boolean): boolean | null {
  const [holds, setHolds] = useState<boolean | null>(null);
  useEffect(() => {
    if (!MESSAGES_OFFERED || !asks) return;
    let live = true;
    void api
      .holdsMessages()
      .catch(() => null)
      .then((value) => live && setHolds(value));
    return () => {
      live = false;
    };
  }, [api, asks]);
  return MESSAGES_OFFERED && asks && holds;
}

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
  const recovered = stopped.kind === "recovered";
  // Whatever became of a new key that this device sent, it holds no more.
  const outcome = useSnapshot(store).said;
  const said = recovered ? null : outcome;
  const holds = useHoldsMessages(state.api, recovered);
  const holdsMessages = holds !== false;
  const reads = recovered && stopped.reads && holds === true;
  const [reading, setReading] = useState(false);
  const readButton = useRef<FocusTarget>(null);
  const wasReading = useRef(false);
  useEffect(() => {
    if (wasReading.current && !reading) focus(readButton.current);
    wasReading.current = reading;
  }, [reading]);
  const { confirming, ask, cancel, trigger } = useConfirmation();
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
  if (reading && reads) {
    return (
      <View style={cover}>
        <KeptMessages api={state.api} leave={() => setReading(false)} />
      </View>
    );
  }
  return (
    <View style={cover}>
      <ActionScreen
        testID="stopped-device"
        actions={
          confirming ? (
            <Confirm
              question={intl.formatMessage({ id: "stopped.confirmMessages" })}
              confirmLabel={intl.formatMessage({ id: "account.signOut" })}
              cancelLabel={intl.formatMessage({ id: "common.cancel" })}
              onConfirm={() => {
                cancel();
                signOut();
              }}
              onCancel={cancel}
              busy={busy}
            />
          ) : (
            <>
              <PillButton
                ref={trigger}
                variant={stopped.kind === "paused" || reads ? "outline" : "primary"}
                label={intl.formatMessage({ id: busy ? "account.signingOut" : "account.signOut" })}
                onPress={holdsMessages ? ask : signOut}
                disabled={busy}
              />
              {reads && (
                <PillButton
                  ref={readButton}
                  variant="primary"
                  label={intl.formatMessage({ id: "stopped.readMessages" })}
                  onPress={() => setReading(true)}
                  disabled={busy}
                />
              )}
              {replaces && said === null && (
                <PillButton
                  variant="primary"
                  label={intl.formatMessage({ id: "replace.title" })}
                  onPress={() => setReplacing(true)}
                  disabled={busy}
                />
              )}
            </>
          )
        }
      >
        {/* A long text scrolls, which a keyboard does only from inside it. */}
        <View tabIndex={0} role="group" aria-label={intl.formatMessage({ id: "stopped.title" })}>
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
                <Text>{intl.formatMessage({ id: "stopped.blockedWayBack" })}</Text>
              </>
            ) : stopped.kind === "recovered" ? (
              <>
                <Text role="alert">
                  {intl.formatMessage({ id: "stopped.recovered" }, { date: dateOf(stopped.at) })}
                </Text>
                <Text>{intl.formatMessage({ id: "stopped.recoveredHelp" })}</Text>
                {holdsMessages && <Text>{intl.formatMessage({ id: "stopped.lastMessages" })}</Text>}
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
        </View>
      </ActionScreen>
    </View>
  );
}
