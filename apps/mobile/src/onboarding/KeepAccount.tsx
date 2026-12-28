import type { MessageId } from "@whitespace/i18n";
import { Icon, Panel, PillButton, Text } from "@whitespace/ui";
import { useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { ActionScreen } from "../components/ActionScreen";
import { ProblemNotice } from "../components/ProblemNotice";
import { useSystemBack } from "../components/systemBack";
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
} as const satisfies Record<Step, Record<"title" | "body" | "press", MessageId>>;

/** Whether another passkey can help after `problem` with the one that the hub knows. */
const helpsAnother = (problem: Problem | null) =>
  problem?.kind === "passkey" && problem.why !== "not_fitting" && problem.why !== "already_there";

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
 * the phrase alone.
 */
export function KeepAccount(props: KeepAccountProps) {
  const { actions, storageKept, askLater, onLater } = props;
  const [setup] = useState(() => actions.passkeySetup());
  const [words, setWords] = useState(false);
  if (setup !== null && !words) {
    return <KeepPasskey {...props} setup={setup} onWords={() => setWords(true)} />;
  }
  return (
    <KeepPhrase
      read={() => actions.readPhrase()}
      storageKept={storageKept}
      onKept={() => actions.forgetPhrase()}
      onLater={setup === null ? onLater : () => setWords(false)}
      askLater={setup === null && askLater}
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
}: KeepAccountProps & { setup: PasskeySetup; onWords: () => void }) {
  const intl = useIntl();
  const say = (id: MessageId) => intl.formatMessage({ id });
  const [at, setAt] = useState<{ step: Step; problem: Problem | null } | null>(null);
  const [unread, setUnread] = useState<Problem | null>(null);
  const [busy, setBusy] = useState(true);
  const running = useRef(false);
  const { confirming, ask, cancel, trigger } = useConfirmation(at?.step);

  const go = async (run: () => Promise<SetupState | null>) => {
    // A second press can come before the button is disabled.
    if (running.current) return;
    running.current = true;
    setBusy(true);
    try {
      const next = await run();
      if (next === null) return;
      const { step, problem } = next;
      if (step === "saved" || step === "kept") {
        actions.passkeyDone(step);
        onDone?.();
      } else setAt({ step, problem });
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
    // Without a handle there is no name for a passkey.
    if (found.value === null) {
      onWords();
      return null;
    }
    return press && found.value.step === "save" ? setup.press("save") : found.value;
  };
  // biome-ignore lint/correctness/useExhaustiveDependencies: the first read, once.
  useEffect(() => void go(() => read(pressed)), []);

  const later = askLater && at?.step !== "check" ? ask : onLater;
  const leave = useSystemBack(() => {
    if (busy) return;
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
              disabled={busy}
            />
            <PillButton label={say("passkey.words")} onPress={onWords} disabled={busy} />
            {at?.step === "check" && helpsAnother(at.problem) && (
              <PillButton
                label={say("passkey.another")}
                onPress={() => void go(() => setup.press("save"))}
                disabled={busy}
              />
            )}
            {(text !== null || unread !== null) && (
              <PillButton
                variant="primary"
                label={say(busy ? "passkey.busy" : (text?.press ?? "common.tryAgain"))}
                onPress={() => void go(() => (at === null ? read(false) : setup.press(at.step)))}
                disabled={busy}
              />
            )}
          </>
        )
      }
    >
      <Panel gap="lg">
        <Icon name="key" decorative />
        <Text variant="title" role="heading">
          {say(text?.title ?? "account.keepTitle")}
        </Text>
        {/* First, since the rest can be longer than the screen. */}
        {unread !== null && <ProblemNotice problem={unread} />}
        {at !== null && at.problem !== null && !busy && <ProblemNotice problem={at.problem} />}
        {text !== null && <Text>{say(text.body)}</Text>}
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
