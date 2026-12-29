import type { MessageId } from "@whitespace/i18n";
import { PillButton, Text, useTheme, webElement } from "@whitespace/ui";
import { type ReactNode, useCallback, useEffect, useRef, useState } from "react";
import { Keyboard, Platform, ScrollView, useWindowDimensions, View } from "react-native";
import { type FocusTarget, focus, refocus } from "../components/focus";
import { Opener } from "../components/Opener";

export type ConfirmProps = {
  /** What will happen, in plain words, already translated. */
  question: string;
  /** What else to know, which the person opens. Never what cannot be undone. */
  more?: { readonly label: string; readonly text: string };
  confirmLabel: string;
  cancelLabel: string;
  onConfirm: () => void;
  onCancel: () => void;
  /** Other ways to say yes, such as one that goes further than the first. */
  further?: readonly {
    readonly label: string;
    readonly onPress: () => void;
    /** Whether it can be pressed while the first one runs. */
    readonly whileBusy?: boolean;
  }[];
  busy?: boolean;
  /** Whether the person can cancel while it runs, since nothing is done yet. */
  mayCancel?: boolean;
  /** Why the last answer did not do it, above the question that stays open. */
  refused?: ReactNode;
  /**
   * What the person must do before the action is offered, such as typing
   * a word, between the question and the buttons. `ready` says whether
   * they did; until then the action is disabled.
   */
  gate?: { readonly field: ReactNode; readonly ready: boolean };
  /** The place around it scrolls, so the question stands in full, whatever the window's height. */
  inScroll?: boolean;
};

type Handle = FocusTarget;

/**
 * Asks before an action that cannot be undone. It goes in the screen's
 * action bar, in place of the button that asked, so the answer stays in
 * thumb reach. No dialog. Focus moves to the question when it appears, so
 * neither the keyboard nor a screen reader is left on a button that is gone,
 * and back to it while the action runs (`busy`). A phone's keyboard goes
 * away. A question higher than a third of the window scrolls, so the buttons
 * stay on the screen while the actions are a bar.
 */
export function Confirm({
  question,
  more,
  confirmLabel,
  cancelLabel,
  onConfirm,
  onCancel,
  further,
  busy = false,
  mayCancel = false,
  refused,
  gate,
  inScroll = false,
}: ConfirmProps) {
  const theme = useTheme();
  const { height } = useWindowDimensions();
  const asked = useRef<Handle>(null);
  const box = useRef<Handle>(null);
  useEffect(() => {
    if (Platform.OS !== "web") Keyboard.dismiss();
    focus(asked.current);
  }, []);
  // While the action runs, the buttons are disabled and leave the focus
  // order, and a browser drops focus that sits on one to the page. Focus
  // inside the question goes back to its text, so it stays where it was.
  useEffect(() => {
    if (busy && Platform.OS === "web") {
      const active = document.activeElement;
      if (active === null || active === document.body || webElement(box.current)?.contains(active))
        focus(asked.current);
    }
  }, [busy]);
  return (
    <View ref={box} style={{ gap: theme.space.md }} testID="confirm">
      {refused}
      <ScrollView
        style={{ flexGrow: 0, ...(!inScroll && { maxHeight: height / 3 }) }}
        contentContainerStyle={{ gap: theme.space.md }}
        persistentScrollbar
      >
        <View ref={asked} tabIndex={-1} testID="confirm-question">
          <Text role="alert">{question}</Text>
        </View>
        {more && (
          <Opener label={more.label}>
            <Text>{more.text}</Text>
          </Opener>
        )}
      </ScrollView>
      {gate?.field}
      <View style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
        <PillButton label={cancelLabel} onPress={onCancel} disabled={busy && !mayCancel} />
        <PillButton
          label={confirmLabel}
          onPress={onConfirm}
          disabled={busy || gate?.ready === false}
        />
        {further?.map(({ label, onPress, whileBusy }) => (
          <PillButton
            key={label}
            label={label}
            onPress={onPress}
            disabled={busy && whileBusy !== true}
          />
        ))}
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
 * person asked: if it changes, the question closes at once, and never opens
 * again with the new subject, so a tap that began on the old question
 * cannot confirm the new one. Focus that was in the question goes back to
 * the button that asked, which is in its place again, as on cancel. `close`
 * moves no focus, for an answer that leads to another screen.
 *
 * `askAfter` first reads whether the question needs one more sentence, which
 * `further` then holds: something only the device knows, and which can change
 * while the button stands there.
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
  // changes back. Its focus fell to the page when it left.
  useEffect(() => {
    if (asked !== null && !confirming) {
      setAsked(null);
      refocus(trigger.current);
    }
  }, [asked, confirming]);
  const ask = useCallback(() => setAsked({ subject: current.current }), []);
  const [further, setFurther] = useState<MessageId | null>(null);
  const askAfter = useCallback(
    async (read?: () => Promise<MessageId | null>) => {
      setFurther(read === undefined ? null : await read());
      ask();
    },
    [ask],
  );
  const cancel = useCallback(() => {
    cancelled.current = true;
    setAsked(null);
  }, []);
  const close = useCallback(() => setAsked(null), []);
  return { confirming, ask, askAfter, further, cancel, close, trigger };
}
