import { PillButton, Text, useTheme } from "@whitespace/ui";
import { type ComponentRef, useCallback, useEffect, useRef, useState } from "react";
import { AccessibilityInfo, Platform, View } from "react-native";

export type ConfirmProps = {
  /** What will happen, in plain words, already translated. */
  question: string;
  confirmLabel: string;
  cancelLabel: string;
  onConfirm: () => void;
  onCancel: () => void;
  busy?: boolean;
};

type Handle = ComponentRef<typeof View>;

/** Moves keyboard and screen reader focus to `view`. */
function focus(view: Handle | null): void {
  if (view === null) return;
  if (Platform.OS === "web") (view as unknown as HTMLElement).focus?.();
  else AccessibilityInfo.sendAccessibilityEvent(view, "focus");
}

/**
 * Asks before an action that cannot be undone. It goes in the screen's
 * action bar, in place of the button that asked, so the answer stays in
 * thumb reach. No dialog. Focus moves to the question when it appears, so
 * neither the keyboard nor a screen reader is left on a button that is gone.
 */
export function Confirm({
  question,
  confirmLabel,
  cancelLabel,
  onConfirm,
  onCancel,
  busy = false,
}: ConfirmProps) {
  const theme = useTheme();
  const asked = useRef<Handle>(null);
  useEffect(() => {
    focus(asked.current);
  }, []);
  return (
    <View style={{ gap: theme.space.md }} testID="confirm">
      <View ref={asked} tabIndex={-1} testID="confirm-question">
        <Text role="alert">{question}</Text>
      </View>
      <View style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
        <PillButton label={cancelLabel} onPress={onCancel} disabled={busy} />
        <PillButton label={confirmLabel} onPress={onConfirm} disabled={busy} />
      </View>
    </View>
  );
}

/**
 * The state of one confirmation: whether it is open, and a ref for the
 * button that opens it, which gets focus back when the person cancels.
 *
 * `subject` is what the question is about, such as whether a request may
 * have left. The confirmation is open only while it is the same as when the
 * person asked: if it changes, the question closes at once, without moving
 * focus, so a tap that began on the old question cannot confirm the new one.
 */
export function useConfirmation(subject?: unknown) {
  const [asked, setAsked] = useState<{ readonly subject: unknown } | null>(null);
  const confirming = asked !== null && Object.is(asked.subject, subject);
  const current = useRef(subject);
  current.current = subject;
  const trigger = useRef<Handle>(null);
  const cancelled = useRef(false);
  useEffect(() => {
    if (!confirming && cancelled.current) {
      cancelled.current = false;
      focus(trigger.current);
    }
  }, [confirming]);
  // A question whose subject changed stays closed, also if the subject
  // changes back.
  useEffect(() => {
    if (asked !== null && !confirming) setAsked(null);
  }, [asked, confirming]);
  const ask = useCallback(() => setAsked({ subject: current.current }), []);
  const cancel = useCallback(() => {
    cancelled.current = true;
    setAsked(null);
  }, []);
  return { confirming, ask, cancel, trigger };
}
