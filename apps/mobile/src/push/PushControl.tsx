import type { MessageId } from "@whitespace/i18n";
import { PillButton, Text, useTheme } from "@whitespace/ui";
import { useMemo } from "react";
import { useIntl } from "react-intl";
import { Linking, Platform, View } from "react-native";
import { ProblemNotice } from "../components/ProblemNotice";
import { useSnapshot } from "../state/accountStores";
import { GOOGLE, type PushStore, type PushTexts } from "./push";

/** The words of the notification: each pair is true for everything that an account it is for is told of. */
export function usePushTexts(): PushTexts {
  const intl = useIntl();
  return useMemo(
    () => ({
      signIn: {
        title: intl.formatMessage({ id: "push.title" }),
        body: intl.formatMessage({ id: "push.body" }),
        opens: "/inbox",
      },
      news: {
        title: intl.formatMessage({ id: "push.newsTitle" }),
        body: intl.formatMessage({ id: "push.newsBody" }),
        opens: "/inbox",
      },
    }),
    [intl],
  );
}

/** What each state says, and what a press does then: none where it could change nothing. */
const STATES = {
  reading: { says: "push.reading", press: null },
  on: { says: "push.on", press: { what: "turn_off", label: "push.turnOff" } },
  off: { says: "push.off", press: { what: "turn_on", label: "push.turnOn" } },
  unsupported: { says: "push.unsupported", press: null },
  home_screen: { says: "push.homeScreen", press: null },
  no_key: { says: "push.noKey", press: null },
  denied: { says: "push.denied", press: null },
  refused: { says: "push.refused", press: { what: "check", label: "common.tryAgain" } },
  ended: { says: "push.ended", press: { what: "turn_on", label: "push.turnOn" } },
  failed: { says: null, press: null },
} as const;

/** Whether this device is told of a new sign-in, and the button that changes it. */
export function PushControl({ push, offer = false }: { push: PushStore; offer?: boolean }) {
  const intl = useIntl();
  const theme = useTheme();
  const texts = usePushTexts();
  const { state, busy, ways } = useSnapshot(push);
  // Where the person picks the way, the buttons of the ways take the place of the one.
  const picks = ways !== null && ["off", "unsupported", "ended", "refused"].includes(state.kind);
  const failed = state.kind === "ended" || state.kind === "refused";
  const says = picks && !failed ? "push.offPick" : STATES[state.kind].says;
  const press = picks ? null : STATES[state.kind].press;
  const button = (label: MessageId, what: Parameters<PushStore["press"]>[0]) => (
    <PillButton
      label={intl.formatMessage({ id: label })}
      onPress={() => void push.press(what, texts)}
      disabled={busy}
    />
  );
  return (
    <View testID="push-control" style={{ gap: theme.space.md }}>
      {state.kind === "failed" && (
        <ProblemNotice
          problem={state.problem}
          action={{
            label: intl.formatMessage({ id: "common.tryAgain" }),
            onPress: () => void push.press("check", texts),
            disabled: busy,
          }}
        />
      )}
      {says !== null && <Text aria-live="polite">{intl.formatMessage({ id: says })}</Text>}
      {picks &&
        ways.map(({ id, name }) => (
          <View key={id} style={{ gap: theme.space.sm, alignItems: "flex-start" }}>
            <Text>
              {id === GOOGLE
                ? intl.formatMessage({ id: "push.googleLearns" })
                : intl.formatMessage({ id: "push.distributorLearns" }, { name })}
            </Text>
            <PillButton
              label={
                id === GOOGLE
                  ? intl.formatMessage({ id: "push.turnOnGoogle" })
                  : intl.formatMessage({ id: "push.turnOnDistributor" }, { name })
              }
              onPress={() => void push.press("turn_on", texts, id)}
              disabled={busy}
            />
          </View>
        ))}
      {picks && ways.every(({ id }) => id === GOOGLE) && (
        <Text>{intl.formatMessage({ id: "push.noDistributor" })}</Text>
      )}
      <View style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
        {press !== null && button(press.label, press.what)}
        {/* The phone asks no second time: only its settings can change it. */}
        {state.kind === "denied" && Platform.OS !== "web" && (
          <PillButton
            label={intl.formatMessage({ id: "push.settings" })}
            onPress={() => void Linking.openSettings()}
          />
        )}
        {/* A way that did not work would be tried again at each start. */}
        {(offer || (picks && state.kind === "refused")) && button("push.later", "turn_off")}
      </View>
    </View>
  );
}
