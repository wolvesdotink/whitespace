import type { MessageId } from "@whitespace/i18n";
import { Icon, Panel, PillButton, Text } from "@whitespace/ui";
import { useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { ActionScreen } from "../components/ActionScreen";
import { type FocusTarget, refocus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { useSystemBack } from "../components/systemBack";
import { useFileQuestion, useIsAsked } from "../passkeys/useQuestion";
import type { SessionController } from "../session/controller";
import type { PasskeySetup, SetupState } from "../session/passkeySetup";
import type { Problem } from "../session/problems";
import { Confirm, useConfirmation } from "./Confirm";
import { KeepPhrase } from "./KeepPhrase";

/** The steps that a press goes on from. */
type Step = Exclude<SetupState["step"], "saved" | "kept">;

const TEXTS = {
  save: { title: "passkey.save.title", body: "passkey.save.body", press: "passkey.save.press" },
  use: { title: "passkey.use.title", body: "passkey.use.body", press: "passkey.use.press" },
  send: { title: "passkey.send.title", body: "passkey.send.body", press: "common.tryAgain" },
  check: { title: "passkey.check.title", body: "passkey.check.body", press: "passkey.use.press" },
  file: { title: "keyFile.check.title", body: "keyFile.check.body", press: "keyFile.choose" },
} as const satisfies Record<Step, Record<"title" | "body" | "press", MessageId>>;

type KeepAccountProps = {
  actions: SessionController;
  storageKept: boolean | null;
  /** Opens the system's sheet at once: the person pressed a button that said so. */
  pressed?: boolean;
  /** Whether "Not now" first says what the person risks. */
  askLater: boolean;
  onLater: () => void;
  /** Leaves the page once the account has a passkey. Without it, the session's state does. */
  onDone?: () => void;
};

/**
 * Gives the account a way back that does not hang on this device: a passkey,
 * or the recovery phrase on paper. Where this device has no passkeys, it is
 * the phrase alone. A key file that the settings put on the list and that
 * opened nothing yet is asked for here too.
 */
export function KeepAccount(props: KeepAccountProps) {
  const { actions, storageKept, askLater, onLater } = props;
  const [setup] = useState(() => actions.passkeySetup());
  // `alone` where no passkey can be made, so nothing leads to its page.
  const [words, setWords] = useState<"alone" | "chosen" | null>(setup === null ? "alone" : null);
  // One press opens one sheet, and none after the way back from the words.
  const [pressed, setPressed] = useState(props.pressed ?? false);
  if (setup !== null && words === null) {
    return (
      <KeepPasskey
        {...props}
        setup={setup}
        pressed={pressed}
        onWords={() => {
          setPressed(false);
          setWords("chosen");
        }}
        onWordsAlone={() => setWords("alone")}
      />
    );
  }
  return (
    <KeepPhrase
      lock={actions.screenLock()}
      read={() => actions.readPhrase()}
      storageKept={storageKept}
      onKept={() => actions.forgetPhrase()}
      onLater={words === "alone" ? onLater : () => setWords(null)}
      askLater={words === "alone" && askLater}
    />
  );
}

function KeepPasskey({
  actions,
  setup,
  pressed = false,
  askLater,
  onLater,
  onDone,
  onWords,
  onWordsAlone,
}: KeepAccountProps & {
  setup: PasskeySetup;
  onWords: () => void;
  /** Only the words are left (`PasskeySetup.read`). */
  onWordsAlone: () => void;
}) {
  const intl = useIntl();
  const say = (id: MessageId) => intl.formatMessage({ id });
  const [at, setAt] = useState<(SetupState & { step: Step }) | null>(null);
  const [unread, setUnread] = useState<Problem | null>(null);
  const [busy, setBusy] = useState(true);
  // The other ways stay open while the system asks, and taking one ends the question.
  const file = useFileQuestion(actions.keyFile());
  const isAsked = useIsAsked(setup.question) || file.isAsked;
  const isOff = busy && !isAsked;
  const running = useRef(false);
  const { confirming, ask, cancel, trigger } = useConfirmation(at?.step);
  const heading = useRef<FocusTarget>(null);
  const main = useRef<FocusTarget>(null);
  // The button is off while it works, and a browser then drops the focus. It
  // goes back there, or to the heading of what comes next.
  const stood = useRef(at?.step);
  useEffect(() => {
    if (busy) return;
    refocus(stood.current === at?.step ? main.current : heading.current);
    stood.current = at?.step;
  }, [busy, at?.step]);

  const go = async (run: () => Promise<SetupState | null>) => {
    // A second press can come before the button is disabled.
    if (running.current) return;
    running.current = true;
    setBusy(true);
    try {
      const next = await run();
      if (next === null) return;
      const { step } = next;
      if (step === "saved" || step === "kept") {
        actions.passkeyDone(step);
        onDone?.();
      } else setAt({ ...next, step });
    } catch {
      const problem = { kind: "unexpected" } as const;
      if (at === null) setUnread(problem);
      else setAt({ ...at, problem });
    } finally {
      running.current = false;
      setBusy(false);
    }
  };
  const read = async (press: boolean): Promise<SetupState | null> => {
    setUnread(null);
    const found = await setup.read();
    if (!found.ok) {
      setUnread(found.problem);
      return null;
    }
    if (found.value === null) {
      onWordsAlone();
      return null;
    }
    if (!press || found.value.step !== "save") return found.value;
    // Behind the sheet the page already says what it is about.
    setAt({ ...found.value, step: "save" });
    return setup.press("save");
  };
  // biome-ignore lint/correctness/useExhaustiveDependencies: the first read, once.
  useEffect(() => {
    void go(() => read(pressed));
    return () => setup.leave();
  }, []);

  const press = async (step: Step) =>
    step === "file" ? setup.file(await file.choose()) : setup.press(step);
  const later = () => {
    setup.question?.close();
    file.close();
    // The hub has what the check asks for, so nothing is at risk.
    if (askLater && at?.step !== "check" && at?.step !== "file") ask();
    else onLater();
  };
  const leave = useSystemBack(() => {
    if (isOff) return;
    if (confirming) cancel();
    else later();
  }, askLater);
  const text = at === null ? null : TEXTS[at.step];
  return (
    <ActionScreen
      testID="keep-account"
      actions={
        confirming ? (
          <Confirm
            question={say("passkey.confirmLater")}
            confirmLabel={say("passkey.confirmGoOn")}
            cancelLabel={say("common.cancel")}
            onConfirm={() => leave(onLater)}
            onCancel={cancel}
          />
        ) : (
          <>
            <PillButton
              ref={trigger}
              label={say("recovery.later")}
              onPress={later}
              disabled={isOff}
            />
            {/* Some browsers never say that somebody closed the dialog. */}
            {file.isAsked && <PillButton label={say("common.cancel")} onPress={file.close} />}
            {at?.another && (
              <PillButton
                label={say(at.step === "file" ? "passkey.save.press" : "passkey.another")}
                onPress={() => void go(() => setup.press("save"))}
                disabled={busy}
              />
            )}
            {(text !== null || unread !== null) && (
              <PillButton
                ref={main}
                variant="primary"
                label={say(busy ? "passkey.busy" : (text?.press ?? "common.tryAgain"))}
                onPress={() => void go(() => (at === null ? read(false) : press(at.step)))}
                disabled={busy}
              />
            )}
          </>
        )
      }
    >
      <Panel gap="lg">
        <Icon name="key" decorative />
        <View ref={heading} tabIndex={-1}>
          <Text variant="headline" role="heading">
            {say(text?.title ?? "account.keepTitle")}
          </Text>
        </View>
        {/* First, since the rest can be longer than the screen. */}
        {unread !== null && <ProblemNotice problem={unread} />}
        {at !== null && at.problem !== null && !busy && <ProblemNotice problem={at.problem} />}
        {text !== null && <Text>{say(text.body)}</Text>}
        {/* Here, since Android's bar for somebody without a passkey covers the actions. */}
        {!confirming && (
          <PillButton label={say("passkey.words")} onPress={onWords} disabled={isOff} />
        )}
        {at?.step === "save" && <Text>{say("passkey.save.until")}</Text>}
        {at === null && unread === null && (
          <Text tone="muted" aria-live="polite">
            {say("passkey.reading")}
          </Text>
        )}
      </Panel>
    </ActionScreen>
  );
}
