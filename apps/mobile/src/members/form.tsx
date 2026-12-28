import type { MessageId } from "@whitespace/i18n";
import { PillButton, Text, useTheme } from "@whitespace/ui";
import { type Ref, useEffect, useRef } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { type FocusTarget, focus } from "../components/focus";
import type { Change } from "./useChange";

/**
 * What a form will do to the page. It takes focus when the form opens,
 * so a screen reader says it before the person comes to the first field.
 */
export function Warning({ id, testID }: { id: MessageId; testID: string }) {
  const intl = useIntl();
  const start = useRef<FocusTarget>(null);
  useEffect(() => focus(start.current), []);
  return (
    <View ref={start} tabIndex={-1} testID={testID}>
      <Text>{intl.formatMessage({ id })}</Text>
    </View>
  );
}

/** The end of a form. Closing it also forgets why its last change failed. */
export function FormButtons({
  label,
  send,
  change,
  cancel,
  ready = true,
  trigger = null,
}: {
  label: string;
  send: () => void;
  change: Change;
  cancel: () => void;
  /** Whether there is something to send. */
  ready?: boolean;
  /** The button that sends, where a question comes before it. */
  trigger?: Ref<FocusTarget>;
}) {
  const intl = useIntl();
  const theme = useTheme();
  const close = () => {
    change.clear();
    cancel();
  };
  return (
    <View style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
      <PillButton
        label={intl.formatMessage({ id: "common.cancel" })}
        onPress={close}
        disabled={change.busy}
      />
      <PillButton ref={trigger} label={label} onPress={send} disabled={change.busy || !ready} />
    </View>
  );
}
